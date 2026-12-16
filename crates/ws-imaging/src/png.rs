//! PNG and APNG: a chunk walk of our own, then the png crate for the pixels.
//!
//! The walk reads every chunk header in one pass. It finds the image header
//! and the animation control, collects the metadata chunks and checks that
//! the file ends with `IEND` and nothing after it. The png crate checks the
//! chunk checksums and decodes.

use std::io::Cursor;

use png::{BitDepth, ColorType, Transformations};

use crate::raster::{Frame, Layout};
use crate::{
    Colour, ColourModel, ImageInfo, ImageType, Limit, Limits, Metadata, Orientation,
    PersonalMetadata, Refusal, exif,
};

struct Walk<'a> {
    width: u32,
    height: u32,
    bit_depth: u8,
    colour_type: u8,
    has_transparency: bool,
    /// Frames of the animation, 1 for a still image.
    frames: u32,
    /// Whether the file has an animation control chunk.
    animated: bool,
    /// Whether the `IDAT` image is the first frame of the animation. If not,
    /// it is a still image for viewers without APNG support.
    idat_in_animation: bool,
    /// Pixels of all frames the decoder decodes.
    total_pixels: u64,
    exif: Option<&'a [u8]>,
    icc_profile: bool,
    text: bool,
}

const SIGNATURE_LEN: usize = 8;
const XMP_KEYWORD: &[u8] = b"XML:com.adobe.xmp";
const RAW_PROFILE: &[u8] = b"Raw profile type ";

/// Chunks the walk accepts without reading them: the palette, the colour
/// chunks and the APNG frame data. The walk reads `IHDR`, `IDAT`, `IEND`,
/// `tRNS`, `iCCP`, `eXIf`, the text chunks, `acTL` and `fcTL`, and refuses
/// every other chunk, since the hub cannot tell what it holds.
const PLAIN_CHUNKS: [&[u8; 4]; 9] = [
    b"PLTE", b"sRGB", b"gAMA", b"cHRM", b"cICP", b"pHYs", b"sBIT", b"bKGD", b"fdAT",
];

/// Refuses a text chunk whose keyword marks metadata the hub refuses.
/// Keywords are compared without regard to case.
fn check_keyword(keyword: &[u8]) -> Result<(), Refusal> {
    use PersonalMetadata::{Iptc, Owner, Unchecked, Xmp};
    if keyword.eq_ignore_ascii_case(XMP_KEYWORD) {
        return Err(Refusal::PersonalMetadata(Xmp));
    }
    if keyword.eq_ignore_ascii_case(b"Author") {
        return Err(Refusal::PersonalMetadata(Owner));
    }
    if let Some(prefix) = keyword.get(..RAW_PROFILE.len())
        && prefix.eq_ignore_ascii_case(RAW_PROFILE)
    {
        // Metadata blocks written as hex text by some tools.
        let profile = keyword[RAW_PROFILE.len()..].to_ascii_lowercase();
        return Err(Refusal::PersonalMetadata(match &profile[..] {
            b"xmp" => Xmp,
            b"iptc" | b"8bim" => Iptc,
            _ => Unchecked,
        }));
    }
    Ok(())
}

fn walk<'a>(bytes: &'a [u8], limits: &Limits) -> Result<Walk<'a>, Refusal> {
    let len = bytes.len();
    let mut i = SIGNATURE_LEN;
    let mut header: Option<(u32, u32, u8, u8)> = None;
    let mut has_transparency = false;
    let mut animation_frames: Option<u32> = None;
    let mut frame_controls = 0u32;
    let mut frame_pixels = 0u64;
    let mut idat_seen = false;
    let mut idat_in_animation = false;
    let mut exif = None;
    let mut icc_profile = false;
    let mut text = false;
    loop {
        if i + 8 > len {
            return Err(Refusal::Truncated);
        }
        let length = u32::from_be_bytes([bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]]);
        if length > i32::MAX as u32 {
            return Err(Refusal::Malformed("a PNG chunk length above 2^31 - 1"));
        }
        let kind: [u8; 4] = [bytes[i + 4], bytes[i + 5], bytes[i + 6], bytes[i + 7]];
        let data_start = i + 8;
        // Data, then a 4-byte checksum.
        let end = data_start.saturating_add(length as usize + 4);
        if end > len {
            return Err(Refusal::Truncated);
        }
        let data = &bytes[data_start..end - 4];
        i = end;

        if header.is_none() && &kind != b"IHDR" {
            return Err(Refusal::Malformed("a PNG that does not start with IHDR"));
        }
        match &kind {
            b"IHDR" => {
                if header.is_some() || data.len() != 13 {
                    return Err(Refusal::Malformed("a bad PNG image header"));
                }
                let width = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
                let height = u32::from_be_bytes([data[4], data[5], data[6], data[7]]);
                if width == 0 || height == 0 {
                    return Err(Refusal::Malformed("a PNG with width or height 0"));
                }
                if width > limits.max_width {
                    return Err(Refusal::OverLimit(Limit::Width));
                }
                if height > limits.max_height {
                    return Err(Refusal::OverLimit(Limit::Height));
                }
                header = Some((width, height, data[8], data[9]));
            }
            b"acTL" => {
                if idat_seen || animation_frames.is_some() || data.len() != 8 {
                    return Err(Refusal::Malformed("a bad PNG animation control"));
                }
                let frames = u32::from_be_bytes([data[0], data[1], data[2], data[3]]);
                if frames == 0 {
                    return Err(Refusal::Malformed("a PNG animation of 0 frames"));
                }
                if frames > limits.max_frames {
                    return Err(Refusal::OverLimit(Limit::Frames));
                }
                animation_frames = Some(frames);
            }
            b"fcTL" => {
                // A sequence number, then the frame's width, height and
                // offsets.
                let Some((width, height)) = header.map(|h| (h.0, h.1)) else {
                    return Err(Refusal::Malformed("a bad PNG frame control"));
                };
                if data.len() != 26 {
                    return Err(Refusal::Malformed("a bad PNG frame control"));
                }
                let field = |at: usize| {
                    u64::from(u32::from_be_bytes([
                        data[at],
                        data[at + 1],
                        data[at + 2],
                        data[at + 3],
                    ]))
                };
                let (w, h, x, y) = (field(4), field(8), field(12), field(16));
                if w == 0 || h == 0 || x + w > u64::from(width) || y + h > u64::from(height) {
                    return Err(Refusal::Malformed("a PNG frame outside the image"));
                }
                frame_pixels = frame_pixels.saturating_add(w * h);
                frame_controls += 1;
                if !idat_seen {
                    idat_in_animation = true;
                }
                if frame_controls > animation_frames.unwrap_or(0) {
                    return Err(Refusal::Malformed(
                        "more PNG frames than the animation control says",
                    ));
                }
            }
            b"IDAT" => idat_seen = true,
            b"tRNS" => has_transparency = true,
            b"iCCP" => icc_profile = true,
            b"eXIf" => {
                if exif.is_some() {
                    return Err(Refusal::Malformed("more than one EXIF block"));
                }
                exif = Some(data);
            }
            b"tEXt" | b"zTXt" | b"iTXt" => {
                check_keyword(data.split(|&b| b == 0).next().unwrap_or_default())?;
                text = true;
            }
            b"IEND" => {
                if i != len {
                    return Err(Refusal::TrailingData);
                }
                break;
            }
            other if PLAIN_CHUNKS.contains(&other) => {}
            _ => return Err(Refusal::PersonalMetadata(PersonalMetadata::Unchecked)),
        }
    }
    let Some((width, height, bit_depth, colour_type)) = header else {
        return Err(Refusal::Malformed("a PNG without an image header"));
    };
    if !idat_seen {
        return Err(Refusal::Malformed("a PNG without image data"));
    }
    let frames = animation_frames.unwrap_or(1);
    if animation_frames.is_some() && frame_controls != frames {
        return Err(Refusal::Malformed(
            "fewer PNG frames than the animation control says",
        ));
    }
    let image_pixels = u64::from(width) * u64::from(height);
    let total_pixels = match animation_frames {
        None => image_pixels,
        // The image data is decoded too when it is no frame of its own.
        Some(_) if idat_in_animation => frame_pixels,
        Some(_) => frame_pixels.saturating_add(image_pixels),
    };
    Ok(Walk {
        total_pixels,
        width,
        height,
        bit_depth,
        colour_type,
        has_transparency,
        frames,
        animated: animation_frames.is_some(),
        idat_in_animation,
        exif,
        icc_profile,
        text,
    })
}

/// The bytes the png crate 0.18.1 holds for the image, read from its source
/// and measured. The output: the decoder expands every pixel to 8-bit grey
/// or RGB, with alpha when the image has an alpha channel or a `tRNS`
/// chunk, and decodes every frame of an animation into the same buffer.
/// Its buffer of filtered rows keeps a few rows and grows in steps of
/// 128 KiB (`decoder/unfiltering_buffer.rs`); measured, it and the inflate
/// state took 13 raw rows at most, so the estimate counts 32 raw rows and
/// 256 KiB.
fn decoded_bytes(walk: &Walk<'_>) -> u64 {
    let (stored, output) = match walk.colour_type {
        2 => (3, 3),
        3 => (1, 3),
        4 => (2, 2),
        6 => (4, 4),
        _ => (1, 1),
    };
    let output = output + u64::from(walk.has_transparency && matches!(walk.colour_type, 0 | 2 | 3));
    let raw_row = (u64::from(walk.width) * stored * u64::from(walk.bit_depth)).div_ceil(8) + 1;
    u64::from(walk.width) * u64::from(walk.height) * output + raw_row * 32 + (256 << 10)
}

pub(crate) fn decode(
    bytes: &[u8],
    limits: &Limits,
    sink: &mut dyn FnMut(&Frame<'_>, Orientation),
) -> Result<ImageInfo, Refusal> {
    let walk = walk(bytes, limits)?;
    let orientation = match walk.exif {
        Some(block) => exif::read(block)?.orientation.unwrap_or_default(),
        None => Orientation::Normal,
    };
    // Viewers do not agree on whether to apply an orientation stored in a
    // PNG, so the hub accepts only the normal one.
    if orientation != Orientation::Normal {
        return Err(Refusal::UnsupportedOrientation);
    }

    let (w, h) = (u64::from(walk.width), u64::from(walk.height));
    limits
        .check_frame(walk.width, walk.height, decoded_bytes(&walk))
        .map_err(Refusal::OverLimit)?;
    limits
        .check_frames(walk.frames, walk.total_pixels)
        .map_err(Refusal::OverLimit)?;

    let mut decoder = png::Decoder::new_with_limits(
        Cursor::new(bytes),
        png::Limits {
            bytes: limits.decoded_bytes_usize(),
        },
    );
    decoder.set_transformations(Transformations::normalize_to_color8());
    // The walk has read the text and the profile chunks. Skipping them here
    // means the decoder never inflates them.
    decoder.set_ignore_text_chunk(true);
    decoder.set_ignore_iccp_chunk(true);
    let bad = |_| Refusal::Malformed("the PNG data does not decode");
    let mut reader = decoder.read_info().map_err(bad)?;
    let info = reader.info();
    if (info.width, info.height) != (walk.width, walk.height) {
        return Err(Refusal::Malformed("the PNG headers disagree"));
    }
    let (colour_type, depth) = reader.output_color_type();
    let layout = match colour_type {
        ColorType::Grayscale => Layout::Grey,
        ColorType::GrayscaleAlpha => Layout::GreyAlpha,
        ColorType::Rgb => Layout::Rgb,
        ColorType::Rgba => Layout::Rgba,
        ColorType::Indexed => return Err(Refusal::Malformed("the PNG palette was not expanded")),
    };
    if depth != BitDepth::Eight {
        return Err(Refusal::Malformed("the PNG was not reduced to 8 bits"));
    }
    let size = reader
        .output_buffer_size()
        .ok_or(Refusal::OverLimit(Limit::DecodedBytes))?;
    if size as u64 != w * h * layout.channels() as u64 {
        return Err(Refusal::Malformed("the PNG headers disagree"));
    }
    let mut pixels = crate::allocate(size)?;

    let first = reader.next_frame(&mut pixels).map_err(bad)?;
    if (first.width, first.height) != (walk.width, walk.height) {
        return Err(Refusal::Malformed("the PNG headers disagree"));
    }
    sink(
        &Frame {
            width: walk.width,
            height: walk.height,
            layout,
            pixels: &pixels,
        },
        orientation,
    );
    // The rest of the animation. Each frame is decoded to check it, into
    // the same buffer, which holds any frame since frames fit the image.
    let rest = if walk.animated {
        walk.frames - u32::from(walk.idat_in_animation)
    } else {
        0
    };
    for _ in 0..rest {
        reader.next_frame(&mut pixels).map_err(bad)?;
    }
    reader.finish().map_err(bad)?;

    Ok(ImageInfo {
        image_type: ImageType::Png,
        width: walk.width,
        height: walk.height,
        orientation,
        has_alpha: matches!(walk.colour_type, 4 | 6) || walk.has_transparency,
        frames: walk.frames,
        colour: Colour {
            model: match walk.colour_type {
                0 | 4 => ColourModel::Grey,
                3 => ColourModel::Indexed,
                _ => ColourModel::Rgb,
            },
            bit_depth: walk.bit_depth,
            icc_profile: walk.icc_profile,
        },
        metadata: Metadata {
            exif: walk.exif.is_some(),
            text: walk.text,
        },
    })
}
