//! AAC audio configuration: mp4a, esds, AudioSpecificConfig.

use super::avc::BitReader;
use super::{ChildRule, Cursor, note, walk_container};
use crate::error::Refusal;

/// Audio parameters from the AudioSpecificConfig.
pub(crate) struct AacInfo {
    pub sample_rate: u32,
    pub channels: u8,
}

// -- audio stsd --------------------------------------------------------------

static MP4A_RULES: &[ChildRule] = &[
    ChildRule {
        types: &[*b"esds"],
        required: false,
        allow_multiple: false,
    },
    ChildRule {
        types: &[*b"wave"],
        required: false,
        allow_multiple: false,
    },
];

static WAVE_RULES: &[ChildRule] = &[ChildRule {
    types: &[*b"esds"],
    required: false,
    allow_multiple: false,
}];

/// Parse audio stsd. Returns (sample_rate, channels) from the
/// AudioSpecificConfig, validated against the mp4a header.
pub(crate) fn parse_audio_stsd(
    body: &[u8],
    non_allowlist: &mut Vec<[u8; 4]>,
) -> Result<AacInfo, Refusal> {
    let (_, data) = super::full_box_header(body)?;
    let mut c = Cursor::new(data);
    let count = c.read_u32()?;
    if count != 1 {
        return Err(Refusal::Malformed("audio stsd must have one entry"));
    }
    let entries = c.rest();
    if entries.len() < 8 {
        return Err(Refusal::Malformed("audio stsd entry too short"));
    }
    let mut ec = Cursor::new(entries);
    let entry_size = ec.read_u32()? as usize;
    let entry_type = ec.read_4cc()?;

    if entry_type != *b"mp4a" {
        return Err(Refusal::UnsupportedAudio("not mp4a"));
    }

    let entry_body = entries
        .get(8..entry_size)
        .ok_or(Refusal::Malformed("mp4a too short"))?;
    if entries.len() != entry_size {
        return Err(Refusal::Malformed("trailing bytes after audio stsd entry"));
    }
    if entry_body.len() < 28 {
        return Err(Refusal::Malformed("mp4a too short"));
    }

    let mut mc = Cursor::new(entry_body);
    mc.advance(8)?; // reserved + data_ref_index
    let version = mc.read_u16()?;
    mc.advance(6)?; // revision_level + vendor
    let mp4a_channels = mc.read_u16()?;
    mc.advance(4)?; // sample_size + compression_id
    let _packet_size = mc.read_u16()?;
    let sample_rate_fp = mc.read_u32()?;
    let mp4a_sample_rate = sample_rate_fp >> 16;

    if version >= 2 {
        return Err(Refusal::UnsupportedAudio("mp4a version 2"));
    }

    let child_offset: usize = if version >= 1 { 44 } else { 28 };
    let children = entry_body
        .get(child_offset..)
        .ok_or(Refusal::Malformed("mp4a too short for children"))?;

    // Find esds: direct child or inside QuickTime wave box.
    let mp4a_entries = walk_container(children, MP4A_RULES, non_allowlist)?;
    let mut esds_body: Option<&[u8]> = None;

    for e in &mp4a_entries {
        match &e.box_type {
            b"esds" => esds_body = Some(e.body),
            b"wave" => {
                let wave_entries = walk_container(e.body, WAVE_RULES, non_allowlist)?;
                for w in &wave_entries {
                    if w.box_type == *b"esds" {
                        esds_body = Some(w.body);
                    }
                }
            }
            _ => {
                note(non_allowlist, e.box_type);
            }
        }
    }

    let esds_data = esds_body.ok_or(Refusal::Malformed("mp4a without esds"))?;
    let aac = verify_esds(esds_data)?;

    // Validate ASC values match mp4a header where mp4a declares them.
    if mp4a_sample_rate != 0 && mp4a_sample_rate != aac.sample_rate {
        return Err(Refusal::Malformed(
            "AudioSpecificConfig sample rate does not match mp4a",
        ));
    }
    let mp4a_ch = u8::try_from(mp4a_channels)
        .map_err(|_| Refusal::Malformed("mp4a channel count too large"))?;
    if mp4a_ch != 0 && mp4a_ch != aac.channels {
        return Err(Refusal::Malformed(
            "AudioSpecificConfig channels do not match mp4a",
        ));
    }

    Ok(aac)
}

// -- esds --------------------------------------------------------------------

fn verify_esds(body: &[u8]) -> Result<AacInfo, Refusal> {
    let (_, data) = super::full_box_header(body)?;
    let (tag, inner, after_es) = read_descriptor(data)?;
    if tag != 3 {
        return Err(Refusal::Malformed("esds does not start with ES_Descriptor"));
    }
    if inner.len() < 3 {
        return Err(Refusal::Malformed("ES_Descriptor too short"));
    }
    let flags = inner
        .get(2)
        .copied()
        .ok_or(Refusal::Malformed("ES_Descriptor too short"))?;
    if flags & 0xE0 != 0 {
        return Err(Refusal::UnsupportedAudio(
            "ES_Descriptor has stream dependence, URL or OCR flag",
        ));
    }

    let rest = inner
        .get(3..)
        .ok_or(Refusal::Malformed("ES_Descriptor too short"))?;

    let (tag2, dec_config, after_dec) = read_descriptor(rest)?;
    if tag2 != 4 {
        return Err(Refusal::Malformed("no DecoderConfigDescriptor"));
    }
    if dec_config.len() < 13 {
        return Err(Refusal::Malformed("DecoderConfigDescriptor too short"));
    }
    let object_type = dec_config
        .first()
        .copied()
        .ok_or(Refusal::Malformed("DecoderConfigDescriptor too short"))?;
    if object_type != 0x40 {
        return Err(Refusal::UnsupportedAudio(
            "object type is not Audio ISO/IEC 14496-3",
        ));
    }

    let dec_rest = dec_config.get(13..).unwrap_or(&[]);
    let (tag3, spec_info, after_spec) = read_descriptor(dec_rest)?;
    if tag3 != 5 {
        return Err(Refusal::Malformed("no DecoderSpecificInfo"));
    }
    if !after_spec.is_empty() {
        return Err(Refusal::Malformed(
            "trailing data after DecoderSpecificInfo in DecoderConfigDescriptor",
        ));
    }

    let aac = verify_audio_specific_config(spec_info)?;

    let (sl_tag, sl_body, after_sl) = read_descriptor(after_dec)?;
    if sl_tag != 6 {
        return Err(Refusal::Malformed(
            "expected SLConfigDescriptor after DecoderConfigDescriptor",
        ));
    }
    // SLConfigDescriptor body must be [0x02] (predefined = 2).
    if sl_body != [0x02] {
        return Err(Refusal::Malformed("SLConfigDescriptor is not predefined"));
    }
    if !after_sl.is_empty() {
        return Err(Refusal::Malformed("trailing data after SLConfigDescriptor"));
    }
    if !after_es.is_empty() {
        return Err(Refusal::Malformed("trailing data after ES_Descriptor"));
    }

    Ok(aac)
}

// -- AudioSpecificConfig (exact shape) ---------------------------------------

/// Sample rate table from ISO 14496-3.
static FREQ_TABLE: &[u32] = &[
    96000, 88200, 64000, 48000, 44100, 32000, 24000, 22050, 16000, 12000, 11025, 8000, 7350,
];

/// Accept exactly: AOT 2 (AAC-LC), freq index from the table (0..=12),
/// channel configuration 1 or 2, three GASpecificConfig bits zero; then
/// either the end, or the ffmpeg SBR extension (0x2B7, ext type 5,
/// sbrPresentFlag 0) followed by zero padding.
fn verify_audio_specific_config(data: &[u8]) -> Result<AacInfo, Refusal> {
    if data.len() < 2 {
        return Err(Refusal::UnsupportedAudio(
            "AudioSpecificConfig shorter than 2 bytes",
        ));
    }
    let mut r = BitReader::new(data);

    let aot = r.read_bits(5)?;
    if aot != 2 {
        return Err(Refusal::UnsupportedAudio("audio object type is not AAC-LC"));
    }

    let freq_idx = r.read_bits(4)?;
    if freq_idx >= 13 {
        return Err(Refusal::UnsupportedAudio(
            "frequency index is reserved or explicit",
        ));
    }
    let sample_rate = FREQ_TABLE
        .get(freq_idx as usize)
        .copied()
        .ok_or(Refusal::UnsupportedAudio("frequency index out of range"))?;

    let chan = r.read_bits(4)?;
    if chan != 1 && chan != 2 {
        return Err(Refusal::UnsupportedAudio(
            "channel configuration is not mono or stereo",
        ));
    }
    let channels = u8::try_from(chan).map_err(|_| Refusal::Malformed("channel overflow"))?;

    // GASpecificConfig: frameLengthFlag(1) + dependsOnCoreCoder(1) + extensionFlag(1)
    let frame_len = r.read_bits(1)?;
    let depends = r.read_bits(1)?;
    let ext_flag = r.read_bits(1)?;
    if frame_len != 0 || depends != 0 || ext_flag != 0 {
        return Err(Refusal::UnsupportedAudio(
            "GASpecificConfig bits are not zero",
        ));
    }

    // After GASpecificConfig: either end or the SBR extension.
    if r.bits_left() == 0 {
        return Ok(AacInfo {
            sample_rate,
            channels,
        });
    }

    // Allow zero padding to byte boundary if remaining bits are all zero.
    if r.bits_left() < 11 {
        return check_zero_padding(&mut r, sample_rate, channels);
    }

    let sync = r.read_bits(11)?;
    if sync != 0x2B7 {
        return Err(Refusal::UnsupportedAudio(
            "unknown extension sync word in AudioSpecificConfig",
        ));
    }
    let ext_aot = r.read_bits(5)?;
    if ext_aot != 5 {
        return Err(Refusal::UnsupportedAudio("extension type is not SBR"));
    }
    let sbr_present = r.read_bits(1)?;
    if sbr_present != 0 {
        return Err(Refusal::UnsupportedAudio(
            "explicit SBR extension with SBR active",
        ));
    }

    // After SBR extension: only zero padding to byte boundary.
    check_zero_padding(&mut r, sample_rate, channels)
}

fn check_zero_padding(
    r: &mut BitReader<'_>,
    sample_rate: u32,
    channels: u8,
) -> Result<AacInfo, Refusal> {
    while r.bits_left() > 0 {
        if r.read_bits(1)? != 0 {
            return Err(Refusal::UnsupportedAudio(
                "non-zero padding bits in AudioSpecificConfig",
            ));
        }
    }
    Ok(AacInfo {
        sample_rate,
        channels,
    })
}

// -- descriptor reader -------------------------------------------------------

fn read_descriptor(data: &[u8]) -> Result<(u8, &[u8], &[u8]), Refusal> {
    let tag = data
        .first()
        .copied()
        .ok_or(Refusal::Malformed("descriptor tag missing"))?;
    let mut size: u32 = 0;
    let mut i: usize = 1;
    for _ in 0..4 {
        let b = data
            .get(i)
            .copied()
            .ok_or(Refusal::Malformed("descriptor length missing"))?;
        i = i
            .checked_add(1)
            .ok_or(Refusal::Malformed("descriptor overflow"))?;
        size = size
            .checked_shl(7)
            .ok_or(Refusal::Malformed("descriptor size overflow"))?
            | u32::from(b & 0x7F);
        if b & 0x80 == 0 {
            break;
        }
    }
    let end = i
        .checked_add(size as usize)
        .ok_or(Refusal::Malformed("descriptor size overflow"))?;
    let inner = data
        .get(i..end)
        .ok_or(Refusal::Malformed("descriptor data too short"))?;
    let after = data.get(end..).unwrap_or(&[]);
    Ok((tag, inner, after))
}
