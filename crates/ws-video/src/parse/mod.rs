//! The boxes of the file itself, and the description put together from them.

use core::ops::Range;

use crate::error::{Limit, Refusal};
use crate::{MAX_MOOV_BYTES, Rotation, VideoDesc, VideoInput};

mod aac;
mod avc;
mod boxes;
mod tables;
mod track;

use boxes::{Cursor, Noted, walk_with};
use track::Stream;

pub(crate) use aac::Sound;
pub(crate) use avc::Format;
pub(crate) use boxes::Kind;
pub(crate) use tables::Sample;
pub(crate) use track::{Duration, Picture, Track};

/// The most boxes the file itself may hold.
const MAX_TOP_BOXES: usize = 256;

/// The longest `ftyp` body: the brand, its version and 32 more brands.
const MAX_FTYP_BYTES: u64 = 136;

/// The tracks the clean copy holds.
pub(crate) struct Movie {
    /// The unit of the edits.
    pub timescale: u32,
    pub video: (Track, Picture),
    pub audio: Option<(Track, Sound)>,
}

/// The description, the tracks it is of, and what only the hub judges.
pub(crate) struct Parsed {
    pub desc: VideoDesc,
    pub movie: Movie,
    /// Where the payload of `mdat` starts.
    pub payload_start: u64,
    /// The sum of the video sample durations.
    pub played: Duration,
    /// Every duration the file states.
    pub durations: Vec<Duration>,
    /// How long each track waits before its first sample.
    pub waits: Vec<Duration>,
}

/// Reads the headers of the file's boxes, and of their bodies only `moov`.
pub(crate) fn parse_file(input: &(impl VideoInput + ?Sized)) -> Result<Parsed, Refusal> {
    const DUPLICATE: Refusal = Refusal::Malformed("duplicate box");
    const MISSING: Refusal = Refusal::Malformed("missing required box");
    let file_len = input.len();
    let (mut ftyp, mut moov, mut mdat) = (None, None, None);
    let mut noted = Noted::default();
    let mut at = 0;
    for _ in 0..MAX_TOP_BOXES {
        if at == file_len {
            break;
        }
        let (kind, body) = top_box(input, at, file_len)?;
        at = body.end;
        let len = body.end.saturating_sub(body.start);
        match &kind {
            b"ftyp" => {
                if !(8..=MAX_FTYP_BYTES).contains(&len) || len % 4 != 0 {
                    return Err(Refusal::Malformed("ftyp is not a list of brands"));
                }
                if ftyp.replace(()).is_some() {
                    return Err(DUPLICATE);
                }
            }
            b"moov" => {
                if moov.is_some() {
                    return Err(DUPLICATE);
                }
                let len = usize::try_from(len)
                    .ok()
                    .filter(|len| *len <= MAX_MOOV_BYTES)
                    .ok_or(Refusal::OverLimit(Limit::MoovSize))?;
                let mut bytes = vec![0; len];
                read_at(input, body.start, &mut bytes)?;
                moov = Some(bytes);
            }
            b"mdat" => {
                if mdat.replace(body).is_some() {
                    return Err(DUPLICATE);
                }
            }
            b"moof" => return Err(Refusal::Fragmented),
            _ => noted.add(kind),
        }
    }
    if at != file_len {
        return Err(Refusal::Malformed("too many boxes"));
    }
    ftyp.ok_or(MISSING)?;
    let (moov, mdat) = moov.zip(mdat).ok_or(MISSING)?;
    parse_moov(&moov, &mdat, file_len, noted)
}

/// The type of the box at `at` and where its body lies. Only here may a box
/// state a 64-bit size, or the size 0 for "to the end of the file".
fn top_box(
    input: &(impl VideoInput + ?Sized),
    at: u64,
    file_len: u64,
) -> Result<(Kind, Range<u64>), Refusal> {
    let header: [u8; 8] = read(input, at, file_len)?;
    let mut c = Cursor(&header);
    let (size, kind) = (c.u32()?, c.array()?);
    let (header, size) = match size {
        0 => (8, file_len.saturating_sub(at)),
        1 => {
            let size = read(input, at.saturating_add(8), file_len)?;
            (16, u64::from_be_bytes(size))
        }
        size => (8, size.into()),
    };
    if size < header {
        return Err(Refusal::Malformed("box size smaller than its header"));
    }
    let end = at
        .checked_add(size)
        .filter(|end| *end <= file_len)
        .ok_or(Refusal::Truncated)?;
    Ok((kind, at.saturating_add(header)..end))
}

fn read<const N: usize>(
    input: &(impl VideoInput + ?Sized),
    at: u64,
    file_len: u64,
) -> Result<[u8; N], Refusal> {
    let mut bytes = [0; N];
    if file_len.saturating_sub(at) < u64::try_from(N).unwrap_or(u64::MAX) {
        return Err(Refusal::Truncated);
    }
    read_at(input, at, &mut bytes)?;
    Ok(bytes)
}

pub(crate) fn read_at(
    input: &(impl VideoInput + ?Sized),
    at: u64,
    buf: &mut [u8],
) -> Result<(), Refusal> {
    input
        .read_at(at, buf)
        .map_err(|error| Refusal::Io(error.to_string()))
}

fn parse_moov(
    moov: &[u8],
    mdat: &Range<u64>,
    file_len: u64,
    mut noted: Noted,
) -> Result<Parsed, Refusal> {
    let mut traks = Vec::new();
    let mut fragmented = false;
    let ([mvhd], []) = walk_with(moov, [b"mvhd"], [], |kind, body| match &kind {
        b"trak" => traks.push(body),
        b"mvex" => fragmented = true,
        _ => noted.add(kind),
    })?;
    if fragmented {
        return Err(Refusal::Fragmented);
    }
    let movie = track::read_mvhd(mvhd)?;

    let (mut video, mut audio) = (None, None);
    let (mut extra_video_tracks, mut extra_audio_tracks, mut disallowed_tracks) =
        (0u32, 0u32, 0u32);
    for trak in traks {
        let has = track::Has {
            video: video.is_some(),
            audio: audio.is_some(),
        };
        match track::read(trak, movie.timescale, mdat, has, &mut noted)? {
            Stream::Video(track, picture) => video = Some((track, picture)),
            Stream::Audio(track, sound) => audio = Some((track, sound)),
            Stream::Unread(kind) if kind == *b"vide" => {
                extra_video_tracks = extra_video_tracks.saturating_add(1);
            }
            Stream::Unread(kind) if kind == *b"soun" => {
                extra_audio_tracks = extra_audio_tracks.saturating_add(1);
            }
            Stream::Unread(handler) => {
                disallowed_tracks = disallowed_tracks.saturating_add(1);
                noted.add(handler);
            }
        }
    }
    let (video, picture) = video.ok_or(Refusal::NoVideoTrack)?;
    let (mut syncs, mut gap, mut largest_gap) = (0u32, 0u64, 0);
    for sample in &video.samples {
        if sample.sync {
            syncs = syncs.saturating_add(1);
            gap = 0;
        }
        gap = gap.saturating_add(sample.size.into());
        largest_gap = largest_gap.max(gap);
    }

    let (coded_width, coded_height) = (picture.format.width, picture.format.height);
    let (display_width, display_height) = match picture.rotation {
        Rotation::None | Rotation::Cw180 => (coded_width, coded_height),
        Rotation::Cw90 | Rotation::Cw270 => (coded_height, coded_width),
    };
    let shortest = video.played.ticks.min(video.media.ticks);
    let average_bitrate_bps = u128::from(file_len)
        .saturating_mul(8)
        .saturating_mul(video.played.timescale.into())
        .checked_div(shortest.into())
        .and_then(|bits| u64::try_from(bits).ok())
        .unwrap_or(u64::MAX);
    let desc = VideoDesc {
        coded_width,
        coded_height,
        display_width,
        display_height,
        rotation: picture.rotation,
        duration_ticks: video.played.ticks,
        timescale: video.played.timescale,
        profile: picture.format.profile,
        level: picture.format.level,
        audio: audio.as_ref().map(|(_, sound)| sound.info),
        sample_count: u32::try_from(video.samples.len()).unwrap_or(u32::MAX),
        sync_sample_count: syncs,
        average_bitrate_bps,
        largest_sync_gap_bytes: largest_gap,
        colour: picture.format.colour,
        non_allowlist_boxes: noted.0,
        extra_video_tracks,
        extra_audio_tracks,
        disallowed_tracks,
    };

    let played = video.played;
    let mut durations = vec![movie];
    let mut waits = Vec::new();
    let tracks = [Some(&video), audio.as_ref().map(|(track, _)| track)];
    for track in tracks.into_iter().flatten() {
        durations.extend([track.played, track.media]);
        durations.extend(&track.others);
        waits.push(Duration {
            ticks: track.edit.wait,
            ..movie
        });
    }
    Ok(Parsed {
        desc,
        movie: Movie {
            timescale: movie.timescale,
            video: (video, picture),
            audio,
        },
        payload_start: mdat.start,
        played,
        durations,
        waits,
    })
}
