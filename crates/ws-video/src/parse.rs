//! Box tree reader and video descriptor builder.

use crate::error::{Limit, Refusal};
use crate::{AudioInfo, ColourDesc, H264Profile, Rotation, VideoDesc, VideoInput};

const MAX_NON_ALLOWLIST: usize = 64;
const MAX_TOP_BOXES: usize = 256;

// -- byte helpers ----------------------------------------------------------

fn u16_be(b: &[u8]) -> Option<u16> {
    Some(u16::from_be_bytes(*b.first_chunk::<2>()?))
}

fn u32_be(b: &[u8]) -> Option<u32> {
    Some(u32::from_be_bytes(*b.first_chunk::<4>()?))
}

fn u64_be(b: &[u8]) -> Option<u64> {
    Some(u64::from_be_bytes(*b.first_chunk::<8>()?))
}

fn i32_be(b: &[u8]) -> Option<i32> {
    Some(i32::from_be_bytes(*b.first_chunk::<4>()?))
}

fn four_cc(b: &[u8]) -> Option<[u8; 4]> {
    Some(*b.first_chunk::<4>()?)
}

// -- box iteration ---------------------------------------------------------

struct BoxIter<'a> {
    data: &'a [u8],
    offset: usize,
}

struct BoxEntry<'a> {
    box_type: [u8; 4],
    body: &'a [u8],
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
        let size_field = u32_be(rest).unwrap_or(0);
        let box_type = four_cc(rest.get(4..8)?)?;

        let (box_size, header_len): (usize, usize) = if size_field == 1 {
            if rest.len() < 16 {
                return Some(Err(Refusal::Truncated));
            }
            let ext = match u64_be(rest.get(8..16)?) {
                Some(v) => v,
                None => return Some(Err(Refusal::Truncated)),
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
        let body = rest.get(header_len..box_size)?;
        self.offset = self.offset.checked_add(box_size)?;
        Some(Ok(BoxEntry { box_type, body }))
    }
}

fn iter_boxes(data: &[u8]) -> BoxIter<'_> {
    BoxIter::new(data)
}

fn full_box_header(body: &[u8]) -> Option<(u8, &[u8])> {
    let version = *body.first()?;
    Some((version, body.get(4..)?))
}

// -- top-level scan --------------------------------------------------------

fn note(list: &mut Vec<[u8; 4]>, t: [u8; 4]) {
    if list.len() < MAX_NON_ALLOWLIST && !list.contains(&t) {
        list.push(t);
    }
}

pub(crate) fn parse_file(input: &(impl VideoInput + ?Sized)) -> Result<VideoDesc, Refusal> {
    let file_len = input.len();
    let mut offset: u64 = 0;
    let mut moov_data: Option<Vec<u8>> = None;
    let mut has_mdat = false;
    let mut non_allowlist: Vec<[u8; 4]> = Vec::new();
    let mut box_count = 0usize;

    while offset < file_len {
        if box_count >= MAX_TOP_BOXES {
            return Err(Refusal::Malformed("too many top-level boxes"));
        }
        box_count = box_count
            .checked_add(1)
            .ok_or(Refusal::Malformed("overflow"))?;

        let mut hdr = [0u8; 8];
        read_at(input, offset, &mut hdr)?;
        let size_field = u32::from_be_bytes(hdr[0..4].try_into().unwrap_or([0; 4]));
        let box_type: [u8; 4] = hdr[4..8].try_into().unwrap_or([0; 4]);

        let (box_size, header_len): (u64, u64) = if size_field == 1 {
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
        let body_len = box_size
            .checked_sub(header_len)
            .ok_or(Refusal::Malformed("box header overflows size"))?;

        match &box_type {
            b"ftyp" => { /* accepted, not checked in step (a) */ }
            b"moov" => {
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
                has_mdat = true;
            }
            b"moof" => return Err(Refusal::Fragmented),
            _ => {
                note(&mut non_allowlist, box_type);
            }
        }
        offset = end;
    }

    let moov = moov_data.ok_or(Refusal::Malformed("no moov box"))?;
    if !has_mdat {
        return Err(Refusal::Malformed("no mdat box"));
    }
    parse_moov(&moov, file_len, non_allowlist)
}

fn read_at(input: &(impl VideoInput + ?Sized), offset: u64, buf: &mut [u8]) -> Result<(), Refusal> {
    input
        .read_at(offset, buf)
        .map_err(|e| Refusal::Io(e.to_string()))
}

// -- moov ------------------------------------------------------------------

fn parse_moov(
    moov: &[u8],
    file_len: u64,
    mut non_allowlist: Vec<[u8; 4]>,
) -> Result<VideoDesc, Refusal> {
    // Check for mvex before parsing tracks (fragmented indicator)
    for entry in iter_boxes(moov) {
        let e = entry?;
        if e.box_type == *b"mvex" {
            return Err(Refusal::Fragmented);
        }
    }

    let mut mvhd: Option<(u32, u64)> = None; // (timescale, duration)
    let mut video: Option<VideoTrack> = None;
    let mut audio: Option<AudioTrack> = None;
    let mut extra_video = false;
    let mut extra_audio = false;

    for entry in iter_boxes(moov) {
        let e = entry?;
        match &e.box_type {
            b"mvhd" => {
                mvhd = Some(parse_mvhd(e.body)?);
            }
            b"trak" => match parse_trak(e.body, &mut non_allowlist, file_len)? {
                Track::Video(v) => {
                    if video.is_some() {
                        extra_video = true;
                    } else {
                        video = Some(v);
                    }
                }
                Track::Audio(a) => {
                    if audio.is_some() {
                        extra_audio = true;
                    } else {
                        audio = Some(a);
                    }
                }
                Track::Other(handler) => {
                    note(&mut non_allowlist, handler);
                }
            },
            b"mvex" => { /* checked above */ }
            b"udta" | b"meta" | b"uuid" => {
                note(&mut non_allowlist, e.box_type);
            }
            _ => {
                if !matches!(&e.box_type, b"free" | b"skip") {
                    note(&mut non_allowlist, e.box_type);
                }
            }
        }
    }

    let (movie_timescale, _movie_duration) = mvhd.ok_or(Refusal::Malformed("no mvhd box"))?;
    let v = video.ok_or(Refusal::NoVideoTrack)?;

    if extra_video {
        note(&mut non_allowlist, *b"vide");
    }
    if extra_audio {
        note(&mut non_allowlist, *b"soun");
    }

    let (display_width, display_height) = displayed_dims(v.coded_width, v.coded_height, v.rotation);

    let total_sample_bytes = v.total_sample_bytes;
    let duration_secs_num = v.duration_ticks;
    let duration_secs_den = u64::from(v.timescale);
    let average_bitrate_bps = if duration_secs_num > 0 && duration_secs_den > 0 {
        total_sample_bytes
            .checked_mul(8)
            .and_then(|bits| bits.checked_mul(duration_secs_den))
            .map(|n| n.checked_div(duration_secs_num).unwrap_or(0))
            .unwrap_or(0)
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
    })
}

fn displayed_dims(w: u32, h: u32, rot: Rotation) -> (u32, u32) {
    match rot {
        Rotation::None | Rotation::Cw180 => (w, h),
        Rotation::Cw90 | Rotation::Cw270 => (h, w),
    }
}

// -- mvhd ------------------------------------------------------------------

fn parse_mvhd(body: &[u8]) -> Result<(u32, u64), Refusal> {
    let (version, data) = full_box_header(body).ok_or(Refusal::Malformed("mvhd too short"))?;
    let (timescale, duration) = if version == 0 {
        let ts = u32_be(
            data.get(8..12)
                .ok_or(Refusal::Malformed("mvhd too short"))?,
        )
        .ok_or(Refusal::Malformed("mvhd too short"))?;
        let dur = u32_be(
            data.get(12..16)
                .ok_or(Refusal::Malformed("mvhd too short"))?,
        )
        .ok_or(Refusal::Malformed("mvhd too short"))?;
        (ts, u64::from(dur))
    } else {
        let ts = u32_be(
            data.get(16..20)
                .ok_or(Refusal::Malformed("mvhd too short"))?,
        )
        .ok_or(Refusal::Malformed("mvhd too short"))?;
        let dur = u64_be(
            data.get(20..28)
                .ok_or(Refusal::Malformed("mvhd too short"))?,
        )
        .ok_or(Refusal::Malformed("mvhd too short"))?;
        (ts, dur)
    };
    if timescale == 0 {
        return Err(Refusal::Malformed("mvhd timescale is zero"));
    }
    Ok((timescale, duration))
}

// -- trak ------------------------------------------------------------------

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
    total_sample_bytes: u64,
    largest_sync_gap_bytes: u64,
    colour: Option<ColourDesc>,
}

struct AudioTrack {
    sample_rate: u32,
    channels: u8,
}

fn parse_trak(
    data: &[u8],
    non_allowlist: &mut Vec<[u8; 4]>,
    file_len: u64,
) -> Result<Track, Refusal> {
    let mut tkhd_data: Option<&[u8]> = None;
    let mut mdia_data: Option<&[u8]> = None;
    let mut elst_data: Option<&[u8]> = None;

    for entry in iter_boxes(data) {
        let e = entry?;
        match &e.box_type {
            b"tkhd" => {
                tkhd_data = Some(e.body);
            }
            b"mdia" => {
                mdia_data = Some(e.body);
            }
            b"edts" => {
                for sub in iter_boxes(e.body) {
                    let s = sub?;
                    if s.box_type == *b"elst" {
                        elst_data = Some(s.body);
                    }
                }
            }
            b"udta" | b"meta" | b"uuid" => {
                note(non_allowlist, e.box_type);
            }
            _ => {}
        }
    }

    let _tkhd = tkhd_data.ok_or(Refusal::Malformed("track without tkhd"))?;
    let mdia = mdia_data.ok_or(Refusal::Malformed("track without mdia"))?;

    let (rotation, _tkhd_w, _tkhd_h) = parse_tkhd(_tkhd)?;
    let handler = parse_mdia_handler(mdia)?;

    if handler != *b"vide" && handler != *b"soun" {
        return Ok(Track::Other(handler));
    }

    // validate edit list if present
    if let Some(elst) = elst_data {
        validate_edit_list(elst)?;
    }

    let (mdhd_ts, mdhd_dur) = parse_mdhd(mdia)?;
    let stbl = find_stbl(mdia)?;

    if handler == *b"vide" {
        let vt = parse_video_stbl(stbl, non_allowlist, file_len)?;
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
            total_sample_bytes: vt.total_sample_bytes,
            largest_sync_gap_bytes: vt.largest_sync_gap_bytes,
            colour: vt.colour,
        }))
    } else {
        let at = parse_audio_stbl(stbl)?;
        Ok(Track::Audio(AudioTrack {
            sample_rate: at.sample_rate,
            channels: at.channels,
        }))
    }
}

// -- tkhd / matrix ---------------------------------------------------------

fn parse_tkhd(body: &[u8]) -> Result<(Rotation, u32, u32), Refusal> {
    let (version, data) = full_box_header(body).ok_or(Refusal::Malformed("tkhd too short"))?;
    let matrix_offset = if version == 0 { 36 } else { 48 };
    let mat = data
        .get(matrix_offset..)
        .ok_or(Refusal::Malformed("tkhd too short"))?;
    if mat.len() < 36 {
        return Err(Refusal::Malformed("tkhd too short for matrix"));
    }
    let rotation = matrix_to_rotation(mat)?;

    // width and height (16.16 fixed-point) follow the 36-byte matrix
    let wh_offset = matrix_offset
        .checked_add(36)
        .ok_or(Refusal::Malformed("tkhd overflow"))?;
    let wh = data
        .get(wh_offset..)
        .ok_or(Refusal::Malformed("tkhd too short for dimensions"))?;
    let w = u32_be(wh.get(0..4).ok_or(Refusal::Malformed("tkhd too short"))?)
        .ok_or(Refusal::Malformed("tkhd too short"))?
        >> 16;
    let h = u32_be(wh.get(4..8).ok_or(Refusal::Malformed("tkhd too short"))?)
        .ok_or(Refusal::Malformed("tkhd too short"))?
        >> 16;
    Ok((rotation, w, h))
}

/// The matrix is 9 values: a, b, u, c, d, v, tx, ty, w as 16.16 / 2.30
/// fixed-point. The four right-angle rotations:
///   0:   1  0  0  1  (a=1,b=0,c=0,d=1)
///  90:   0  1 -1  0  (a=0,b=1,c=-1,d=0)
/// 180:  -1  0  0 -1
/// 270:   0 -1  1  0
fn matrix_to_rotation(mat: &[u8]) -> Result<Rotation, Refusal> {
    let a = i32_be(
        mat.get(0..4)
            .ok_or(Refusal::Malformed("matrix too short"))?,
    )
    .ok_or(Refusal::Malformed("matrix too short"))?;
    let b = i32_be(
        mat.get(4..8)
            .ok_or(Refusal::Malformed("matrix too short"))?,
    )
    .ok_or(Refusal::Malformed("matrix too short"))?;
    let c = i32_be(
        mat.get(12..16)
            .ok_or(Refusal::Malformed("matrix too short"))?,
    )
    .ok_or(Refusal::Malformed("matrix too short"))?;
    let d = i32_be(
        mat.get(16..20)
            .ok_or(Refusal::Malformed("matrix too short"))?,
    )
    .ok_or(Refusal::Malformed("matrix too short"))?;

    // 16.16 fixed-point: 1 = 0x0001_0000, -1 = 0xFFFF_0000 (as i32: -65536)
    const ONE: i32 = 0x0001_0000;
    const NEG: i32 = -0x0001_0000;

    match (a, b, c, d) {
        (ONE, 0, 0, ONE) => Ok(Rotation::None),
        (0, ONE, NEG, 0) => Ok(Rotation::Cw90),
        (NEG, 0, 0, NEG) => Ok(Rotation::Cw180),
        (0, NEG, ONE, 0) => Ok(Rotation::Cw270),
        _ => Err(Refusal::UnsupportedRotation),
    }
}

// -- mdhd ------------------------------------------------------------------

fn parse_mdhd(mdia: &[u8]) -> Result<(u32, u64), Refusal> {
    for entry in iter_boxes(mdia) {
        let e = entry?;
        if e.box_type == *b"mdhd" {
            let (version, data) =
                full_box_header(e.body).ok_or(Refusal::Malformed("mdhd too short"))?;
            return if version == 0 {
                let ts = u32_be(
                    data.get(8..12)
                        .ok_or(Refusal::Malformed("mdhd too short"))?,
                )
                .ok_or(Refusal::Malformed("mdhd too short"))?;
                let dur = u32_be(
                    data.get(12..16)
                        .ok_or(Refusal::Malformed("mdhd too short"))?,
                )
                .ok_or(Refusal::Malformed("mdhd too short"))?;
                Ok((ts, u64::from(dur)))
            } else {
                let ts = u32_be(
                    data.get(16..20)
                        .ok_or(Refusal::Malformed("mdhd too short"))?,
                )
                .ok_or(Refusal::Malformed("mdhd too short"))?;
                let dur = u64_be(
                    data.get(20..28)
                        .ok_or(Refusal::Malformed("mdhd too short"))?,
                )
                .ok_or(Refusal::Malformed("mdhd too short"))?;
                Ok((ts, dur))
            };
        }
    }
    Err(Refusal::Malformed("track without mdhd"))
}

fn parse_mdia_handler(mdia: &[u8]) -> Result<[u8; 4], Refusal> {
    for entry in iter_boxes(mdia) {
        let e = entry?;
        if e.box_type == *b"hdlr" {
            let (_, data) = full_box_header(e.body).ok_or(Refusal::Malformed("hdlr too short"))?;
            return four_cc(data.get(4..8).ok_or(Refusal::Malformed("hdlr too short"))?)
                .ok_or(Refusal::Malformed("hdlr too short"));
        }
    }
    Err(Refusal::Malformed("track without hdlr"))
}

fn find_stbl(mdia: &[u8]) -> Result<&[u8], Refusal> {
    for entry in iter_boxes(mdia) {
        let e = entry?;
        if e.box_type == *b"minf" {
            for sub in iter_boxes(e.body) {
                let s = sub?;
                if s.box_type == *b"stbl" {
                    return Ok(s.body);
                }
            }
        }
    }
    Err(Refusal::Malformed("track without stbl"))
}

// -- edit list -------------------------------------------------------------

fn validate_edit_list(body: &[u8]) -> Result<(), Refusal> {
    let (version, data) = full_box_header(body).ok_or(Refusal::Malformed("elst too short"))?;
    let count = u32_be(data.get(0..4).ok_or(Refusal::Malformed("elst too short"))?)
        .ok_or(Refusal::Malformed("elst too short"))?;
    let entry_size: usize = if version == 0 { 12 } else { 20 };

    if count == 0 {
        return Ok(());
    }
    if count > 2 {
        return Err(Refusal::UnsupportedEditList);
    }

    let entries = data.get(4..).ok_or(Refusal::Malformed("elst too short"))?;
    let needed = (count as usize)
        .checked_mul(entry_size)
        .ok_or(Refusal::Malformed("elst overflow"))?;
    if entries.len() < needed {
        return Err(Refusal::Malformed("elst too short for its entries"));
    }

    if count == 1 {
        let media_time = if version == 0 {
            i64::from(
                i32_be(entries.get(4..8).ok_or(Refusal::Malformed("elst entry"))?)
                    .ok_or(Refusal::Malformed("elst entry"))?,
            )
        } else {
            i64::from_be_bytes(
                *entries
                    .get(8..16)
                    .ok_or(Refusal::Malformed("elst entry"))?
                    .first_chunk::<8>()
                    .ok_or(Refusal::Malformed("elst entry"))?,
            )
        };
        if media_time < 0 {
            return Err(Refusal::UnsupportedEditList);
        }
        return Ok(());
    }

    // count == 2: first must be empty (media_time == -1), second must have media_time >= 0
    let first_media_time = if version == 0 {
        i64::from(
            i32_be(entries.get(4..8).ok_or(Refusal::Malformed("elst entry"))?)
                .ok_or(Refusal::Malformed("elst entry"))?,
        )
    } else {
        i64::from_be_bytes(
            *entries
                .get(8..16)
                .ok_or(Refusal::Malformed("elst entry"))?
                .first_chunk::<8>()
                .ok_or(Refusal::Malformed("elst entry"))?,
        )
    };
    if first_media_time != -1 {
        return Err(Refusal::UnsupportedEditList);
    }

    let second_offset = entry_size;
    let second = entries
        .get(second_offset..)
        .ok_or(Refusal::Malformed("elst entry"))?;
    let second_media_time = if version == 0 {
        i64::from(
            i32_be(second.get(4..8).ok_or(Refusal::Malformed("elst entry"))?)
                .ok_or(Refusal::Malformed("elst entry"))?,
        )
    } else {
        i64::from_be_bytes(
            *second
                .get(8..16)
                .ok_or(Refusal::Malformed("elst entry"))?
                .first_chunk::<8>()
                .ok_or(Refusal::Malformed("elst entry"))?,
        )
    };
    if second_media_time < 0 {
        return Err(Refusal::UnsupportedEditList);
    }
    Ok(())
}

// -- video stbl ------------------------------------------------------------

struct VideoStblInfo {
    coded_width: u32,
    coded_height: u32,
    profile: H264Profile,
    level: u8,
    colour: Option<ColourDesc>,
    sample_count: u32,
    sync_sample_count: u32,
    total_sample_bytes: u64,
    largest_sync_gap_bytes: u64,
}

fn parse_video_stbl(
    stbl: &[u8],
    non_allowlist: &mut Vec<[u8; 4]>,
    file_len: u64,
) -> Result<VideoStblInfo, Refusal> {
    let mut stsd_body: Option<&[u8]> = None;
    let mut stsz_body: Option<&[u8]> = None;
    let mut stss_body: Option<&[u8]> = None;
    let mut stco_body: Option<&[u8]> = None;
    let mut co64_body: Option<&[u8]> = None;

    for entry in iter_boxes(stbl) {
        let e = entry?;
        match &e.box_type {
            b"stsd" => {
                stsd_body = Some(e.body);
            }
            b"stsz" => {
                stsz_body = Some(e.body);
            }
            b"stss" => {
                stss_body = Some(e.body);
            }
            b"stco" => {
                stco_body = Some(e.body);
            }
            b"co64" => {
                co64_body = Some(e.body);
            }
            b"stts" | b"ctts" | b"stsc" => {}
            _ => {
                note(non_allowlist, e.box_type);
            }
        }
    }

    let stsd = stsd_body.ok_or(Refusal::Malformed("no stsd in video track"))?;
    let (coded_width, coded_height, profile, level, colour) = parse_video_stsd(stsd)?;

    let stsz = stsz_body.ok_or(Refusal::Malformed("no stsz in video track"))?;
    let (sample_count, total_sample_bytes, sample_sizes) = read_stsz(stsz)?;

    let (sync_sample_count, largest_sync_gap_bytes) = if let Some(stss) = stss_body {
        compute_sync_gap(stss, &sample_sizes)?
    } else {
        // no stss: every sample is a sync sample
        (sample_count, 0)
    };

    // validate chunk offsets
    if let Some(co) = stco_body {
        validate_chunk_offsets_32(co, file_len)?;
    } else if let Some(co) = co64_body {
        validate_chunk_offsets_64(co, file_len)?;
    }

    Ok(VideoStblInfo {
        coded_width,
        coded_height,
        profile,
        level,
        colour,
        sample_count,
        sync_sample_count,
        total_sample_bytes,
        largest_sync_gap_bytes,
    })
}

fn parse_video_stsd(
    body: &[u8],
) -> Result<(u32, u32, H264Profile, u8, Option<ColourDesc>), Refusal> {
    let (_, data) = full_box_header(body).ok_or(Refusal::Malformed("stsd too short"))?;
    let _count = u32_be(data.get(0..4).ok_or(Refusal::Malformed("stsd too short"))?)
        .ok_or(Refusal::Malformed("stsd too short"))?;
    let entries = data.get(4..).ok_or(Refusal::Malformed("stsd too short"))?;

    // read first sample entry header (size + type)
    if entries.len() < 8 {
        return Err(Refusal::Malformed("stsd entry too short"));
    }
    let entry_size = u32_be(entries.get(0..4).ok_or(Refusal::Malformed("stsd entry"))?)
        .ok_or(Refusal::Malformed("stsd entry"))? as usize;
    let entry_type = four_cc(entries.get(4..8).ok_or(Refusal::Malformed("stsd entry"))?)
        .ok_or(Refusal::Malformed("stsd entry"))?;

    if entry_type != *b"avc1" {
        if entry_type == *b"avc3" {
            return Err(Refusal::UnsupportedCodec);
        }
        return Err(Refusal::UnsupportedCodec);
    }

    let entry_body = entries
        .get(8..entry_size)
        .ok_or(Refusal::Malformed("avc1 entry too short"))?;
    parse_avc1(entry_body)
}

fn parse_avc1(body: &[u8]) -> Result<(u32, u32, H264Profile, u8, Option<ColourDesc>), Refusal> {
    // avc1 sample entry: 6 reserved + 2 data_ref_index (SampleEntry, 8)
    // + 2 pre_defined + 2 reserved + 12 pre_defined + 2 width + 2 height
    // + 4 horiz_res + 4 vert_res + 4 reserved + 2 frame_count
    // + 32 compressorname + 2 depth + 2 pre_defined = 78 bytes, then child boxes
    if body.len() < 78 {
        return Err(Refusal::Malformed("avc1 too short"));
    }
    let coded_width = u32::from(
        u16_be(
            body.get(24..26)
                .ok_or(Refusal::Malformed("avc1 too short"))?,
        )
        .ok_or(Refusal::Malformed("avc1 too short"))?,
    );
    let coded_height = u32::from(
        u16_be(
            body.get(26..28)
                .ok_or(Refusal::Malformed("avc1 too short"))?,
        )
        .ok_or(Refusal::Malformed("avc1 too short"))?,
    );

    let children = body
        .get(78..)
        .ok_or(Refusal::Malformed("avc1 no children"))?;
    let mut avcc: Option<&[u8]> = None;
    let mut colour: Option<ColourDesc> = None;

    for entry in iter_boxes(children) {
        let e = entry?;
        match &e.box_type {
            b"avcC" => {
                avcc = Some(e.body);
            }
            b"colr" => {
                colour = parse_colr(e.body)?;
            }
            b"pasp" => { /* noted but not used for dimensions in step (a) */ }
            _ => {}
        }
    }

    let avcc_data = avcc.ok_or(Refusal::Malformed("avc1 without avcC"))?;
    let (profile, level) = parse_avcc(avcc_data)?;

    Ok((coded_width, coded_height, profile, level, colour))
}

// -- avcC / SPS ------------------------------------------------------------

fn parse_avcc(data: &[u8]) -> Result<(H264Profile, u8), Refusal> {
    if data.len() < 7 {
        return Err(Refusal::Malformed("avcC too short"));
    }
    let _config_version = data
        .first()
        .copied()
        .ok_or(Refusal::Malformed("avcC too short"))?;
    let profile_idc = data
        .get(1)
        .copied()
        .ok_or(Refusal::Malformed("avcC too short"))?;
    let _compat = data
        .get(2)
        .copied()
        .ok_or(Refusal::Malformed("avcC too short"))?;
    let level_idc = data
        .get(3)
        .copied()
        .ok_or(Refusal::Malformed("avcC too short"))?;
    let num_sps = data
        .get(5)
        .copied()
        .ok_or(Refusal::Malformed("avcC too short"))?
        & 0x1F;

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

    // For High profile, parse the first SPS to check chroma and bit depth
    if profile == H264Profile::High && num_sps > 0 {
        let sps_start = 6usize;
        let sps_len = u16_be(
            data.get(
                sps_start
                    ..sps_start
                        .checked_add(2)
                        .ok_or(Refusal::Malformed("avcC overflow"))?,
            )
            .ok_or(Refusal::Malformed("avcC too short for SPS"))?,
        )
        .ok_or(Refusal::Malformed("avcC too short for SPS"))? as usize;
        let sps_end = sps_start
            .checked_add(2)
            .and_then(|s| s.checked_add(sps_len))
            .ok_or(Refusal::Malformed("avcC SPS overflow"))?;
        let sps_nal = data
            .get(
                sps_start
                    .checked_add(2)
                    .ok_or(Refusal::Malformed("avcC overflow"))?..sps_end,
            )
            .ok_or(Refusal::Malformed("avcC too short for SPS data"))?;
        verify_sps_high(sps_nal)?;
    }

    Ok((profile, level_idc))
}

/// Strip emulation prevention bytes (0x00 0x00 0x03 -> 0x00 0x00) from a NAL.
fn remove_emulation_prevention(nal: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(nal.len());
    let mut i = 0usize;
    while i < nal.len() {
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

/// For High profile, verify 8-bit 4:2:0 from the SPS.
fn verify_sps_high(nal: &[u8]) -> Result<(), Refusal> {
    // Skip the NAL header byte
    let rbsp_data = if !nal.is_empty() {
        remove_emulation_prevention(nal.get(1..).unwrap_or(&[]))
    } else {
        return Err(Refusal::Malformed("SPS is empty"));
    };

    let mut reader = BitReader::new(&rbsp_data);
    let _profile_idc = reader.read_bits(8)?;
    let _constraint_flags = reader.read_bits(8)?;
    let _level_idc = reader.read_bits(8)?;
    let _seq_parameter_set_id = reader.read_ue()?;

    // High profile: chroma_format_idc and bit depth follow
    let chroma_format_idc = reader.read_ue()?;
    if chroma_format_idc != 1 {
        return Err(Refusal::UnsupportedProfile("chroma is not 4:2:0"));
    }
    let bit_depth_luma = reader
        .read_ue()?
        .checked_add(8)
        .ok_or(Refusal::Malformed("SPS bit depth overflow"))?;
    if bit_depth_luma != 8 {
        return Err(Refusal::UnsupportedProfile("bit depth is not 8"));
    }
    let bit_depth_chroma = reader
        .read_ue()?
        .checked_add(8)
        .ok_or(Refusal::Malformed("SPS bit depth overflow"))?;
    if bit_depth_chroma != 8 {
        return Err(Refusal::UnsupportedProfile("chroma bit depth is not 8"));
    }
    Ok(())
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
                .ok_or(Refusal::Malformed("SPS bit position overflow"))?;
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
        let mut leading_zeros: u32 = 0;
        loop {
            let bit = self.read_bits(1)?;
            if bit == 1 {
                break;
            }
            leading_zeros = leading_zeros
                .checked_add(1)
                .ok_or(Refusal::Malformed("SPS exp-golomb too long"))?;
            if leading_zeros > 31 {
                return Err(Refusal::Malformed("SPS exp-golomb too long"));
            }
        }
        if leading_zeros == 0 {
            return Ok(0);
        }
        let lz_u8 = u8::try_from(leading_zeros)
            .map_err(|_| Refusal::Malformed("SPS exp-golomb too long"))?;
        let suffix = self.read_bits(lz_u8)?;
        1u32.checked_shl(leading_zeros)
            .and_then(|base| base.checked_sub(1))
            .and_then(|base| base.checked_add(suffix))
            .ok_or(Refusal::Malformed("SPS exp-golomb overflow"))
    }
}

// -- colr ------------------------------------------------------------------

fn parse_colr(data: &[u8]) -> Result<Option<ColourDesc>, Refusal> {
    if data.len() < 4 {
        return Ok(None);
    }
    let colour_type = four_cc(data.get(0..4).ok_or(Refusal::Malformed("colr too short"))?)
        .ok_or(Refusal::Malformed("colr too short"))?;
    match &colour_type {
        b"nclx" | b"nclc" => {
            if data.len() < 10 {
                return Ok(None);
            }
            let primaries = u16_be(data.get(4..6).ok_or(Refusal::Malformed("colr too short"))?)
                .ok_or(Refusal::Malformed("colr too short"))?;
            let transfer = u16_be(data.get(6..8).ok_or(Refusal::Malformed("colr too short"))?)
                .ok_or(Refusal::Malformed("colr too short"))?;
            let matrix = u16_be(
                data.get(8..10)
                    .ok_or(Refusal::Malformed("colr too short"))?,
            )
            .ok_or(Refusal::Malformed("colr too short"))?;
            let full_range = if colour_type == *b"nclx" && data.len() > 10 {
                data.get(10).copied().unwrap_or(0) & 0x80 != 0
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
        _ => Ok(None),
    }
}

// -- audio stbl ------------------------------------------------------------

struct AudioStblInfo {
    sample_rate: u32,
    channels: u8,
}

fn parse_audio_stbl(stbl: &[u8]) -> Result<AudioStblInfo, Refusal> {
    for entry in iter_boxes(stbl) {
        let e = entry?;
        if e.box_type == *b"stsd" {
            return parse_audio_stsd(e.body);
        }
    }
    Err(Refusal::Malformed("no stsd in audio track"))
}

fn parse_audio_stsd(body: &[u8]) -> Result<AudioStblInfo, Refusal> {
    let (_, data) = full_box_header(body).ok_or(Refusal::Malformed("stsd too short"))?;
    let entries = data.get(4..).ok_or(Refusal::Malformed("stsd too short"))?;
    if entries.len() < 8 {
        return Err(Refusal::Malformed("audio stsd entry too short"));
    }
    let entry_size = u32_be(entries.get(0..4).ok_or(Refusal::Malformed("stsd entry"))?)
        .ok_or(Refusal::Malformed("stsd entry"))? as usize;
    let entry_type = four_cc(entries.get(4..8).ok_or(Refusal::Malformed("stsd entry"))?)
        .ok_or(Refusal::Malformed("stsd entry"))?;

    if entry_type != *b"mp4a" {
        return Err(Refusal::UnsupportedAudio("not mp4a"));
    }

    // mp4a AudioSampleEntry: 6 reserved + 2 data_ref_index (SampleEntry, 8)
    // + version(2) + revision(2) + vendor(4) + channelcount(2) + samplesize(2)
    // + compression_id(2) + packet_size(2) + samplerate(4) = 28 bytes.
    // QuickTime version 1 adds 16 bytes (4 fields of 4 bytes each).
    let entry_body = entries
        .get(8..entry_size)
        .ok_or(Refusal::Malformed("mp4a too short"))?;
    if entry_body.len() < 28 {
        return Err(Refusal::Malformed("mp4a too short"));
    }
    let version = u16_be(
        entry_body
            .get(8..10)
            .ok_or(Refusal::Malformed("mp4a too short"))?,
    )
    .ok_or(Refusal::Malformed("mp4a too short"))?;
    let channels = u16_be(
        entry_body
            .get(16..18)
            .ok_or(Refusal::Malformed("mp4a too short"))?,
    )
    .ok_or(Refusal::Malformed("mp4a too short"))?;
    let sample_rate_fp = u32_be(
        entry_body
            .get(24..28)
            .ok_or(Refusal::Malformed("mp4a too short"))?,
    )
    .ok_or(Refusal::Malformed("mp4a too short"))?;
    let sample_rate = sample_rate_fp >> 16;

    // QuickTime v1 has 16 extra bytes before child boxes
    let child_offset: usize = if version >= 1 { 44 } else { 28 };
    let children = entry_body.get(child_offset..).unwrap_or(&[]);

    // The esds may be a direct child or inside a QuickTime wave box
    if let Some(esds) = find_esds_in_children(children)? {
        verify_esds(esds)?;
        let ch =
            u8::try_from(channels).map_err(|_| Refusal::Malformed("channel count too large"))?;
        return Ok(AudioStblInfo {
            sample_rate,
            channels: ch,
        });
    }
    Err(Refusal::Malformed("mp4a without esds"))
}

/// Find the esds box, either as a direct child or inside a QuickTime wave box.
fn find_esds_in_children(children: &[u8]) -> Result<Option<&[u8]>, Refusal> {
    for child in iter_boxes(children) {
        let c = child?;
        if c.box_type == *b"esds" {
            return Ok(Some(c.body));
        }
        if c.box_type == *b"wave" {
            for sub in iter_boxes(c.body) {
                let s = sub?;
                if s.box_type == *b"esds" {
                    return Ok(Some(s.body));
                }
            }
        }
    }
    Ok(None)
}

// -- esds ------------------------------------------------------------------

fn verify_esds(body: &[u8]) -> Result<(), Refusal> {
    let (_, data) = full_box_header(body).ok_or(Refusal::Malformed("esds too short"))?;
    // read ES_Descriptor (tag 3)
    let (tag, inner) = read_descriptor(data)?;
    if tag != 3 {
        return Err(Refusal::Malformed("esds does not start with ES_Descriptor"));
    }
    // skip ES_ID (2) + stream priority (1) = 3 bytes
    let rest = inner
        .get(3..)
        .ok_or(Refusal::Malformed("ES_Descriptor too short"))?;

    // DecoderConfigDescriptor (tag 4)
    let (tag, dec_config) = read_descriptor(rest)?;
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

    // DecoderSpecificInfo (tag 5)
    let dec_rest = dec_config.get(13..).unwrap_or(&[]);
    let (tag, spec_info) = read_descriptor(dec_rest)?;
    if tag != 5 {
        return Err(Refusal::Malformed("no DecoderSpecificInfo"));
    }
    if spec_info.is_empty() {
        return Err(Refusal::Malformed("AudioSpecificConfig is empty"));
    }

    // AudioSpecificConfig: audioObjectType (5 bits), samplingFrequencyIndex (4 bits)
    let first = spec_info
        .first()
        .copied()
        .ok_or(Refusal::Malformed("AudioSpecificConfig too short"))?;
    let audio_object_type = (first >> 3) & 0x1F;
    if audio_object_type != 2 {
        return Err(Refusal::UnsupportedAudio("audio object type is not AAC-LC"));
    }
    Ok(())
}

fn read_descriptor(data: &[u8]) -> Result<(u8, &[u8]), Refusal> {
    let tag = data
        .first()
        .copied()
        .ok_or(Refusal::Malformed("descriptor tag missing"))?;
    let mut size: u32 = 0;
    let mut i = 1usize;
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
    Ok((tag, inner))
}

// -- sample tables ---------------------------------------------------------

fn read_stsz(body: &[u8]) -> Result<(u32, u64, Vec<u32>), Refusal> {
    let (_, data) = full_box_header(body).ok_or(Refusal::Malformed("stsz too short"))?;
    let uniform_size = u32_be(data.get(0..4).ok_or(Refusal::Malformed("stsz too short"))?)
        .ok_or(Refusal::Malformed("stsz too short"))?;
    let count = u32_be(data.get(4..8).ok_or(Refusal::Malformed("stsz too short"))?)
        .ok_or(Refusal::Malformed("stsz too short"))?;

    if uniform_size > 0 {
        let total = u64::from(uniform_size)
            .checked_mul(u64::from(count))
            .ok_or(Refusal::Malformed("stsz total overflow"))?;
        let sizes: Vec<u32> = (0..count).map(|_| uniform_size).collect();
        return Ok((count, total, sizes));
    }

    let entries = data.get(8..).ok_or(Refusal::Malformed("stsz too short"))?;
    let needed = (count as usize)
        .checked_mul(4)
        .ok_or(Refusal::Malformed("stsz overflow"))?;
    if entries.len() < needed {
        return Err(Refusal::Malformed("stsz shorter than its count"));
    }

    let mut sizes = Vec::new();
    sizes
        .try_reserve_exact(count as usize)
        .map_err(|_| Refusal::OverLimit(Limit::MoovSize))?;
    let mut total: u64 = 0;
    for i in 0..count as usize {
        let off = i
            .checked_mul(4)
            .ok_or(Refusal::Malformed("stsz overflow"))?;
        let s = u32_be(
            entries
                .get(
                    off..off
                        .checked_add(4)
                        .ok_or(Refusal::Malformed("stsz overflow"))?,
                )
                .ok_or(Refusal::Malformed("stsz entry missing"))?,
        )
        .ok_or(Refusal::Malformed("stsz entry missing"))?;
        sizes.push(s);
        total = total
            .checked_add(u64::from(s))
            .ok_or(Refusal::Malformed("stsz total overflow"))?;
    }
    Ok((count, total, sizes))
}

fn compute_sync_gap(stss_body: &[u8], sample_sizes: &[u32]) -> Result<(u32, u64), Refusal> {
    let (_, data) = full_box_header(stss_body).ok_or(Refusal::Malformed("stss too short"))?;
    let count = u32_be(data.get(0..4).ok_or(Refusal::Malformed("stss too short"))?)
        .ok_or(Refusal::Malformed("stss too short"))?;
    let entries = data.get(4..).ok_or(Refusal::Malformed("stss too short"))?;
    let needed = (count as usize)
        .checked_mul(4)
        .ok_or(Refusal::Malformed("stss overflow"))?;
    if entries.len() < needed {
        return Err(Refusal::Malformed("stss shorter than its count"));
    }

    if count == 0 {
        return Ok((0, 0));
    }

    let mut max_gap: u64 = 0;
    let mut prev_sample: u32 = 0;

    for i in 0..count as usize {
        let off = i
            .checked_mul(4)
            .ok_or(Refusal::Malformed("stss overflow"))?;
        let sample_num = u32_be(
            entries
                .get(
                    off..off
                        .checked_add(4)
                        .ok_or(Refusal::Malformed("stss overflow"))?,
                )
                .ok_or(Refusal::Malformed("stss entry missing"))?,
        )
        .ok_or(Refusal::Malformed("stss entry missing"))?;

        if sample_num == 0 {
            return Err(Refusal::Malformed("stss sample number is zero"));
        }

        if prev_sample > 0 {
            // gap in bytes from prev_sample to sample_num (exclusive)
            let mut gap: u64 = 0;
            // sample numbers are 1-based; iterate samples [prev_sample, sample_num)
            let start_idx = prev_sample
                .checked_sub(1)
                .ok_or(Refusal::Malformed("stss underflow"))? as usize;
            let end_idx = sample_num
                .checked_sub(1)
                .ok_or(Refusal::Malformed("stss underflow"))? as usize;
            for idx in start_idx..end_idx {
                let s = sample_sizes
                    .get(idx)
                    .copied()
                    .ok_or(Refusal::Malformed("stss references sample beyond stsz"))?;
                gap = gap
                    .checked_add(u64::from(s))
                    .ok_or(Refusal::Malformed("sync gap overflow"))?;
            }
            if gap > max_gap {
                max_gap = gap;
            }
        }
        prev_sample = sample_num;
    }

    // gap from last sync sample to end
    if prev_sample > 0 {
        let start_idx = prev_sample
            .checked_sub(1)
            .ok_or(Refusal::Malformed("stss underflow"))? as usize;
        let mut gap: u64 = 0;
        for idx in start_idx..sample_sizes.len() {
            let s = sample_sizes
                .get(idx)
                .copied()
                .ok_or(Refusal::Malformed("stss overflow"))?;
            gap = gap
                .checked_add(u64::from(s))
                .ok_or(Refusal::Malformed("sync gap overflow"))?;
        }
        if gap > max_gap {
            max_gap = gap;
        }
    }

    Ok((count, max_gap))
}

// -- chunk offset validation -----------------------------------------------

fn validate_chunk_offsets_32(body: &[u8], file_len: u64) -> Result<(), Refusal> {
    let (_, data) = full_box_header(body).ok_or(Refusal::Malformed("stco too short"))?;
    let count = u32_be(data.get(0..4).ok_or(Refusal::Malformed("stco too short"))?)
        .ok_or(Refusal::Malformed("stco too short"))?;
    let entries = data.get(4..).ok_or(Refusal::Malformed("stco too short"))?;
    let needed = (count as usize)
        .checked_mul(4)
        .ok_or(Refusal::Malformed("stco overflow"))?;
    if entries.len() < needed {
        return Err(Refusal::Malformed("stco shorter than its count"));
    }
    for i in 0..count as usize {
        let off = i
            .checked_mul(4)
            .ok_or(Refusal::Malformed("stco overflow"))?;
        let chunk_off = u64::from(
            u32_be(
                entries
                    .get(
                        off..off
                            .checked_add(4)
                            .ok_or(Refusal::Malformed("stco overflow"))?,
                    )
                    .ok_or(Refusal::Malformed("stco entry missing"))?,
            )
            .ok_or(Refusal::Malformed("stco entry missing"))?,
        );
        if chunk_off > file_len {
            return Err(Refusal::Malformed(
                "a chunk offset past the end of the file",
            ));
        }
    }
    Ok(())
}

fn validate_chunk_offsets_64(body: &[u8], file_len: u64) -> Result<(), Refusal> {
    let (_, data) = full_box_header(body).ok_or(Refusal::Malformed("co64 too short"))?;
    let count = u32_be(data.get(0..4).ok_or(Refusal::Malformed("co64 too short"))?)
        .ok_or(Refusal::Malformed("co64 too short"))?;
    let entries = data.get(4..).ok_or(Refusal::Malformed("co64 too short"))?;
    let needed = (count as usize)
        .checked_mul(8)
        .ok_or(Refusal::Malformed("co64 overflow"))?;
    if entries.len() < needed {
        return Err(Refusal::Malformed("co64 shorter than its count"));
    }
    for i in 0..count as usize {
        let off = i
            .checked_mul(8)
            .ok_or(Refusal::Malformed("co64 overflow"))?;
        let chunk_off = u64_be(
            entries
                .get(
                    off..off
                        .checked_add(8)
                        .ok_or(Refusal::Malformed("co64 overflow"))?,
                )
                .ok_or(Refusal::Malformed("co64 entry missing"))?,
        )
        .ok_or(Refusal::Malformed("co64 entry missing"))?;
        if chunk_off > file_len {
            return Err(Refusal::Malformed(
                "a chunk offset past the end of the file",
            ));
        }
    }
    Ok(())
}
