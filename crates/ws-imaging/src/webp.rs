//! WebP: a RIFF chunk walk of our own, then image-webp for the pixels.
//!
//! The walk checks that the RIFF size matches the file exactly, reads every
//! chunk header in one pass, counts the animation frames, notes how each
//! image is coded and checks the metadata chunks. A still image holds
//! exactly one image chunk, after at most one `ALPH`; an animation holds
//! image chunks only inside its frames, one in each. So every image chunk
//! in the file is one the decoder decodes. Only then does the decoder run.

use std::io::Cursor;

use image_webp::WebPDecoder;

use crate::raster::{Frame, Layout};
use crate::{
    Colour, ColourModel, ImageInfo, ImageType, Limit, Limits, Metadata, Orientation,
    PersonalMetadata, Refusal, exif, icc,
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
    /// The frame's offset, width and height, from its `ANMF` header. A
    /// still image takes the canvas size, so these stay 0.
    x: u32,
    y: u32,
    width: u32,
    height: u32,
    /// Whether the image chunk was seen.
    image: bool,
    /// A `VP8L` chunk; otherwise `VP8 `.
    lossless: bool,
    /// An `ALPH` chunk before a `VP8 ` one.
    alpha: bool,
    /// Bytes of the `VP8 ` chunk.
    lossy_bytes: u64,
    /// Bytes of the largest chunk coded with the lossless format: the
    /// `VP8L` chunk, or an `ALPH` chunk that uses it.
    lossless_bytes: u64,
}

impl Coding {
    /// Notes one chunk of image data: at most one `ALPH`, and only before a
    /// `VP8 `, then exactly one `VP8 ` or `VP8L`.
    fn add(&mut self, kind: &[u8], data: &[u8]) -> Result<(), Refusal> {
        if self.image {
            return Err(Refusal::Malformed("more than one WebP image chunk"));
        }
        match kind {
            b"VP8L" => {
                if self.alpha {
                    return Err(Refusal::Malformed("a WebP alpha chunk before VP8L"));
                }
                self.image = true;
                self.lossless = true;
                self.lossless_bytes = self.lossless_bytes.max(data.len() as u64);
            }
            b"VP8 " => {
                self.image = true;
                self.lossy_bytes = data.len() as u64;
            }
            b"ALPH" => {
                if self.alpha {
                    return Err(Refusal::Malformed("more than one WebP alpha chunk"));
                }
                self.alpha = true;
                // The low two bits of the first byte: 1 for the lossless
                // format, 0 for raw bytes.
                if data.first().is_some_and(|b| b & 0x03 == 1) {
                    self.lossless_bytes = self.lossless_bytes.max(data.len() as u64);
                }
            }
            _ => unreachable!("only image chunks are added"),
        }
        Ok(())
    }

    /// Checks that the image chunk came.
    fn finish(self) -> Result<Self, Refusal> {
        if !self.image {
            return Err(Refusal::Malformed("a WebP image without image data"));
        }
        Ok(self)
    }
}

/// The chunks of a RIFF body from `at` to `end`, as kind and data.
fn chunks(
    bytes: &[u8],
    mut at: usize,
    end: usize,
) -> impl Iterator<Item = Result<([u8; 4], &[u8]), Refusal>> {
    std::iter::from_fn(move || {
        if at >= end {
            return None;
        }
        let Some(header) = bytes.get(at..at + 8).filter(|_| at + 8 <= end) else {
            at = end;
            return Some(Err(Refusal::Malformed(
                "a WebP chunk header runs past the end",
            )));
        };
        let kind = [header[0], header[1], header[2], header[3]];
        let size = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        let data_start = at + 8;
        // Chunks are padded to an even length.
        let next = data_start.saturating_add(size).saturating_add(size & 1);
        if next > end {
            at = end;
            return Some(Err(Refusal::Malformed("a WebP chunk runs past the end")));
        }
        at = next;
        Some(Ok((kind, &bytes[data_start..data_start + size])))
    })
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
    let mut chunks = chunks(bytes, 12, total);
    let (first, data) = chunks
        .next()
        .ok_or(Refusal::Malformed("a WebP without an image chunk"))??;
    match &first {
        // The simple format: one image chunk and nothing else, since a
        // decoder reads nothing after it.
        b"VP8 " | b"VP8L" => {
            let mut still = Coding::default();
            still.add(&first, data)?;
            if chunks.next().is_some() {
                return Err(Refusal::Malformed(
                    "a chunk after the image of a simple WebP",
                ));
            }
            return Ok(Walk {
                frames: 1,
                animated: false,
                images: vec![still],
                exif: None,
                icc_profile: false,
            });
        }
        b"VP8X" if data.len() == 10 => {}
        b"VP8X" => return Err(Refusal::Malformed("a bad WebP extended header")),
        _ => {
            return Err(Refusal::Malformed(
                "a WebP that does not start with an image chunk",
            ));
        }
    }

    let mut frames = 0u32;
    let mut animated = false;
    let mut still = Coding::default();
    let mut images = Vec::new();
    let mut exif = None;
    let mut icc_profile = false;
    let mut metadata = 0u64;
    for chunk in chunks {
        let (kind, data) = chunk?;
        match &kind {
            b"ANIM" => {
                if animated || still.image || still.alpha || data.len() != 6 {
                    return Err(Refusal::Malformed("a bad WebP animation header"));
                }
                animated = true;
            }
            b"ANMF" => {
                if !animated {
                    return Err(Refusal::Malformed("a WebP frame outside an animation"));
                }
                frames += 1;
                if frames > limits.max_frames {
                    return Err(Refusal::OverLimit(Limit::Frames));
                }
                images.push(frame_coding(data)?);
            }
            b"ICCP" => {
                if icc_profile {
                    return Err(Refusal::Malformed("more than one ICC profile"));
                }
                metadata += data.len() as u64;
                limits.check_metadata(metadata)?;
                icc::check(data)?;
                icc_profile = true;
            }
            b"EXIF" => {
                if exif.is_some() {
                    return Err(Refusal::Malformed("more than one EXIF block"));
                }
                metadata += data.len() as u64;
                limits.check_metadata(metadata)?;
                exif = Some(data);
            }
            b"XMP " => return Err(Refusal::PersonalMetadata(PersonalMetadata::Xmp)),
            b"VP8 " | b"VP8L" | b"ALPH" => {
                if animated {
                    return Err(Refusal::Malformed(
                        "a WebP image chunk outside the frames of an animation",
                    ));
                }
                still.add(&kind, data)?;
            }
            b"VP8X" => return Err(Refusal::Malformed("more than one WebP extended header")),
            // The hub cannot tell what another chunk holds.
            _ => return Err(Refusal::PersonalMetadata(PersonalMetadata::Unchecked)),
        }
    }
    if animated {
        if frames == 0 {
            return Err(Refusal::Malformed("a WebP animation without frames"));
        }
    } else {
        images = vec![still.finish()?];
    }
    Ok(Walk {
        frames: frames.max(1),
        animated,
        images,
        exif,
        icc_profile,
    })
}

/// Reads an animation frame: its offset and size from the 16-byte header,
/// then its chunks: at most one `ALPH` and exactly one image chunk.
fn frame_coding(frame: &[u8]) -> Result<Coding, Refusal> {
    let header = frame
        .get(..16)
        .ok_or(Refusal::Malformed("a short WebP frame"))?;
    let u24 = |at: usize| u32::from_le_bytes([header[at], header[at + 1], header[at + 2], 0]);
    let mut coding = Coding {
        x: u24(0) * 2,
        y: u24(3) * 2,
        width: u24(6) + 1,
        height: u24(9) + 1,
        ..Coding::default()
    };
    for chunk in chunks(frame, 16, frame.len()) {
        let (kind, data) =
            chunk.map_err(|_| Refusal::Malformed("a WebP frame chunk runs past the end"))?;
        if !matches!(&kind, b"VP8 " | b"VP8L" | b"ALPH") {
            return Err(Refusal::PersonalMetadata(PersonalMetadata::Unchecked));
        }
        coding.add(&kind, data)?;
    }
    coding.finish()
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
/// the largest chunk in the lossless format, and 3 bytes per byte of the
/// largest `VP8 ` chunk: the decoder copies each partition of the chunk
/// into a buffer of its own, and reads the last one, usually nearly all of
/// the data, with `read_to_end` into a vector that can grow to twice its
/// size before it is copied (`lossy/mod.rs`, `init_partitions`).
fn decoded_bytes(walk: &Walk<'_>, width: u32, height: u32, out: u64) -> u64 {
    let pixels = u64::from(width) * u64::from(height);
    let lossy_data = walk.images.iter().map(|c| c.lossy_bytes).max().unwrap_or(0) * 3;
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
    image + huffman + lossy_data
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
    if walk.images.iter().any(|c| {
        u64::from(c.x) + u64::from(c.width) > w || u64::from(c.y) + u64::from(c.height) > h
    }) {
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
