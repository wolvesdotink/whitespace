//! WebP: a RIFF chunk walk of our own, then image-webp for the pixels.
//!
//! The walk checks that the RIFF size matches the file exactly, reads every
//! chunk header in one pass, counts the animation frames, notes how each
//! image is coded and collects the metadata chunks. Only then does the
//! decoder run.

use std::io::Cursor;

use image_webp::WebPDecoder;

use crate::raster::{Frame, Layout};
use crate::{
    Colour, ColourModel, ImageInfo, ImageType, Limit, Limits, Metadata, Orientation,
    PersonalMetadata, Refusal, exif,
};

struct Walk<'a> {
    /// Frames of the animation, 1 for a still image.
    frames: u32,
    animated: bool,
    /// The still image, or each frame of the animation.
    images: Vec<Coding>,
    exif: Option<&'a [u8]>,
    icc_profile: bool,
}

/// How one image or frame is coded, as the walk sees it.
#[derive(Clone, Copy, Default)]
struct Coding {
    /// The frame's width and height, from its `ANMF` header. A still image
    /// takes the canvas size, so these stay 0.
    width: u32,
    height: u32,
    /// A `VP8L` chunk; otherwise `VP8 `.
    lossless: bool,
    /// An `ALPH` chunk next to a `VP8 ` one.
    alpha: bool,
    /// Bytes of the largest chunk coded with the lossless format: the
    /// `VP8L` chunk, or an `ALPH` chunk that uses it.
    lossless_bytes: u64,
}

impl Coding {
    /// Notes one image chunk.
    fn add(&mut self, kind: &[u8], data: &[u8]) {
        match kind {
            b"VP8L" => {
                self.lossless = true;
                self.lossless_bytes = self.lossless_bytes.max(data.len() as u64);
            }
            b"ALPH" => {
                self.alpha = true;
                // The low two bits of the first byte: 1 for the lossless
                // format, 0 for raw bytes.
                if data.first().is_some_and(|b| b & 0x03 == 1) {
                    self.lossless_bytes = self.lossless_bytes.max(data.len() as u64);
                }
            }
            _ => {}
        }
    }
}

fn walk<'a>(bytes: &'a [u8], limits: &Limits) -> Result<Walk<'a>, Refusal> {
    // The sniffer checked `RIFF` and `WEBP`, so the size field is there.
    let riff_size = u32::from_le_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    let total = (riff_size as usize).saturating_add(8);
    if total > bytes.len() {
        return Err(Refusal::Truncated);
    }
    if total < bytes.len() {
        return Err(Refusal::TrailingData);
    }
    let mut i = 12;
    let mut frames = 0u32;
    let mut animated = false;
    let mut still = Coding::default();
    let mut images = Vec::new();
    let mut exif = None;
    let mut icc_profile = false;
    let mut first = true;
    while i < total {
        if i + 8 > total {
            return Err(Refusal::Malformed("a WebP chunk header runs past the end"));
        }
        let kind: [u8; 4] = [bytes[i], bytes[i + 1], bytes[i + 2], bytes[i + 3]];
        let size =
            u32::from_le_bytes([bytes[i + 4], bytes[i + 5], bytes[i + 6], bytes[i + 7]]) as usize;
        let data_start = i + 8;
        // Chunks are padded to an even length.
        let end = data_start.saturating_add(size).saturating_add(size & 1);
        if end > total {
            return Err(Refusal::Malformed("a WebP chunk runs past the end"));
        }
        let data = &bytes[data_start..data_start + size];
        i = end;

        if first && !matches!(&kind, b"VP8 " | b"VP8L" | b"VP8X") {
            return Err(Refusal::Malformed(
                "a WebP that does not start with an image chunk",
            ));
        }
        first = false;
        match &kind {
            b"ANIM" => animated = true,
            b"ANMF" => {
                frames += 1;
                if frames > limits.max_frames {
                    return Err(Refusal::OverLimit(Limit::Frames));
                }
                images.push(frame_coding(data)?);
            }
            b"ICCP" => icc_profile = true,
            b"EXIF" => {
                if exif.is_some() {
                    return Err(Refusal::Malformed("more than one EXIF block"));
                }
                exif = Some(data);
            }
            b"XMP " => return Err(Refusal::PersonalMetadata(PersonalMetadata::Xmp)),
            b"VP8 " | b"VP8L" | b"ALPH" => still.add(&kind, data),
            b"VP8X" => {}
            // The hub cannot tell what another chunk holds.
            _ => return Err(Refusal::PersonalMetadata(PersonalMetadata::Unchecked)),
        }
    }
    if first {
        return Err(Refusal::Malformed("a WebP without an image chunk"));
    }
    if animated && frames == 0 {
        return Err(Refusal::Malformed("a WebP animation without frames"));
    }
    if !animated {
        images = vec![still];
    }
    Ok(Walk {
        frames: frames.max(1),
        animated,
        images,
        exif,
        icc_profile,
    })
}

/// Reads an animation frame: its size from the 16-byte header, then its
/// chunks, of which only image data is accepted.
fn frame_coding(frame: &[u8]) -> Result<Coding, Refusal> {
    let bad = Refusal::Malformed("a WebP frame chunk runs past the end");
    let header = frame
        .get(..16)
        .ok_or(Refusal::Malformed("a short WebP frame"))?;
    let u24 = |at: usize| u32::from_le_bytes([header[at], header[at + 1], header[at + 2], 0]);
    let mut coding = Coding {
        width: u24(6) + 1,
        height: u24(9) + 1,
        ..Coding::default()
    };
    let mut i = 16;
    while i < frame.len() {
        let header = frame.get(i..i + 8).ok_or(bad.clone())?;
        let size = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        if !matches!(&header[..4], b"VP8 " | b"VP8L" | b"ALPH") {
            return Err(Refusal::PersonalMetadata(PersonalMetadata::Unchecked));
        }
        let data_end = (i + 8).saturating_add(size);
        let end = data_end.saturating_add(size & 1);
        if end > frame.len() {
            return Err(bad);
        }
        coding.add(&header[..4], &frame[i + 8..data_end]);
        i = end;
    }
    Ok(coding)
}

/// Bytes image-webp 0.2.5 may hold for its Huffman tables per byte of data
/// in the lossless format. The decoder builds the tables of every group the
/// image names before it decodes a pixel (`lossless/decoder/mod.rs`,
/// `read_huffman_codes`), up to 65536 groups of five codes. The cheapest
/// code with a table of 1024 entries, 2048 bytes, takes 61 bits; with four
/// one-symbol codes and the group's own 280 bytes, a group takes 77 bits
/// for about 2600 bytes, 34 bytes per bit. 36 per bit leaves room for the
/// allocator.
const HUFFMAN_BYTES_PER_BYTE: u64 = 36 * 8;

/// The bytes a lossy image of this size takes inside the decoder: the
/// Y, U and V planes padded to whole macroblocks of 16 by 16 pixels, 384
/// bytes each, and 64 bytes of state per macroblock.
fn lossy_planes(width: u32, height: u32) -> u64 {
    let blocks = u64::from(width).div_ceil(16) * u64::from(height).div_ceil(16);
    blocks * (384 + 64)
}

/// The bytes image-webp 0.2.5 holds for the image, read from its source
/// (`decoder.rs`, `read_image` and `read_frame`) and measured. Per pixel,
/// with `out` the channels of the output: a lossless still image decodes
/// as RGBA, into the output when it has alpha and into a buffer of its own
/// otherwise; a lossy one keeps its planes next to the output. Decoding an
/// alpha plane in the lossless format takes an RGBA buffer and a plane, 5
/// bytes, and one more for the lossless format's own small images. An
/// animation keeps an RGBA canvas next to the output, and decodes each
/// frame into a buffer of its own: RGBA for a lossless frame or one with
/// alpha, RGB for a lossy one. On top come the Huffman tables, bounded by
/// the largest chunk in the lossless format.
fn decoded_bytes(walk: &Walk<'_>, width: u32, height: u32, out: u64) -> u64 {
    let pixels = u64::from(width) * u64::from(height);
    let huffman = walk
        .images
        .iter()
        .map(|c| c.lossless_bytes)
        .max()
        .unwrap_or(0)
        * HUFFMAN_BYTES_PER_BYTE;
    let image = if walk.animated {
        let frame = walk
            .images
            .iter()
            .map(|c| {
                let frame_pixels = u64::from(c.width) * u64::from(c.height);
                if c.lossless {
                    frame_pixels * 5
                } else if c.alpha {
                    lossy_planes(c.width, c.height) + frame_pixels * 5
                } else {
                    lossy_planes(c.width, c.height) + frame_pixels * 3
                }
            })
            .max()
            .unwrap_or(0);
        pixels * (out + 4) + frame
    } else {
        let still = walk.images.first().copied().unwrap_or_default();
        if still.lossless {
            pixels * (out + 1) + if out == 4 { 0 } else { pixels * 4 }
        } else {
            let alpha = if still.alpha { pixels * 6 } else { 0 };
            lossy_planes(width, height) + pixels * out + alpha
        }
    };
    image + huffman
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
    // WebP, so the hub accepts only the normal one.
    if orientation != Orientation::Normal {
        return Err(Refusal::UnsupportedOrientation);
    }

    let bad = |_| Refusal::Malformed("the WebP data does not decode");
    let mut decoder = WebPDecoder::new(Cursor::new(bytes)).map_err(bad)?;
    decoder.set_memory_limit(limits.decoded_bytes_usize());
    let (width, height) = decoder.dimensions();
    if width == 0 || height == 0 {
        return Err(Refusal::Malformed("a WebP with width or height 0"));
    }
    if decoder.is_animated() != walk.animated
        || (walk.animated && decoder.num_frames() != walk.frames)
    {
        return Err(Refusal::Malformed("the WebP headers disagree"));
    }
    if width > limits.max_width {
        return Err(Refusal::OverLimit(Limit::Width));
    }
    if height > limits.max_height {
        return Err(Refusal::OverLimit(Limit::Height));
    }
    let (w, h) = (u64::from(width), u64::from(height));
    let size = decoder
        .output_buffer_size()
        .ok_or(Refusal::OverLimit(Limit::DecodedBytes))?;
    let layout = Layout::from_channels(size / (width as usize * height as usize))
        .filter(|l| {
            matches!(l, Layout::Rgb | Layout::Rgba) && size as u64 == w * h * l.channels() as u64
        })
        .ok_or(Refusal::Malformed("the WebP headers disagree"))?;
    if walk
        .images
        .iter()
        .any(|c| c.width > width || c.height > height)
    {
        return Err(Refusal::Malformed("a WebP frame larger than the canvas"));
    }
    let estimate = decoded_bytes(&walk, width, height, layout.channels() as u64);
    limits
        .check_frame(width, height, estimate)
        .map_err(Refusal::OverLimit)?;
    let total_pixels = if walk.animated {
        walk.images
            .iter()
            .map(|c| u64::from(c.width) * u64::from(c.height))
            .fold(0u64, u64::saturating_add)
    } else {
        w * h
    };
    limits
        .check_frames(walk.frames, total_pixels)
        .map_err(Refusal::OverLimit)?;
    let has_alpha = decoder.has_alpha();
    let mut pixels = crate::allocate(size)?;

    if walk.animated {
        for frame in 0..walk.frames {
            decoder.read_frame(&mut pixels).map_err(bad)?;
            if frame == 0 {
                sink(
                    &Frame {
                        width,
                        height,
                        layout,
                        pixels: &pixels,
                    },
                    orientation,
                );
            }
        }
    } else {
        decoder.read_image(&mut pixels).map_err(bad)?;
        sink(
            &Frame {
                width,
                height,
                layout,
                pixels: &pixels,
            },
            orientation,
        );
    }

    Ok(ImageInfo {
        image_type: ImageType::Webp,
        width,
        height,
        orientation,
        has_alpha,
        frames: walk.frames,
        colour: Colour {
            model: ColourModel::Rgb,
            bit_depth: 8,
            icc_profile: walk.icc_profile,
        },
        metadata: Metadata {
            exif: walk.exif.is_some(),
            text: false,
        },
    })
}
