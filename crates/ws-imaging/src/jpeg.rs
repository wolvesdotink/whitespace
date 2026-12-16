//! JPEG: a marker walk of our own, then zune-jpeg for the pixels.
//!
//! The walk reads every marker segment and skips the entropy-coded data
//! between them, in one pass. It finds the frame header, counts the scans,
//! collects the metadata segments and checks that the file ends with the
//! end-of-image marker and nothing after it. Only then does the decoder run.

use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;

use crate::raster::{Frame, Layout};
use crate::{
    Colour, ColourModel, ImageInfo, ImageType, Limit, Limits, Metadata, Orientation,
    PersonalMetadata, Refusal, exif,
};

/// What the marker walk found.
struct Walk<'a> {
    width: u32,
    height: u32,
    components: u8,
    precision: u8,
    progressive: bool,
    exif: Option<&'a [u8]>,
    icc_profile: bool,
    text: bool,
}

const EXIF_ID: &[u8] = b"Exif\0\0";
const XMP_IDS: [&[u8]; 2] = [
    b"http://ns.adobe.com/xap/1.0/\0",
    b"http://ns.adobe.com/xmp/extension/\0",
];
const ICC_ID: &[u8] = b"ICC_PROFILE\0";
const PHOTOSHOP_ID: &[u8] = b"Photoshop 3.0\0";

fn walk<'a>(bytes: &'a [u8], limits: &Limits) -> Result<Walk<'a>, Refusal> {
    let len = bytes.len();
    let mut frame: Option<(u32, u32, u8, u8, bool)> = None;
    let mut scans = 0u32;
    let mut exif = None;
    let mut icc_profile = false;
    let mut text = false;
    // The sniffer checked the start-of-image marker.
    let mut i = 2;
    loop {
        if i >= len {
            return Err(Refusal::Truncated);
        }
        if bytes[i] != 0xFF {
            return Err(Refusal::Malformed("expected a JPEG marker"));
        }
        // Any number of 0xFF fill bytes may precede a marker.
        while i < len && bytes[i] == 0xFF {
            i += 1;
        }
        if i >= len {
            return Err(Refusal::Truncated);
        }
        let marker = bytes[i];
        i += 1;
        match marker {
            0xD9 => {
                if i != len {
                    return Err(Refusal::TrailingData);
                }
                break;
            }
            0x00 | 0xD8 | 0xD0..=0xD7 => {
                return Err(Refusal::Malformed("a JPEG marker in the wrong place"));
            }
            // TEM has no length.
            0x01 => continue,
            _ => {}
        }
        if i + 2 > len {
            return Err(Refusal::Truncated);
        }
        let seg_len = usize::from(u16::from_be_bytes([bytes[i], bytes[i + 1]]));
        if seg_len < 2 {
            return Err(Refusal::Malformed("a JPEG segment length below 2"));
        }
        let end = i + seg_len;
        if end > len {
            return Err(Refusal::Truncated);
        }
        let body = &bytes[i + 2..end];
        i = end;
        match marker {
            // Frame headers. 0xC4, 0xC8 and 0xCC are other segments.
            0xC0..=0xCF if !matches!(marker, 0xC4 | 0xC8 | 0xCC) => {
                if frame.is_some() {
                    return Err(Refusal::Malformed("more than one JPEG frame header"));
                }
                if !matches!(marker, 0xC0..=0xC2) {
                    return Err(Refusal::Malformed(
                        "an arithmetic-coded, lossless or hierarchical JPEG",
                    ));
                }
                if body.len() < 6 {
                    return Err(Refusal::Malformed("a short JPEG frame header"));
                }
                let precision = body[0];
                let height = u32::from(u16::from_be_bytes([body[1], body[2]]));
                let width = u32::from(u16::from_be_bytes([body[3], body[4]]));
                let components = body[5];
                if body.len() != 6 + 3 * usize::from(components) {
                    return Err(Refusal::Malformed(
                        "a JPEG frame header of the wrong length",
                    ));
                }
                if width == 0 || height == 0 {
                    return Err(Refusal::Malformed("a JPEG with width or height 0"));
                }
                if !matches!(components, 1 | 3 | 4) {
                    return Err(Refusal::Malformed(
                        "a JPEG with other than 1, 3 or 4 components",
                    ));
                }
                if width > limits.max_width {
                    return Err(Refusal::OverLimit(Limit::Width));
                }
                if height > limits.max_height {
                    return Err(Refusal::OverLimit(Limit::Height));
                }
                frame = Some((width, height, components, precision, marker == 0xC2));
            }
            0xDA => {
                if frame.is_none() {
                    return Err(Refusal::Malformed("a JPEG scan before the frame header"));
                }
                scans += 1;
                if scans > limits.max_scans {
                    return Err(Refusal::OverLimit(Limit::Scans));
                }
                i = skip_entropy_coded(bytes, i)?;
            }
            0xE1 => {
                if let Some(block) = body.strip_prefix(EXIF_ID) {
                    if exif.is_some() {
                        return Err(Refusal::Malformed("more than one EXIF block"));
                    }
                    exif = Some(block);
                } else if XMP_IDS.iter().any(|id| body.starts_with(id)) {
                    return Err(Refusal::PersonalMetadata(PersonalMetadata::Xmp));
                }
            }
            0xE2 if body.starts_with(ICC_ID) => icc_profile = true,
            0xED if body.starts_with(PHOTOSHOP_ID) => {
                return Err(Refusal::PersonalMetadata(PersonalMetadata::Iptc));
            }
            0xFE => text = true,
            _ => {}
        }
    }
    let Some((width, height, components, precision, progressive)) = frame else {
        return Err(Refusal::Malformed("a JPEG without a frame header"));
    };
    if scans == 0 {
        return Err(Refusal::Malformed("a JPEG without a scan"));
    }
    Ok(Walk {
        width,
        height,
        components,
        precision,
        progressive,
        exif,
        icc_profile,
        text,
    })
}

/// Returns the position of the marker that ends the entropy-coded data
/// starting at `i`. Inside it, 0xFF is followed by 0x00 (a stuffed byte) or
/// a restart marker.
fn skip_entropy_coded(bytes: &[u8], mut i: usize) -> Result<usize, Refusal> {
    loop {
        let Some(offset) = bytes[i..].iter().position(|&b| b == 0xFF) else {
            return Err(Refusal::Truncated);
        };
        let at = i + offset;
        match bytes.get(at + 1) {
            None => return Err(Refusal::Truncated),
            Some(0x00 | 0xD0..=0xD7) => i = at + 2,
            Some(_) => return Ok(at),
        }
    }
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

    // The decoder writes RGB, and a progressive JPEG also keeps 16-bit
    // coefficients for every component, padded to whole 8 by 8 blocks.
    let (w, h) = (u64::from(walk.width), u64::from(walk.height));
    let mut decoded = w * h * 3;
    if walk.progressive {
        decoded += w.div_ceil(8) * 8 * h.div_ceil(8) * 8 * u64::from(walk.components) * 2;
    }
    limits
        .check_frame(walk.width, walk.height, decoded)
        .map_err(Refusal::OverLimit)?;

    let options = DecoderOptions::new_safe()
        .set_strict_mode(true)
        .set_max_width(limits.max_width as usize)
        .set_max_height(limits.max_height as usize)
        .jpeg_set_max_scans(limits.max_scans as usize)
        .jpeg_set_out_colorspace(ColorSpace::RGB);
    let mut decoder = JpegDecoder::new_with_options(ZCursor::new(bytes), options);
    decoder
        .decode_headers()
        .map_err(|_| Refusal::Malformed("the JPEG headers do not decode"))?;
    let size = decoder
        .output_buffer_size()
        .ok_or(Refusal::Malformed("the JPEG headers do not decode"))?;
    if decoder.dimensions() != Some((walk.width as usize, walk.height as usize))
        || size as u64 != w * h * 3
    {
        return Err(Refusal::Malformed("the JPEG headers disagree"));
    }
    let mut pixels = crate::allocate(size)?;
    decoder
        .decode_into(&mut pixels)
        .map_err(|_| Refusal::Malformed("the JPEG data does not decode"))?;
    sink(
        &Frame {
            width: walk.width,
            height: walk.height,
            layout: Layout::Rgb,
            pixels: &pixels,
        },
        orientation,
    );

    Ok(ImageInfo {
        image_type: ImageType::Jpeg,
        width: walk.width,
        height: walk.height,
        orientation,
        has_alpha: false,
        frames: 1,
        colour: Colour {
            model: match walk.components {
                1 => ColourModel::Grey,
                4 => ColourModel::Cmyk,
                _ => ColourModel::Rgb,
            },
            bit_depth: walk.precision,
            icc_profile: walk.icc_profile,
        },
        metadata: Metadata {
            exif: walk.exif.is_some(),
            text: walk.text,
        },
    })
}
