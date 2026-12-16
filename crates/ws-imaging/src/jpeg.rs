//! JPEG: a marker walk of our own, then zune-jpeg for the pixels.
//!
//! The walk reads every marker segment in one pass. It finds the frame
//! header, checks that the tables and scan headers are as long as their
//! content, counts the scans, checks the metadata segments against the few
//! it accepts and checks that the file ends with the end-of-image marker
//! and nothing after it. It reads the codes of every sequential scan to
//! find where its last block ends (see `entropy.rs`), and adds up the data
//! of every progressive scan. Only then does the decoder run.

use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;
use zune_jpeg::JpegDecoder;

use crate::entropy::{self, ScanComponent, Table};
use crate::raster::{Frame, Layout};
use crate::{
    Colour, ColourModel, ImageInfo, ImageType, Limit, Limits, Metadata, Orientation,
    PersonalMetadata, Refusal, exif, icc,
};

/// What the marker walk found.
struct Walk<'a> {
    frame: FrameHeader,
    /// Scans in the file.
    scans: u32,
    /// Components in the first scan.
    first_scan_components: u8,
    exif: Option<&'a [u8]>,
    icc_profile: bool,
    text: bool,
}

/// The frame header.
struct FrameHeader {
    width: u32,
    height: u32,
    precision: u8,
    progressive: bool,
    /// The horizontal and vertical sampling factors of each component, 1
    /// to 4.
    sampling: Vec<(u8, u8)>,
    /// The identifier of each component, which scans refer to.
    ids: Vec<u8>,
}

impl FrameHeader {
    fn components(&self) -> u8 {
        self.sampling.len() as u8
    }

    fn max_sampling(&self) -> (u64, u64) {
        let h = self.sampling.iter().map(|s| s.0).max().unwrap_or(1);
        let v = self.sampling.iter().map(|s| s.1).max().unwrap_or(1);
        (u64::from(h), u64::from(v))
    }

    /// The 8 by 8 blocks of each component, as the decoder stores them for
    /// the whole image: whole MCUs, so padded to the largest sampling
    /// factors.
    fn stored_blocks(&self) -> u64 {
        let (h_max, v_max) = self.max_sampling();
        let mcus_x = u64::from(self.width).div_ceil(8 * h_max);
        let mcus_y = u64::from(self.height).div_ceil(8 * v_max);
        self.sampling
            .iter()
            .map(|&(h, v)| mcus_x * mcus_y * u64::from(h) * u64::from(v))
            .sum()
    }

    /// The 8 by 8 blocks that cover each component, without padding to
    /// whole MCUs. A scan of one component codes exactly these.
    fn covering_blocks(&self) -> u64 {
        let (h_max, v_max) = self.max_sampling();
        self.sampling
            .iter()
            .map(|&(h, v)| {
                let width = (u64::from(self.width) * u64::from(h)).div_ceil(h_max);
                let height = (u64::from(self.height) * u64::from(v)).div_ceil(v_max);
                width.div_ceil(8) * height.div_ceil(8)
            })
            .sum()
    }
}

const EXIF_ID: &[u8] = b"Exif\0\0";
const XMP_IDS: [&[u8]; 2] = [
    b"http://ns.adobe.com/xap/1.0/\0",
    b"http://ns.adobe.com/xmp/extension/\0",
];
const ICC_ID: &[u8] = b"ICC_PROFILE\0";
const PHOTOSHOP_IDS: [&[u8]; 2] = [b"Photoshop 3.0\0", b"Adobe_Photoshop2.5:"];

/// An application segment the hub accepts.
enum Application<'a> {
    Exif(&'a [u8]),
    /// A piece of an ICC profile, after the identifier.
    IccProfile(&'a [u8]),
    Other,
}

/// Checks an application segment against the few the hub reads, and
/// refuses every other one: the hub cannot tell what an unknown segment
/// holds. The accepted ones are a JFIF header without a thumbnail, EXIF
/// (exactly `Exif\0\0`), an ICC profile and the Adobe segment that tells
/// the colour transform. XMP and IPTC are refused with their own reason.
fn application(marker: u8, body: &[u8]) -> Result<Application<'_>, Refusal> {
    use PersonalMetadata::{Iptc, Thumbnail, Unchecked, Xmp};
    let refuse = |kind| Err(Refusal::PersonalMetadata(kind));
    match marker {
        // After the identifier: the version, the units and the two
        // densities, then the width and height of the thumbnail.
        0xE0 if body.starts_with(b"JFIF\0") => match body.get(12..14) {
            Some([0, 0]) if body.len() == 14 => Ok(Application::Other),
            Some([0, 0]) => Err(Refusal::Malformed("a JFIF header of the wrong length")),
            Some(_) => refuse(Thumbnail),
            None => Err(Refusal::Malformed("a JFIF header of the wrong length")),
        },
        // The JFIF extension segment holds nothing but a thumbnail.
        0xE0 if body.starts_with(b"JFXX\0") => refuse(Thumbnail),
        0xE1 => {
            if let Some(block) = body.strip_prefix(EXIF_ID) {
                Ok(Application::Exif(block))
            } else if XMP_IDS.iter().any(|id| body.starts_with(id)) {
                refuse(Xmp)
            } else {
                refuse(Unchecked)
            }
        }
        0xE2 if body.starts_with(ICC_ID) => Ok(Application::IccProfile(&body[ICC_ID.len()..])),
        0xED if PHOTOSHOP_IDS.iter().any(|id| body.starts_with(id)) => refuse(Iptc),
        // The identifier, then the version, two flag words and the colour
        // transform.
        0xEE if body.starts_with(b"Adobe") => match body.len() {
            12 => Ok(Application::Other),
            _ => Err(Refusal::Malformed("an Adobe segment of the wrong length")),
        },
        _ => refuse(Unchecked),
    }
}

/// The most bytes of Huffman and quantisation table segments in a file. A
/// table can hold arbitrary bytes, and a file any number of table segments;
/// encoders write a few hundred bytes of tables, and an optimised
/// progressive JPEG a few thousand.
const MAX_TABLE_BYTES: u64 = 64 << 10;

/// Reads a DHT segment into the tables it defines.
fn huffman_tables(mut body: &[u8], tables: &mut [[Option<Table>; 4]; 2]) -> Result<(), Refusal> {
    let bad = Refusal::Malformed("a bad JPEG Huffman table segment");
    while let [class_and_id, rest @ ..] = body {
        let (class, id) = (
            usize::from(class_and_id >> 4),
            usize::from(class_and_id & 0x0F),
        );
        if class > 1 || id > 3 || rest.len() < 16 {
            return Err(bad);
        }
        let counts: [u8; 16] = rest[..16].try_into().map_err(|_| bad.clone())?;
        let total: usize = counts.iter().map(|&c| usize::from(c)).sum();
        let symbols = rest.get(16..16 + total).ok_or(bad.clone())?;
        tables[class][id] = Some(Table::new(&counts, symbols)?);
        body = &rest[16 + total..];
    }
    Ok(())
}

/// Checks that a DQT segment holds whole tables and nothing else.
fn quantisation_tables(mut body: &[u8]) -> Result<(), Refusal> {
    while let [precision_and_id, rest @ ..] = body {
        let len = 64 * (1 + usize::from(precision_and_id >> 4));
        if precision_and_id >> 4 > 1 || precision_and_id & 0x0F > 3 || rest.len() < len {
            return Err(Refusal::Malformed("a bad JPEG quantisation table segment"));
        }
        body = &rest[len..];
    }
    Ok(())
}

fn walk<'a>(bytes: &'a [u8], limits: &Limits) -> Result<Walk<'a>, Refusal> {
    let len = bytes.len();
    let mut frame: Option<FrameHeader> = None;
    let mut scans = 0u32;
    let mut first_scan_components = 0u8;
    // Which frame components a sequential scan has coded.
    let mut scanned: Vec<bool> = Vec::new();
    // Bytes of entropy-coded data in all progressive scans, without
    // restart markers.
    let mut entropy_bytes = 0u64;
    // DC and AC Huffman tables, as defined so far.
    let mut tables: [[Option<Table>; 4]; 2] = Default::default();
    let mut restart_interval = 0u16;
    let mut table_bytes = 0u64;
    let mut exif = None;
    let mut icc_pieces = icc::Pieces::default();
    let mut text = false;
    let mut metadata = 0u64;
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
                let specs = body[6..].as_chunks::<3>().0;
                let sampling: Vec<(u8, u8)> =
                    specs.iter().map(|c| (c[1] >> 4, c[1] & 0x0F)).collect();
                let ids: Vec<u8> = specs.iter().map(|c| c[0]).collect();
                if sampling
                    .iter()
                    .any(|&(h, v)| !(1..=4).contains(&h) || !(1..=4).contains(&v))
                {
                    return Err(Refusal::Malformed("a JPEG sampling factor outside 1 to 4"));
                }
                if precision != 8 {
                    return Err(Refusal::Malformed("a JPEG of other than 8 bits"));
                }
                if width == 0 || height == 0 {
                    return Err(Refusal::Malformed("a JPEG with width or height 0"));
                }
                if !matches!(components, 1 | 3 | 4) {
                    return Err(Refusal::Malformed(
                        "a JPEG with other than 1, 3 or 4 components",
                    ));
                }
                if (1..ids.len()).any(|k| ids[..k].contains(&ids[k])) {
                    return Err(Refusal::Malformed(
                        "two JPEG components with one identifier",
                    ));
                }
                if width > limits.max_width {
                    return Err(Refusal::OverLimit(Limit::Width));
                }
                if height > limits.max_height {
                    return Err(Refusal::OverLimit(Limit::Height));
                }
                scanned = vec![false; ids.len()];
                frame = Some(FrameHeader {
                    width,
                    height,
                    precision,
                    progressive: marker == 0xC2,
                    sampling,
                    ids,
                });
            }
            0xDA => {
                let Some(frame) = &frame else {
                    return Err(Refusal::Malformed("a JPEG scan before the frame header"));
                };
                // The component count, a selector and tables for each, the
                // spectral range and the successive approximation.
                let components = usize::from(body.first().copied().unwrap_or(0));
                if !(1..=4).contains(&components) || body.len() != 1 + 2 * components + 3 {
                    return Err(Refusal::Malformed("a bad JPEG scan header"));
                }
                scans += 1;
                if scans > limits.max_scans {
                    return Err(Refusal::OverLimit(Limit::Scans));
                }
                if scans == 1 {
                    first_scan_components = components as u8;
                }
                if frame.progressive {
                    let (end, data) = skip_entropy_coded(bytes, i)?;
                    i = end;
                    entropy_bytes += data;
                    continue;
                }
                if body[1 + 2 * components..] != [0, 63, 0] {
                    return Err(Refusal::Malformed(
                        "a sequential JPEG scan of part of the blocks",
                    ));
                }
                let mut scan_components = Vec::with_capacity(components);
                for spec in body[1..1 + 2 * components].as_chunks::<2>().0 {
                    let index = frame
                        .ids
                        .iter()
                        .position(|&id| id == spec[0])
                        .ok_or(Refusal::Malformed("a JPEG scan of an unknown component"))?;
                    // Each component in exactly one sequential scan: the
                    // decoder would take a second scan's data over the
                    // first's.
                    let seen = scanned
                        .get_mut(index)
                        .ok_or(Refusal::Malformed("a bad JPEG scan header"))?;
                    if *seen {
                        return Err(Refusal::Malformed(
                            "a JPEG component in more than one sequential scan",
                        ));
                    }
                    *seen = true;
                    let missing = Refusal::Malformed("a JPEG scan without its Huffman table");
                    let (dc, ac) = (usize::from(spec[1] >> 4), usize::from(spec[1] & 0x0F));
                    let (h, v) = frame.sampling[index];
                    scan_components.push(ScanComponent {
                        h,
                        v,
                        dc: tables[0]
                            .get(dc)
                            .and_then(Option::as_ref)
                            .ok_or(missing.clone())?,
                        ac: tables[1].get(ac).and_then(Option::as_ref).ok_or(missing)?,
                    });
                }
                let (h_max, v_max) = frame.max_sampling();
                i = entropy::sequential(
                    bytes,
                    i,
                    &entropy::Scan {
                        width: frame.width,
                        height: frame.height,
                        h_max: h_max as u8,
                        v_max: v_max as u8,
                        components: scan_components,
                        restart_interval,
                    },
                )?;
            }
            0xC4 | 0xDB => {
                table_bytes += body.len() as u64;
                if table_bytes > MAX_TABLE_BYTES {
                    return Err(Refusal::Malformed(
                        "more JPEG table data than encoders write",
                    ));
                }
                if marker == 0xC4 {
                    huffman_tables(body, &mut tables)?;
                } else {
                    quantisation_tables(body)?;
                }
            }
            0xDD => {
                let [high, low] = body else {
                    return Err(Refusal::Malformed("a bad JPEG restart interval"));
                };
                restart_interval = u16::from_be_bytes([*high, *low]);
            }
            0xE0..=0xEF => match application(marker, body)? {
                Application::Exif(block) => {
                    if exif.is_some() {
                        return Err(Refusal::Malformed("more than one EXIF block"));
                    }
                    metadata += block.len() as u64;
                    exif = Some(block);
                }
                Application::IccProfile(piece) => {
                    metadata += piece.len() as u64;
                    icc_pieces.add(piece)?;
                }
                Application::Other => {}
            },
            0xFE => {
                metadata += body.len() as u64;
                text = true;
            }
            // DNL, DAC, the hierarchical markers and the reserved ones.
            _ => return Err(Refusal::Malformed("a JPEG marker the hub does not read")),
        }
        limits.check_metadata(metadata)?;
    }
    let Some(frame) = frame else {
        return Err(Refusal::Malformed("a JPEG without a frame header"));
    };
    if scans == 0 {
        return Err(Refusal::Malformed("a JPEG without a scan"));
    }
    // Every block of every component has its DC coefficient coded in some
    // scan, with a Huffman code of at least one bit. Less data than that is
    // a cut file, which the decoder would pad with zeros. A sequential scan
    // was read code by code above.
    if frame.progressive && entropy_bytes * 8 < frame.covering_blocks() {
        return Err(Refusal::Truncated);
    }
    // A sequential JPEG whose scans leave out a component, such as a file
    // of one scan per component cut after the first: the decoder fills the
    // missing component with zeros.
    if !frame.progressive && scanned.contains(&false) {
        return Err(Refusal::Truncated);
    }
    let icc_profile = !icc_pieces.is_empty();
    if icc_profile {
        icc::check(&icc_pieces.assemble()?)?;
    }
    Ok(Walk {
        frame,
        scans,
        first_scan_components,
        exif,
        icc_profile,
        text,
    })
}

/// Returns the position of the marker that ends the entropy-coded data
/// starting at `i`, and the bytes of data before it. Inside the data, 0xFF
/// is followed by 0x00 (a stuffed byte, counted as one byte of data) or a
/// restart marker (not counted).
fn skip_entropy_coded(bytes: &[u8], mut i: usize) -> Result<(usize, u64), Refusal> {
    let mut data = 0u64;
    loop {
        let Some(offset) = bytes[i..].iter().position(|&b| b == 0xFF) else {
            return Err(Refusal::Truncated);
        };
        let at = i + offset;
        data += offset as u64;
        if bytes.get(at + 1) == Some(&0x00) {
            data += 1;
            i = at + 2;
            continue;
        }
        // A restart marker, after any fill bytes, continues the scan. Any
        // other marker ends it, and so does 0x00 after fill bytes, which
        // the marker loop then refuses.
        let code = entropy::marker_code(bytes, at);
        match bytes.get(code) {
            None => return Err(Refusal::Truncated),
            Some(0xD0..=0xD7) => i = code + 1,
            Some(_) => return Ok((at, data)),
        }
    }
}

/// The bytes zune-jpeg 0.5.15 holds for the image, read from its source and
/// measured: the RGB output; its buffers for a row of MCUs and the
/// upsampling; and when it must buffer the whole image before colour
/// conversion, 64 coefficients of 16 bits for every stored block of every
/// component. It buffers a progressive JPEG, and a baseline JPEG whose first
/// scan does not hold every component (`mcu.rs`,
/// `all_components_in_first_scan`). The estimate also counts a baseline JPEG
/// with more than one scan, which the decoder only buffers in the second
/// case.
///
/// The row buffers of a component (`components.rs`,
/// `setup_upsample_scanline`, and `raw_coeff` in `mcu.rs`) are 16-bit
/// samples: a row of MCUs of coefficients, two rows for the upsampler, and
/// the upsampled rows, which grow with how far the component is upsampled.
/// Per column of the width padded to whole MCUs, they come to at most 54
/// bytes times the largest vertical sampling factor, and the upsampler's
/// scratch row to 16 bytes. The estimate counts 128 bytes times the largest
/// vertical sampling factor per column and component, which also covers
/// the scratch row.
fn decoded_bytes(walk: &Walk<'_>) -> u64 {
    let frame = &walk.frame;
    let (h_max, v_max) = frame.max_sampling();
    let padded_width = u64::from(frame.width).div_ceil(8 * h_max) * 8 * h_max;
    let mut bytes = u64::from(frame.width) * u64::from(frame.height) * 3
        + padded_width * 128 * v_max * u64::from(frame.components());
    if frame.progressive || walk.scans > 1 || walk.first_scan_components != frame.components() {
        bytes += frame.stored_blocks() * 64 * 2;
    }
    bytes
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

    let frame = &walk.frame;
    let (w, h) = (u64::from(frame.width), u64::from(frame.height));
    limits
        .check_frame(frame.width, frame.height, decoded_bytes(&walk))
        .map_err(Refusal::OverLimit)?;
    limits.check_frames(1, w * h).map_err(Refusal::OverLimit)?;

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
    if decoder.dimensions() != Some((frame.width as usize, frame.height as usize))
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
            width: frame.width,
            height: frame.height,
            layout: Layout::Rgb,
            pixels: &pixels,
        },
        orientation,
    );

    Ok(ImageInfo {
        image_type: ImageType::Jpeg,
        width: frame.width,
        height: frame.height,
        orientation,
        has_alpha: false,
        frames: 1,
        colour: Colour {
            model: match frame.components() {
                1 => ColourModel::Grey,
                4 => ColourModel::Cmyk,
                _ => ColourModel::Rgb,
            },
            bit_depth: frame.precision,
            icc_profile: walk.icc_profile,
        },
        metadata: Metadata {
            exif: walk.exif.is_some(),
            text: walk.text,
        },
    })
}
