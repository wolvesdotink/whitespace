//! The video codec: `avc1`, `avcC`, the sequence parameter set, `colr` and
//! `pasp`.

use super::boxes::{Cursor, Noted, only_entry, walk};
use crate::error::Refusal;
use crate::units::unescape;
use crate::{ColourDesc, H264Profile};

/// What a player decodes the video track as.
#[derive(Clone)]
pub(crate) struct Format {
    pub width: u32,
    pub height: u32,
    pub profile: H264Profile,
    pub level: u8,
    pub colour: Option<ColourDesc>,
    /// Horizontal and vertical spacing of the pixels.
    pub spacing: Option<[u32; 2]>,
    /// Profile, constraint flags and level as `avcC` states them.
    pub stated: [u8; 3],
    /// How many bytes the length before a unit has, less 1.
    pub length_size: u8,
    pub sequence_sets: Vec<Vec<u8>>,
    pub picture_sets: Vec<Vec<u8>>,
}

/// Reads the video `stsd`. Players decode by the sequence parameter sets, so
/// each of them must state the size, profile and level the boxes state.
pub(crate) fn read_stsd(body: &[u8], noted: &mut Noted) -> Result<Format, Refusal> {
    let (kind, entry) = only_entry(body)?;
    if kind != *b"avc1" {
        return Err(Refusal::UnsupportedCodec);
    }
    let mut c = Cursor(entry);
    c.bytes(24)?; // reserved, data reference index, QuickTime fields
    let size = (c.u16()?.into(), c.u16()?.into());
    c.bytes(50)?; // resolution, frame count, compressor name, depth
    let ([avcc], [colr, pasp]) = walk(c.0, [b"avcC"], [b"colr", b"pasp"], noted)?;
    let mut format = read_avcc(avcc, size)?;
    format.spacing = pasp
        .map(|pasp| read_pasp(pasp, format.width))
        .transpose()?
        .flatten();
    format.colour = colr.map(read_colr).transpose()?;
    Ok(format)
}

/// Reads `avcC`, whose pictures have this width and height.
pub(crate) fn read_avcc(body: &[u8], size: (u32, u32)) -> Result<Format, Refusal> {
    let mut c = Cursor(body);
    if c.u8()? != 1 {
        return Err(Refusal::Malformed("unknown avcC version"));
    }
    let stated = c.array()?;
    let [profile, _, level] = stated;
    let profile = match profile {
        66 => H264Profile::Baseline,
        77 => H264Profile::Main,
        100 => H264Profile::High,
        _ => return Err(Refusal::UnsupportedProfile("not Baseline, Main or High")),
    };
    let length_size = c.u8()? & 3;
    let sets = c.u8()? & 0x1F;
    let (mut sequence_sets, mut picture_sets) = (Vec::new(), Vec::new());
    for _ in 0..sets {
        let len = c.u16()?;
        let set = c.bytes(len.into())?;
        sequence_sets.push(set.to_vec());
        let mut nal = Cursor(set);
        if nal.u8()? & 0x9F != 7 {
            return Err(Refusal::Malformed("not a sequence parameter set"));
        }
        if read_sps(nal.0, stated, profile)?.0 != size {
            return Err(Refusal::Malformed(
                "the parameter set and avc1 state another size",
            ));
        }
    }
    let pictures = c.u8()?;
    if sets == 0 || pictures == 0 {
        return Err(Refusal::Malformed("avcC without parameter sets"));
    }
    for _ in 0..pictures {
        let len = c.u16()?;
        let set = c.bytes(len.into())?;
        if Cursor(set).u8()? & 0x9F != 8 {
            return Err(Refusal::Malformed("not a picture parameter set"));
        }
        picture_sets.push(set.to_vec());
    }
    // High may repeat the chroma format and the bit depths, and then state
    // that no parameter set extension follows.
    if profile == H264Profile::High && !c.0.is_empty() {
        let [chroma, luma_depth, chroma_depth, extensions] = c.array()?;
        if [chroma & 3, luma_depth & 7, chroma_depth & 7, extensions] != [1, 0, 0, 0] {
            return Err(Refusal::UnsupportedProfile("avcC is not 8-bit 4:2:0"));
        }
    }
    c.finish()?;
    Ok(Format {
        width: size.0,
        height: size.1,
        profile,
        level,
        colour: None,
        spacing: None,
        stated,
        length_size,
        sequence_sets,
        picture_sets,
    })
}

/// Reads a sequence parameter set after its first byte, up to the cropping.
/// It must start with the `stated` profile, constraint flags and level.
/// Returns the cropped width and height, and the bits that follow.
fn read_sps(
    rest: &[u8],
    stated: [u8; 3],
    profile: H264Profile,
) -> Result<((u32, u32), Bits), Refusal> {
    let bytes = unescape(rest)?.into_iter();
    let bits = bytes.flat_map(|byte| MASKS.map(|mask| byte & mask != 0));
    let mut r = Bits(bits.collect::<Vec<_>>().into_iter());
    for byte in stated {
        for mask in MASKS {
            if r.bit()? != (byte & mask != 0) {
                return Err(Refusal::UnsupportedProfile(
                    "the parameter set and avcC state another profile or level",
                ));
            }
        }
    }
    r.ue()?; // set id
    if profile == H264Profile::High {
        if (r.ue()?, r.ue()?, r.ue()?) != (1, 0, 0) {
            return Err(Refusal::UnsupportedProfile("not 8-bit 4:2:0"));
        }
        r.bit()?; // transform bypass
        if r.bit()? {
            for size in [16, 16, 16, 16, 16, 16, 64, 64] {
                skip_scaling_list(&mut r, size)?;
            }
        }
    }
    r.ue()?; // frame number length
    match r.ue()? {
        0 => {
            r.ue()?; // picture order count length
        }
        1 => {
            r.bit()?;
            r.ue()?;
            r.ue()?;
            for _ in 0..r.ue()? {
                r.ue()?;
            }
        }
        2 => {}
        _ => return Err(Refusal::Malformed("unknown picture order count type")),
    }
    r.ue()?; // reference frames
    r.bit()?; // gaps allowed
    let blocks = (r.ue()?, r.ue()?);
    if !r.bit()? {
        return Err(Refusal::UnsupportedProfile("interlaced"));
    }
    r.bit()?; // direct 8x8 inference
    let [left, right, top, bottom] = if r.bit()? {
        [r.ue()?, r.ue()?, r.ue()?, r.ue()?]
    } else {
        [0; 4]
    };
    // Macroblocks of 16 pixels; at 4:2:0 cropping counts in twos.
    let side = |blocks: u32, before: u32, after: u32| {
        let cropped = before.checked_add(after)?.checked_mul(2)?;
        let whole = blocks.checked_add(1)?.checked_mul(16)?;
        whole.checked_sub(cropped).filter(|side| *side > 0)
    };
    let size = side(blocks.0, left, right).zip(side(blocks.1, top, bottom));
    let size = size.ok_or(Refusal::Malformed("the parameter set has no picture"))?;
    Ok((size, r))
}

/// The matrix coefficients code that the sequence parameter sets state, if they
/// do. Chrome goes by it, and not by `colr`.
pub(crate) fn stated_matrix(format: &Format) -> Result<Option<u32>, Refusal> {
    for set in &format.sequence_sets {
        let rest = set.get(1..).unwrap_or_default();
        let (_, mut r) = read_sps(rest, format.stated, format.profile)?;
        if !r.bit()? {
            continue;
        }
        // The shape of a pixel, where 255 stands for two numbers that follow.
        if r.bit()? && r.number(8)? == 255 {
            r.number(32)?;
        }
        if r.bit()? {
            r.bit()?; // overscan
        }
        if has_colours(&mut r)? {
            r.number(16)?; // primaries, transfer
            return r.number(8).map(Some);
        }
    }
    Ok(None)
}

/// Whether the colours follow the video format and the range.
fn has_colours(r: &mut Bits) -> Result<bool, Refusal> {
    if !r.bit()? {
        return Ok(false);
    }
    r.number(4)?;
    r.bit()
}

fn skip_scaling_list(r: &mut Bits, size: u32) -> Result<(), Refusal> {
    if !r.bit()? {
        return Ok(());
    }
    // The list ends early where the next scale becomes 0, modulo 256.
    let mut scale = 8u32;
    for _ in 0..size {
        let code = r.ue()?;
        let step = code.div_ceil(2);
        scale = if code % 2 == 1 {
            scale.wrapping_add(step)
        } else {
            scale.wrapping_sub(step)
        } & 0xFF;
        if scale == 0 {
            break;
        }
    }
    Ok(())
}

/// The bits of a byte, the highest first.
const MASKS: [u8; 8] = [0x80, 0x40, 0x20, 0x10, 8, 4, 2, 1];

/// Reads a parameter set bit by bit.
struct Bits(std::vec::IntoIter<bool>);

impl Bits {
    fn bit(&mut self) -> Result<bool, Refusal> {
        self.0.next().ok_or(Refusal::Truncated)
    }

    fn number(&mut self, bits: u32) -> Result<u32, Refusal> {
        (0..bits).try_fold(0, |number, _| Ok(number << 1 | u32::from(self.bit()?)))
    }

    /// An unsigned Exp-Golomb code: as many zeros as bits follow the first
    /// one. A signed code has the same length.
    fn ue(&mut self) -> Result<u32, Refusal> {
        let mut zeros = 0u32;
        while !self.bit()? {
            zeros = zeros.saturating_add(1);
        }
        if zeros > 31 {
            return Err(Refusal::Malformed("a parameter set number over 32 bits"));
        }
        let mut code = 1u32;
        for _ in 0..zeros {
            code = code << 1 | u32::from(self.bit()?);
        }
        Ok(code.saturating_sub(1))
    }
}

/// Reads `pasp`: the spacing of the pixels of a picture of this width, or `None`
/// for a shape without a side, which players ignore.
pub(super) fn read_pasp(body: &[u8], width: u32) -> Result<Option<[u32; 2]>, Refusal> {
    let mut c = Cursor(body);
    let (across, down) = (c.u32()?, c.u32()?);
    c.finish()?;
    match u64::from(width)
        .saturating_mul(across.into())
        .checked_div(down.into())
    {
        Some(shown) if across > 0 => {
            if !(1..=0xFFFF).contains(&shown) {
                return Err(Refusal::Malformed("pixels of an impossible shape"));
            }
            Ok(Some([across, down]))
        }
        _ => Ok(None),
    }
}

/// Reads `colr`: colour codes only, no ICC profile.
pub(super) fn read_colr(body: &[u8]) -> Result<ColourDesc, Refusal> {
    let mut c = Cursor(body);
    let ranged = match &c.array()? {
        b"nclx" => true,
        b"nclc" => false,
        _ => return Err(Refusal::Malformed("colr holds no colour codes")),
    };
    let colour = ColourDesc {
        primaries: c.u16()?,
        transfer: c.u16()?,
        matrix: c.u16()?,
        full_range: ranged.then(|| c.u8()).transpose()?.map(|b| b & 0x80 != 0),
    };
    c.finish()?;
    Ok(colour)
}
