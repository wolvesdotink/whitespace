//! WebP: a RIFF chunk walk of our own, then image-webp for the pixels.
//!
//! The walk checks that the RIFF size matches the file exactly, reads every
//! chunk header in one pass, counts the animation frames, notes how each
//! image is coded and checks the metadata chunks. A still image holds
//! exactly one image chunk, after at most one `ALPH`; an animation holds
//! image chunks only inside its frames, one in each. So every image chunk
//! in the file is one the decoder decodes. It also reads the header of each
//! bitstream, and refuses one whose size differs from the image it belongs
//! to, because image-webp decodes a whole lossy frame before it compares
//! the sizes. Only then does the decoder run.

use std::io::Cursor;

use image_webp::WebPDecoder;

use crate::raster::{Frame, Layout};
use crate::{
    Colour, ColourModel, ImageInfo, ImageType, Limit, Limits, Metadata, Orientation,
    PersonalMetadata, Refusal, exif, icc,
};

struct Walk<'a> {
    /// The image size: the canvas of an extended WebP, or the size in the
    /// bitstream header of a simple one.
    width: u32,
    height: u32,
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
    /// The frame's offset, from its `ANMF` header; 0 for a still image.
    x: u32,
    y: u32,
    /// The size the image chunk must have: the frame's, from its `ANMF`
    /// header, or the canvas for a still image.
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

/// A chunk that holds image data.
#[derive(Clone, Copy, PartialEq, Eq)]
enum ImageChunk {
    /// `VP8 `: a lossy bitstream.
    Lossy,
    /// `VP8L`: a lossless bitstream.
    Lossless,
    /// `ALPH`: the alpha plane of a lossy image.
    Alpha,
}

impl ImageChunk {
    /// The image chunk of this kind, if it is one.
    fn of(kind: &[u8; 4]) -> Option<Self> {
        match kind {
            b"VP8 " => Some(Self::Lossy),
            b"VP8L" => Some(Self::Lossless),
            b"ALPH" => Some(Self::Alpha),
            _ => None,
        }
    }
}

/// The width and height in the header of a `VP8 ` or `VP8L` bitstream,
/// read as image-webp 0.2.5 reads them (`decoder.rs`, `WebPDecoder::new`;
/// `lossy/mod.rs`, `read_frame_header`; `lossless/decoder/mod.rs`,
/// `decode_frame`). `lossless` tells which.
fn bitstream_size(lossless: bool, data: &[u8]) -> Result<(u32, u32), Refusal> {
    const BAD: Refusal = Refusal::Malformed("a bad WebP bitstream header");
    if lossless {
        // The signature 0x2f, then 14 bits of width - 1, 14 bits of
        // height - 1, 1 bit of alpha and 3 bits of version, which must be 0.
        let Some(&[0x2f, b1, b2, b3, b4]) = data.first_chunk::<5>() else {
            return Err(BAD);
        };
        let bits = u32::from_le_bytes([b1, b2, b3, b4]);
        if bits >> 29 != 0 {
            return Err(BAD);
        }
        // 14 bits and 1 fit in a u32.
        let side = |bits: u32| (bits & 0x3FFF).saturating_add(1);
        return Ok((side(bits), side(bits >> 14)));
    }
    // A 3-byte frame tag, the start code 9D 01 2A, then the width and
    // height in 14 bits each, under 2 bits of scaling that the decoder
    // ignores.
    let Some((&[t0, t1, t2, s0, s1, s2, w0, w1, h0, h1], partitions)) =
        data.split_first_chunk::<10>()
    else {
        return Err(BAD);
    };
    let tag = u32::from_le_bytes([t0, t1, t2, 0]);
    // Only a key frame stands alone.
    if tag & 1 != 0 || [s0, s1, s2] != [0x9d, 0x01, 0x2a] {
        return Err(BAD);
    }
    // image-webp allocates the first partition at its declared size, up to
    // 512 KiB, before it reads it.
    let first_partition = (tag >> 5) as usize;
    if first_partition > partitions.len() {
        return Err(Refusal::Malformed(
            "a WebP lossy partition runs past its chunk",
        ));
    }
    let width = u32::from(u16::from_le_bytes([w0, w1]) & 0x3FFF);
    let height = u32::from(u16::from_le_bytes([h0, h1]) & 0x3FFF);
    if width == 0 || height == 0 {
        return Err(Refusal::Malformed("a WebP with width or height 0"));
    }
    Ok((width, height))
}

impl Coding {
    /// Notes one chunk of image data: at most one `ALPH`, and only before a
    /// `VP8 `, then exactly one `VP8 ` or `VP8L` of the image's size.
    fn add(&mut self, kind: ImageChunk, data: &[u8]) -> Result<(), Refusal> {
        if self.image {
            return Err(Refusal::Malformed("more than one WebP image chunk"));
        }
        match kind {
            ImageChunk::Lossless | ImageChunk::Lossy => {
                let lossless = kind == ImageChunk::Lossless;
                if bitstream_size(lossless, data)? != (self.width, self.height) {
                    return Err(Refusal::Malformed(
                        "a WebP bitstream whose size differs from its image",
                    ));
                }
                self.image = true;
                if lossless {
                    if self.alpha {
                        return Err(Refusal::Malformed("a WebP alpha chunk before VP8L"));
                    }
                    self.lossless = true;
                    self.lossless_bytes = self.lossless_bytes.max(data.len() as u64);
                } else {
                    self.lossy_bytes = data.len() as u64;
                }
            }
            ImageChunk::Alpha => {
                if self.alpha {
                    return Err(Refusal::Malformed("more than one WebP alpha chunk"));
                }
                self.alpha = true;
                // The first byte: 2 reserved bits, which must be 0, 2 bits
                // of preprocessing, 2 of filtering and 2 of compression: 1
                // for the lossless format, which takes the image's size
                // from here, 0 for one raw byte per pixel. The decoder
                // refuses the other values.
                let (&info, plane) = data
                    .split_first()
                    .ok_or(Refusal::Malformed("an empty WebP alpha chunk"))?;
                if info & 0xC0 != 0 {
                    return Err(Refusal::Malformed("a bad WebP alpha header"));
                }
                if info & 0x03 == 1 {
                    self.lossless_bytes = self.lossless_bytes.max(data.len() as u64);
                } else if info & 0x03 == 0
                    && plane.len() as u64 != crate::limits::pixels(self.width, self.height)
                {
                    // The decoder reads one byte per pixel and ignores the
                    // rest.
                    return Err(Refusal::Malformed(
                        "a raw WebP alpha plane whose size differs from its image",
                    ));
                }
            }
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
        let Some((&[k0, k1, k2, k3, s0, s1, s2, s3], body)) =
            bytes.get(at..end).and_then(<[u8]>::split_first_chunk::<8>)
        else {
            at = end;
            return Some(Err(Refusal::Malformed(
                "a WebP chunk header runs past the end",
            )));
        };
        let size = u32::from_le_bytes([s0, s1, s2, s3]) as usize;
        // Chunks are padded to an even length, with a zero byte, which is
        // all libwebp writes there.
        let padding = size & 1;
        let Some((data, pad)) = body
            .split_at_checked(size)
            .and_then(|(data, after)| Some((data, after.get(..padding)?)))
        else {
            at = end;
            return Some(Err(Refusal::Malformed("a WebP chunk runs past the end")));
        };
        // The chunk lies before `end`, so its end does not saturate.
        at = at
            .saturating_add(8)
            .saturating_add(size)
            .saturating_add(padding);
        if pad.iter().any(|&b| b != 0) {
            at = end;
            return Some(Err(Refusal::Malformed(
                "a WebP chunk padding byte that is not 0",
            )));
        }
        Some(Ok(([k0, k1, k2, k3], data)))
    })
}

fn walk<'a>(bytes: &'a [u8], limits: &Limits) -> Result<Walk<'a>, Refusal> {
    // The sniffer checked `RIFF` and `WEBP`, so the size field is there.
    let Some(&[_, _, _, _, s0, s1, s2, s3]) = bytes.first_chunk::<8>() else {
        return Err(Refusal::Truncated);
    };
    let riff_size = u32::from_le_bytes([s0, s1, s2, s3]);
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
            let lossless = &first == b"VP8L";
            let (width, height) = bitstream_size(lossless, data)?;
            check_size(width, height, limits)?;
            let mut still = Coding {
                width,
                height,
                ..Coding::default()
            };
            let kind = if lossless {
                ImageChunk::Lossless
            } else {
                ImageChunk::Lossy
            };
            still.add(kind, data)?;
            if chunks.next().is_some() {
                return Err(Refusal::Malformed(
                    "a chunk after the image of a simple WebP",
                ));
            }
            return Ok(Walk {
                width,
                height,
                frames: 1,
                animated: false,
                images: vec![still],
                exif: None,
                icc_profile: false,
            });
        }
        b"VP8X" => {}
        _ => {
            return Err(Refusal::Malformed(
                "a WebP that does not start with an image chunk",
            ));
        }
    }
    // The extended header: a byte of flags whose top 2 and lowest bits
    // are reserved, 3 reserved bytes, then the canvas width and height
    // minus 1 in 3 bytes each. Reserved bits must be 0.
    let &[flags, 0, 0, 0, w0, w1, w2, h0, h1, h2] = data else {
        return Err(Refusal::Malformed("a bad WebP extended header"));
    };
    if flags & 0xC1 != 0 {
        return Err(Refusal::Malformed("a bad WebP extended header"));
    }
    let (width, height) = (u24_plus_1([w0, w1, w2]), u24_plus_1([h0, h1, h2]));
    check_size(width, height, limits)?;

    let mut frames = 0u32;
    let mut animated = false;
    let mut still = Coding {
        width,
        height,
        ..Coding::default()
    };
    let mut images = Vec::new();
    let mut exif = None;
    let mut icc_profile = false;
    let mut metadata = 0u64;
    for chunk in chunks {
        let (kind, data) = chunk?;
        if let Some(image) = ImageChunk::of(&kind) {
            if animated {
                return Err(Refusal::Malformed(
                    "a WebP image chunk outside the frames of an animation",
                ));
            }
            still.add(image, data)?;
            continue;
        }
        match &kind {
            b"ANIM" => {
                if animated || still.image || still.alpha || data.len() != 6 {
                    return Err(Refusal::Malformed("a bad WebP animation header"));
                }
                limits.check_animation()?;
                animated = true;
            }
            b"ANMF" => {
                if !animated {
                    return Err(Refusal::Malformed("a WebP frame outside an animation"));
                }
                // Each frame takes 24 bytes of the file, so the count stays
                // far below u32::MAX.
                frames = frames.saturating_add(1);
                if frames > limits.max_frames {
                    return Err(Refusal::OverLimit(Limit::Frames));
                }
                let frame = frame_coding(data)?;
                // A sum past u32::MAX lies outside any canvas.
                let outside = |start: u32, size: u32, side: u32| {
                    start.checked_add(size).is_none_or(|end| end > side)
                };
                if outside(frame.x, frame.width, width) || outside(frame.y, frame.height, height) {
                    return Err(Refusal::Malformed("a WebP frame larger than the canvas"));
                }
                images.push(frame);
            }
            b"ICCP" => {
                if icc_profile {
                    return Err(Refusal::Malformed("more than one ICC profile"));
                }
                metadata = metadata.saturating_add(data.len() as u64);
                limits.check_metadata(metadata)?;
                icc::check(data)?;
                icc_profile = true;
            }
            b"EXIF" => {
                if exif.is_some() {
                    return Err(Refusal::Malformed("more than one EXIF block"));
                }
                metadata = metadata.saturating_add(data.len() as u64);
                limits.check_metadata(metadata)?;
                exif = Some(data);
            }
            b"XMP " => return Err(Refusal::PersonalMetadata(PersonalMetadata::Xmp)),
            b"VP8X" => return Err(Refusal::Malformed("more than one WebP extended header")),
            // The hub cannot tell what another chunk holds.
            _ => return Err(Refusal::PersonalMetadata(PersonalMetadata::Unchecked)),
        }
    }
    // The flags of the extended header announce the profile, the EXIF and
    // XMP blocks and the animation, and readers go by them. libwebp sets
    // each exactly when the chunk is present.
    let announced = |flag: u8| flags & flag != 0;
    if announced(0x20) != icc_profile
        || announced(0x08) != exif.is_some()
        || announced(0x04)
        || announced(0x02) != animated
    {
        return Err(Refusal::Malformed(
            "a WebP extended header whose flags differ from its chunks",
        ));
    }
    if animated {
        if frames == 0 {
            return Err(Refusal::Malformed("a WebP animation without frames"));
        }
    } else {
        // image-webp reads the alpha chunk of a still image only when the
        // extended header says the image has alpha.
        if still.alpha && flags & 0x10 == 0 {
            return Err(Refusal::Malformed(
                "a WebP alpha chunk that the header does not announce",
            ));
        }
        images = vec![still.finish()?];
    }
    Ok(Walk {
        width,
        height,
        frames: frames.max(1),
        animated,
        images,
        exif,
        icc_profile,
    })
}

/// Refuses a width or height above the limits.
fn check_size(width: u32, height: u32, limits: &Limits) -> Result<(), Refusal> {
    if width > limits.max_width {
        return Err(Refusal::OverLimit(Limit::Width));
    }
    if height > limits.max_height {
        return Err(Refusal::OverLimit(Limit::Height));
    }
    Ok(())
}

/// Reads an animation frame: its offset and size from the 16-byte header,
/// then its chunks: at most one `ALPH` and exactly one image chunk of the
/// frame's size.
fn frame_coding(frame: &[u8]) -> Result<Coding, Refusal> {
    let &[
        x0,
        x1,
        x2,
        y0,
        y1,
        y2,
        w0,
        w1,
        w2,
        h0,
        h1,
        h2,
        _,
        _,
        _,
        bits,
    ] = frame
        .first_chunk::<16>()
        .ok_or(Refusal::Malformed("a short WebP frame"))?;
    // The last byte holds the blending and disposal bits; the other 6 are
    // reserved and must be 0.
    if bits & 0xFC != 0 {
        return Err(Refusal::Malformed("a bad WebP frame header"));
    }
    // Blending is on when bit 1 is 0.
    // The offsets are coded halved, in 24 bits, so doubled they fit.
    let offset = |b: [u8; 3]| u32::from_le_bytes([b[0], b[1], b[2], 0]).saturating_mul(2);
    let mut coding = Coding {
        x: offset([x0, x1, x2]),
        y: offset([y0, y1, y2]),
        width: u24_plus_1([w0, w1, w2]),
        height: u24_plus_1([h0, h1, h2]),
        ..Coding::default()
    };
    for chunk in chunks(frame, 16, frame.len()) {
        let (kind, data) =
            chunk.map_err(|_| Refusal::Malformed("a WebP frame chunk runs past the end"))?;
        let kind =
            ImageChunk::of(&kind).ok_or(Refusal::PersonalMetadata(PersonalMetadata::Unchecked))?;
        coding.add(kind, data)?;
    }
    let coding = coding.finish()?;
    // image-webp 0.2.5 blends a frame over the canvas when blending is on
    // and the frame has alpha, which for it means a `VP8L` chunk or an
    // `ALPH` chunk (`read_frame` in `decoder.rs`, `composite_frame` in
    // `extended.rs`). Its blend (`alpha_blending.rs`) fails a debug
    // assertion for a pixel of alpha 1 with a channel of 255 over a canvas
    // pixel of alpha 0, which panics in a build with debug assertions. The
    // walk does not decode pixels, so it refuses every frame that reaches
    // the blend.
    if bits & 0x02 == 0 && (coding.lossless || coding.alpha) {
        return Err(Refusal::Malformed(
            "a WebP animation frame that blends with alpha, which image-webp 0.2.5 does not composite",
        ));
    }
    Ok(coding)
}

/// A side coded as itself minus 1 in 24 bits, as the extended and frame
/// headers code it. 2^24 fits in a u32.
fn u24_plus_1(bytes: [u8; 3]) -> u32 {
    let [b0, b1, b2] = bytes;
    u32::from_le_bytes([b0, b1, b2, 0]).saturating_add(1)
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
    let blocks = u64::from(width)
        .div_ceil(16)
        .saturating_mul(u64::from(height).div_ceil(16));
    blocks.saturating_mul(384 + 64)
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
///
/// The terms saturate, to a sum above every limit, rather than wrap.
fn decoded_bytes(walk: &Walk<'_>, width: u32, height: u32, out: u64) -> u64 {
    let pixels = crate::limits::pixels(width, height);
    let lossy_data = walk
        .images
        .iter()
        .map(|c| c.lossy_bytes)
        .max()
        .unwrap_or(0)
        .saturating_mul(3);
    let huffman = walk
        .images
        .iter()
        .map(|c| c.lossless_bytes)
        .max()
        .unwrap_or(0)
        .saturating_mul(HUFFMAN_BYTES_PER_BYTE);
    let image = if walk.animated {
        let frame = walk
            .images
            .iter()
            .map(|c| {
                let frame_pixels = crate::limits::pixels(c.width, c.height);
                if c.lossless {
                    frame_pixels.saturating_mul(5)
                } else if c.alpha {
                    lossy_planes(c.width, c.height).saturating_add(frame_pixels.saturating_mul(5))
                } else {
                    lossy_planes(c.width, c.height).saturating_add(frame_pixels.saturating_mul(3))
                }
            })
            .max()
            .unwrap_or(0);
        pixels
            .saturating_mul(out.saturating_add(4))
            .saturating_add(frame)
    } else {
        let still = walk.images.first().copied().unwrap_or_default();
        if still.lossless {
            let rgba = if out == 4 {
                0
            } else {
                pixels.saturating_mul(4)
            };
            pixels
                .saturating_mul(out.saturating_add(1))
                .saturating_add(rgba)
        } else {
            let alpha = if still.alpha {
                pixels.saturating_mul(6)
            } else {
                0
            };
            lossy_planes(width, height)
                .saturating_add(pixels.saturating_mul(out))
                .saturating_add(alpha)
        }
    };
    image.saturating_add(huffman).saturating_add(lossy_data)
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
    if (width, height) != (walk.width, walk.height)
        || decoder.is_animated() != walk.animated
        || (walk.animated && decoder.num_frames() != walk.frames)
    {
        return Err(Refusal::Malformed("the WebP headers disagree"));
    }
    let area = crate::limits::pixels(width, height);
    let size = decoder
        .output_buffer_size()
        .ok_or(Refusal::OverLimit(Limit::DecodedBytes))?;
    let layout = usize::try_from(area)
        .ok()
        .and_then(|area| size.checked_div(area))
        .and_then(Layout::from_channels)
        .filter(|l| {
            matches!(l, Layout::Rgb | Layout::Rgba)
                && Some(size as u64) == area.checked_mul(l.channels() as u64)
        })
        .ok_or(Refusal::Malformed("the WebP headers disagree"))?;
    let estimate = decoded_bytes(&walk, width, height, layout.channels() as u64);
    limits
        .check_frame(width, height, estimate)
        .map_err(Refusal::OverLimit)?;
    let total_pixels = if walk.animated {
        walk.images
            .iter()
            .map(|c| crate::limits::pixels(c.width, c.height))
            .fold(0u64, u64::saturating_add)
    } else {
        area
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
                sink(&Frame::new(width, height, layout, &pixels)?, orientation);
            }
        }
    } else {
        decoder.read_image(&mut pixels).map_err(bad)?;
        sink(&Frame::new(width, height, layout, &pixels)?, orientation);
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A WebP with a 16 by 16 canvas and a `VP8 ` frame header that says
    /// 16383 by 16383, 72 bytes in all: the walk alone refuses it, so the
    /// decoder never allocates for the frame.
    #[test]
    fn the_walk_refuses_a_lossy_frame_larger_than_its_canvas() {
        let mut bytes = b"RIFF\x40\0\0\0WEBPVP8X\x0a\0\0\0\0\0\0\0\x0f\0\0\x0f\0\0".to_vec();
        bytes.extend_from_slice(b"VP8 \x22\0\0\0");
        // A key frame shown, with a first partition of 24 bytes.
        bytes.extend_from_slice(&[0x10, 0x03, 0x00, 0x9d, 0x01, 0x2a, 0xff, 0x3f, 0xff, 0x3f]);
        bytes.extend_from_slice(&[0; 24]);
        assert_eq!(bytes.len(), 72);
        assert_eq!(
            walk(&bytes, &Limits::DEFAULT).err(),
            Some(Refusal::Malformed(
                "a WebP bitstream whose size differs from its image"
            ))
        );
        // With the header set to the canvas size, the walk passes it.
        bytes[44..48].copy_from_slice(&[0x10, 0, 0x10, 0]);
        let walk = walk(&bytes, &Limits::DEFAULT).unwrap();
        assert_eq!((walk.width, walk.height), (16, 16));
    }
}
