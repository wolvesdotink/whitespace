//! H.264 codec configuration: avc1, avcC, SPS parsing, colr and pasp.

use super::{ChildRule, Cursor, walk_container};
use crate::error::Refusal;
use crate::{ColourDesc, H264Profile};

// -- video stsd --------------------------------------------------------------

/// Parse `stsd` for a video track. Returns (width, height, profile, level, colour).
/// Width and height come from the SPS (cropped), validated against `avc1`.
pub(crate) fn parse_video_stsd(
    body: &[u8],
    non_allowlist: &mut Vec<[u8; 4]>,
) -> Result<(u32, u32, H264Profile, u8, Option<ColourDesc>), Refusal> {
    let (_, data) = super::full_box_header(body)?;
    let mut c = Cursor::new(data);
    let count = c.read_u32()?;
    if count != 1 {
        return Err(Refusal::Malformed("stsd must have one entry"));
    }
    let entries = c.rest();
    if entries.len() < 8 {
        return Err(Refusal::Malformed("stsd entry too short"));
    }
    let mut ec = Cursor::new(entries);
    let entry_size = ec.read_u32()? as usize;
    let entry_type = ec.read_4cc()?;

    if entry_type != *b"avc1" {
        return Err(Refusal::UnsupportedCodec);
    }

    let entry_body = entries
        .get(8..entry_size)
        .ok_or(Refusal::Malformed("avc1 entry too short"))?;
    // Check no trailing bytes in stsd after the entry.
    if entries.len() != entry_size {
        return Err(Refusal::Malformed("trailing bytes after stsd entry"));
    }
    parse_avc1(entry_body, non_allowlist)
}

// -- avc1 sample entry -------------------------------------------------------

static AVC1_RULES: &[ChildRule] = &[
    ChildRule {
        types: &[*b"avcC"],
        required: true,
        allow_multiple: false,
    },
    ChildRule {
        types: &[*b"colr"],
        required: false,
        allow_multiple: false,
    },
    ChildRule {
        types: &[*b"pasp"],
        required: false,
        allow_multiple: false,
    },
];

fn parse_avc1(
    body: &[u8],
    non_allowlist: &mut Vec<[u8; 4]>,
) -> Result<(u32, u32, H264Profile, u8, Option<ColourDesc>), Refusal> {
    if body.len() < 78 {
        return Err(Refusal::Malformed("avc1 too short"));
    }
    let mut c = Cursor::new(body);
    c.advance(24)?;
    let avc1_width = u32::from(c.read_u16()?);
    let avc1_height = u32::from(c.read_u16()?);
    c.advance(50)?; // rest of fixed fields

    let children = c.rest();
    let entries = walk_container(children, AVC1_RULES, non_allowlist)?;

    let mut avcc_body: Option<&[u8]> = None;
    let mut colour: Option<ColourDesc> = None;

    for e in &entries {
        match &e.box_type {
            b"avcC" => avcc_body = Some(e.body),
            b"colr" => colour = parse_colr(e.body)?,
            b"pasp" => parse_pasp(e.body)?,
            _ => {}
        }
    }

    let avcc_data = avcc_body.ok_or(Refusal::Malformed("avc1 without avcC"))?;
    let (profile, level, sps_w, sps_h) = parse_avcc(avcc_data)?;

    if sps_w != avc1_width || sps_h != avc1_height {
        return Err(Refusal::Malformed(
            "SPS dimensions do not match avc1 sample entry",
        ));
    }
    if sps_w == 0 || sps_h == 0 {
        return Err(Refusal::Malformed("coded dimensions are zero"));
    }

    Ok((sps_w, sps_h, profile, level, colour))
}

// -- avcC --------------------------------------------------------------------

/// Parse avcC: returns (profile, level, sps_width, sps_height).
fn parse_avcc(data: &[u8]) -> Result<(H264Profile, u8, u32, u32), Refusal> {
    let mut c = Cursor::new(data);
    let _config_version = c.read_u8()?;
    let profile_idc = c.read_u8()?;
    let _compat = c.read_u8()?;
    let avcc_level = c.read_u8()?;
    let _length_size = c.read_u8()?;
    let num_sps = c.read_u8()? & 0x1F;

    if num_sps == 0 {
        return Err(Refusal::Malformed("avcC has no SPS"));
    }

    let profile = match profile_idc {
        66 => H264Profile::Baseline,
        77 => H264Profile::Main,
        100 => H264Profile::High,
        _ => {
            return Err(Refusal::UnsupportedProfile(
                "profile is not Baseline, Main or High",
            ));
        }
    };

    let mut sps_width: u32 = 0;
    let mut sps_height: u32 = 0;

    for _ in 0..num_sps {
        let sps_len = c.read_u16()? as usize;
        let sps_nal = c.read_exact(sps_len)?;
        let info = verify_sps(sps_nal, profile_idc, profile)?;
        // All SPSs must agree on dimensions; take the first one.
        if sps_width == 0 {
            sps_width = info.width;
            sps_height = info.height;
        }
        if info.level != avcc_level {
            return Err(Refusal::UnsupportedProfile("SPS level does not match avcC"));
        }
    }

    // Read PPS entries.
    let num_pps = c.read_u8()?;
    for _ in 0..num_pps {
        let pps_len = c.read_u16()? as usize;
        c.advance(pps_len)?;
    }

    // For High profile, avcC has trailing fields.
    if profile == H264Profile::High && c.remaining() > 0 {
        let _chroma = c.read_u8()? & 0x03;
        let _luma_depth = c.read_u8()? & 0x07;
        let _chroma_depth = c.read_u8()? & 0x07;
        let num_sps_ext = c.read_u8()?;
        for _ in 0..num_sps_ext {
            let ext_len = c.read_u16()? as usize;
            c.advance(ext_len)?;
        }
    }

    c.finish()?;

    Ok((profile, avcc_level, sps_width, sps_height))
}

// -- SPS parsing -------------------------------------------------------------

struct SpsInfo {
    width: u32,
    height: u32,
    level: u8,
}

fn verify_sps(nal: &[u8], avcc_profile: u8, profile: H264Profile) -> Result<SpsInfo, Refusal> {
    if nal.is_empty() {
        return Err(Refusal::Malformed("SPS is empty"));
    }
    let nal_type = nal.first().copied().ok_or(Refusal::Truncated)? & 0x1F;
    if nal_type != 7 {
        return Err(Refusal::Malformed("SPS NAL type is not 7"));
    }
    let rbsp = remove_emulation_prevention(nal.get(1..).ok_or(Refusal::Truncated)?, 128);
    let mut r = BitReader::new(&rbsp);

    let sps_profile = r.read_bits(8)?;
    if sps_profile != u32::from(avcc_profile) {
        return Err(Refusal::UnsupportedProfile(
            "SPS profile does not match avcC",
        ));
    }
    let _constraint = r.read_bits(8)?;
    let level_idc = r.read_bits(8)?;
    let level = u8::try_from(level_idc).map_err(|_| Refusal::Malformed("SPS level overflow"))?;
    let _seq_id = r.read_ue()?;

    if profile == H264Profile::High {
        let chroma = r.read_ue()?;
        if chroma != 1 {
            return Err(Refusal::UnsupportedProfile("chroma is not 4:2:0"));
        }
        // chroma_format_idc == 3 would have separate_colour_plane_flag; refused above
        let luma_depth = r
            .read_ue()?
            .checked_add(8)
            .ok_or(Refusal::Malformed("SPS bit depth overflow"))?;
        if luma_depth != 8 {
            return Err(Refusal::UnsupportedProfile("bit depth is not 8"));
        }
        let chroma_depth = r
            .read_ue()?
            .checked_add(8)
            .ok_or(Refusal::Malformed("SPS bit depth overflow"))?;
        if chroma_depth != 8 {
            return Err(Refusal::UnsupportedProfile("chroma bit depth is not 8"));
        }
        let _qpprime = r.read_bits(1)?;
        let seq_scaling_present = r.read_bits(1)?;
        if seq_scaling_present == 1 {
            // 6 matrices of size 16, then 2 of size 64
            for i in 0u32..8 {
                let size = if i < 6 { 16u32 } else { 64 };
                skip_scaling_list(&mut r, size)?;
            }
        }
    }

    // Fields common to all profiles after the profile-specific part.
    let _log2_max_frame_num = r.read_ue()?;
    let poc_type = r.read_ue()?;
    if poc_type == 0 {
        let _log2_max_poc_lsb = r.read_ue()?;
    } else if poc_type == 1 {
        let _delta_always_zero = r.read_bits(1)?;
        let _offset_non_ref = r.read_se()?;
        let _offset_top_bottom = r.read_se()?;
        let num_ref = r.read_ue()?;
        for _ in 0..num_ref {
            let _off = r.read_se()?;
        }
    }
    let _max_ref_frames = r.read_ue()?;
    let _gaps = r.read_bits(1)?;

    let pic_width_mbs = r
        .read_ue()?
        .checked_add(1)
        .ok_or(Refusal::Malformed("SPS width overflow"))?;
    let pic_height_map_units = r
        .read_ue()?
        .checked_add(1)
        .ok_or(Refusal::Malformed("SPS height overflow"))?;
    let frame_mbs_only = r.read_bits(1)?;

    if frame_mbs_only == 0 {
        return Err(Refusal::UnsupportedProfile(
            "interlaced video is not accepted",
        ));
    }

    // For progressive (frame_mbs_only == 1):
    let raw_width = pic_width_mbs
        .checked_mul(16)
        .ok_or(Refusal::Malformed("SPS width overflow"))?;
    let raw_height = pic_height_map_units
        .checked_mul(16)
        .ok_or(Refusal::Malformed("SPS height overflow"))?;

    // mb_adaptive_frame_field_flag (skipped since frame_mbs_only == 1)
    let _direct_8x8 = r.read_bits(1)?;
    let crop_flag = r.read_bits(1)?;

    let (width, height) = if crop_flag == 1 {
        let crop_left = r.read_ue()?;
        let crop_right = r.read_ue()?;
        let crop_top = r.read_ue()?;
        let crop_bottom = r.read_ue()?;
        // For 4:2:0, CropUnitX = 2, CropUnitY = 2 (progressive)
        let w = raw_width
            .checked_sub(
                crop_left
                    .checked_add(crop_right)
                    .and_then(|v| v.checked_mul(2))
                    .ok_or(Refusal::Malformed("SPS crop overflow"))?,
            )
            .ok_or(Refusal::Malformed("SPS crop exceeds width"))?;
        let h = raw_height
            .checked_sub(
                crop_top
                    .checked_add(crop_bottom)
                    .and_then(|v| v.checked_mul(2))
                    .ok_or(Refusal::Malformed("SPS crop overflow"))?,
            )
            .ok_or(Refusal::Malformed("SPS crop exceeds height"))?;
        (w, h)
    } else {
        (raw_width, raw_height)
    };

    Ok(SpsInfo {
        width,
        height,
        level,
    })
}

fn skip_scaling_list(r: &mut BitReader<'_>, size: u32) -> Result<(), Refusal> {
    let present = r.read_bits(1)?;
    if present == 0 {
        return Ok(());
    }
    let mut last_scale: i32 = 8;
    let mut next_scale: i32 = 8;
    for _ in 0..size {
        if next_scale != 0 {
            let delta = r.read_se()?;
            // next_scale = (last_scale + delta + 256) % 256
            let sum = last_scale
                .checked_add(delta)
                .and_then(|v| v.checked_add(256))
                .ok_or(Refusal::Malformed("scaling list overflow"))?;
            next_scale = sum
                .checked_rem(256)
                .ok_or(Refusal::Malformed("scaling list overflow"))?;
        }
        last_scale = if next_scale == 0 {
            last_scale
        } else {
            next_scale
        };
    }
    Ok(())
}

// -- emulation prevention bytes ----------------------------------------------

fn remove_emulation_prevention(nal: &[u8], max_out: usize) -> Vec<u8> {
    let cap = max_out.min(nal.len());
    let mut out = Vec::with_capacity(cap);
    let mut i: usize = 0;
    while i < nal.len() && out.len() < max_out {
        if i.checked_add(2).is_some_and(|end| end < nal.len())
            && nal.get(i).copied() == Some(0)
            && nal.get(i.checked_add(1).unwrap_or(0)).copied() == Some(0)
            && nal.get(i.checked_add(2).unwrap_or(0)).copied() == Some(3)
        {
            out.push(0);
            out.push(0);
            i = i.saturating_add(3);
        } else {
            if let Some(&b) = nal.get(i) {
                out.push(b);
            }
            i = i.saturating_add(1);
        }
    }
    out
}

// -- bit reader --------------------------------------------------------------

pub(crate) struct BitReader<'a> {
    data: &'a [u8],
    byte_pos: usize,
    bit_pos: u8,
}

impl<'a> BitReader<'a> {
    pub fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            byte_pos: 0,
            bit_pos: 0,
        }
    }

    pub fn bits_left(&self) -> usize {
        self.data
            .len()
            .saturating_sub(self.byte_pos)
            .saturating_mul(8)
            .saturating_sub(self.bit_pos as usize)
    }

    pub fn read_bits(&mut self, n: u8) -> Result<u32, Refusal> {
        let mut value: u32 = 0;
        for _ in 0..n {
            let byte = self
                .data
                .get(self.byte_pos)
                .ok_or(Refusal::Malformed("bitstream ended prematurely"))?;
            let shift = 7u8
                .checked_sub(self.bit_pos)
                .ok_or(Refusal::Malformed("bit overflow"))?;
            let bit = (byte >> shift) & 1;
            value = value
                .checked_shl(1)
                .ok_or(Refusal::Malformed("value overflow"))?
                | u32::from(bit);
            self.bit_pos = self
                .bit_pos
                .checked_add(1)
                .ok_or(Refusal::Malformed("bit overflow"))?;
            if self.bit_pos >= 8 {
                self.bit_pos = 0;
                self.byte_pos = self
                    .byte_pos
                    .checked_add(1)
                    .ok_or(Refusal::Malformed("byte overflow"))?;
            }
        }
        Ok(value)
    }

    pub fn read_ue(&mut self) -> Result<u32, Refusal> {
        let mut lz: u32 = 0;
        loop {
            if self.read_bits(1)? == 1 {
                break;
            }
            lz = lz
                .checked_add(1)
                .ok_or(Refusal::Malformed("exp-golomb too long"))?;
            if lz > 31 {
                return Err(Refusal::Malformed("exp-golomb too long"));
            }
        }
        if lz == 0 {
            return Ok(0);
        }
        let lz_u8 = u8::try_from(lz).map_err(|_| Refusal::Malformed("exp-golomb too long"))?;
        let suffix = self.read_bits(lz_u8)?;
        1u32.checked_shl(lz)
            .and_then(|b| b.checked_sub(1))
            .and_then(|b| b.checked_add(suffix))
            .ok_or(Refusal::Malformed("exp-golomb overflow"))
    }

    pub fn read_se(&mut self) -> Result<i32, Refusal> {
        let ue = self.read_ue()?;
        let abs = ue.checked_add(1).ok_or(Refusal::Malformed("se overflow"))? / 2;
        let abs_i = i32::try_from(abs).map_err(|_| Refusal::Malformed("se overflow"))?;
        if ue % 2 == 0 {
            abs_i.checked_neg().ok_or(Refusal::Malformed("se overflow"))
        } else {
            Ok(abs_i)
        }
    }
}

// -- colr --------------------------------------------------------------------

fn parse_colr(data: &[u8]) -> Result<Option<ColourDesc>, Refusal> {
    let mut c = Cursor::new(data);
    let colour_type = c.read_4cc()?;
    match &colour_type {
        b"nclx" => {
            let primaries = c.read_u16()?;
            let transfer = c.read_u16()?;
            let matrix = c.read_u16()?;
            let full_range = c.read_u8()? & 0x80 != 0;
            c.finish()?;
            Ok(Some(ColourDesc {
                primaries,
                transfer,
                matrix,
                full_range,
            }))
        }
        b"nclc" => {
            let primaries = c.read_u16()?;
            let transfer = c.read_u16()?;
            let matrix = c.read_u16()?;
            c.finish()?;
            Ok(Some(ColourDesc {
                primaries,
                transfer,
                matrix,
                full_range: false,
            }))
        }
        b"rICC" | b"prof" => Err(Refusal::Malformed("colr with ICC profile")),
        _ => Err(Refusal::Malformed("unknown colr type")),
    }
}

// -- pasp --------------------------------------------------------------------

fn parse_pasp(body: &[u8]) -> Result<(), Refusal> {
    let mut c = Cursor::new(body);
    let _h_spacing = c.read_u32()?;
    let _v_spacing = c.read_u32()?;
    c.finish()
}
