//! WebP: a RIFF chunk walk of our own, then image-webp for the pixels.
//!
//! The walk checks that the RIFF size matches the file exactly, reads every
//! chunk header in one pass, counts the animation frames and collects the
//! metadata chunks. Only then does the decoder run.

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
    exif: Option<&'a [u8]>,
    icc_profile: bool,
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
                check_frame_chunks(data)?;
            }
            b"ICCP" => icc_profile = true,
            b"EXIF" => {
                if exif.is_some() {
                    return Err(Refusal::Malformed("more than one EXIF block"));
                }
                exif = Some(data);
            }
            b"XMP " => return Err(Refusal::PersonalMetadata(PersonalMetadata::Xmp)),
            b"VP8 " | b"VP8L" | b"VP8X" | b"ALPH" => {}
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
    Ok(Walk {
        frames: frames.max(1),
        animated,
        exif,
        icc_profile,
    })
}

/// Checks the chunks inside an animation frame, after its 16-byte header:
/// only image data is accepted there.
fn check_frame_chunks(frame: &[u8]) -> Result<(), Refusal> {
    let bad = Refusal::Malformed("a WebP frame chunk runs past the end");
    let mut i = 16;
    if frame.len() < i {
        return Err(Refusal::Malformed("a short WebP frame"));
    }
    while i < frame.len() {
        let header = frame.get(i..i + 8).ok_or(bad.clone())?;
        let size = u32::from_le_bytes([header[4], header[5], header[6], header[7]]) as usize;
        if !matches!(&header[..4], b"VP8 " | b"VP8L" | b"ALPH") {
            return Err(Refusal::PersonalMetadata(PersonalMetadata::Unchecked));
        }
        let end = (i + 8).saturating_add(size).saturating_add(size & 1);
        if end > frame.len() {
            return Err(bad);
        }
        i = end;
    }
    Ok(())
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
    // An animation also keeps a canvas of the same size inside the decoder.
    let copies = if walk.animated { 2 } else { 1 };
    limits
        .check_frame(width, height, w * h * 4 * copies)
        .map_err(Refusal::OverLimit)?;
    let size = decoder
        .output_buffer_size()
        .ok_or(Refusal::OverLimit(Limit::DecodedBytes))?;
    let layout = Layout::from_channels(size / (width as usize * height as usize))
        .filter(|l| {
            matches!(l, Layout::Rgb | Layout::Rgba) && size as u64 == w * h * l.channels() as u64
        })
        .ok_or(Refusal::Malformed("the WebP headers disagree"))?;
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
