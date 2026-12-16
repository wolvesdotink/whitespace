//! JPEG: a marker walk of our own, then the baseline decoder for the
//! pixels.
//!
//! The walk reads every marker segment in one pass. It finds the frame
//! header, checks that the tables and scan headers are as long as their
//! content, checks the metadata segments against the few it accepts and
//! checks that the file ends with the end-of-image marker and nothing after
//! it. It accepts sequential JPEGs of one scan only, and reads every code of
//! that scan to find where its last block ends (see `entropy.rs`), checking
//! each block against the bounds inside which `baseline.rs` computes what
//! libjpeg-turbo computes. It refuses progressive JPEGs, more than one
//! scan, samplings the decoder does not compute exactly, four components
//! and colour transforms viewers read differently. Only then does the
//! decoder run, reading the scan a second time.

use crate::baseline::{self, Coding, Component, Decoder, Plan, Quantisation, Ratio};
use crate::entropy::{self, Blocks, MAX_SYMBOLS, ScanComponent, Table};
use crate::raster::{Frame, Layout};
use crate::{
    Colour, ColourModel, ImageInfo, ImageType, Limit, Limits, Metadata, Orientation,
    PersonalMetadata, Refusal, exif, icc,
};

/// What the marker walk found.
struct Walk<'a> {
    frame: FrameHeader,
    /// The decoder's layout, from the frame header.
    plan: Plan,
    exif: Option<&'a [u8]>,
    icc_profile: bool,
    text: bool,
    /// The one scan, for the decoder to read again.
    scan: ScanData,
    coding: Coding,
}

/// What the decoder needs to read the scan again: where its data starts,
/// the Huffman tables its components select, as they were when it started,
/// the tables each component uses and the quantisation table of each
/// component.
struct ScanData {
    start: usize,
    tables: [[Option<Table>; 4]; 2],
    selectors: Vec<(usize, usize)>,
    quantisation: Vec<Quantisation>,
    restart_interval: u16,
}

impl ScanData {
    /// The scan as the entropy reader takes it.
    fn scan(&self, frame: &FrameHeader) -> Result<entropy::Scan<'_>, Refusal> {
        let missing = Refusal::Malformed("a JPEG scan without its Huffman table");
        let mut components = Vec::with_capacity(self.selectors.len());
        for (&(h, v), &(dc, ac)) in frame.sampling.iter().zip(&self.selectors) {
            components.push(ScanComponent {
                h,
                v,
                dc: self.tables[0]
                    .get(dc)
                    .and_then(Option::as_ref)
                    .ok_or(missing.clone())?,
                ac: self.tables[1]
                    .get(ac)
                    .and_then(Option::as_ref)
                    .ok_or(missing.clone())?,
            });
        }
        let (h_max, v_max) = frame.max_sampling();
        Ok(entropy::Scan {
            width: frame.width,
            height: frame.height,
            h_max: h_max as u8,
            v_max: v_max as u8,
            components,
            restart_interval: self.restart_interval,
        })
    }
}

/// Checks each block of the scan against the bounds of
/// [`baseline::transform`], without keeping its samples.
struct Bounds<'q> {
    quantisation: &'q [Quantisation],
}

impl Blocks for Bounds<'_> {
    fn block(
        &mut self,
        component: usize,
        _x: u32,
        _y: u32,
        coefficients: &entropy::Coefficients,
    ) -> Result<(), Refusal> {
        match self.quantisation.get(component) {
            Some(table) => baseline::check(coefficients, table),
            None => Ok(()),
        }
    }
}

/// The frame header.
struct FrameHeader {
    width: u32,
    height: u32,
    precision: u8,
    /// The horizontal and vertical sampling factors of each component, 1
    /// to 4.
    sampling: Vec<(u8, u8)>,
    /// The identifier of each component, which scans refer to.
    ids: Vec<u8>,
    /// The quantisation table each component names, 0 to 3.
    tables: Vec<u8>,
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
    Jfif,
    Exif(&'a [u8]),
    /// A piece of an ICC profile, after the identifier.
    IccProfile(&'a [u8]),
    /// The Adobe segment, with its colour transform.
    Adobe(u8),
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
            Some([0, 0]) if body.len() == 14 => Ok(Application::Jfif),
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
        0xEE if body.starts_with(b"Adobe") => match body {
            [.., transform] if body.len() == 12 => Ok(Application::Adobe(*transform)),
            _ => Err(Refusal::Malformed("an Adobe segment of the wrong length")),
        },
        _ => refuse(Unchecked),
    }
}

/// The most bytes of Huffman and quantisation table segments in a file. A
/// table can hold arbitrary bytes, and a file any number of table segments;
/// encoders write a few hundred bytes of tables.
const MAX_TABLE_BYTES: u64 = 64 << 10;

/// The longest side libjpeg-turbo decodes (`JPEG_MAX_DIMENSION`): it refuses a
/// wider or taller frame whatever the caller allows.
const MAX_SIDE: u32 = 65_500;

/// Reads a DHT segment and gives each table it defines to `store`, with
/// its class and id. Refuses what libjpeg-turbo's `get_dht` refuses, in a
/// segment before the scan or after it: a class other than DC or AC, an id
/// above 3, a table of more than [`MAX_SYMBOLS`] symbols and a segment
/// shorter than its tables.
fn huffman_tables(
    mut body: &[u8],
    store: &mut dyn FnMut(usize, usize, Table),
) -> Result<(), Refusal> {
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
        if total as u64 > MAX_SYMBOLS {
            return Err(bad);
        }
        let symbols = rest.get(16..16 + total).ok_or(bad.clone())?;
        store(class, id, Table::new(&counts, symbols)?);
        body = &rest[16 + total..];
    }
    Ok(())
}

/// Reads a DQT segment into the tables it defines, in natural order.
/// Refuses an entry of 0, which T.81 does not allow (B.2.4.1), and one
/// above 32767: libjpeg-turbo's SIMD build holds the entries as signed
/// 16-bit numbers (`ISLOW_MULT_TYPE` is `short` there, `jddctmgr.c`), so it
/// reads 32768 and above as negative where other decoders do not. Its own
/// encoder writes no entry above 32767 (`jpeg_add_quant_table`).
fn quantisation_tables(
    mut body: &[u8],
    tables: &mut [Option<Quantisation>; 4],
) -> Result<(), Refusal> {
    let bad = Refusal::Malformed("a bad JPEG quantisation table segment");
    while let [precision_and_id, rest @ ..] = body {
        let wide = precision_and_id >> 4;
        let id = usize::from(precision_and_id & 0x0F);
        let len = 64 * (1 + usize::from(wide));
        if wide > 1 || id > 3 || rest.len() < len {
            return Err(bad);
        }
        let mut table = [0u16; 64];
        for k in 0..64 {
            let value = if wide == 1 {
                u16::from_be_bytes([rest[2 * k], rest[2 * k + 1]])
            } else {
                u16::from(rest[k])
            };
            if value == 0 || value > 32767 {
                return Err(Refusal::Malformed(
                    "a JPEG quantisation table entry outside 1 to 32767",
                ));
            }
            table[entropy::natural(k)] = value;
        }
        tables[id] = Some(table);
        body = &rest[len..];
    }
    Ok(())
}

fn walk<'a>(bytes: &'a [u8], limits: &Limits) -> Result<Walk<'a>, Refusal> {
    let len = bytes.len();
    let mut frame: Option<FrameHeader> = None;
    let mut layout: Option<Plan> = None;
    let mut scans = 0u32;
    let mut jfif = false;
    let mut adobe_transform: Option<u8> = None;
    // DC and AC Huffman tables, as defined so far.
    let mut huffman: [[Option<Table>; 4]; 2] = Default::default();
    let mut quantisation: [Option<Quantisation>; 4] = [None; 4];
    let mut scan_data: Option<ScanData> = None;
    let mut restart_interval: Option<u16> = None;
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
            // TEM has no length and no use in a JPEG file.
            0x01 => return Err(Refusal::Malformed("a JPEG marker the hub does not read")),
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
                // A progressive JPEG needs the coefficients of the whole
                // image held at once and a second decoder for its scans.
                // Platform encoders write baseline by default.
                if marker == 0xC2 {
                    return Err(Refusal::Malformed(
                        "a progressive JPEG, which the hub does not accept",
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
                let tables: Vec<u8> = specs.iter().map(|c| c[2]).collect();
                if tables.iter().any(|&t| t > 3) {
                    return Err(Refusal::Malformed(
                        "a JPEG component with a quantisation table other than 0 to 3",
                    ));
                }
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
                if components == 4 {
                    // CMYK or YCCK: viewers convert them with the embedded
                    // profile, which the hub does not apply.
                    return Err(Refusal::Malformed("a JPEG of four components"));
                }
                if !matches!(components, 1 | 3) {
                    return Err(Refusal::Malformed(
                        "a JPEG with other than 1 or 3 components",
                    ));
                }
                check_sampling(&sampling)?;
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
                if width > MAX_SIDE || height > MAX_SIDE {
                    return Err(Refusal::Malformed(
                        "a JPEG side above 65,500, which libjpeg-turbo refuses",
                    ));
                }
                let header = FrameHeader {
                    width,
                    height,
                    precision,
                    sampling,
                    ids,
                    tables,
                };
                // Every limit that the frame header settles, before the
                // scan is read: reading a scan of the largest size costs
                // seconds.
                let plan = plan(&header)?;
                limits
                    .check_frame(width, height, plan.decoded_bytes())
                    .map_err(Refusal::OverLimit)?;
                limits
                    .check_frames(1, u64::from(width) * u64::from(height))
                    .map_err(Refusal::OverLimit)?;
                frame = Some(header);
                layout = Some(plan);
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
                // The frame index of each component of the scan, which must
                // follow the frame's order, each once (B.2.3).
                let mut indices = Vec::with_capacity(components);
                for spec in body[1..1 + 2 * components].as_chunks::<2>().0 {
                    let index = frame
                        .ids
                        .iter()
                        .position(|&id| id == spec[0])
                        .ok_or(Refusal::Malformed("a JPEG scan of an unknown component"))?;
                    if indices.last().is_some_and(|&last| index <= last) {
                        return Err(Refusal::Malformed(
                            "a JPEG scan whose components are out of frame order",
                        ));
                    }
                    indices.push(index);
                }
                let [ss, se, approximation] = body[1 + 2 * components..] else {
                    return Err(Refusal::Malformed("a bad JPEG scan header"));
                };
                // The decoder reads one scan with every component, MCU row
                // by MCU row. Encoders write that.
                if scans > 1 || indices.len() != frame.ids.len() {
                    return Err(Refusal::Malformed(
                        "a sequential JPEG of more than one scan",
                    ));
                }
                if [ss, se, approximation] != [0, 63, 0] {
                    return Err(Refusal::Malformed(
                        "a sequential JPEG scan of part of the blocks",
                    ));
                }
                let mut selectors = Vec::with_capacity(components);
                for spec in body[1..1 + 2 * components].as_chunks::<2>().0 {
                    selectors.push((usize::from(spec[1] >> 4), usize::from(spec[1] & 0x0F)));
                }
                // libjpeg takes each component's quantisation table when
                // its first scan starts (`latch_quant_tables` in
                // `jdinput.c`).
                let mut tables = Vec::with_capacity(components);
                for &t in &frame.tables {
                    tables.push(quantisation[usize::from(t)].ok_or(Refusal::Malformed(
                        "a JPEG scan without its quantisation table",
                    ))?);
                }
                // The scan keeps the tables its components select, moved
                // out, and the rest are dropped: no later scan is accepted.
                // So at most eight tables are held at any time, and one
                // more while a definition replaces one of them
                // (`baseline::FIXED_BYTES`).
                let mut defined = std::mem::take(&mut huffman);
                let mut selected: [[Option<Table>; 4]; 2] = Default::default();
                for &(dc, ac) in &selectors {
                    for (class, id) in [(0, dc), (1, ac)] {
                        if let (Some(to), Some(from)) =
                            (selected[class].get_mut(id), defined[class].get_mut(id))
                            && to.is_none()
                        {
                            *to = from.take();
                        }
                    }
                }
                drop(defined);
                // libjpeg-turbo refuses a DC table that a scan selects if
                // it holds a symbol above 15, used or not
                // (`jpeg_make_d_derived_tbl` in `jdhuff.c`).
                if selected[0]
                    .iter()
                    .flatten()
                    .any(|table| table.symbols().iter().any(|&s| s > 15))
                {
                    return Err(Refusal::Malformed(
                        "a JPEG DC Huffman table with a symbol above 15",
                    ));
                }
                let data = ScanData {
                    start: i,
                    tables: selected,
                    selectors,
                    quantisation: tables,
                    restart_interval: restart_interval.unwrap_or(0),
                };
                i = entropy::sequential(
                    bytes,
                    i,
                    &data.scan(frame)?,
                    &mut Bounds {
                        quantisation: &data.quantisation,
                    },
                )?;
                scan_data = Some(data);
            }
            0xC4 | 0xDB => {
                table_bytes += body.len() as u64;
                if table_bytes > MAX_TABLE_BYTES {
                    return Err(Refusal::Malformed(
                        "more JPEG table data than encoders write",
                    ));
                }
                if marker == 0xC4 {
                    // After the scan no scan reads a table, so each is
                    // built to check it and dropped.
                    if scans > 0 {
                        huffman_tables(body, &mut |_, _, _| {})?;
                    } else {
                        huffman_tables(body, &mut |class, id, table| {
                            huffman[class][id] = Some(table);
                        })?;
                    }
                } else {
                    // The decoders take the tables at different times; an
                    // encoder writes them all before the first scan.
                    if scans > 0 {
                        return Err(Refusal::Malformed(
                            "a JPEG quantisation table after the first scan",
                        ));
                    }
                    quantisation_tables(body, &mut quantisation)?;
                }
            }
            0xDD => {
                let [high, low] = body else {
                    return Err(Refusal::Malformed("a bad JPEG restart interval"));
                };
                // Encoders write one before the scan. A second one, or one
                // after the scan, would be read by one decoder and not
                // another, or by none.
                if restart_interval.is_some() || scans > 0 {
                    return Err(Refusal::Malformed(
                        "a JPEG restart interval twice or after the scan",
                    ));
                }
                restart_interval = Some(u16::from_be_bytes([*high, *low]));
            }
            // The walk takes the orientation, the profile and the colour
            // transform from segments before the frame header, where
            // encoders write them. libjpeg also reads them up to the scan.
            0xE0..=0xEF if frame.is_some() => {
                return Err(Refusal::Malformed(
                    "a JPEG application segment after the frame header",
                ));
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
                Application::Jfif => jfif = true,
                Application::Adobe(transform) => {
                    if adobe_transform.is_some() {
                        return Err(Refusal::Malformed("more than one Adobe segment"));
                    }
                    adobe_transform = Some(transform);
                }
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
    let (Some(frame), Some(plan)) = (frame, layout) else {
        return Err(Refusal::Malformed("a JPEG without a frame header"));
    };
    let Some(scan) = scan_data else {
        return Err(Refusal::Malformed("a JPEG without a scan"));
    };
    let coding = colour_transform(&frame, jfif, adobe_transform)?;
    let icc_profile = !icc_pieces.is_empty();
    if icc_profile {
        icc::check(&icc_pieces.assemble()?)?;
    }
    Ok(Walk {
        frame,
        plan,
        exif,
        icc_profile,
        text,
        scan,
        coding,
    })
}

/// Refuses sampling factors the decoder does not compute exactly as
/// libjpeg-turbo does. One component passes with any factors: libjpeg
/// decodes it at full size whatever they are, one block per MCU. With three
/// components, the first (luma) must have the largest factors, and each
/// other component's [`Ratio`], luma's factors divided by its own, must be
/// 1 or 2 each way and the same for both. Those ratios use the routines
/// the decoder follows; others use libjpeg's generic upsampler, and two
/// different ratios would mix routines, which the decoder does not do. An
/// MCU holds at most 10 blocks (B.2.3), which libjpeg enforces.
fn check_sampling(sampling: &[(u8, u8)]) -> Result<Option<Ratio>, Refusal> {
    let [(h_max, v_max), rest @ ..] = sampling else {
        return Ok(None);
    };
    if rest.is_empty() {
        return Ok(None);
    }
    let blocks: u32 = sampling
        .iter()
        .map(|&(h, v)| u32::from(h) * u32::from(v))
        .sum();
    if blocks > 10 {
        return Err(Refusal::Malformed("a JPEG MCU of more than 10 blocks"));
    }
    let ratio = |&(h, v): &(u8, u8)| {
        (h_max % h == 0 && v_max % v == 0).then(|| Ratio {
            h: h_max / h,
            v: v_max / v,
        })
    };
    let ratios: Vec<Option<Ratio>> = rest.iter().map(ratio).collect();
    match ratios[..] {
        [Some(first), ..]
            if matches!((first.h, first.v), (1 | 2, 1 | 2))
                && ratios.iter().all(|r| *r == Some(first)) =>
        {
            Ok(Some(first))
        }
        _ => Err(Refusal::Malformed(
            "a JPEG chroma sampling other than 4:4:4, 4:2:2, 4:2:0 and 4:4:0",
        )),
    }
}

/// Finds the colour coding libjpeg reads a JPEG in (`default_decompress_parms`
/// in `jdapimin.c`), and refuses the three-component codings other decoders
/// read otherwise. libjpeg takes YCbCr when a JFIF header is present,
/// otherwise the Adobe transform (0 for RGB, 1 for YCbCr, YCbCr for any
/// other value), otherwise RGB for the component identifiers `R`, `G`, `B`
/// and YCbCr for any others. Decoders differ on the precedence of these
/// signals, so RGB passes with those identifiers, no JFIF header and no
/// transform other than 0, and YCbCr with other identifiers and no
/// transform other than 1.
fn colour_transform(
    frame: &FrameHeader,
    jfif: bool,
    adobe_transform: Option<u8>,
) -> Result<Coding, Refusal> {
    if frame.ids.len() != 3 {
        return Ok(Coding::Grey);
    }
    if frame.ids == b"RGB" {
        if !jfif && matches!(adobe_transform, None | Some(0)) {
            return Ok(Coding::Rgb);
        }
    } else if matches!(adobe_transform, None | Some(1)) {
        return Ok(Coding::YCbCr);
    }
    Err(Refusal::Malformed(
        "a JPEG whose colour transform readers disagree on",
    ))
}

/// The decoder's layout of a frame whose header the walk accepted.
fn plan(frame: &FrameHeader) -> Result<Plan, Refusal> {
    let (h_max, v_max) = frame.max_sampling();
    let single = frame.sampling.len() == 1;
    let ratio = check_sampling(&frame.sampling)?.unwrap_or(Ratio { h: 1, v: 1 });
    let mcus_x = u64::from(frame.width).div_ceil(8 * h_max);
    let mut components = Vec::with_capacity(frame.sampling.len());
    for (index, &(h, v)) in frame.sampling.iter().enumerate() {
        let ratio = if index == 0 {
            Ratio { h: 1, v: 1 }
        } else {
            ratio
        };
        let width = frame.width.div_ceil(u32::from(ratio.h));
        let height = frame.height.div_ceil(u32::from(ratio.v));
        // A scan of one component codes one block per MCU.
        let (rows, stride) = if single {
            (8, u64::from(width).div_ceil(8) * 8)
        } else {
            (8 * u32::from(v), mcus_x * 8 * u64::from(h))
        };
        components.push(Component {
            ratio,
            width,
            height,
            rows,
            stride: u32::try_from(stride).map_err(|_| Refusal::OverLimit(Limit::Width))?,
        });
    }
    Ok(Plan {
        width: frame.width,
        height: frame.height,
        rows: if single { 8 } else { 8 * v_max as u32 },
        components,
    })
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

    // The walk checked the limits at the frame header.
    let frame = &walk.frame;
    let mut decoder = Decoder::new(&walk.plan, walk.coding, &walk.scan.quantisation)?;
    let decoded = entropy::sequential(
        bytes,
        walk.scan.start,
        &walk.scan.scan(frame)?,
        &mut decoder,
    );
    // The walk read the same scan and checked every block against the
    // same bounds, so the decoder refuses nothing after it has allocated.
    // The tests and the fuzz target run with this check on.
    debug_assert_eq!(
        decoded.as_ref().err(),
        None,
        "the decoder refused after the walk"
    );
    decoded?;
    let pixels = decoder.finish();
    sink(
        &Frame {
            width: frame.width,
            height: frame.height,
            layout: match walk.coding {
                Coding::Grey => Layout::Grey,
                Coding::YCbCr | Coding::Rgb => Layout::Rgb,
            },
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

/// The largest magnitudes a file's blocks reach, for the comparison in
/// `src/reference.rs`: of a dequantised coefficient, of a 16-bit lane of
/// the inverse DCT and of an output of its second pass.
#[cfg(test)]
pub(crate) fn peaks(bytes: &[u8]) -> Option<[i64; 3]> {
    struct Peaks([i64; 3]);
    impl baseline::Watch for Peaks {
        fn dequantised(&mut self, value: i64) -> Result<(), Refusal> {
            self.0[0] = self.0[0].max(value.abs());
            Ok(())
        }
        fn lane(&mut self, value: i64) -> Result<(), Refusal> {
            self.0[1] = self.0[1].max(value.abs());
            Ok(())
        }
        fn output(&mut self, value: i64) -> Result<(), Refusal> {
            self.0[2] = self.0[2].max(value.abs());
            Ok(())
        }
    }
    struct Measure<'q>(&'q [Quantisation], Peaks);
    impl Blocks for Measure<'_> {
        fn block(
            &mut self,
            component: usize,
            _x: u32,
            _y: u32,
            coefficients: &entropy::Coefficients,
        ) -> Result<(), Refusal> {
            let table = self.0.get(component).ok_or(Refusal::Truncated)?;
            baseline::islow(coefficients, table, &mut [0; 64], &mut self.1)
        }
    }
    let walk = walk(bytes, &Limits::DEFAULT).ok()?;
    let mut measure = Measure(&walk.scan.quantisation, Peaks([0; 3]));
    entropy::sequential(
        bytes,
        walk.scan.start,
        &walk.scan.scan(&walk.frame).ok()?,
        &mut measure,
    )
    .ok()?;
    Some(measure.1.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The short lists that [`baseline::LISTS`] bounds, each at its most
    /// entries: three components, and four in a scan header, which the
    /// walk refuses only after it has read them.
    #[test]
    fn the_short_lists_fit_their_bound() {
        let frame = 3 * (size_of::<(u8, u8)>() + 2 * size_of::<u8>());
        let plan = 3 * size_of::<Component>();
        let scan_header = 4 * (size_of::<usize>() + size_of::<(usize, usize)>());
        let quantisation = 3 * size_of::<Quantisation>();
        let reader = 3 * (size_of::<ScanComponent<'_>>() + size_of::<(u32, u32)>() + 4);
        let decoder = 5 * size_of::<Vec<u8>>();
        let sum = frame + plan + scan_header + quantisation + reader + decoder;
        assert!(sum as u64 <= baseline::LISTS, "{sum}");
        // The list of ICC pieces grows to 256 entries.
        const { assert!(crate::icc::MAX_PIECES < 256) };
        assert!(size_of::<(u8, u8, &[u8])>() <= 24);
    }

    /// A table of `class_and_id` with these symbols: up to 255 codes of 9
    /// bits, then codes of 10 bits. The first code, nine 0 bits, is the
    /// first symbol's.
    fn table(class_and_id: u8, symbols: &[u8]) -> Vec<u8> {
        let mut counts = [0u8; 16];
        counts[8] = symbols.len().min(255) as u8;
        counts[9] = symbols.len().saturating_sub(255) as u8;
        [&[class_and_id][..], &counts, symbols].concat()
    }

    fn segment(marker: u8, body: &[u8]) -> Vec<u8> {
        let len = (body.len() + 2) as u16;
        [&[0xFF, marker][..], &len.to_be_bytes(), body].concat()
    }

    /// An 8 by 8 grey JPEG whose one block is the first code of DC table 0
    /// and of AC table 0, eighteen 0 bits: DC difference 0, end of block.
    /// `before` and `after` are the DHT segments before and after the scan.
    fn grey(before: &[Vec<u8>], after: &[Vec<u8>]) -> Vec<u8> {
        let mut out = vec![0xFF, 0xD8];
        out.extend(segment(0xDB, &[[0].as_slice(), &[1; 64]].concat()));
        out.extend(segment(0xC0, &[8, 0, 8, 0, 8, 1, 1, 0x11, 0]));
        for body in before {
            out.extend(segment(0xC4, body));
        }
        out.extend(segment(0xDA, &[1, 1, 0x00, 0, 63, 0]));
        out.extend([0x00, 0x00, 0x3F]);
        for body in after {
            out.extend(segment(0xC4, body));
        }
        out.extend([0xFF, 0xD9]);
        out
    }

    fn check(bytes: &[u8]) -> Result<(), Refusal> {
        decode(bytes, &Limits::DEFAULT, &mut |_, _| {}).map(|_| ())
    }

    /// [`MAX_SYMBOLS`] is the most a table can hold, and [`TABLE_BYTES`]
    /// covers the heap of a table of that many.
    ///
    /// [`TABLE_BYTES`]: entropy::TABLE_BYTES
    #[test]
    fn a_table_holds_at_most_max_symbols() {
        let most = MAX_SYMBOLS as usize;
        let mut built = Vec::new();
        huffman_tables(&table(0x10, &vec![0; most]), &mut |_, _, t| built.push(t)).unwrap();
        let [full] = &built[..] else {
            panic!("one table")
        };
        assert_eq!(full.heap_bytes() as u64, entropy::TABLE_BYTES);
        assert_eq!(
            huffman_tables(&table(0x10, &vec![0; most + 1]), &mut |_, _, _| {}).err(),
            Some(Refusal::Malformed("a bad JPEG Huffman table segment"))
        );
    }

    /// libjpeg-turbo refuses a table of more than 256 symbols wherever it
    /// is defined: used by the scan, unused before it, or after it.
    #[test]
    fn tables_of_257_symbols_are_refused_anywhere() {
        let dc = table(0x00, &[0]);
        let ac = |n: usize| table(0x10, &vec![0; n]);
        let unused = table(0x11, &vec![0; 257]);
        let bad = Err(Refusal::Malformed("a bad JPEG Huffman table segment"));
        assert_eq!(check(&grey(&[dc.clone(), ac(256)], &[])), Ok(()));
        assert_eq!(check(&grey(&[dc.clone(), ac(257)], &[])), bad);
        assert_eq!(check(&grey(&[dc.clone(), ac(1), unused.clone()], &[])), bad);
        assert_eq!(check(&grey(&[dc, ac(1)], &[unused])), bad);
    }

    /// libjpeg-turbo refuses a DC table the scan selects that holds a
    /// symbol above 15, even one the scan does not use; in a table the scan
    /// does not select, or one defined after it, it does not look.
    #[test]
    fn a_selected_dc_table_holds_no_symbol_above_15() {
        let ac = table(0x10, &[0]);
        let refused = Err(Refusal::Malformed(
            "a JPEG DC Huffman table with a symbol above 15",
        ));
        for symbol in [16, 200] {
            let wide = |id: u8| table(id, &[0, symbol]);
            assert_eq!(check(&grey(&[wide(0x00), ac.clone()], &[])), refused);
            let plain = table(0x00, &[0, 15]);
            assert_eq!(
                check(&grey(&[plain.clone(), wide(0x01), ac.clone()], &[])),
                Ok(())
            );
            assert_eq!(check(&grey(&[plain, ac.clone()], &[wide(0x00)])), Ok(()));
        }
    }

    /// [`baseline::FIXED_BYTES`] counts nine tables: the eight a file can
    /// define, and one more while a definition replaces one. The walk of a
    /// file with eight definitions, two replacements and tables after the
    /// scan holds no more, and the decode after it neither.
    #[test]
    fn at_most_nine_tables_are_alive() {
        let mut before: Vec<Vec<u8>> = [0x00, 0x01, 0x02, 0x03, 0x10, 0x11, 0x12, 0x13]
            .iter()
            .map(|&id| table(id, &[0]))
            .collect();
        before.push(table(0x00, &[0, 1]));
        before.push(table(0x12, &[0, 1]));
        let after = vec![table(0x00, &[0]), table(0x11, &[0]), table(0x13, &[0])];
        let bytes = grey(&before, &after);
        entropy::live::reset();
        assert_eq!(check(&bytes), Ok(()));
        assert_eq!(entropy::live::get(), (0, 9));
    }
}
