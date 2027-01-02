//! The boxes of the file itself, and the description put together from them.

use core::iter::once;
use core::ops::Range;
use std::sync::Arc;

use crate::audio::AudioDesc;
use crate::error::{Limit, Refusal};
use crate::moov::shown_size;
use crate::{MAX_MOOV_BYTES, VideoDesc, VideoInput};

mod aac;
mod avc;
mod boxes;
mod source;
mod tables;
mod track;

use boxes::{Cursor, Noted, walk_with};

pub(crate) use aac::Sound;
pub(crate) use avc::{Format, read_avcc, stated_matrix};
pub(crate) use boxes::Kind;
pub(crate) use source::{Source, read_source};
pub(crate) use tables::Sample;
pub(crate) use track::{Codec, Duration, Edit, Picture, Track};

/// The most boxes the file itself may hold.
const MAX_TOP_BOXES: usize = 256;

/// The longest `ftyp` body: the brand, its version and 32 more brands.
const MAX_FTYP_BYTES: u64 = 136;

/// What a file is read as.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Medium {
    /// Pictures, with or without sound.
    Video,
    /// Sound alone: a track of pictures is not read.
    Audio,
}

/// The tracks the clean copy holds.
pub(crate) struct Movie {
    /// The unit of the edits.
    pub timescale: u32,
    /// The pictures of a video, or the sound of an audio file.
    pub main: Track,
    /// The sound of a video.
    /// Each rendition shares it with the original: its rows can take tens of
    /// megabytes.
    pub sound: Option<Arc<Track>>,
}

impl Movie {
    /// Every track, in the order of the copy.
    pub fn tracks(&self) -> impl Iterator<Item = &Track> {
        once(&self.main).chain(self.sound.as_deref())
    }

    pub fn tracks_mut(&mut self) -> impl Iterator<Item = &mut Track> {
        once(&mut self.main).chain(self.sound.as_mut().map(Arc::make_mut))
    }
}

/// The tracks, what the file holds beside them, and what only the hub judges.
pub(crate) struct Parsed {
    pub movie: Movie,
    /// Four-character types of boxes or tracks outside the allowlist.
    pub noted: Vec<Kind>,
    pub extra_video_tracks: u32,
    pub extra_audio_tracks: u32,
    pub disallowed_tracks: u32,
    pub average_bitrate_bps: u64,
    /// Where the payload of `mdat` starts.
    pub payload_start: u64,
    /// Every duration the file states.
    pub durations: Vec<Duration>,
    /// How long each track waits before its first sample.
    pub waits: Vec<Duration>,
}

/// The boxes of the file itself.
struct Top {
    moov: Vec<u8>,
    /// Where the payload of `mdat` lies.
    mdat: Range<u64>,
    noted: Noted,
}

pub(crate) fn parse_file(
    input: &(impl VideoInput + ?Sized),
    medium: Medium,
) -> Result<Parsed, Refusal> {
    parse_moov(&read_top(input)?, input.len(), medium)
}

/// Reads the headers of the file's boxes, and of their bodies only `moov`.
fn read_top(input: &(impl VideoInput + ?Sized)) -> Result<Top, Refusal> {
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
    Ok(Top { moov, mdat, noted })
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

/// The duration of the movie and the body of each `trak`.
fn read_movie<'a>(moov: &'a [u8], noted: &mut Noted) -> Result<(Duration, Vec<&'a [u8]>), Refusal> {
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
    Ok((track::read_mvhd(mvhd)?, traks))
}

fn parse_moov(top: &Top, file_len: u64, medium: Medium) -> Result<Parsed, Refusal> {
    let Top { moov, mdat, .. } = top;
    let mut noted = Noted(top.noted.0.clone());
    let (movie, traks) = read_movie(moov, &mut noted)?;

    let (mut video, mut audio) = (None, None);
    let (mut extra_video_tracks, mut extra_audio_tracks, mut disallowed_tracks) =
        (0u32, 0u32, 0u32);
    for trak in traks {
        let wants = track::Wants {
            video: medium == Medium::Video && video.is_none(),
            audio: audio.is_none(),
        };
        let (handler, track) = track::read(trak, movie.timescale, mdat, wants, &mut noted)?;
        match (track, &handler) {
            (Some(track), _) => match track.codec {
                Codec::Picture(_) => video = Some(track),
                Codec::Sound(_) => audio = Some(track),
            },
            (None, b"vide") if medium == Medium::Video => {
                extra_video_tracks = extra_video_tracks.saturating_add(1);
            }
            (None, b"soun") => extra_audio_tracks = extra_audio_tracks.saturating_add(1),
            (None, _) => {
                disallowed_tracks = disallowed_tracks.saturating_add(1);
                noted.add(handler);
            }
        }
    }
    let (main, sound) = match medium {
        Medium::Video => (video.ok_or(Refusal::NoVideoTrack)?, audio),
        Medium::Audio => (audio.ok_or(Refusal::NoAudioTrack)?, None),
    };
    let shortest = main.played.ticks.min(main.media.ticks);
    let average_bitrate_bps = u128::from(file_len)
        .saturating_mul(8)
        .saturating_mul(main.played.timescale.into())
        .checked_div(shortest.into())
        .and_then(|bits| u64::try_from(bits).ok())
        .unwrap_or(u64::MAX);

    let mut durations = vec![movie];
    let mut waits = Vec::new();
    let movie = Movie {
        timescale: movie.timescale,
        main,
        sound: sound.map(Arc::new),
    };
    for track in movie.tracks() {
        durations.extend([track.played, track.media]);
        durations.extend(&track.others);
        waits.push(Duration {
            ticks: track.edit.wait,
            timescale: movie.timescale,
        });
    }
    Ok(Parsed {
        movie,
        noted: noted.0,
        extra_video_tracks,
        extra_audio_tracks,
        disallowed_tracks,
        average_bitrate_bps,
        payload_start: mdat.start,
        durations,
        waits,
    })
}

impl Parsed {
    /// The description of a file read as [`Medium::Video`].
    pub fn video(self) -> Result<VideoDesc, Refusal> {
        let (track, sound) = (self.movie.main, self.movie.sound);
        let Codec::Picture(picture) = track.codec else {
            return Err(Refusal::NoVideoTrack);
        };
        let (mut syncs, mut gap, mut largest_gap) = (0u32, 0u64, 0);
        for sample in &track.samples {
            if sample.sync {
                syncs = syncs.saturating_add(1);
                gap = 0;
            }
            gap = gap.saturating_add(sample.size.into());
            largest_gap = largest_gap.max(gap);
        }
        let start = i64::from(track.edit.start);
        let hidden = |s: &Sample| s.shown().saturating_add(s.ticks.into()) <= start;
        let (display_width, display_height) = shown_size(&picture);
        Ok(VideoDesc {
            coded_width: picture.format.width,
            coded_height: picture.format.height,
            display_width,
            display_height,
            rotation: picture.rotation,
            duration_ticks: track.played.ticks,
            timescale: track.played.timescale,
            profile: picture.format.profile,
            level: picture.format.level,
            audio: sound.and_then(|track| match &track.codec {
                Codec::Sound(sound) => Some(sound.info),
                Codec::Picture(_) => None,
            }),
            hidden_start: track.samples.iter().any(hidden),
            sample_count: u32::try_from(track.samples.len()).unwrap_or(u32::MAX),
            sync_sample_count: syncs,
            average_bitrate_bps: self.average_bitrate_bps,
            largest_sync_gap_bytes: largest_gap,
            colour: picture.format.colour,
            non_allowlist_boxes: self.noted,
            extra_video_tracks: self.extra_video_tracks,
            extra_audio_tracks: self.extra_audio_tracks,
            disallowed_tracks: self.disallowed_tracks,
        })
    }

    /// The description of a file read as [`Medium::Audio`].
    pub fn audio(self) -> Result<AudioDesc, Refusal> {
        let track = self.movie.main;
        let Codec::Sound(sound) = track.codec else {
            return Err(Refusal::NoAudioTrack);
        };
        Ok(AudioDesc {
            sound: sound.info,
            duration_ticks: track.played.ticks,
            timescale: track.played.timescale,
            non_allowlist_boxes: self.noted,
            extra_audio_tracks: self.extra_audio_tracks,
            disallowed_tracks: self.disallowed_tracks,
        })
    }
}
