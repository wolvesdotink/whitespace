//! Track-level parsing: moov, trak, mdia, tkhd, edts.

use super::tables::{
    ChunkRange, compute_chunk_ranges, compute_sync_gap, read_co64, read_ctts, read_stco, read_stsc,
    read_stsz, read_stts, validate_mdat_coverage, validate_stss,
};
use super::{ChildRule, Cursor, ParseResult, full_box_header, note, walk_container};
use crate::error::Refusal;
use crate::{AudioInfo, ColourDesc, H264Profile, Rotation, VideoDesc};

// -- schemas -----------------------------------------------------------------

/// moov: mvhd (required, once), trak (required, multiple).
static MOOV_RULES: &[ChildRule] = &[
    ChildRule {
        types: &[*b"mvhd"],
        required: true,
        allow_multiple: false,
    },
    ChildRule {
        types: &[*b"trak"],
        required: true,
        allow_multiple: true,
    },
];

/// trak: tkhd (required, once), mdia (required, once), edts (optional, once).
static TRAK_RULES: &[ChildRule] = &[
    ChildRule {
        types: &[*b"tkhd"],
        required: true,
        allow_multiple: false,
    },
    ChildRule {
        types: &[*b"mdia"],
        required: true,
        allow_multiple: false,
    },
    ChildRule {
        types: &[*b"edts"],
        required: false,
        allow_multiple: false,
    },
];

/// mdia: mdhd, hdlr, minf (all required, once).
static MDIA_RULES: &[ChildRule] = &[
    ChildRule {
        types: &[*b"mdhd"],
        required: true,
        allow_multiple: false,
    },
    ChildRule {
        types: &[*b"hdlr"],
        required: true,
        allow_multiple: false,
    },
    ChildRule {
        types: &[*b"minf"],
        required: true,
        allow_multiple: false,
    },
];

/// minf: vmhd, smhd (optional, once each), dinf (required, once),
/// stbl (required, once).
static MINF_RULES: &[ChildRule] = &[
    ChildRule {
        types: &[*b"vmhd"],
        required: false,
        allow_multiple: false,
    },
    ChildRule {
        types: &[*b"smhd"],
        required: false,
        allow_multiple: false,
    },
    ChildRule {
        types: &[*b"dinf"],
        required: true,
        allow_multiple: false,
    },
    ChildRule {
        types: &[*b"stbl"],
        required: true,
        allow_multiple: false,
    },
];

/// dinf: dref (required, once).
static DINF_RULES: &[ChildRule] = &[ChildRule {
    types: &[*b"dref"],
    required: true,
    allow_multiple: false,
}];

/// edts: elst (optional, once).
static EDTS_RULES: &[ChildRule] = &[ChildRule {
    types: &[*b"elst"],
    required: false,
    allow_multiple: false,
}];

/// stbl: stsd, stts, stsc, stsz (required, once each),
/// stco/co64 (required, one of them, once), stss (optional, once),
/// ctts (optional, once).
static STBL_RULES: &[ChildRule] = &[
    ChildRule {
        types: &[*b"stsd"],
        required: true,
        allow_multiple: false,
    },
    ChildRule {
        types: &[*b"stts"],
        required: true,
        allow_multiple: false,
    },
    ChildRule {
        types: &[*b"stsc"],
        required: true,
        allow_multiple: false,
    },
    ChildRule {
        types: &[*b"stsz"],
        required: true,
        allow_multiple: false,
    },
    ChildRule {
        types: &[*b"stco", *b"co64"],
        required: true,
        allow_multiple: false,
    },
    ChildRule {
        types: &[*b"stss"],
        required: false,
        allow_multiple: false,
    },
    ChildRule {
        types: &[*b"ctts"],
        required: false,
        allow_multiple: false,
    },
];

// -- track types -------------------------------------------------------------

enum Track {
    Video(VideoTrack),
    Audio(AudioTrack),
    Other([u8; 4]),
}

struct VideoTrack {
    coded_width: u32,
    coded_height: u32,
    rotation: Rotation,
    tkhd_duration: u64,
    mdhd_duration: u64,
    mdhd_timescale: u32,
    stts_sum: u64,
    elst_segment_sum: Option<u64>,
    profile: H264Profile,
    level: u8,
    sample_count: u32,
    sync_sample_count: u32,
    largest_sync_gap_bytes: u64,
    colour: Option<ColourDesc>,
    chunk_ranges: Vec<ChunkRange>,
    total_sample_bytes: u64,
}

struct AudioTrack {
    tkhd_duration: u64,
    mdhd_duration: u64,
    mdhd_timescale: u32,
    stts_sum: u64,
    elst_segment_sum: Option<u64>,
    sample_rate: u32,
    channels: u8,
    chunk_ranges: Vec<ChunkRange>,
    total_sample_bytes: u64,
}

// -- parse moov --------------------------------------------------------------

pub(super) fn parse_moov(
    moov: &[u8],
    file_len: u64,
    mdat_start: u64,
    mdat_end: u64,
    mut non_allowlist: Vec<[u8; 4]>,
) -> Result<ParseResult, Refusal> {
    let entries = walk_container(moov, MOOV_RULES, &mut non_allowlist)?;

    // Check for mvex (fragmented).
    for e in &entries {
        if e.box_type == *b"mvex" {
            return Err(Refusal::Fragmented);
        }
    }

    let mut mvhd_data: Option<(u32, u64)> = None;
    let mut tracks: Vec<Track> = Vec::new();

    for e in &entries {
        match &e.box_type {
            b"mvhd" => mvhd_data = Some(parse_mvhd(e.body)?),
            b"trak" => {
                let (movie_ts, _) = mvhd_data.ok_or(Refusal::Malformed("trak before mvhd"))?;
                tracks.push(parse_trak(
                    e.body,
                    &mut non_allowlist,
                    movie_ts,
                    mdat_start,
                    mdat_end,
                )?);
            }
            _ => {}
        }
    }

    let (movie_timescale, mvhd_duration) = mvhd_data.ok_or(Refusal::Malformed("no mvhd"))?;

    let mut video: Option<VideoTrack> = None;
    let mut audio: Option<AudioTrack> = None;
    let mut extra_video: u32 = 0;
    let mut extra_audio: u32 = 0;
    let mut disallowed_tracks: u32 = 0;

    for t in tracks {
        match t {
            Track::Video(v) => {
                if video.is_some() {
                    extra_video = extra_video.saturating_add(1);
                } else {
                    video = Some(v);
                }
            }
            Track::Audio(a) => {
                if audio.is_some() {
                    extra_audio = extra_audio.saturating_add(1);
                } else {
                    audio = Some(a);
                }
            }
            Track::Other(handler) => {
                disallowed_tracks = disallowed_tracks.saturating_add(1);
                note(&mut non_allowlist, handler);
            }
        }
    }

    let v = video.ok_or(Refusal::NoVideoTrack)?;

    // Merge and validate chunk ranges across tracks.
    let mut all_ranges = v.chunk_ranges;
    let mut total_bytes = v.total_sample_bytes;
    if let Some(ref a) = audio {
        all_ranges.extend_from_slice(&a.chunk_ranges);
        total_bytes = total_bytes
            .checked_add(a.total_sample_bytes)
            .ok_or(Refusal::Malformed("total sample bytes overflow"))?;
    }
    validate_mdat_coverage(&mut all_ranges, total_bytes, mdat_start, mdat_end)?;

    let (display_width, display_height) = displayed_dims(v.coded_width, v.coded_height, v.rotation);

    // Duration: the stts sum of the video track.
    let stts_ticks = v.stts_sum;
    let timescale = v.mdhd_timescale;

    // Bitrate: file_len over the shorter of mdhd and stts duration.
    let shorter = v.mdhd_duration.min(v.stts_sum);
    let average_bitrate_bps = if shorter > 0 && timescale > 0 {
        let bits = u128::from(file_len)
            .checked_mul(8)
            .ok_or(Refusal::Malformed("bitrate overflow"))?;
        let bps = bits
            .checked_mul(u128::from(timescale))
            .ok_or(Refusal::Malformed("bitrate overflow"))?
            .checked_div(u128::from(shorter))
            .unwrap_or(0);
        u64::try_from(bps).unwrap_or(u64::MAX)
    } else {
        0
    };

    // Collect duration entries for the limit check in inspect.
    let mut duration_entries: Vec<(u64, u32)> = vec![
        (mvhd_duration, movie_timescale),
        (v.tkhd_duration, movie_timescale),
        (v.mdhd_duration, v.mdhd_timescale),
        (v.stts_sum, v.mdhd_timescale),
    ];
    if let Some(elst_sum) = v.elst_segment_sum {
        duration_entries.push((elst_sum, movie_timescale));
    }
    if let Some(ref a) = audio {
        duration_entries.push((a.tkhd_duration, movie_timescale));
        duration_entries.push((a.mdhd_duration, a.mdhd_timescale));
        duration_entries.push((a.stts_sum, a.mdhd_timescale));
        if let Some(elst_sum) = a.elst_segment_sum {
            duration_entries.push((elst_sum, movie_timescale));
        }
    }

    let desc = VideoDesc {
        coded_width: v.coded_width,
        coded_height: v.coded_height,
        display_width,
        display_height,
        rotation: v.rotation,
        duration_ticks: stts_ticks,
        timescale,
        profile: v.profile,
        level: v.level,
        audio: audio.map(|a| AudioInfo {
            sample_rate: a.sample_rate,
            channels: a.channels,
        }),
        sample_count: v.sample_count,
        sync_sample_count: v.sync_sample_count,
        average_bitrate_bps,
        largest_sync_gap_bytes: v.largest_sync_gap_bytes,
        colour: v.colour,
        non_allowlist_boxes: non_allowlist,
        movie_timescale,
        extra_video_tracks: extra_video,
        extra_audio_tracks: extra_audio,
        disallowed_tracks,
    };

    Ok(ParseResult {
        desc,
        duration_entries,
    })
}

fn displayed_dims(w: u32, h: u32, rot: Rotation) -> (u32, u32) {
    match rot {
        Rotation::None | Rotation::Cw180 => (w, h),
        Rotation::Cw90 | Rotation::Cw270 => (h, w),
    }
}

// -- mvhd --------------------------------------------------------------------

fn parse_mvhd(body: &[u8]) -> Result<(u32, u64), Refusal> {
    let (version, data) = full_box_header(body)?;
    let mut c = Cursor::new(data);
    let (timescale, duration) = if version == 0 {
        c.advance(8)?;
        (c.read_u32()?, u64::from(c.read_u32()?))
    } else {
        c.advance(16)?;
        (c.read_u32()?, c.read_u64()?)
    };
    if timescale == 0 {
        return Err(Refusal::Malformed("mvhd timescale is zero"));
    }
    Ok((timescale, duration))
}

// -- parse trak --------------------------------------------------------------

fn parse_trak(
    data: &[u8],
    non_allowlist: &mut Vec<[u8; 4]>,
    movie_timescale: u32,
    mdat_start: u64,
    mdat_end: u64,
) -> Result<Track, Refusal> {
    let entries = walk_container(data, TRAK_RULES, non_allowlist)?;

    let mut tkhd_body: Option<&[u8]> = None;
    let mut mdia_body: Option<&[u8]> = None;
    let mut edts_body: Option<&[u8]> = None;

    for e in &entries {
        match &e.box_type {
            b"tkhd" => tkhd_body = Some(e.body),
            b"mdia" => mdia_body = Some(e.body),
            b"edts" => edts_body = Some(e.body),
            _ => {}
        }
    }

    let tkhd = tkhd_body.ok_or(Refusal::Malformed("track without tkhd"))?;
    let mdia = mdia_body.ok_or(Refusal::Malformed("track without mdia"))?;

    let (rotation, tkhd_duration) = parse_tkhd(tkhd)?;

    // Parse mdia in one pass.
    let mdia_info = parse_mdia(mdia, non_allowlist)?;

    if mdia_info.handler != *b"vide" && mdia_info.handler != *b"soun" {
        return Ok(Track::Other(mdia_info.handler));
    }

    let elst_segment_sum = if let Some(edts) = edts_body {
        parse_edts(edts, non_allowlist, movie_timescale)?
    } else {
        None
    };

    let is_video = mdia_info.handler == *b"vide";

    // Check vmhd/smhd presence.
    if is_video && !mdia_info.has_vmhd {
        return Err(Refusal::Malformed("video track without vmhd"));
    }
    if is_video && mdia_info.has_smhd {
        return Err(Refusal::Malformed("video track has smhd"));
    }
    if !is_video && !mdia_info.has_smhd {
        return Err(Refusal::Malformed("audio track without smhd"));
    }
    if !is_video && mdia_info.has_vmhd {
        return Err(Refusal::Malformed("audio track has vmhd"));
    }

    let stbl = mdia_info.stbl;

    if is_video {
        parse_video_track(
            stbl,
            non_allowlist,
            rotation,
            tkhd_duration,
            mdia_info.mdhd_timescale,
            mdia_info.mdhd_duration,
            mdia_info.stts_sum,
            elst_segment_sum,
            mdat_start,
            mdat_end,
        )
    } else {
        parse_audio_track(
            stbl,
            non_allowlist,
            tkhd_duration,
            mdia_info.mdhd_timescale,
            mdia_info.mdhd_duration,
            mdia_info.stts_sum,
            elst_segment_sum,
            mdat_start,
            mdat_end,
        )
    }
}

// -- tkhd / matrix -----------------------------------------------------------

fn parse_tkhd(body: &[u8]) -> Result<(Rotation, u64), Refusal> {
    let (version, data) = full_box_header(body)?;
    let mut c = Cursor::new(data);
    let duration = if version == 0 {
        c.advance(16)?;
        u64::from(c.read_u32()?)
    } else {
        c.advance(24)?;
        c.read_u64()?
    };
    c.advance(16)?; // reserved, layer, alternate_group, volume, reserved
    matrix_to_rotation(&mut c).map(|rot| (rot, duration))
}

fn matrix_to_rotation(c: &mut Cursor<'_>) -> Result<Rotation, Refusal> {
    let a = c.read_i32()?;
    let b = c.read_i32()?;
    let u = c.read_i32()?;
    let cc = c.read_i32()?;
    let d = c.read_i32()?;
    let v = c.read_i32()?;
    let _tx = c.read_i32()?;
    let _ty = c.read_i32()?;
    let w = c.read_u32()?;

    if u != 0 || v != 0 || w != 0x4000_0000 {
        return Err(Refusal::UnsupportedRotation);
    }

    const ONE: i32 = 0x0001_0000;
    const NEG: i32 = -0x0001_0000;

    match (a, b, cc, d) {
        (ONE, 0, 0, ONE) => Ok(Rotation::None),
        (0, ONE, NEG, 0) => Ok(Rotation::Cw90),
        (NEG, 0, 0, NEG) => Ok(Rotation::Cw180),
        (0, NEG, ONE, 0) => Ok(Rotation::Cw270),
        _ => Err(Refusal::UnsupportedRotation),
    }
}

// -- mdia (single pass) ------------------------------------------------------

struct MdiaInfo<'a> {
    handler: [u8; 4],
    mdhd_timescale: u32,
    mdhd_duration: u64,
    stts_sum: u64,
    stbl: &'a [u8],
    has_vmhd: bool,
    has_smhd: bool,
}

fn parse_mdia<'a>(
    data: &'a [u8],
    non_allowlist: &mut Vec<[u8; 4]>,
) -> Result<MdiaInfo<'a>, Refusal> {
    let entries = walk_container(data, MDIA_RULES, non_allowlist)?;

    let mut mdhd_body: Option<&[u8]> = None;
    let mut hdlr_body: Option<&[u8]> = None;
    let mut minf_body: Option<&[u8]> = None;

    for e in &entries {
        match &e.box_type {
            b"mdhd" => mdhd_body = Some(e.body),
            b"hdlr" => hdlr_body = Some(e.body),
            b"minf" => minf_body = Some(e.body),
            _ => {}
        }
    }

    let (mdhd_timescale, mdhd_duration) =
        parse_mdhd(mdhd_body.ok_or(Refusal::Malformed("no mdhd"))?)?;
    let handler = parse_hdlr(hdlr_body.ok_or(Refusal::Malformed("no hdlr"))?)?;
    let minf = minf_body.ok_or(Refusal::Malformed("no minf"))?;

    // Parse minf: get stbl, vmhd/smhd presence, validate dinf/dref.
    let minf_entries = walk_container(minf, MINF_RULES, non_allowlist)?;
    let mut stbl: Option<&'a [u8]> = None;
    let mut has_vmhd = false;
    let mut has_smhd = false;

    for e in &minf_entries {
        match &e.box_type {
            b"stbl" => stbl = Some(e.body),
            b"vmhd" => has_vmhd = true,
            b"smhd" => has_smhd = true,
            b"dinf" => validate_dinf(e.body, non_allowlist)?,
            _ => {}
        }
    }

    let stbl_data = stbl.ok_or(Refusal::Malformed("no stbl"))?;

    // Parse stts from the stbl to get stts_sum.
    let stbl_entries = walk_container(stbl_data, STBL_RULES, non_allowlist)?;
    let mut stts_body: Option<&[u8]> = None;
    for e in &stbl_entries {
        if e.box_type == *b"stts" {
            stts_body = Some(e.body);
        }
    }
    let stts = stts_body.ok_or(Refusal::Malformed("no stts"))?;
    let (_, stts_sum) = read_stts(stts)?;

    if mdhd_duration == 0 {
        return Err(Refusal::Malformed("mdhd duration is zero"));
    }
    if stts_sum == 0 {
        return Err(Refusal::Malformed("stts duration sum is zero"));
    }

    Ok(MdiaInfo {
        handler,
        mdhd_timescale,
        mdhd_duration,
        stts_sum,
        stbl: stbl_data,
        has_vmhd,
        has_smhd,
    })
}

fn parse_mdhd(body: &[u8]) -> Result<(u32, u64), Refusal> {
    let (version, data) = full_box_header(body)?;
    let mut c = Cursor::new(data);
    let (ts, dur) = if version == 0 {
        c.advance(8)?;
        (c.read_u32()?, u64::from(c.read_u32()?))
    } else {
        c.advance(16)?;
        (c.read_u32()?, c.read_u64()?)
    };
    if ts == 0 {
        return Err(Refusal::Malformed("mdhd timescale is zero"));
    }
    Ok((ts, dur))
}

fn parse_hdlr(body: &[u8]) -> Result<[u8; 4], Refusal> {
    let (_, data) = full_box_header(body)?;
    let mut c = Cursor::new(data);
    c.advance(4)?;
    c.read_4cc()
}

fn validate_dinf(data: &[u8], non_allowlist: &mut Vec<[u8; 4]>) -> Result<(), Refusal> {
    let entries = walk_container(data, DINF_RULES, non_allowlist)?;
    for e in &entries {
        if e.box_type == *b"dref" {
            validate_dref(e.body)?;
        }
    }
    Ok(())
}

/// The dref must have exactly one entry, a self-contained `url ` box of
/// 12 bytes (8 header + 4 version/flags with flag bit 0 set).
fn validate_dref(body: &[u8]) -> Result<(), Refusal> {
    let (_, data) = full_box_header(body)?;
    let mut c = Cursor::new(data);
    let count = c.read_u32()?;
    if count != 1 {
        return Err(Refusal::Malformed("dref must have exactly one entry"));
    }
    let entry_data = c.rest();
    if entry_data.len() < 12 {
        return Err(Refusal::Malformed("dref entry too short"));
    }
    let mut ec = Cursor::new(entry_data);
    let entry_size = ec.read_u32()? as usize;
    let _entry_type = ec.read_4cc()?;
    if entry_size != 12 {
        return Err(Refusal::Malformed(
            "dref entry is not a 12-byte self-contained url",
        ));
    }
    // The entry body (4 bytes) is version + flags. Flag bit 0 must be set.
    let _version = ec.read_u8()?;
    let _f1 = ec.read_u8()?;
    let _f2 = ec.read_u8()?;
    let flags_byte = ec.read_u8()?;
    if flags_byte & 1 != 1 {
        return Err(Refusal::Malformed("dref entry is not self-contained"));
    }
    // No more entries.
    ec.finish()?;
    Ok(())
}

// -- edts / elst -------------------------------------------------------------

/// Parse edts and return the sum of segment_duration values, if any.
fn parse_edts(
    data: &[u8],
    non_allowlist: &mut Vec<[u8; 4]>,
    _movie_timescale: u32,
) -> Result<Option<u64>, Refusal> {
    let entries = walk_container(data, EDTS_RULES, non_allowlist)?;
    for e in &entries {
        if e.box_type == *b"elst" {
            return validate_edit_list(e.body).map(Some);
        }
    }
    Ok(None)
}

/// Validate edit list and return the sum of segment_duration values.
fn validate_edit_list(body: &[u8]) -> Result<u64, Refusal> {
    let (version, data) = full_box_header(body)?;
    let mut c = Cursor::new(data);
    let count = c.read_u32()?;

    if count == 0 {
        return Ok(0);
    }
    if count > 2 {
        return Err(Refusal::UnsupportedEditList);
    }

    let entry_size: usize = if version == 0 { 12 } else { 20 };
    let _ = super::check_table(&c, count, entry_size)?;

    let mut seg_sum: u64 = 0;

    if count == 1 {
        let (seg_dur, media_time, rate_int, rate_frac) = read_elst_entry(&mut c, version)?;
        if media_time < 0 || rate_int != 1 || rate_frac != 0 {
            return Err(Refusal::UnsupportedEditList);
        }
        seg_sum = seg_sum
            .checked_add(seg_dur)
            .ok_or(Refusal::Malformed("elst overflow"))?;
        return Ok(seg_sum);
    }

    // count == 2: first must be empty, second must be a media edit.
    let (seg1, mt1, _, _) = read_elst_entry(&mut c, version)?;
    if mt1 != -1 {
        return Err(Refusal::UnsupportedEditList);
    }
    seg_sum = seg_sum
        .checked_add(seg1)
        .ok_or(Refusal::Malformed("elst overflow"))?;

    let (seg2, mt2, rate_int, rate_frac) = read_elst_entry(&mut c, version)?;
    if mt2 < 0 || rate_int != 1 || rate_frac != 0 {
        return Err(Refusal::UnsupportedEditList);
    }
    seg_sum = seg_sum
        .checked_add(seg2)
        .ok_or(Refusal::Malformed("elst overflow"))?;

    Ok(seg_sum)
}

fn read_elst_entry(c: &mut Cursor<'_>, version: u8) -> Result<(u64, i64, u16, u16), Refusal> {
    if version == 0 {
        let seg_dur = u64::from(c.read_u32()?);
        let media_time = i64::from(c.read_i32()?);
        let rate_raw = c.read_u32()?;
        let rate_int =
            u16::try_from(rate_raw >> 16).map_err(|_| Refusal::Malformed("elst rate overflow"))?;
        let rate_frac = u16::try_from(rate_raw & 0xFFFF)
            .map_err(|_| Refusal::Malformed("elst rate overflow"))?;
        Ok((seg_dur, media_time, rate_int, rate_frac))
    } else {
        let seg_dur = c.read_u64()?;
        let media_time = c.read_i64()?;
        let rate_int = c.read_u16()?;
        let rate_frac = c.read_u16()?;
        Ok((seg_dur, media_time, rate_int, rate_frac))
    }
}

// -- video track stbl --------------------------------------------------------

#[expect(clippy::too_many_arguments, reason = "one container's parsed fields")]
fn parse_video_track(
    stbl: &[u8],
    non_allowlist: &mut Vec<[u8; 4]>,
    rotation: Rotation,
    tkhd_duration: u64,
    mdhd_timescale: u32,
    mdhd_duration: u64,
    stts_sum: u64,
    elst_segment_sum: Option<u64>,
    mdat_start: u64,
    mdat_end: u64,
) -> Result<Track, Refusal> {
    let entries = walk_container(stbl, STBL_RULES, non_allowlist)?;

    let mut stsd_body: Option<&[u8]> = None;
    let mut stts_body: Option<&[u8]> = None;
    let mut stsc_body: Option<&[u8]> = None;
    let mut stsz_body: Option<&[u8]> = None;
    let mut stco_body: Option<&[u8]> = None;
    let mut co64_body: Option<&[u8]> = None;
    let mut stss_body: Option<&[u8]> = None;
    let mut ctts_body: Option<&[u8]> = None;

    for e in &entries {
        match &e.box_type {
            b"stsd" => stsd_body = Some(e.body),
            b"stts" => stts_body = Some(e.body),
            b"stsc" => stsc_body = Some(e.body),
            b"stsz" => stsz_body = Some(e.body),
            b"stco" => stco_body = Some(e.body),
            b"co64" => co64_body = Some(e.body),
            b"stss" => stss_body = Some(e.body),
            b"ctts" => ctts_body = Some(e.body),
            _ => {}
        }
    }

    let (coded_width, coded_height, profile, level, colour) = super::avc::parse_video_stsd(
        stsd_body.ok_or(Refusal::Malformed("no stsd"))?,
        non_allowlist,
    )?;

    let (sample_count, sample_sizes) = read_stsz(stsz_body.ok_or(Refusal::Malformed("no stsz"))?)?;

    // Validate stts sample count matches stsz.
    let (stts_samples, _) = read_stts(stts_body.ok_or(Refusal::Malformed("no stts"))?)?;
    if stts_samples != sample_count {
        return Err(Refusal::Malformed("stts sample count does not match stsz"));
    }

    let chunk_offsets = if let Some(co) = stco_body {
        read_stco(co)?
    } else if let Some(co) = co64_body {
        read_co64(co)?
    } else {
        return Err(Refusal::Malformed("no stco or co64"));
    };

    let total_chunks =
        u32::try_from(chunk_offsets.len()).map_err(|_| Refusal::Malformed("too many chunks"))?;
    let stsc_entries = read_stsc(
        stsc_body.ok_or(Refusal::Malformed("no stsc"))?,
        total_chunks,
    )?;

    let (chunk_ranges, total_sample_bytes) = compute_chunk_ranges(
        &chunk_offsets,
        &stsc_entries,
        &sample_sizes,
        sample_count,
        mdat_start,
        mdat_end,
    )?;

    // stss is required for video.
    let stss = stss_body.ok_or(Refusal::Malformed("video track without stss"))?;
    let sync_sample_count = validate_stss(stss, sample_count)?;
    let largest_sync_gap_bytes = compute_sync_gap(stss, &sample_sizes, sample_count)?;

    // Consume ctts if present.
    if let Some(ctts) = ctts_body {
        read_ctts(ctts)?;
    }

    Ok(Track::Video(VideoTrack {
        coded_width,
        coded_height,
        rotation,
        tkhd_duration,
        mdhd_duration,
        mdhd_timescale,
        stts_sum,
        elst_segment_sum,
        profile,
        level,
        sample_count,
        sync_sample_count,
        largest_sync_gap_bytes,
        colour,
        chunk_ranges,
        total_sample_bytes,
    }))
}

// -- audio track stbl --------------------------------------------------------

#[expect(clippy::too_many_arguments, reason = "one container's parsed fields")]
fn parse_audio_track(
    stbl: &[u8],
    non_allowlist: &mut Vec<[u8; 4]>,
    tkhd_duration: u64,
    mdhd_timescale: u32,
    mdhd_duration: u64,
    stts_sum: u64,
    elst_segment_sum: Option<u64>,
    mdat_start: u64,
    mdat_end: u64,
) -> Result<Track, Refusal> {
    let entries = walk_container(stbl, STBL_RULES, non_allowlist)?;

    let mut stsd_body: Option<&[u8]> = None;
    let mut stts_body: Option<&[u8]> = None;
    let mut stsc_body: Option<&[u8]> = None;
    let mut stsz_body: Option<&[u8]> = None;
    let mut stco_body: Option<&[u8]> = None;
    let mut co64_body: Option<&[u8]> = None;
    let mut ctts_body: Option<&[u8]> = None;

    for e in &entries {
        match &e.box_type {
            b"stsd" => stsd_body = Some(e.body),
            b"stts" => stts_body = Some(e.body),
            b"stsc" => stsc_body = Some(e.body),
            b"stsz" => stsz_body = Some(e.body),
            b"stco" => stco_body = Some(e.body),
            b"co64" => co64_body = Some(e.body),
            b"ctts" => ctts_body = Some(e.body),
            _ => {}
        }
    }

    let aac_info = super::aac::parse_audio_stsd(
        stsd_body.ok_or(Refusal::Malformed("no audio stsd"))?,
        non_allowlist,
    )?;

    let (sample_count, sample_sizes) =
        read_stsz(stsz_body.ok_or(Refusal::Malformed("no audio stsz"))?)?;

    let (stts_samples, _) = read_stts(stts_body.ok_or(Refusal::Malformed("no audio stts"))?)?;
    if stts_samples != sample_count {
        return Err(Refusal::Malformed(
            "audio stts sample count does not match stsz",
        ));
    }

    let chunk_offsets = if let Some(co) = stco_body {
        read_stco(co)?
    } else if let Some(co) = co64_body {
        read_co64(co)?
    } else {
        return Err(Refusal::Malformed("no audio stco or co64"));
    };

    let total_chunks = u32::try_from(chunk_offsets.len())
        .map_err(|_| Refusal::Malformed("too many audio chunks"))?;
    let stsc_entries = read_stsc(
        stsc_body.ok_or(Refusal::Malformed("no audio stsc"))?,
        total_chunks,
    )?;

    let (chunk_ranges, total_sample_bytes) = compute_chunk_ranges(
        &chunk_offsets,
        &stsc_entries,
        &sample_sizes,
        sample_count,
        mdat_start,
        mdat_end,
    )?;

    if let Some(ctts) = ctts_body {
        read_ctts(ctts)?;
    }

    Ok(Track::Audio(AudioTrack {
        tkhd_duration,
        mdhd_duration,
        mdhd_timescale,
        stts_sum,
        elst_segment_sum,
        sample_rate: aac_info.sample_rate,
        channels: aac_info.channels,
        chunk_ranges,
        total_sample_bytes,
    }))
}
