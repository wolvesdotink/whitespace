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

use std::num::{NonZeroU8, NonZeroU32};

use crate::baseline::{
    self, Coding, Component, Decoder, Plan, Quantisation, Ratio, Step, UNREACHED,
};
use crate::entropy::{self, Blocks, MAX_SYMBOLS, NATURAL_ORDER, ScanComponent, Table};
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
    /// The ICC profile, empty for none.
    icc_profile: Vec<u8>,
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
        // The walk accepts only a scan of every component of the frame, so
        // the zip below pairs each component with its selectors.
        if self.selectors.len() != frame.sampling.len() {
            return Err(UNREACHED);
        }
        let mut components = Vec::with_capacity(self.selectors.len());
        for (&Sampling { h, v }, &(dc, ac)) in frame.sampling.iter().zip(&self.selectors) {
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
        Ok(entropy::Scan {
            width: frame.width,
            height: frame.height,
            h_max: frame.max.h,
            v_max: frame.max.v,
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
        // The scan has a table for each of its components.
        let table = self.quantisation.get(component).ok_or(UNREACHED)?;
        baseline::check(coefficients, table)
    }
}

/// The frame header.
struct FrameHeader {
    width: u32,
    height: u32,
    precision: u8,
    /// The sampling factors of each component.
    sampling: Vec<Sampling>,
    /// The largest factors across and down.
    max: Sampling,
    /// The identifier of each component, which scans refer to.
    ids: Vec<u8>,
    /// The quantisation table each component names, 0 to 3.
    tables: Vec<u8>,
}

/// The horizontal and vertical sampling factors of a component, 1 to 4,
/// as the walk reads them from the frame header.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Sampling {
    h: NonZeroU8,
    v: NonZeroU8,
}

impl Sampling {
    /// The factors of one byte of a frame header, the horizontal factor in
    /// the high nibble, or `None` for a factor outside 1 to 4.
    fn of(byte: u8) -> Option<Self> {
        let factor = |f: u8| NonZeroU8::new(f).filter(|f| f.get() <= 4);
        Some(Sampling {
            h: factor(byte >> 4)?,
            v: factor(byte & 0x0F)?,
        })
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
        0xE2 if let Some(piece) = body.strip_prefix(ICC_ID) => Ok(Application::IccProfile(piece)),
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
    store: &mut dyn FnMut(usize, usize, Table) -> Result<(), Refusal>,
) -> Result<(), Refusal> {
    let bad = Refusal::Malformed("a bad JPEG Huffman table segment");
    while let [class_and_id, rest @ ..] = body {
        let (class, id) = (
            usize::from(class_and_id >> 4),
            usize::from(class_and_id & 0x0F),
        );
        let (false, Some((counts, rest))) = (class > 1 || id > 3, rest.split_first_chunk::<16>())
        else {
            return Err(bad);
        };
        // 16 counts of at most 255 do not saturate.
        let total = counts
            .iter()
            .map(|&c| usize::from(c))
            .fold(0, usize::saturating_add);
        if total as u64 > MAX_SYMBOLS {
            return Err(bad);
        }
        let (symbols, after) = rest.split_at_checked(total).ok_or(bad.clone())?;
        store(class, id, Table::new(counts, symbols)?)?;
        body = after;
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
        let len = if wide == 1 { 128 } else { 64 };
        let (false, Some((entries, after)), Some(slot)) =
            (wide > 1, rest.split_at_checked(len), tables.get_mut(id))
        else {
            return Err(bad);
        };
        // The entries in zigzag order.
        let mut zigzag = [0u16; 64];
        if wide == 1 {
            for (z, pair) in zigzag.iter_mut().zip(entries.as_chunks::<2>().0) {
                *z = u16::from_be_bytes(*pair);
            }
        } else {
            for (z, &byte) in zigzag.iter_mut().zip(entries) {
                *z = u16::from(byte);
            }
        }
        let mut table = [0u16; 64];
        for (&value, &position) in zigzag.iter().zip(&NATURAL_ORDER) {
            if value == 0 || value > 32767 {
                return Err(Refusal::Malformed(
                    "a JPEG quantisation table entry outside 1 to 32767",
                ));
            }
            *table.get_mut(usize::from(position)).ok_or(UNREACHED)? = value;
        }
        *slot = Some(table);
        body = after;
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
    // The sniffer checked the start-of-image marker. `i` is a position in
    // `bytes`, at most its length, so steps from it do not saturate.
    let mut i = 2;
    loop {
        let Some(rest) = bytes.get(i..).filter(|rest| !rest.is_empty()) else {
            return Err(Refusal::Truncated);
        };
        // Any number of 0xFF fill bytes may precede a marker.
        let fill = rest.iter().take_while(|&&b| b == 0xFF).count();
        if fill == 0 {
            return Err(Refusal::Malformed("expected a JPEG marker"));
        }
        i = i.saturating_add(fill);
        let Some(&marker) = bytes.get(i) else {
            return Err(Refusal::Truncated);
        };
        i = i.saturating_add(1);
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
        let Some(&[high, low]) = bytes.get(i..).and_then(<[u8]>::first_chunk::<2>) else {
            return Err(Refusal::Truncated);
        };
        let seg_len = usize::from(u16::from_be_bytes([high, low]));
        if seg_len < 2 {
            return Err(Refusal::Malformed("a JPEG segment length below 2"));
        }
        let end = i.saturating_add(seg_len);
        let Some(body) = bytes.get(i.saturating_add(2)..end) else {
            return Err(Refusal::Truncated);
        };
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
                let Some((&[precision, h0, h1, w0, w1, components], specs)) =
                    body.split_first_chunk::<6>()
                else {
                    return Err(Refusal::Malformed("a short JPEG frame header"));
                };
                let height = u32::from(u16::from_be_bytes([h0, h1]));
                let width = u32::from(u16::from_be_bytes([w0, w1]));
                let (specs, []) = specs.as_chunks::<3>() else {
                    return Err(Refusal::Malformed(
                        "a JPEG frame header of the wrong length",
                    ));
                };
                if specs.len() != usize::from(components) {
                    return Err(Refusal::Malformed(
                        "a JPEG frame header of the wrong length",
                    ));
                }
                let ids: Vec<u8> = specs.iter().map(|c| c[0]).collect();
                let tables: Vec<u8> = specs.iter().map(|c| c[2]).collect();
                if tables.iter().any(|&t| t > 3) {
                    return Err(Refusal::Malformed(
                        "a JPEG component with a quantisation table other than 0 to 3",
                    ));
                }
                let sampling: Vec<Sampling> = specs
                    .iter()
                    .map(|c| Sampling::of(c[1]))
                    .collect::<Option<_>>()
                    .ok_or(Refusal::Malformed("a JPEG sampling factor outside 1 to 4"))?;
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
                if ids
                    .iter()
                    .enumerate()
                    .any(|(k, id)| ids.iter().take(k).any(|other| other == id))
                {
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
                let max = sampling.iter().fold(
                    Sampling {
                        h: NonZeroU8::MIN,
                        v: NonZeroU8::MIN,
                    },
                    |max, s| Sampling {
                        h: max.h.max(s.h),
                        v: max.v.max(s.v),
                    },
                );
                let header = FrameHeader {
                    width,
                    height,
                    precision,
                    sampling,
                    max,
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
                    .check_frames(1, crate::limits::pixels(width, height))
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
                let bad = Refusal::Malformed("a bad JPEG scan header");
                let Some((&components, rest)) = body.split_first() else {
                    return Err(bad);
                };
                let components = usize::from(components);
                let Some((specs, &[ss, se, approximation])) = rest.split_last_chunk::<3>() else {
                    return Err(bad);
                };
                let (specs, odd) = specs.as_chunks::<2>();
                if !(1..=4).contains(&components) || !odd.is_empty() || specs.len() != components {
                    return Err(bad);
                }
                // At most one scan passes the check below.
                scans = scans.saturating_add(1);
                // The frame index of each component of the scan, which must
                // follow the frame's order, each once (B.2.3).
                let mut indices = Vec::with_capacity(components);
                for &[selector, _] in specs {
                    let index = frame
                        .ids
                        .iter()
                        .position(|&id| id == selector)
                        .ok_or(Refusal::Malformed("a JPEG scan of an unknown component"))?;
                    if indices.last().is_some_and(|&last| index <= last) {
                        return Err(Refusal::Malformed(
                            "a JPEG scan whose components are out of frame order",
                        ));
                    }
                    indices.push(index);
                }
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
                for &[_, tables] in specs {
                    selectors.push((usize::from(tables >> 4), usize::from(tables & 0x0F)));
                }
                // libjpeg takes each component's quantisation table when
                // its first scan starts (`latch_quant_tables` in
                // `jdinput.c`).
                let mut tables = Vec::with_capacity(components);
                for &t in &frame.tables {
                    tables.push(quantisation.get(usize::from(t)).copied().flatten().ok_or(
                        Refusal::Malformed("a JPEG scan without its quantisation table"),
                    )?);
                }
                // The scan keeps the tables its components select, moved
                // out, and the rest are dropped: no later scan is accepted.
                // So at most eight tables are held at any time, and one
                // more while a definition replaces one of them
                // (`baseline::FIXED_BYTES`).
                let mut defined = std::mem::take(&mut huffman);
                let mut selected: [[Option<Table>; 4]; 2] = Default::default();
                for &(dc, ac) in &selectors {
                    for ((selected, defined), id) in
                        selected.iter_mut().zip(&mut defined).zip([dc, ac])
                    {
                        // A selector above 3 names no table and selects
                        // nothing: `ScanData::scan` refuses the scan for
                        // its missing table. A table that an earlier
                        // component selected is already moved.
                        let (Some(to), Some(from)) = (selected.get_mut(id), defined.get_mut(id))
                        else {
                            continue;
                        };
                        if to.is_none() {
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
                // The table bytes are bytes of the file.
                table_bytes = table_bytes.saturating_add(body.len() as u64);
                if table_bytes > MAX_TABLE_BYTES {
                    return Err(Refusal::Malformed(
                        "more JPEG table data than encoders write",
                    ));
                }
                if marker == 0xC4 {
                    // After the scan no scan reads a table, so each is
                    // built to check it and dropped.
                    if scans > 0 {
                        huffman_tables(body, &mut |_, _, _| Ok(()))?;
                    } else {
                        huffman_tables(body, &mut |class, id, table| {
                            let slot = huffman.get_mut(class).and_then(|tables| tables.get_mut(id));
                            *slot.ok_or(UNREACHED)? = Some(table);
                            Ok(())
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
                    metadata = metadata.saturating_add(block.len() as u64);
                    exif = Some(block);
                }
                Application::IccProfile(piece) => {
                    metadata = metadata.saturating_add(piece.len() as u64);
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
                metadata = metadata.saturating_add(body.len() as u64);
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
    let mut icc_profile = Vec::new();
    if !icc_pieces.is_empty() {
        icc_profile = icc_pieces.assemble()?;
        icc::check(&icc_profile)?;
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
fn check_sampling(sampling: &[Sampling]) -> Result<Option<Ratio>, Refusal> {
    let [luma, rest @ ..] = sampling else {
        return Ok(None);
    };
    if rest.is_empty() {
        return Ok(None);
    }
    // At most 3 components of 16 blocks: nothing saturates.
    let blocks = sampling
        .iter()
        .map(|s| u32::from(s.h.get()).saturating_mul(u32::from(s.v.get())))
        .fold(0, u32::saturating_add);
    if blocks > 10 {
        return Err(Refusal::Malformed("a JPEG MCU of more than 10 blocks"));
    }
    let ratio = |s: &Sampling| {
        Some(Ratio {
            h: Step::between(luma.h, s.h)?,
            v: Step::between(luma.v, s.v)?,
        })
    };
    let ratios: Vec<Option<Ratio>> = rest.iter().map(ratio).collect();
    match ratios.as_slice() {
        &[Some(first), ..] if ratios.iter().all(|r| *r == Some(first)) => Ok(Some(first)),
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
    let single = frame.sampling.len() == 1;
    let ratio = check_sampling(&frame.sampling)?.unwrap_or(Ratio::FULL);
    // ceil(ceil(a / 8) / b) is ceil(a / 8b).
    let mcus_x = u64::from(frame.width)
        .div_ceil(8)
        .div_ceil(u64::from(frame.max.h.get()));
    // Sample rows in a row of MCUs: 8 for each unit of a sampling factor,
    // at most 32.
    let rows = |factor: NonZeroU8| NonZeroU32::from(factor).saturating_mul(EIGHT);
    let mut components = Vec::with_capacity(frame.sampling.len());
    for (index, &Sampling { h, v }) in frame.sampling.iter().enumerate() {
        let ratio = if index == 0 { Ratio::FULL } else { ratio };
        let width = ratio.h.samples(frame.width);
        let height = ratio.v.samples(frame.height);
        // A scan of one component codes one block per MCU.
        // The stride of a 16-bit width does not saturate.
        let (rows, stride) = if single {
            (EIGHT, u64::from(width).div_ceil(8).saturating_mul(8))
        } else {
            (
                rows(v),
                mcus_x.saturating_mul(8).saturating_mul(u64::from(h.get())),
            )
        };
        let stride = u32::try_from(stride).map_err(|_| Refusal::OverLimit(Limit::Width))?;
        components.push(Component::new(ratio, width, height, rows, stride));
    }
    Ok(Plan {
        width: frame.width,
        height: frame.height,
        rows: if single { EIGHT } else { rows(frame.max.v) },
        components,
    })
}

/// Eight, the samples of a block across and down.
const EIGHT: NonZeroU32 = NonZeroU32::MIN.saturating_add(7);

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
    // The walk read the same scan and checked every block against the
    // same bounds, so the decoder refuses nothing after it has allocated.
    // If it did, that is a bug in the crate, with its own reason, which
    // the tests check no file of theirs gets.
    entropy::sequential(
        bytes,
        walk.scan.start,
        &walk.scan.scan(frame)?,
        &mut decoder,
    )
    .map_err(|_| UNREACHED)?;
    let pixels = decoder.finish()?;
    let layout = match walk.coding {
        Coding::Grey => Layout::Grey,
        Coding::YCbCr | Coding::Rgb => Layout::Rgb,
    };
    sink(
        &Frame::new(frame.width, frame.height, layout, &pixels)?.with_profile(&walk.icc_profile),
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
            model: match frame.sampling.len() {
                1 => ColourModel::Grey,
                _ => ColourModel::Rgb,
            },
            bit_depth: frame.precision,
            icc_profile: !walk.icc_profile.is_empty(),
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
        fn dequantised(&mut self, value: i64) -> Result<i16, Refusal> {
            self.0[0] = self.0[0].max(value.abs());
            baseline::Refuse.dequantised(value)
        }
        fn lane(&mut self, value: i64) -> Result<i16, Refusal> {
            self.0[1] = self.0[1].max(value.abs());
            baseline::Refuse.lane(value)
        }
        fn output(&mut self, value: i64) -> Result<u8, Refusal> {
            self.0[2] = self.0[2].max(value.abs());
            Ok(0)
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
        huffman_tables(&table(0x10, &vec![0; most]), &mut |_, _, t| {
            built.push(t);
            Ok(())
        })
        .unwrap();
        let [full] = &built[..] else {
            panic!("one table")
        };
        assert_eq!(full.heap_bytes() as u64, entropy::TABLE_BYTES);
        assert_eq!(
            huffman_tables(&table(0x10, &vec![0; most + 1]), &mut |_, _, _| Ok(())).err(),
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
