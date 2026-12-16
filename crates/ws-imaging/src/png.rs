//! PNG and APNG: a chunk walk of our own, then the png crate for the pixels.
//!
//! The walk reads every chunk header in one pass. It finds the image header
//! and the animation control, checks the length of every chunk it accepts,
//! collects the metadata chunks and the image data of each frame, and
//! checks that the file ends with `IEND` and nothing after it. Before the
//! decoder runs, each zlib stream of image data is inflated once to check
//! that it gives exactly the rows of its frame and ends with its last
//! chunk. The png crate checks the chunk checksums and decodes.

use std::io::Cursor;

use png::{BitDepth, ColorType, Transformations};

use crate::raster::{Frame, Layout};
use crate::{
    Colour, ColourModel, ImageInfo, ImageType, Limit, Limits, Metadata, Orientation,
    PersonalMetadata, Refusal, exif, icc, zlib,
};

struct Walk<'a> {
    /// The whole file, which the streams point into.
    bytes: &'a [u8],
    width: u32,
    height: u32,
    bit_depth: u8,
    colour_type: u8,
    interlaced: bool,
    has_transparency: bool,
    /// Frames of the animation, 1 for a still image.
    frames: u32,
    /// Whether the file has an animation control chunk.
    animated: bool,
    /// Pixels of all frames the decoder decodes.
    total_pixels: u64,
    /// The image data: the `IDAT` stream at the image size, then the
    /// `fdAT` stream of each later frame at the frame's size.
    streams: Vec<Stream>,
    exif: Option<&'a [u8]>,
    icc_profile: bool,
    text: bool,
}

/// One zlib stream of image data. The walk keeps where its first chunk
/// starts, not the chunks, so a file of many small chunks costs no memory
/// per chunk.
struct Stream {
    width: u32,
    height: u32,
    /// The offset of its first `IDAT` or `fdAT` chunk, if it has one.
    first: Option<usize>,
}

/// What the stream check returns when a chunk the walk accepted does not
/// fit the file, or miniz_oxide reports reading or writing past its
/// buffers: states no input reaches.
const UNFIT: Refusal = Refusal::Defect("a PNG chunk the walk accepted does not fit the file");
const INFLATER: Refusal = Refusal::Defect("miniz_oxide read or wrote past its buffers");

/// The data of the chunks of `kind` from `at` up to the first chunk of
/// another kind, without the sequence number of `fdAT`. The walk checked
/// every chunk length and that a chunk of another kind follows, so a chunk
/// that does not fit is a defect of the crate: the iterator gives [`UNFIT`]
/// and ends.
fn stream_parts(bytes: &[u8], at: usize) -> impl Iterator<Item = Result<&[u8], Refusal>> {
    let mut rest = Some(bytes.get(at..).ok_or(UNFIT));
    let kind = bytes.get(at..).and_then(|chunk| chunk.get(4..8));
    let skip = if kind == Some(b"fdAT") { 4 } else { 0 };
    std::iter::from_fn(move || {
        let chunk = match rest.take()? {
            Ok(chunk) => chunk,
            Err(defect) => return Some(Err(defect)),
        };
        let Some((&[l0, l1, l2, l3, k0, k1, k2, k3], body)) = chunk.split_first_chunk::<8>() else {
            return Some(Err(UNFIT));
        };
        if Some(&[k0, k1, k2, k3][..]) != kind {
            return None;
        }
        let length = u32::from_be_bytes([l0, l1, l2, l3]) as usize;
        // The data, then the 4-byte checksum, then the next chunk.
        let parts = body
            .split_at_checked(length)
            .and_then(|(data, after)| Some((data.get(skip..)?, after.get(4..)?)));
        let Some((data, after)) = parts else {
            return Some(Err(UNFIT));
        };
        rest = Some(Ok(after));
        Some(Ok(data))
    })
}

const SIGNATURE_LEN: usize = 8;
const XMP_KEYWORD: &[u8] = b"XML:com.adobe.xmp";
const RAW_PROFILE: &[u8] = b"Raw profile type ";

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
    if let Some((prefix, profile)) = keyword.split_at_checked(RAW_PROFILE.len())
        && prefix.eq_ignore_ascii_case(RAW_PROFILE)
    {
        // Metadata blocks written as hex text by some tools.
        let profile = profile.to_ascii_lowercase();
        return Err(Refusal::PersonalMetadata(match &profile[..] {
            b"xmp" => Xmp,
            b"iptc" | b"8bim" => Iptc,
            _ => Unchecked,
        }));
    }
    Ok(())
}

/// Checks the length of a chunk the walk accepts without reading it, for
/// the image's colour type, so that it carries no bytes beyond its fields.
fn check_length(kind: &[u8; 4], len: usize, colour_type: u8) -> Result<(), Refusal> {
    let ok = match kind {
        b"PLTE" => len.is_multiple_of(3) && (3..=768).contains(&len),
        b"tRNS" => match colour_type {
            0 => len == 2,
            2 => len == 6,
            3 => len <= 256,
            _ => false,
        },
        b"sRGB" => len == 1,
        b"gAMA" | b"cICP" => len == 4,
        b"cHRM" => len == 32,
        b"pHYs" => len == 9,
        b"sBIT" => {
            len == match colour_type {
                0 => 1,
                4 => 2,
                6 => 4,
                _ => 3,
            }
        }
        b"bKGD" => {
            len == match colour_type {
                3 => 1,
                0 | 4 => 2,
                _ => 6,
            }
        }
        _ => true,
    };
    if !ok {
        return Err(Refusal::Malformed("a PNG chunk of the wrong length"));
    }
    Ok(())
}

/// Chunks that may occur once at most.
const SINGLE_CHUNKS: [&[u8; 4]; 12] = [
    b"PLTE", b"tRNS", b"iCCP", b"sRGB", b"gAMA", b"cHRM", b"cICP", b"pHYs", b"sBIT", b"bKGD",
    b"eXIf", b"acTL",
];

/// The `gAMA` values the walk accepts: the gammas of common displays, from
/// 1/2.5 to 1/1.8 (older Macs), around sRGB's 1/2.2 (45455), times
/// 100000. Browsers apply the gamma when no `sRGB`, `iCCP` or `cICP` chunk
/// is present, and the hub reads every pixel as sRGB, so a gamma of 1.0
/// would show viewers a lighter picture than the hub sees, and an extreme
/// one a picture where the hub sees near black. Within these bounds a tone
/// moves by at most 19 levels of 255.
const GAMMA: std::ops::RangeInclusive<u32> = 40_000..=55_556;

fn check_gamma(data: &[u8]) -> Result<(), Refusal> {
    let gamma = data
        .first_chunk::<4>()
        .map(|b| u32::from_be_bytes(*b))
        .ok_or(Refusal::Malformed("a bad PNG gamma"))?;
    if !GAMMA.contains(&gamma) {
        return Err(Refusal::Malformed("a PNG gamma far from sRGB's"));
    }
    Ok(())
}

/// A `cICP` chunk must describe sRGB, or leave its fields unspecified:
/// BT.709 primaries (1) or unspecified (2), the sRGB transfer function
/// (13) or unspecified (2), the RGB matrix (0, the only one PNG allows)
/// and full range. Browsers apply it in preference to every other colour
/// chunk; PQ and HLG transfer, other primaries or narrow range would show
/// viewers another picture than the hub's sRGB reading.
fn check_cicp(data: &[u8]) -> Result<(), Refusal> {
    match data {
        [1 | 2, 13 | 2, 0, 1] => Ok(()),
        _ => Err(Refusal::Malformed("a PNG cICP chunk other than sRGB")),
    }
}

/// Reads an `iCCP` chunk: a keyword, the compression method 0, and the
/// profile as a zlib stream that must end with the chunk. Returns the
/// profile, at most `max` bytes.
fn icc_chunk(data: &[u8], max: u64) -> Result<Vec<u8>, Refusal> {
    let bad = Refusal::Malformed("a bad PNG ICC profile chunk");
    let nul = data.iter().position(|&b| b == 0).ok_or(bad.clone())?;
    // The keyword's NUL, then the compression method 0.
    let (true, Some([_, 0, stream @ ..])) = ((1..=79).contains(&nul), data.get(nul..)) else {
        return Err(bad);
    };
    let mut profile = Vec::new();
    match zlib::inflate([stream], max, Some(&mut profile)) {
        Ok(_) => Ok(profile),
        Err(zlib::Error::TooLong) => Err(Refusal::OverLimit(Limit::MetadataBytes)),
        Err(zlib::Error::Defect) => Err(INFLATER),
        Err(zlib::Error::Corrupt | zlib::Error::Trailing) => Err(bad),
    }
}

fn walk<'a>(bytes: &'a [u8], limits: &Limits) -> Result<Walk<'a>, Refusal> {
    let len = bytes.len();
    let mut i = SIGNATURE_LEN;
    let mut header: Option<(u32, u32, u8, u8, bool)> = None;
    let mut has_transparency = false;
    let mut animation_frames: Option<u32> = None;
    let mut frame_controls = 0u32;
    let mut frame_pixels = 0u64;
    let mut idat_seen = false;
    let mut idat_in_animation = false;
    let mut idat: Option<usize> = None;
    // The frames after the image data, each with the size its fcTL gives.
    let mut frame_streams: Vec<Stream> = Vec::new();
    let mut seen: Vec<[u8; 4]> = Vec::new();
    let mut previous = [0u8; 4];
    let mut exif = None;
    let mut icc_profile = false;
    let mut text = false;
    let mut metadata = 0u64;
    loop {
        let chunk = i;
        let Some((&[l0, l1, l2, l3, k0, k1, k2, k3], body)) =
            bytes.get(chunk..).and_then(<[u8]>::split_first_chunk::<8>)
        else {
            return Err(Refusal::Truncated);
        };
        let length = u32::from_be_bytes([l0, l1, l2, l3]);
        if length > i32::MAX as u32 {
            return Err(Refusal::Malformed("a PNG chunk length above 2^31 - 1"));
        }
        let kind: [u8; 4] = [k0, k1, k2, k3];
        // Data, then a 4-byte checksum.
        let Some((data, [_, _, _, _, ..])) = body.split_at_checked(length as usize) else {
            return Err(Refusal::Truncated);
        };
        // The chunk lies inside the file, so its end does not saturate.
        i = chunk.saturating_add(12).saturating_add(data.len());

        // Only the image header may come first.
        let Some((width, height, _, colour_type, _)) = header else {
            if &kind != b"IHDR" {
                return Err(Refusal::Malformed("a PNG that does not start with IHDR"));
            }
            let &[
                w0,
                w1,
                w2,
                w3,
                h0,
                h1,
                h2,
                h3,
                depth,
                colour,
                _,
                _,
                interlace,
            ] = data
            else {
                return Err(Refusal::Malformed("a bad PNG image header"));
            };
            let width = u32::from_be_bytes([w0, w1, w2, w3]);
            let height = u32::from_be_bytes([h0, h1, h2, h3]);
            if width == 0 || height == 0 {
                return Err(Refusal::Malformed("a PNG with width or height 0"));
            }
            if width > limits.max_width {
                return Err(Refusal::OverLimit(Limit::Width));
            }
            if height > limits.max_height {
                return Err(Refusal::OverLimit(Limit::Height));
            }
            if interlace > 1 {
                return Err(Refusal::Malformed("a bad PNG image header"));
            }
            header = Some((width, height, depth, colour, interlace == 1));
            previous = kind;
            continue;
        };
        if SINGLE_CHUNKS.contains(&&kind) {
            if seen.contains(&kind) {
                return Err(Refusal::Malformed(
                    "a PNG chunk that may occur once occurs twice",
                ));
            }
            seen.push(kind);
        }
        check_length(&kind, data.len(), colour_type)?;
        match &kind {
            b"IHDR" => return Err(Refusal::Malformed("a bad PNG image header")),
            b"acTL" => {
                let (false, &[f0, f1, f2, f3, _, _, _, _]) = (idat_seen, data) else {
                    return Err(Refusal::Malformed("a bad PNG animation control"));
                };
                limits.check_animation()?;
                let frames = u32::from_be_bytes([f0, f1, f2, f3]);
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
                let (26, Some([_, w, h, x, y])) = (
                    data.len(),
                    data.first_chunk::<20>().map(|f| f.as_chunks::<4>().0),
                ) else {
                    return Err(Refusal::Malformed("a bad PNG frame control"));
                };
                let [w, h, x, y] = [w, h, x, y].map(|f| u32::from_be_bytes(*f));
                // A sum past u32::MAX lies outside any image.
                let outside = |start: u32, size: u32, side: u32| {
                    start.checked_add(size).is_none_or(|end| end > side)
                };
                if w == 0 || h == 0 || outside(x, w, width) || outside(y, h, height) {
                    return Err(Refusal::Malformed("a PNG frame outside the image"));
                }
                frame_pixels = frame_pixels.saturating_add(crate::limits::pixels(w, h));
                // Each frame control takes 38 bytes of the file, so the
                // count stays far below u32::MAX.
                frame_controls = frame_controls.saturating_add(1);
                if frame_controls > animation_frames.unwrap_or(0) {
                    return Err(Refusal::Malformed(
                        "more PNG frames than the animation control says",
                    ));
                }
                if idat_seen {
                    frame_streams.push(Stream {
                        width: w,
                        height: h,
                        first: None,
                    });
                } else {
                    // The image data is the first frame, and so the whole
                    // image, as the APNG specification requires.
                    if (w, h, x, y) != (width, height, 0, 0) {
                        return Err(Refusal::Malformed(
                            "a PNG animation whose first frame is not the whole image",
                        ));
                    }
                    idat_in_animation = true;
                }
            }
            b"IDAT" => {
                if idat_seen && &previous != b"IDAT" {
                    return Err(Refusal::Malformed("PNG image data chunks apart"));
                }
                idat_seen = true;
                idat.get_or_insert(chunk);
            }
            b"fdAT" => {
                // A sequence number, then the frame's data.
                let stream = frame_streams
                    .last_mut()
                    .filter(|_| matches!(&previous, b"fcTL" | b"fdAT"))
                    .ok_or(Refusal::Malformed("PNG frame data out of place"))?;
                if data.len() < 4 {
                    return Err(Refusal::Malformed("PNG frame data out of place"));
                }
                stream.first.get_or_insert(chunk);
            }
            b"tRNS" => has_transparency = true,
            b"iCCP" => {
                let room = limits.max_metadata_bytes.saturating_sub(metadata);
                let profile = icc_chunk(data, room)?;
                metadata = metadata.saturating_add(data.len() as u64);
                icc::check(&profile)?;
                icc_profile = true;
            }
            b"eXIf" => {
                metadata = metadata.saturating_add(data.len() as u64);
                exif = Some(data);
            }
            b"tEXt" | b"zTXt" | b"iTXt" => {
                check_keyword(data.split(|&b| b == 0).next().unwrap_or_default())?;
                metadata = metadata.saturating_add(data.len() as u64);
                text = true;
            }
            b"IEND" => {
                if !data.is_empty() {
                    return Err(Refusal::Malformed("a PNG end chunk with data"));
                }
                if i != len {
                    return Err(Refusal::TrailingData);
                }
                break;
            }
            b"gAMA" => check_gamma(data)?,
            b"cICP" => check_cicp(data)?,
            b"PLTE" | b"sRGB" | b"cHRM" | b"pHYs" | b"sBIT" | b"bKGD" => {}
            _ => return Err(Refusal::PersonalMetadata(PersonalMetadata::Unchecked)),
        }
        limits.check_metadata(metadata)?;
        previous = kind;
    }
    let Some((width, height, bit_depth, colour_type, interlaced)) = header else {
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
    if frame_streams.iter().any(|s| s.first.is_none()) {
        return Err(Refusal::Malformed("a PNG frame without data"));
    }
    // Viewers that read APNG skip image data that is no frame of the
    // animation and show the frames after it, while the decoder gives the
    // image data first, so the hub would derive from a picture no viewer
    // shows.
    if animation_frames.is_some() && !idat_in_animation {
        return Err(Refusal::Malformed(
            "a PNG animation whose image data is not its first frame",
        ));
    }
    let total_pixels = match animation_frames {
        None => crate::limits::pixels(width, height),
        Some(_) => frame_pixels,
    };
    let mut streams = vec![Stream {
        width,
        height,
        first: idat,
    }];
    streams.extend(frame_streams);
    Ok(Walk {
        bytes,
        total_pixels,
        width,
        height,
        bit_depth,
        colour_type,
        interlaced,
        has_transparency,
        frames,
        animated: animation_frames.is_some(),
        streams,
        exif,
        icc_profile,
        text,
    })
}

/// The bytes of filtered rows a frame's image data holds: a filter byte and
/// the packed samples of each row, over the seven passes when interlaced.
fn raw_size(width: u32, height: u32, bits_per_pixel: u64, interlaced: bool) -> u64 {
    // Each term is at most 8 bytes a pixel times the pixels, which the
    // limits bound far below u64::MAX, so nothing saturates.
    let rows = |w: u64, h: u64| {
        if w == 0 || h == 0 {
            0
        } else {
            let row = w
                .saturating_mul(bits_per_pixel)
                .div_ceil(8)
                .saturating_add(1);
            h.saturating_mul(row)
        }
    };
    let (w, h) = (u64::from(width), u64::from(height));
    if !interlaced {
        return rows(w, h);
    }
    // Adam7: the start and step of each pass, across and down.
    [
        (0, 0, 8, 8),
        (4, 0, 8, 8),
        (0, 4, 4, 8),
        (2, 0, 4, 4),
        (0, 2, 2, 4),
        (1, 0, 2, 2),
        (0, 1, 1, 2),
    ]
    .iter()
    .map(|&(x, y, dx, dy)| {
        rows(
            w.saturating_sub(x).div_ceil(dx),
            h.saturating_sub(y).div_ceil(dy),
        )
    })
    .fold(0, u64::saturating_add)
}

/// Checks that each stream of image data inflates to exactly the rows of
/// its frame and ends with its last chunk, so no data the decoder skips
/// sits behind the image.
fn check_streams(walk: &Walk<'_>) -> Result<(), Refusal> {
    let channels: u64 = match walk.colour_type {
        2 => 3,
        4 => 2,
        6 => 4,
        _ => 1,
    };
    let bits_per_pixel = channels.saturating_mul(u64::from(walk.bit_depth));
    for stream in &walk.streams {
        let expected = raw_size(stream.width, stream.height, bits_per_pixel, walk.interlaced);
        // A part that does not fit ends the parts, and the check returns
        // its defect, whatever the inflater made of the parts before it.
        let mut unfit = None;
        let parts = stream
            .first
            .into_iter()
            .flat_map(|at| stream_parts(walk.bytes, at))
            .map_while(|part| part.map_err(|defect| unfit = Some(defect)).ok());
        let inflated = zlib::inflate(parts, expected, None);
        if let Some(defect) = unfit {
            return Err(defect);
        }
        match inflated {
            Ok(n) if n == expected => {}
            Ok(_) => return Err(Refusal::Truncated),
            Err(zlib::Error::Trailing) => {
                return Err(Refusal::Malformed(
                    "PNG image data after the end of its stream",
                ));
            }
            Err(zlib::Error::TooLong) => {
                return Err(Refusal::Malformed("PNG image data beyond the image"));
            }
            Err(zlib::Error::Corrupt) => {
                return Err(Refusal::Malformed("the PNG image data does not inflate"));
            }
            Err(zlib::Error::Defect) => return Err(INFLATER),
        }
    }
    Ok(())
}

/// The bytes the png crate 0.18.1 holds for the image, read from its source
/// and measured. The output: the decoder expands every pixel to 8-bit grey
/// or RGB, with alpha when the image has an alpha channel or a `tRNS`
/// chunk, and decodes every frame of an animation into the same buffer.
/// Its buffer of filtered rows keeps a few rows and grows in steps of
/// 128 KiB (`decoder/unfiltering_buffer.rs`); measured, it and the inflate
/// state took 13 raw rows at most, so the estimate counts 32 raw rows and
/// 256 KiB. The sum saturates, which no limit allows, rather than wraps.
fn decoded_bytes(walk: &Walk<'_>) -> u64 {
    let (stored, output) = match walk.colour_type {
        2 => (3, 3),
        3 => (1, 3),
        4 => (2, 2),
        6 => (4, 4),
        _ => (1, 1),
    };
    let output = u64::from(walk.has_transparency && matches!(walk.colour_type, 0 | 2 | 3))
        .saturating_add(output);
    let raw_row = u64::from(walk.width)
        .saturating_mul(stored)
        .saturating_mul(u64::from(walk.bit_depth))
        .div_ceil(8)
        .saturating_add(1);
    crate::limits::pixels(walk.width, walk.height)
        .saturating_mul(output)
        .saturating_add(raw_row.saturating_mul(32))
        .saturating_add(256 << 10)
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

    limits
        .check_frame(walk.width, walk.height, decoded_bytes(&walk))
        .map_err(Refusal::OverLimit)?;
    limits
        .check_frames(walk.frames, walk.total_pixels)
        .map_err(Refusal::OverLimit)?;
    check_streams(&walk)?;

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
    let expected =
        crate::limits::pixels(walk.width, walk.height).checked_mul(layout.channels() as u64);
    if Some(size as u64) != expected {
        return Err(Refusal::Malformed("the PNG headers disagree"));
    }
    let mut pixels = crate::allocate(size)?;

    let first = reader.next_frame(&mut pixels).map_err(bad)?;
    if (first.width, first.height) != (walk.width, walk.height) {
        return Err(Refusal::Malformed("the PNG headers disagree"));
    }
    sink(
        &Frame::new(walk.width, walk.height, layout, &pixels)?,
        orientation,
    );
    // The rest of the animation. Each frame is decoded to check it, into
    // the same buffer, which holds any frame since frames fit the image.
    // An animation has at least one frame.
    let rest = if walk.animated {
        walk.frames.saturating_sub(1)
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
