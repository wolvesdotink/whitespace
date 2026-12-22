//! Box tree reader and video descriptor builder.

use crate::error::{Limit, Refusal};
use crate::{AudioInfo, ColourDesc, H264Profile, Rotation, VideoDesc, VideoInput};

const MAX_NON_ALLOWLIST: usize = 64;
const MAX_TOP_BOXES: usize = 256;

// -- cursor over a byte slice ------------------------------------------------

/// Checked reader over `&[u8]`. Every read returns `Refusal::Truncated` on
/// underflow so the caller never indexes.
struct Cursor<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Cursor<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, pos: 0 }
    }

    fn remaining(&self) -> usize {
        self.data.len().saturating_sub(self.pos)
    }

    fn advance(&mut self, n: usize) -> Result<(), Refusal> {
        self.pos = self
            .pos
            .checked_add(n)
            .filter(|&p| p <= self.data.len())
            .ok_or(Refusal::Truncated)?;
        Ok(())
    }

    fn read_u8(&mut self) -> Result<u8, Refusal> {
        let b = self.data.get(self.pos).copied().ok_or(Refusal::Truncated)?;
        self.pos = self.pos.checked_add(1).ok_or(Refusal::Truncated)?;
        Ok(b)
    }

    fn read_u16(&mut self) -> Result<u16, Refusal> {
        let s = self
            .data
            .get(self.pos..)
            .and_then(|d| d.first_chunk::<2>())
            .ok_or(Refusal::Truncated)?;
        self.pos = self.pos.checked_add(2).ok_or(Refusal::Truncated)?;
        Ok(u16::from_be_bytes(*s))
    }

    fn read_u32(&mut self) -> Result<u32, Refusal> {
        let s = self
            .data
            .get(self.pos..)
            .and_then(|d| d.first_chunk::<4>())
            .ok_or(Refusal::Truncated)?;
        self.pos = self.pos.checked_add(4).ok_or(Refusal::Truncated)?;
        Ok(u32::from_be_bytes(*s))
    }

    fn read_i32(&mut self) -> Result<i32, Refusal> {
        let s = self
            .data
            .get(self.pos..)
            .and_then(|d| d.first_chunk::<4>())
            .ok_or(Refusal::Truncated)?;
        self.pos = self.pos.checked_add(4).ok_or(Refusal::Truncated)?;
        Ok(i32::from_be_bytes(*s))
    }

    fn read_u64(&mut self) -> Result<u64, Refusal> {
        let s = self
            .data
            .get(self.pos..)
            .and_then(|d| d.first_chunk::<8>())
            .ok_or(Refusal::Truncated)?;
        self.pos = self.pos.checked_add(8).ok_or(Refusal::Truncated)?;
        Ok(u64::from_be_bytes(*s))
    }

    fn read_i64(&mut self) -> Result<i64, Refusal> {
        let s = self
            .data
            .get(self.pos..)
            .and_then(|d| d.first_chunk::<8>())
            .ok_or(Refusal::Truncated)?;
        self.pos = self.pos.checked_add(8).ok_or(Refusal::Truncated)?;
        Ok(i64::from_be_bytes(*s))
    }

    fn read_4cc(&mut self) -> Result<[u8; 4], Refusal> {
        let s = self
            .data
            .get(self.pos..)
            .and_then(|d| d.first_chunk::<4>())
            .ok_or(Refusal::Truncated)?;
        self.pos = self.pos.checked_add(4).ok_or(Refusal::Truncated)?;
        Ok(*s)
    }
}

// -- box iteration -----------------------------------------------------------

struct BoxEntry<'a> {
    box_type: [u8; 4],
    body: &'a [u8],
}

struct BoxIter<'a> {
    data: &'a [u8],
    offset: usize,
}

impl<'a> BoxIter<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, offset: 0 }
    }
}

impl<'a> Iterator for BoxIter<'a> {
    type Item = Result<BoxEntry<'a>, Refusal>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.offset >= self.data.len() {
            return None;
        }
        let rest = self.data.get(self.offset..)?;
        if rest.len() < 8 {
            return Some(Err(Refusal::Truncated));
        }
        let mut c = Cursor::new(rest);
        let size_field = match c.read_u32() {
            Ok(v) => v,
            Err(e) => return Some(Err(e)),
        };
        let box_type = match c.read_4cc() {
            Ok(v) => v,
            Err(e) => return Some(Err(e)),
        };

        let (box_size, header_len): (usize, usize) = if size_field == 1 {
            if rest.len() < 16 {
                return Some(Err(Refusal::Truncated));
            }
            let ext = match c.read_u64() {
                Ok(v) => v,
                Err(e) => return Some(Err(e)),
            };
            let s = match usize::try_from(ext) {
                Ok(s) if s >= 16 => s,
                _ => {
                    return Some(Err(Refusal::Malformed(
                        "a 64-bit box size smaller than its header",
                    )));
                }
            };
            (s, 16)
        } else if size_field == 0 {
            (rest.len(), 8)
        } else {
            let s = size_field as usize;
            if s < 8 {
                return Some(Err(Refusal::Malformed(
                    "a box size smaller than its header",
                )));
            }
            (s, 8)
        };

        if box_size > rest.len() {
            return Some(Err(Refusal::Malformed(
                "a box size that exceeds its parent",
            )));
        }
        let body = match rest.get(header_len..box_size) {
            Some(b) => b,
            None => return Some(Err(Refusal::Truncated)),
        };
        self.offset = match self.offset.checked_add(box_size) {
            Some(o) => o,
            None => return Some(Err(Refusal::Truncated)),
        };
        Some(Ok(BoxEntry { box_type, body }))
    }
}

fn iter_boxes(data: &[u8]) -> BoxIter<'_> {
    BoxIter::new(data)
}

fn note(list: &mut Vec<[u8; 4]>, t: [u8; 4]) {
    if list.len() < MAX_NON_ALLOWLIST && !list.contains(&t) {
        list.push(t);
    }
}

/// Note a box type as non-allowlist if it is not in the given list.
fn note_unless(list: &mut Vec<[u8; 4]>, t: [u8; 4], allowlist: &[[u8; 4]]) {
    if !allowlist.contains(&t) {
        note(list, t);
    }
}

/// Read a full box header (version + 3 flags bytes) and return
/// (version, rest of body). Refuses version above 1.
fn full_box_version(body: &[u8]) -> Result<(u8, &[u8]), Refusal> {
    if body.len() < 4 {
        return Err(Refusal::Truncated);
    }
    let version = body.first().copied().ok_or(Refusal::Truncated)?;
    if version > 1 {
        return Err(Refusal::Malformed("box version above 1"));
    }
    Ok((version, body.get(4..).ok_or(Refusal::Truncated)?))
}

// -- top-level scan ----------------------------------------------------------

pub(crate) fn parse_file(input: &(impl VideoInput + ?Sized)) -> Result<VideoDesc, Refusal> {
    let file_len = input.len();
    let mut offset: u64 = 0;
    let mut moov_data: Option<Vec<u8>> = None;
    let mut mdat_offset: Option<u64> = None;
    let mut mdat_end: Option<u64> = None;
    let mut has_ftyp = false;
    let mut non_allowlist: Vec<[u8; 4]> = Vec::new();
    let mut box_count: usize = 0;

    while offset < file_len {
        if box_count >= MAX_TOP_BOXES {
            return Err(Refusal::Malformed("too many top-level boxes"));
        }
        box_count = box_count
            .checked_add(1)
            .ok_or(Refusal::Malformed("overflow"))?;

        // S8: check remaining bytes before reading
        let hdr_end = offset.checked_add(8).ok_or(Refusal::Truncated)?;
        if hdr_end > file_len {
            return Err(Refusal::Truncated);
        }
        let mut hdr = [0u8; 8];
        read_at(input, offset, &mut hdr)?;
        let size_field = u32::from_be_bytes(*hdr.first_chunk::<4>().ok_or(Refusal::Truncated)?);
        let box_type: [u8; 4] = *hdr
            .get(4..8)
            .and_then(|s| <&[u8; 4]>::try_from(s).ok())
            .ok_or(Refusal::Truncated)?;

        let (box_size, header_len): (u64, u64) = if size_field == 1 {
            let ext_end = offset.checked_add(16).ok_or(Refusal::Truncated)?;
            if ext_end > file_len {
                return Err(Refusal::Truncated);
            }
            let mut ext = [0u8; 8];
            read_at(
                input,
                offset.checked_add(8).ok_or(Refusal::Truncated)?,
                &mut ext,
            )?;
            let s = u64::from_be_bytes(ext);
            if s < 16 {
                return Err(Refusal::Malformed(
                    "a 64-bit box size smaller than its header",
                ));
            }
            (s, 16)
        } else if size_field == 0 {
            (file_len.checked_sub(offset).ok_or(Refusal::Truncated)?, 8)
        } else {
            let s = u64::from(size_field);
            if s < 8 {
                return Err(Refusal::Malformed("a box size smaller than its header"));
            }
            (s, 8)
        };

        let end = offset.checked_add(box_size).ok_or(Refusal::Truncated)?;
        if end > file_len {
            return Err(Refusal::Truncated);
        }

        match &box_type {
            b"ftyp" => {
                if has_ftyp {
                    return Err(Refusal::Malformed("more than one ftyp box"));
                }
                has_ftyp = true;
            }
            b"moov" => {
                if moov_data.is_some() {
                    return Err(Refusal::Malformed("more than one moov box"));
                }
                let body_len = box_size
                    .checked_sub(header_len)
                    .ok_or(Refusal::Malformed("box header overflows size"))?;
                if body_len > crate::MAX_MOOV_BYTES as u64 {
                    return Err(Refusal::OverLimit(Limit::MoovSize));
                }
                let len =
                    usize::try_from(body_len).map_err(|_| Refusal::OverLimit(Limit::MoovSize))?;
                let mut buf = Vec::new();
                buf.try_reserve_exact(len)
                    .map_err(|_| Refusal::OverLimit(Limit::MoovSize))?;
                buf.resize(len, 0);
                read_at(
                    input,
                    offset.checked_add(header_len).ok_or(Refusal::Truncated)?,
                    &mut buf,
                )?;
                moov_data = Some(buf);
            }
            b"mdat" => {
                if mdat_offset.is_some() {
                    return Err(Refusal::Malformed("more than one mdat box"));
                }
                mdat_offset = Some(offset.checked_add(header_len).ok_or(Refusal::Truncated)?);
                mdat_end = Some(end);
            }
            b"moof" => return Err(Refusal::Fragmented),
            _ => {
                note(&mut non_allowlist, box_type);
            }
        }
        offset = end;
    }

    if !has_ftyp {
        return Err(Refusal::Malformed("no ftyp box"));
    }
    let moov = moov_data.ok_or(Refusal::Malformed("no moov box"))?;
    let mdat_start = mdat_offset.ok_or(Refusal::Malformed("no mdat box"))?;
    let mdat_stop = mdat_end.ok_or(Refusal::Malformed("no mdat box"))?;

    parse_moov(&moov, file_len, mdat_start, mdat_stop, non_allowlist)
}

fn read_at(input: &(impl VideoInput + ?Sized), offset: u64, buf: &mut [u8]) -> Result<(), Refusal> {
    input
        .read_at(offset, buf)
        .map_err(|e| Refusal::Io(e.to_string()))
}

// -- moov (S4: allowlist at every level) -------------------------------------

static MOOV_ALLOWLIST: &[[u8; 4]] = &[*b"mvhd", *b"trak"];

fn parse_moov(
    moov: &[u8],
    file_len: u64,
    mdat_start: u64,
    mdat_end: u64,
    mut non_allowlist: Vec<[u8; 4]>,
) -> Result<VideoDesc, Refusal> {
    let mut mvhd_data: Option<(u32, u64)> = None;
    let mut tracks: Vec<Track> = Vec::new();

    for entry in iter_boxes(moov) {
        let e = entry?;
        match &e.box_type {
            b"mvhd" => mvhd_data = Some(parse_mvhd(e.body)?),
            b"trak" => tracks.push(parse_trak(
                e.body,
                &mut non_allowlist,
                file_len,
                mdat_start,
                mdat_end,
            )?),
            b"mvex" => return Err(Refusal::Fragmented),
            _ => note_unless(&mut non_allowlist, e.box_type, MOOV_ALLOWLIST),
        }
    }

    let (movie_timescale, _movie_duration) = mvhd_data.ok_or(Refusal::Malformed("no mvhd box"))?;

    let mut video: Option<VideoTrack> = None;
    let mut audio: Option<AudioTrack> = None;
    let mut extra_video = 0u32;
    let mut extra_audio = 0u32;
    let mut disallowed_tracks = 0u32;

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
    let (display_width, display_height) = displayed_dims(v.coded_width, v.coded_height, v.rotation);

    // S3: bitrate = file_len * 8 / video track duration, in u128
    let average_bitrate_bps = if v.duration_ticks > 0 && v.timescale > 0 {
        let bits_128 = u128::from(file_len)
            .checked_mul(8)
            .ok_or(Refusal::Malformed("bitrate overflow"))?;
        let bps_128 = bits_128
            .checked_mul(u128::from(v.timescale))
            .ok_or(Refusal::Malformed("bitrate overflow"))?
            .checked_div(u128::from(v.duration_ticks))
            .unwrap_or(0);
        u64::try_from(bps_128).unwrap_or(u64::MAX)
    } else {
        0
    };

    Ok(VideoDesc {
        coded_width: v.coded_width,
        coded_height: v.coded_height,
        display_width,
        display_height,
        rotation: v.rotation,
        duration_ticks: v.duration_ticks,
        timescale: v.timescale,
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
    let (version, data) = full_box_version(body)?;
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

// -- trak --------------------------------------------------------------------

enum Track {
    Video(VideoTrack),
    Audio(AudioTrack),
    Other([u8; 4]),
}

struct VideoTrack {
    coded_width: u32,
    coded_height: u32,
    rotation: Rotation,
    duration_ticks: u64,
    timescale: u32,
    profile: H264Profile,
    level: u8,
    sample_count: u32,
    sync_sample_count: u32,
    largest_sync_gap_bytes: u64,
    colour: Option<ColourDesc>,
}

struct AudioTrack {
    sample_rate: u32,
    channels: u8,
}

static TRAK_ALLOWLIST: &[[u8; 4]] = &[*b"tkhd", *b"mdia", *b"edts"];

fn parse_trak(
    data: &[u8],
    non_allowlist: &mut Vec<[u8; 4]>,
    file_len: u64,
    mdat_start: u64,
    mdat_end: u64,
) -> Result<Track, Refusal> {
    let mut tkhd_data: Option<&[u8]> = None;
    let mut mdia_data: Option<&[u8]> = None;
    let mut edts_data: Option<&[u8]> = None;

    for entry in iter_boxes(data) {
        let e = entry?;
        match &e.box_type {
            b"tkhd" => tkhd_data = Some(e.body),
            b"mdia" => mdia_data = Some(e.body),
            b"edts" => edts_data = Some(e.body),
            _ => note_unless(non_allowlist, e.box_type, TRAK_ALLOWLIST),
        }
    }

    let tkhd = tkhd_data.ok_or(Refusal::Malformed("track without tkhd"))?;
    let mdia = mdia_data.ok_or(Refusal::Malformed("track without mdia"))?;

    let rotation = parse_tkhd(tkhd)?;
    let handler = parse_mdia_handler(mdia)?;

    if handler != *b"vide" && handler != *b"soun" {
        return Ok(Track::Other(handler));
    }

    if let Some(edts) = edts_data {
        parse_edts(edts, non_allowlist)?;
    }

    let (mdhd_ts, mdhd_dur) = parse_mdhd(mdia, non_allowlist)?;
    let stbl = find_stbl(mdia, non_allowlist)?;

    if handler == *b"vide" {
        let vt = parse_video_stbl(stbl, non_allowlist, file_len, mdat_start, mdat_end)?;
        let stts_count = read_stts_sample_count(stbl)?;
        if stts_count != vt.sample_count {
            return Err(Refusal::Malformed("stts sample count does not match stsz"));
        }
        Ok(Track::Video(VideoTrack {
            coded_width: vt.coded_width,
            coded_height: vt.coded_height,
            rotation,
            duration_ticks: mdhd_dur,
            timescale: mdhd_ts,
            profile: vt.profile,
            level: vt.level,
            sample_count: vt.sample_count,
            sync_sample_count: vt.sync_sample_count,
            largest_sync_gap_bytes: vt.largest_sync_gap_bytes,
            colour: vt.colour,
        }))
    } else {
        let at = parse_audio_stbl(stbl, non_allowlist)?;
        Ok(Track::Audio(AudioTrack {
            sample_rate: at.sample_rate,
            channels: at.channels,
        }))
    }
}

// -- tkhd / matrix (S9: check u, v, w) --------------------------------------

fn parse_tkhd(body: &[u8]) -> Result<Rotation, Refusal> {
    let (version, data) = full_box_version(body)?;
    let matrix_offset: usize = if version == 0 { 36 } else { 48 };
    let mat_data = data
        .get(matrix_offset..)
        .ok_or(Refusal::Malformed("tkhd too short"))?;
    if mat_data.len() < 36 {
        return Err(Refusal::Malformed("tkhd too short for matrix"));
    }
    matrix_to_rotation(mat_data)
}

fn matrix_to_rotation(mat: &[u8]) -> Result<Rotation, Refusal> {
    let mut c = Cursor::new(mat);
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

// -- mdia --------------------------------------------------------------------

static MDIA_ALLOWLIST: &[[u8; 4]] = &[*b"mdhd", *b"hdlr", *b"minf"];
static MINF_ALLOWLIST: &[[u8; 4]] = &[*b"vmhd", *b"smhd", *b"dinf", *b"stbl"];
static DINF_ALLOWLIST: &[[u8; 4]] = &[*b"dref"];

fn parse_mdhd(mdia: &[u8], non_allowlist: &mut Vec<[u8; 4]>) -> Result<(u32, u64), Refusal> {
    for entry in iter_boxes(mdia) {
        let e = entry?;
        if e.box_type == *b"mdhd" {
            let (version, data) = full_box_version(e.body)?;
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
            return Ok((ts, dur));
        }
        note_unless(non_allowlist, e.box_type, MDIA_ALLOWLIST);
    }
    Err(Refusal::Malformed("track without mdhd"))
}

fn parse_mdia_handler(mdia: &[u8]) -> Result<[u8; 4], Refusal> {
    for entry in iter_boxes(mdia) {
        let e = entry?;
        if e.box_type == *b"hdlr" {
            let (_, data) = full_box_version(e.body)?;
            let mut c = Cursor::new(data);
            c.advance(4)?;
            return c.read_4cc();
        }
    }
    Err(Refusal::Malformed("track without hdlr"))
}

fn find_stbl<'a>(mdia: &'a [u8], non_allowlist: &mut Vec<[u8; 4]>) -> Result<&'a [u8], Refusal> {
    for entry in iter_boxes(mdia) {
        let e = entry?;
        if e.box_type == *b"minf" {
            for sub in iter_boxes(e.body) {
                let s = sub?;
                if s.box_type == *b"stbl" {
                    return Ok(s.body);
                } else if s.box_type == *b"dinf" {
                    // Validate dinf/dref: self-contained only
                    validate_dinf(s.body, non_allowlist)?;
                } else {
                    note_unless(non_allowlist, s.box_type, MINF_ALLOWLIST);
                }
            }
        } else {
            note_unless(non_allowlist, e.box_type, MDIA_ALLOWLIST);
        }
    }
    Err(Refusal::Malformed("track without stbl"))
}

fn validate_dinf(data: &[u8], non_allowlist: &mut Vec<[u8; 4]>) -> Result<(), Refusal> {
    for entry in iter_boxes(data) {
        let e = entry?;
        if e.box_type == *b"dref" {
            let (_, dref_data) = full_box_version(e.body)?;
            let mut c = Cursor::new(dref_data);
            let count = c.read_u32()?;
            if count != 1 {
                return Err(Refusal::Malformed("dref must have exactly one entry"));
            }
            // The one entry must be self-contained (flags & 1 == 1)
            let entry_data = dref_data.get(4..).ok_or(Refusal::Truncated)?;
            for de in iter_boxes(entry_data) {
                let d = de?;
                if d.body.len() >= 4 {
                    let flags_byte = d.body.get(3).copied().ok_or(Refusal::Truncated)?;
                    if flags_byte & 1 != 1 {
                        return Err(Refusal::Malformed("dref entry is not self-contained"));
                    }
                }
            }
        } else {
            note_unless(non_allowlist, e.box_type, DINF_ALLOWLIST);
        }
    }
    Ok(())
}

// -- edts / elst (S9: media rate, version check) -----------------------------

static EDTS_ALLOWLIST: &[[u8; 4]] = &[*b"elst"];

fn parse_edts(data: &[u8], non_allowlist: &mut Vec<[u8; 4]>) -> Result<(), Refusal> {
    for entry in iter_boxes(data) {
        let e = entry?;
        if e.box_type == *b"elst" {
            validate_edit_list(e.body)?;
        } else {
            note_unless(non_allowlist, e.box_type, EDTS_ALLOWLIST);
        }
    }
    Ok(())
}

fn validate_edit_list(body: &[u8]) -> Result<(), Refusal> {
    let (version, data) = full_box_version(body)?;
    let mut c = Cursor::new(data);
    let count = c.read_u32()?;

    if count == 0 {
        return Ok(());
    }
    if count > 2 {
        return Err(Refusal::UnsupportedEditList);
    }

    let entry_size: usize = if version == 0 { 12 } else { 20 };
    let entries = data.get(4..).ok_or(Refusal::Truncated)?;
    let needed = entry_size
        .checked_mul(count as usize)
        .ok_or(Refusal::Malformed("elst overflow"))?;
    if entries.len() < needed {
        return Err(Refusal::Malformed("elst too short for its entries"));
    }

    if count == 1 {
        let (_, media_time, rate_int, rate_frac) = read_elst_entry(entries, version)?;
        if media_time < 0 || rate_int != 1 || rate_frac != 0 {
            return Err(Refusal::UnsupportedEditList);
        }
        return Ok(());
    }

    // count == 2: first must be empty (media_time == -1), second media_time >= 0
    let (_, first_mt, _, _) = read_elst_entry(entries, version)?;
    if first_mt != -1 {
        return Err(Refusal::UnsupportedEditList);
    }

    let second = entries
        .get(entry_size..)
        .ok_or(Refusal::Malformed("elst too short"))?;
    let (_, second_mt, rate_int, rate_frac) = read_elst_entry(second, version)?;
    if second_mt < 0 || rate_int != 1 || rate_frac != 0 {
        return Err(Refusal::UnsupportedEditList);
    }
    Ok(())
}

/// Read one edit list entry. Returns (segment_duration, media_time, rate_int, rate_frac).
fn read_elst_entry(data: &[u8], version: u8) -> Result<(u64, i64, u16, u16), Refusal> {
    let mut c = Cursor::new(data);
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

// -- video stbl (S4: allowlist at every level) --------------------------------

static VIDEO_STBL_ALLOWLIST: &[[u8; 4]] = &[
    *b"stsd", *b"stts", *b"ctts", *b"stss", *b"stsc", *b"stsz", *b"stco", *b"co64",
];

struct VideoStblInfo {
    coded_width: u32,
    coded_height: u32,
    profile: H264Profile,
    level: u8,
    colour: Option<ColourDesc>,
    sample_count: u32,
    sync_sample_count: u32,
    largest_sync_gap_bytes: u64,
}

fn parse_video_stbl(
    stbl: &[u8],
    non_allowlist: &mut Vec<[u8; 4]>,
    _file_len: u64,
    mdat_start: u64,
    mdat_end: u64,
) -> Result<VideoStblInfo, Refusal> {
    let mut stsd_body: Option<&[u8]> = None;
    let mut stsz_body: Option<&[u8]> = None;
    let mut stss_body: Option<&[u8]> = None;
    let mut stco_body: Option<&[u8]> = None;
    let mut co64_body: Option<&[u8]> = None;
    let mut stsc_body: Option<&[u8]> = None;

    for entry in iter_boxes(stbl) {
        let e = entry?;
        match &e.box_type {
            b"stsd" => stsd_body = Some(e.body),
            b"stsz" => stsz_body = Some(e.body),
            b"stss" => stss_body = Some(e.body),
            b"stco" => stco_body = Some(e.body),
            b"co64" => co64_body = Some(e.body),
            b"stsc" => stsc_body = Some(e.body),
            _ => note_unless(non_allowlist, e.box_type, VIDEO_STBL_ALLOWLIST),
        }
    }

    let stsd = stsd_body.ok_or(Refusal::Malformed("no stsd in video track"))?;
    let (coded_width, coded_height, profile, level, colour) =
        parse_video_stsd(stsd, non_allowlist)?;

    let stsz = stsz_body.ok_or(Refusal::Malformed("no stsz in video track"))?;
    let (sample_count, sample_sizes) = read_stsz(stsz)?;

    let chunk_offsets = if let Some(co) = stco_body {
        read_stco(co)?
    } else if let Some(co) = co64_body {
        read_co64(co)?
    } else {
        return Err(Refusal::Malformed("no stco or co64 in video track"));
    };

    let stsc = stsc_body.ok_or(Refusal::Malformed("no stsc in video track"))?;

    validate_samples_in_mdat(&sample_sizes, &chunk_offsets, stsc, mdat_start, mdat_end)?;

    let (sync_sample_count, largest_sync_gap_bytes) = if let Some(stss) = stss_body {
        compute_sync_gap(stss, &sample_sizes, sample_count)?
    } else {
        (sample_count, 0)
    };

    Ok(VideoStblInfo {
        coded_width,
        coded_height,
        profile,
        level,
        colour,
        sample_count,
        sync_sample_count,
        largest_sync_gap_bytes,
    })
}

fn parse_video_stsd(
    body: &[u8],
    non_allowlist: &mut Vec<[u8; 4]>,
) -> Result<(u32, u32, H264Profile, u8, Option<ColourDesc>), Refusal> {
    let (_, data) = full_box_version(body)?;
    let mut c = Cursor::new(data);
    let count = c.read_u32()?;
    if count != 1 {
        return Err(Refusal::Malformed("stsd must have exactly one entry"));
    }
    let entries = data.get(4..).ok_or(Refusal::Truncated)?;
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
    parse_avc1(entry_body, non_allowlist)
}

static AVC1_ALLOWLIST: &[[u8; 4]] = &[*b"avcC", *b"colr", *b"pasp"];

fn parse_avc1(
    body: &[u8],
    non_allowlist: &mut Vec<[u8; 4]>,
) -> Result<(u32, u32, H264Profile, u8, Option<ColourDesc>), Refusal> {
    if body.len() < 78 {
        return Err(Refusal::Malformed("avc1 too short"));
    }
    let coded_width = u32::from(u16::from_be_bytes(
        *body
            .get(24..26)
            .and_then(|s| <&[u8; 2]>::try_from(s).ok())
            .ok_or(Refusal::Malformed("avc1 too short"))?,
    ));
    let coded_height = u32::from(u16::from_be_bytes(
        *body
            .get(26..28)
            .and_then(|s| <&[u8; 2]>::try_from(s).ok())
            .ok_or(Refusal::Malformed("avc1 too short"))?,
    ));

    let children = body
        .get(78..)
        .ok_or(Refusal::Malformed("avc1 no children"))?;
    let mut avcc: Option<&[u8]> = None;
    let mut colour: Option<ColourDesc> = None;

    for entry in iter_boxes(children) {
        let e = entry?;
        match &e.box_type {
            b"avcC" => avcc = Some(e.body),
            b"colr" => colour = parse_colr(e.body)?,
            b"pasp" => {}
            _ => note_unless(non_allowlist, e.box_type, AVC1_ALLOWLIST),
        }
    }

    let avcc_data = avcc.ok_or(Refusal::Malformed("avc1 without avcC"))?;
    let (profile, level) = parse_avcc(avcc_data)?;

    Ok((coded_width, coded_height, profile, level, colour))
}

// -- avcC / SPS (S5: validate every SPS, check NAL type, profile match) ------

fn parse_avcc(data: &[u8]) -> Result<(H264Profile, u8), Refusal> {
    if data.len() < 7 {
        return Err(Refusal::Malformed("avcC too short"));
    }
    let mut c = Cursor::new(data);
    let _config_version = c.read_u8()?;
    let profile_idc = c.read_u8()?;
    let _compat = c.read_u8()?;
    let level_idc = c.read_u8()?;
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

    let mut sps_offset: usize = 6;
    for _ in 0..num_sps {
        let sps_len_data = data
            .get(sps_offset..sps_offset.checked_add(2).ok_or(Refusal::Truncated)?)
            .ok_or(Refusal::Malformed("avcC too short for SPS"))?;
        let sps_len = u16::from_be_bytes(
            *<&[u8; 2]>::try_from(sps_len_data)
                .map_err(|_| Refusal::Malformed("avcC SPS length"))?,
        ) as usize;
        let sps_start = sps_offset
            .checked_add(2)
            .ok_or(Refusal::Malformed("avcC overflow"))?;
        let sps_end = sps_start
            .checked_add(sps_len)
            .ok_or(Refusal::Malformed("avcC SPS overflow"))?;
        let sps_nal = data
            .get(sps_start..sps_end)
            .ok_or(Refusal::Malformed("avcC too short for SPS data"))?;
        verify_sps(sps_nal, profile_idc, profile)?;
        sps_offset = sps_end;
    }

    Ok((profile, level_idc))
}

fn verify_sps(nal: &[u8], avcc_profile: u8, profile: H264Profile) -> Result<(), Refusal> {
    if nal.is_empty() {
        return Err(Refusal::Malformed("SPS is empty"));
    }
    let nal_type = nal.first().copied().ok_or(Refusal::Truncated)? & 0x1F;
    if nal_type != 7 {
        return Err(Refusal::Malformed("SPS NAL type is not 7"));
    }
    let rbsp = remove_emulation_prevention(nal.get(1..).ok_or(Refusal::Truncated)?, 32);
    let mut reader = BitReader::new(&rbsp);
    let sps_profile = reader.read_bits(8)?;
    if sps_profile != u32::from(avcc_profile) {
        return Err(Refusal::UnsupportedProfile(
            "SPS profile does not match avcC",
        ));
    }
    let _constraint = reader.read_bits(8)?;
    let _level = reader.read_bits(8)?;
    let _seq_id = reader.read_ue()?;

    if profile == H264Profile::High {
        let chroma = reader.read_ue()?;
        if chroma != 1 {
            return Err(Refusal::UnsupportedProfile("chroma is not 4:2:0"));
        }
        let luma_depth = reader
            .read_ue()?
            .checked_add(8)
            .ok_or(Refusal::Malformed("SPS bit depth overflow"))?;
        if luma_depth != 8 {
            return Err(Refusal::UnsupportedProfile("bit depth is not 8"));
        }
        let chroma_depth = reader
            .read_ue()?
            .checked_add(8)
            .ok_or(Refusal::Malformed("SPS bit depth overflow"))?;
        if chroma_depth != 8 {
            return Err(Refusal::UnsupportedProfile("chroma bit depth is not 8"));
        }
    }
    Ok(())
}

fn remove_emulation_prevention(nal: &[u8], max_out: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(max_out.min(nal.len()));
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

struct BitReader<'a> {
    data: &'a [u8],
    byte_pos: usize,
    bit_pos: u8,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            byte_pos: 0,
            bit_pos: 0,
        }
    }

    fn read_bits(&mut self, n: u8) -> Result<u32, Refusal> {
        let mut value: u32 = 0;
        for _ in 0..n {
            let byte = self
                .data
                .get(self.byte_pos)
                .ok_or(Refusal::Malformed("SPS ended prematurely"))?;
            let shift = 7u8
                .checked_sub(self.bit_pos)
                .ok_or(Refusal::Malformed("SPS bit overflow"))?;
            let bit = (byte >> shift) & 1;
            value = value
                .checked_shl(1)
                .ok_or(Refusal::Malformed("SPS value overflow"))?
                | u32::from(bit);
            self.bit_pos = self
                .bit_pos
                .checked_add(1)
                .ok_or(Refusal::Malformed("SPS bit overflow"))?;
            if self.bit_pos >= 8 {
                self.bit_pos = 0;
                self.byte_pos = self
                    .byte_pos
                    .checked_add(1)
                    .ok_or(Refusal::Malformed("SPS byte overflow"))?;
            }
        }
        Ok(value)
    }

    fn read_ue(&mut self) -> Result<u32, Refusal> {
        let mut lz: u32 = 0;
        loop {
            if self.read_bits(1)? == 1 {
                break;
            }
            lz = lz
                .checked_add(1)
                .ok_or(Refusal::Malformed("SPS exp-golomb too long"))?;
            if lz > 31 {
                return Err(Refusal::Malformed("SPS exp-golomb too long"));
            }
        }
        if lz == 0 {
            return Ok(0);
        }
        let lz_u8 = u8::try_from(lz).map_err(|_| Refusal::Malformed("SPS exp-golomb too long"))?;
        let suffix = self.read_bits(lz_u8)?;
        1u32.checked_shl(lz)
            .and_then(|b| b.checked_sub(1))
            .and_then(|b| b.checked_add(suffix))
            .ok_or(Refusal::Malformed("SPS exp-golomb overflow"))
    }
}

// -- colr --------------------------------------------------------------------

fn parse_colr(data: &[u8]) -> Result<Option<ColourDesc>, Refusal> {
    if data.len() < 4 {
        return Err(Refusal::Malformed("colr too short"));
    }
    let mut c = Cursor::new(data);
    let colour_type = c.read_4cc()?;
    match &colour_type {
        b"nclx" | b"nclc" => {
            let primaries = c.read_u16()?;
            let transfer = c.read_u16()?;
            let matrix = c.read_u16()?;
            let full_range = if colour_type == *b"nclx" && c.remaining() > 0 {
                c.read_u8()? & 0x80 != 0
            } else {
                false
            };
            Ok(Some(ColourDesc {
                primaries,
                transfer,
                matrix,
                full_range,
            }))
        }
        b"rICC" | b"prof" => Err(Refusal::Malformed("colr with ICC profile is not accepted")),
        _ => Err(Refusal::Malformed("colr type is not nclx or nclc")),
    }
}

// -- audio stbl (S4, S5, S16) ------------------------------------------------

static AUDIO_STBL_ALLOWLIST: &[[u8; 4]] = &[
    *b"stsd", *b"stts", *b"stsc", *b"stsz", *b"stco", *b"co64", *b"ctts",
];

struct AudioStblInfo {
    sample_rate: u32,
    channels: u8,
}

fn parse_audio_stbl(
    stbl: &[u8],
    non_allowlist: &mut Vec<[u8; 4]>,
) -> Result<AudioStblInfo, Refusal> {
    for entry in iter_boxes(stbl) {
        let e = entry?;
        if e.box_type == *b"stsd" {
            return parse_audio_stsd(e.body, non_allowlist);
        }
        note_unless(non_allowlist, e.box_type, AUDIO_STBL_ALLOWLIST);
    }
    Err(Refusal::Malformed("no stsd in audio track"))
}

static MP4A_ALLOWLIST: &[[u8; 4]] = &[*b"esds", *b"wave"];
static WAVE_ALLOWLIST: &[[u8; 4]] = &[*b"esds"];

fn parse_audio_stsd(
    body: &[u8],
    non_allowlist: &mut Vec<[u8; 4]>,
) -> Result<AudioStblInfo, Refusal> {
    let (_, data) = full_box_version(body)?;
    let mut c = Cursor::new(data);
    let count = c.read_u32()?;
    if count != 1 {
        return Err(Refusal::Malformed("audio stsd must have exactly one entry"));
    }
    let entries = data.get(4..).ok_or(Refusal::Truncated)?;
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
    if entry_body.len() < 28 {
        return Err(Refusal::Malformed("mp4a too short"));
    }
    let version = u16::from_be_bytes(
        *entry_body
            .get(8..10)
            .and_then(|s| <&[u8; 2]>::try_from(s).ok())
            .ok_or(Refusal::Malformed("mp4a too short"))?,
    );

    if version >= 2 {
        return Err(Refusal::UnsupportedAudio("mp4a version 2 is not accepted"));
    }

    let channels = u16::from_be_bytes(
        *entry_body
            .get(16..18)
            .and_then(|s| <&[u8; 2]>::try_from(s).ok())
            .ok_or(Refusal::Malformed("mp4a too short"))?,
    );
    let sample_rate_fp = u32::from_be_bytes(
        *entry_body
            .get(24..28)
            .and_then(|s| <&[u8; 4]>::try_from(s).ok())
            .ok_or(Refusal::Malformed("mp4a too short"))?,
    );
    let sample_rate = sample_rate_fp >> 16;

    let child_offset: usize = if version >= 1 { 44 } else { 28 };
    let children = entry_body.get(child_offset..).unwrap_or(&[]);

    // Find esds: direct child or inside QuickTime wave box
    let mut esds: Option<&[u8]> = None;
    for entry in iter_boxes(children) {
        let e = entry?;
        if e.box_type == *b"esds" {
            esds = Some(e.body);
        } else if e.box_type == *b"wave" {
            for sub in iter_boxes(e.body) {
                let s = sub?;
                if s.box_type == *b"esds" {
                    esds = Some(s.body);
                } else {
                    note_unless(non_allowlist, s.box_type, WAVE_ALLOWLIST);
                }
            }
        } else {
            note_unless(non_allowlist, e.box_type, MP4A_ALLOWLIST);
        }
    }

    let esds_data = esds.ok_or(Refusal::Malformed("mp4a without esds"))?;
    verify_esds(esds_data)?;
    let ch = u8::try_from(channels).map_err(|_| Refusal::Malformed("channel count too large"))?;
    Ok(AudioStblInfo {
        sample_rate,
        channels: ch,
    })
}

// -- esds (S5: flags, two descriptors only, SBR/PS check) --------------------

fn verify_esds(body: &[u8]) -> Result<(), Refusal> {
    let (_, data) = full_box_version(body)?;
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

    let (tag, dec_config, after_dec) = read_descriptor(rest)?;
    if tag != 4 {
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
    let (tag, spec_info, _) = read_descriptor(dec_rest)?;
    if tag != 5 {
        return Err(Refusal::Malformed("no DecoderSpecificInfo"));
    }
    if spec_info.is_empty() {
        return Err(Refusal::Malformed("AudioSpecificConfig is empty"));
    }
    verify_audio_specific_config(spec_info)?;

    let (sl_tag, _, after_sl) = read_descriptor(after_dec)?;
    if sl_tag != 6 {
        return Err(Refusal::Malformed(
            "expected SLConfigDescriptor after DecoderConfigDescriptor",
        ));
    }
    if !after_sl.is_empty() {
        return Err(Refusal::Malformed("trailing data after SLConfigDescriptor"));
    }
    if !after_es.is_empty() {
        return Err(Refusal::Malformed("trailing data after ES_Descriptor"));
    }
    Ok(())
}

fn verify_audio_specific_config(data: &[u8]) -> Result<(), Refusal> {
    let first = data
        .first()
        .copied()
        .ok_or(Refusal::Malformed("AudioSpecificConfig too short"))?;
    let aot = (first >> 3) & 0x1F;
    if aot != 2 {
        return Err(Refusal::UnsupportedAudio("audio object type is not AAC-LC"));
    }
    // Check for explicit SBR/PS extension (0x2B7 sync word after GASpecificConfig)
    if data.len() >= 3 {
        let mut r = BitReader::new(data);
        let _aot = r.read_bits(5)?;
        let freq_idx = r.read_bits(4)?;
        if freq_idx == 0xF {
            let _ = r.read_bits(24); // explicit frequency, may fail on short data
            return Ok(());
        }
        let _chan = r.read_bits(4)?;
        let _frame = r.read_bits(1)?;
        let depends = r.read_bits(1)?;
        if depends == 1 {
            let _ = r.read_bits(14);
            return Ok(());
        }
        let _ext = r.read_bits(1)?;
        let sync = r.read_bits(11).unwrap_or(0);
        let ext_aot = if sync == 0x2B7 {
            r.read_bits(5).unwrap_or(0)
        } else {
            0
        };
        if sync == 0x2B7 && ext_aot == 5 {
            // SBR: refuse only when sbrPresentFlag == 1 (SBR active).
            // sbrPresentFlag == 0 is standard in AAC-LC output from
            // ffmpeg and phone encoders; it signals capability, not use.
            if r.read_bits(1).ok() == Some(1) {
                return Err(Refusal::UnsupportedAudio(
                    "explicit SBR extension with SBR active",
                ));
            }
            if r.read_bits(11).ok() == Some(0x2B7) && r.read_bits(5).is_ok_and(|ps| ps == 22) {
                return Err(Refusal::UnsupportedAudio(
                    "explicit PS extension in AudioSpecificConfig",
                ));
            }
        } else if sync == 0x2B7 && ext_aot == 22 {
            return Err(Refusal::UnsupportedAudio(
                "explicit PS extension in AudioSpecificConfig",
            ));
        }
    }
    Ok(())
}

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

// -- sample tables (S1: uniform variant, S2: sync gap, S3: validation) -------

/// Uniform or per-sample sizes.
enum SampleSizes {
    /// All samples have the same size.
    Uniform { size: u32, count: u32 },
    /// Each sample has its own size.
    PerSample(Vec<u32>),
}

impl SampleSizes {
    fn count(&self) -> u32 {
        match self {
            Self::Uniform { count, .. } => *count,
            // The Vec was allocated from a u32 count, so it fits.
            Self::PerSample(v) => u32::try_from(v.len()).unwrap_or(u32::MAX),
        }
    }

    fn get(&self, index: u32) -> Option<u32> {
        match self {
            Self::Uniform { size, count } => {
                if index < *count {
                    Some(*size)
                } else {
                    None
                }
            }
            Self::PerSample(v) => v.get(index as usize).copied(),
        }
    }
}

fn read_stsz(body: &[u8]) -> Result<(u32, SampleSizes), Refusal> {
    let (_, data) = full_box_version(body)?;
    let mut c = Cursor::new(data);
    let uniform = c.read_u32()?;
    let count = c.read_u32()?;

    if uniform > 0 {
        return Ok((
            count,
            SampleSizes::Uniform {
                size: uniform,
                count,
            },
        ));
    }

    let entries_data = data.get(8..).ok_or(Refusal::Truncated)?;
    let needed = (count as usize)
        .checked_mul(4)
        .ok_or(Refusal::Malformed("stsz overflow"))?;
    if entries_data.len() < needed {
        return Err(Refusal::Malformed("stsz shorter than its count"));
    }
    let mut sizes = Vec::new();
    sizes
        .try_reserve_exact(count as usize)
        .map_err(|_| Refusal::OverLimit(Limit::MoovSize))?;
    let mut ec = Cursor::new(entries_data);
    for _ in 0..count {
        sizes.push(ec.read_u32()?);
    }
    Ok((count, SampleSizes::PerSample(sizes)))
}

fn read_stco(body: &[u8]) -> Result<Vec<u64>, Refusal> {
    let (_, data) = full_box_version(body)?;
    let mut c = Cursor::new(data);
    let count = c.read_u32()?;
    let mut offsets = Vec::new();
    offsets
        .try_reserve_exact(count as usize)
        .map_err(|_| Refusal::OverLimit(Limit::MoovSize))?;
    for _ in 0..count {
        offsets.push(u64::from(c.read_u32()?));
    }
    Ok(offsets)
}

fn read_co64(body: &[u8]) -> Result<Vec<u64>, Refusal> {
    let (_, data) = full_box_version(body)?;
    let mut c = Cursor::new(data);
    let count = c.read_u32()?;
    let mut offsets = Vec::new();
    offsets
        .try_reserve_exact(count as usize)
        .map_err(|_| Refusal::OverLimit(Limit::MoovSize))?;
    for _ in 0..count {
        offsets.push(c.read_u64()?);
    }
    Ok(offsets)
}

fn read_stts_sample_count(stbl: &[u8]) -> Result<u32, Refusal> {
    for entry in iter_boxes(stbl) {
        let e = entry?;
        if e.box_type == *b"stts" {
            let (_, data) = full_box_version(e.body)?;
            let mut c = Cursor::new(data);
            let entry_count = c.read_u32()?;
            let mut total: u32 = 0;
            for _ in 0..entry_count {
                let sample_count = c.read_u32()?;
                let _delta = c.read_u32()?;
                total = total
                    .checked_add(sample_count)
                    .ok_or(Refusal::Malformed("stts sample count overflow"))?;
            }
            return Ok(total);
        }
    }
    Err(Refusal::Malformed("no stts in track"))
}

fn compute_sync_gap(
    stss_body: &[u8],
    sample_sizes: &SampleSizes,
    sample_count: u32,
) -> Result<(u32, u64), Refusal> {
    let (_, data) = full_box_version(stss_body)?;
    let mut c = Cursor::new(data);
    let count = c.read_u32()?;

    if count == 0 {
        return Err(Refusal::Malformed("stss has no entries"));
    }

    let mut prev: u32 = 0;
    let mut max_gap: u64 = 0;
    let mut running_bytes: u64 = 0;
    let mut running_sample: u32 = 1;

    for _ in 0..count {
        let sample_num = c.read_u32()?;
        if sample_num == 0 || sample_num > sample_count {
            return Err(Refusal::Malformed("stss entry out of range"));
        }
        if sample_num <= prev {
            return Err(Refusal::Malformed("stss entries not strictly increasing"));
        }
        if prev == 0 && sample_num != 1 {
            return Err(Refusal::Malformed("stss does not start at sample 1"));
        }

        while running_sample < sample_num {
            let sz = sample_sizes
                .get(
                    running_sample
                        .checked_sub(1)
                        .ok_or(Refusal::Malformed("stss underflow"))?,
                )
                .ok_or(Refusal::Malformed("stss references sample beyond stsz"))?;
            running_bytes = running_bytes
                .checked_add(u64::from(sz))
                .ok_or(Refusal::Malformed("sync gap overflow"))?;
            running_sample = running_sample
                .checked_add(1)
                .ok_or(Refusal::Malformed("stss overflow"))?;
        }

        if prev > 0 && running_bytes > max_gap {
            max_gap = running_bytes;
        }

        let sz = sample_sizes
            .get(
                sample_num
                    .checked_sub(1)
                    .ok_or(Refusal::Malformed("stss underflow"))?,
            )
            .ok_or(Refusal::Malformed("stss references sample beyond stsz"))?;
        running_bytes = u64::from(sz);
        running_sample = sample_num
            .checked_add(1)
            .ok_or(Refusal::Malformed("stss overflow"))?;
        prev = sample_num;
    }

    // Gap from last sync sample to end
    while running_sample <= sample_count {
        let sz = sample_sizes
            .get(
                running_sample
                    .checked_sub(1)
                    .ok_or(Refusal::Malformed("stss underflow"))?,
            )
            .ok_or(Refusal::Malformed("stss references sample beyond stsz"))?;
        running_bytes = running_bytes
            .checked_add(u64::from(sz))
            .ok_or(Refusal::Malformed("sync gap overflow"))?;
        running_sample = running_sample
            .checked_add(1)
            .ok_or(Refusal::Malformed("stss overflow"))?;
    }
    if running_bytes > max_gap {
        max_gap = running_bytes;
    }

    Ok((count, max_gap))
}

fn validate_samples_in_mdat(
    sample_sizes: &SampleSizes,
    chunk_offsets: &[u64],
    stsc_body: &[u8],
    mdat_start: u64,
    mdat_end: u64,
) -> Result<(), Refusal> {
    let (_, data) = full_box_version(stsc_body)?;
    let mut c = Cursor::new(data);
    let entry_count = c.read_u32()?;

    let mut stsc_entries: Vec<(u32, u32)> = Vec::new();
    stsc_entries
        .try_reserve_exact(entry_count as usize)
        .map_err(|_| Refusal::OverLimit(Limit::MoovSize))?;
    for _ in 0..entry_count {
        let first_chunk = c.read_u32()?;
        let samples_per_chunk = c.read_u32()?;
        let _desc = c.read_u32()?;
        stsc_entries.push((first_chunk, samples_per_chunk));
    }

    let total_chunks = chunk_offsets.len();
    let mut sample_idx: u32 = 0;
    let sample_count = sample_sizes.count();

    for chunk_idx in 0..total_chunks {
        let chunk_num = u32::try_from(chunk_idx)
            .map_err(|_| Refusal::Malformed("too many chunks"))?
            .checked_add(1)
            .ok_or(Refusal::Malformed("chunk overflow"))?;

        let mut spc: u32 = 0;
        for (i, &(first, samples)) in stsc_entries.iter().enumerate() {
            if chunk_num >= first {
                let next = stsc_entries.get(
                    i.checked_add(1)
                        .ok_or(Refusal::Malformed("stsc overflow"))?,
                );
                if next.is_none() || chunk_num < next.map(|e| e.0).unwrap_or(0) {
                    spc = samples;
                    break;
                }
            }
        }
        if spc == 0 {
            continue;
        }

        let mut offset = chunk_offsets
            .get(chunk_idx)
            .copied()
            .ok_or(Refusal::Malformed("chunk offset missing"))?;

        for _ in 0..spc {
            if sample_idx >= sample_count {
                return Err(Refusal::Malformed("stsc implies more samples than stsz"));
            }
            let sz = sample_sizes
                .get(sample_idx)
                .ok_or(Refusal::Malformed("sample index out of range"))?;
            let end = offset
                .checked_add(u64::from(sz))
                .ok_or(Refusal::Malformed("sample range overflow"))?;
            if offset < mdat_start || end > mdat_end {
                return Err(Refusal::Malformed("a sample byte range lies outside mdat"));
            }
            offset = end;
            sample_idx = sample_idx
                .checked_add(1)
                .ok_or(Refusal::Malformed("sample overflow"))?;
        }
    }
    Ok(())
}
