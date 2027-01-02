//! One `trak`: its times, its rotation, its sample tables and its codec.

use core::ops::Range;

use super::boxes::{Cursor, Kind, Noted, only_entry, rows, walk};
use super::tables::{Sample, Tables};
use super::{aac, avc};
use crate::Rotation;
use crate::error::Refusal;

/// A stated length of time: neither its ticks nor its ticks per second are 0.
#[derive(Clone, Copy)]
pub(crate) struct Duration {
    pub ticks: u64,
    pub timescale: u32,
}

impl Duration {
    pub fn new(ticks: u64, timescale: u32) -> Result<Self, Refusal> {
        if ticks == 0 || timescale == 0 {
            return Err(Refusal::Malformed("a duration or a timescale is zero"));
        }
        Ok(Self { ticks, timescale })
    }

    pub fn exceeds(self, seconds: u32) -> bool {
        u128::from(self.ticks) > u128::from(seconds).saturating_mul(self.timescale.into())
    }

    /// Whether the two are at most one second apart.
    pub fn agrees_with(self, other: Self) -> bool {
        let (a, b) = (u128::from(self.timescale), u128::from(other.timescale));
        let ours = b.saturating_mul(self.ticks.into());
        let theirs = a.saturating_mul(other.ticks.into());
        ours.abs_diff(theirs) <= a.saturating_mul(b)
    }
}

/// What the tables of a video or an audio track say. `C` is how a player
/// decodes it, or what stands for that before somebody read it.
#[derive(Clone)]
pub(crate) struct Track<C = Codec> {
    /// The sum of the sample durations.
    pub played: Duration,
    /// The duration `mdhd` states.
    pub media: Duration,
    /// Every other duration of the track.
    pub others: Vec<Duration>,
    /// The language code of `mdhd`.
    pub language: u16,
    pub edit: Edit,
    pub samples: Vec<Sample>,
    pub codec: C,
}

impl<C> Track<C> {
    /// The track with what `read` makes of its codec.
    pub fn with<D>(self, read: impl FnOnce(C) -> Result<D, Refusal>) -> Result<Track<D>, Refusal> {
        Ok(Track {
            played: self.played,
            media: self.media,
            others: self.others,
            language: self.language,
            edit: self.edit,
            samples: self.samples,
            codec: read(self.codec)?,
        })
    }
}

/// The codec of a track as the file states it, not read yet.
pub(crate) struct Stated<'a> {
    pub rotation: Rotation,
    pub stsd: &'a [u8],
}

/// How a player decodes a track.
#[derive(Clone)]
pub(crate) enum Codec {
    Picture(Picture),
    Sound(aac::Sound),
}

/// What the edit list of a track says.
#[derive(Clone)]
pub(crate) struct Edit {
    /// How long an empty edit makes the track wait, in ticks of the movie.
    pub wait: u64,
    /// When the track then starts, in its own ticks.
    pub start: u32,
    /// How long it plays, in ticks of the movie.
    pub lasts: u64,
}

impl Edit {
    /// What a track without an edit list plays: all of it.
    const WHOLE: Self = Self {
        wait: 0,
        start: 0,
        lasts: u64::MAX,
    };
}

/// What only a video track has.
#[derive(Clone)]
pub(crate) struct Picture {
    pub rotation: Rotation,
    pub format: avc::Format,
}

/// The kinds of track to read.
#[derive(Clone, Copy)]
pub(crate) struct Wants {
    pub video: bool,
    pub audio: bool,
}

/// Reads one `trak`: its handler, and the track if it is of a kind that
/// `wants` names, with a codec of the clean copy.
pub(crate) fn read(
    trak: &[u8],
    movie_timescale: u32,
    mdat: &Range<u64>,
    wants: Wants,
    noted: &mut Noted,
) -> Result<(Kind, Option<Track>), Refusal> {
    let (handler, track) = open(trak, movie_timescale, mdat, wants, noted)?;
    let codec = |Stated { rotation, stsd }: Stated<'_>| {
        Ok(if handler == *b"vide" {
            let format = avc::read_stsd(stsd, noted)?;
            Codec::Picture(Picture { rotation, format })
        } else {
            Codec::Sound(aac::read_stsd(stsd, noted)?)
        })
    };
    let track = track.map(|track| track.with(codec)).transpose()?;
    Ok((handler, track))
}

/// [`read`] for a track of any codec. `movie_timescale` is the unit of `tkhd`
/// and `elst`. A caller wants no second track of a kind: with every one read, a small
/// `moov` of many tracks with large tables could keep the hub busy for minutes.
pub(crate) fn open<'a>(
    trak: &'a [u8],
    movie_timescale: u32,
    mdat: &Range<u64>,
    wants: Wants,
    noted: &mut Noted,
) -> Result<(Kind, Option<Track<Stated<'a>>>), Refusal> {
    let ([tkhd, mdia], [edts]) = walk(trak, [b"tkhd", b"mdia"], [b"edts"], noted)?;
    let ([mdhd, hdlr, minf], []) = walk(mdia, [b"mdhd", b"hdlr", b"minf"], [], noted)?;
    let handler = read_hdlr(hdlr)?;
    let (header, header_len) = match &handler {
        b"vide" if wants.video => (b"vmhd", 8),
        b"soun" if wants.audio => (b"smhd", 4),
        _ => return Ok((handler, None)),
    };
    let ([header, dinf, stbl], []) = walk(minf, [header, b"dinf", b"stbl"], [], noted)?;
    let mut c = Cursor(header);
    c.version(0)?;
    c.bytes(header_len)?;
    c.finish()?;
    let ([dref], []) = walk(dinf, [b"dref"], [], noted)?;
    // Version 0 and flag 1: the samples are in this file.
    if only_entry(dref)? != (*b"url ", &[0, 0, 0, 1]) {
        return Err(Refusal::Malformed("dref does not point at this file"));
    }

    let ([stsd, stts, stsc, stsz], [ctts, stco, co64, stss]) = walk(
        stbl,
        [b"stsd", b"stts", b"stsc", b"stsz"],
        [b"ctts", b"stco", b"co64", b"stss"],
        noted,
    )?;
    let video = handler == *b"vide";
    if video && stss.is_none() {
        return Err(Refusal::Malformed("missing required box"));
    }
    if !video && stss.is_some() {
        noted.add(*b"stss");
    }
    let samples = Tables {
        stts,
        ctts,
        stsc,
        stsz,
        stco,
        co64,
        stss: stss.filter(|_| video),
    }
    .samples(mdat)?;

    let (header, rotation) = read_tkhd(tkhd, movie_timescale)?;
    let (media, language) = read_mdhd(mdhd)?;
    let ticks = samples.last().map_or(0, Sample::end);
    let played = Duration::new(ticks.unsigned_abs(), media.timescale)?;
    let mut others = vec![header];
    let mut edit = Edit::WHOLE;
    if let Some(edts) = edts {
        let ([elst], []) = walk(edts, [b"elst"], [], noted)?;
        edit = read_elst(elst, movie_timescale, played, &mut others)?;
    }
    let track = Track {
        played,
        media,
        others,
        language,
        edit,
        samples,
        codec: Stated { rotation, stsd },
    };
    Ok((handler, Some(track)))
}

/// Reads `mvhd`. Its matrix turns every track, so it must turn nothing.
pub(crate) fn read_mvhd(body: &[u8]) -> Result<Duration, Refusal> {
    let mut c = Cursor(body);
    let duration = read_times(&mut c)?;
    c.bytes(16)?; // rate, volume, reserved
    if read_matrix(&mut c)? != Rotation::None {
        return Err(Refusal::UnsupportedRotation);
    }
    c.bytes(28)?; // predefined, next track id
    c.finish()?;
    Ok(duration)
}

fn read_mdhd(body: &[u8]) -> Result<(Duration, u16), Refusal> {
    let mut c = Cursor(body);
    let duration = read_times(&mut c)?;
    let language = c.u16()?;
    c.bytes(2)?; // predefined
    c.finish()?;
    Ok((duration, language))
}

/// The fields `mvhd` and `mdhd` both start with.
fn read_times(c: &mut Cursor<'_>) -> Result<Duration, Refusal> {
    let version = c.version(1)?;
    c.long(version)?; // creation time
    c.long(version)?; // modification time
    let timescale = c.u32()?;
    Duration::new(c.long(version)?, timescale)
}

fn read_tkhd(body: &[u8], movie_timescale: u32) -> Result<(Duration, Rotation), Refusal> {
    let mut c = Cursor(body);
    let version = c.version(1)?;
    c.long(version)?; // creation time
    c.long(version)?; // modification time
    c.bytes(8)?; // track id, reserved
    let duration = Duration::new(c.long(version)?, movie_timescale)?;
    c.bytes(16)?; // reserved, layer, group, volume, reserved
    let rotation = read_matrix(&mut c)?;
    c.bytes(8)?; // width, height
    c.finish()?;
    Ok((duration, rotation))
}

fn read_matrix(c: &mut Cursor<'_>) -> Result<Rotation, Refusal> {
    const ONE: u32 = 0x0001_0000;
    const NEG: u32 = 0xFFFF_0000;
    let mut matrix = [0; 9];
    for field in &mut matrix {
        *field = c.u32()?;
    }
    let [a, b, u, c, d, v, _, _, w] = matrix;
    match ([a, b, c, d], [u, v, w]) {
        ([ONE, 0, 0, ONE], [0, 0, 0x4000_0000]) => Ok(Rotation::None),
        ([0, ONE, NEG, 0], [0, 0, 0x4000_0000]) => Ok(Rotation::Cw90),
        ([NEG, 0, 0, NEG], [0, 0, 0x4000_0000]) => Ok(Rotation::Cw180),
        ([0, NEG, ONE, 0], [0, 0, 0x4000_0000]) => Ok(Rotation::Cw270),
        _ => Err(Refusal::UnsupportedRotation),
    }
}

/// Reads `hdlr`: the handler, then one name, ended by a zero byte (MP4) or
/// after its length (QuickTime). What the name says is not judged.
fn read_hdlr(body: &[u8]) -> Result<Kind, Refusal> {
    let mut c = Cursor(body);
    c.version(0)?;
    c.bytes(4)?;
    let handler = c.array()?;
    c.bytes(12)?;
    let ended = c.0.iter().position(|byte| *byte == 0) == c.0.len().checked_sub(1);
    let counted = matches!(c.0, [len, name @ ..] if usize::from(*len) == name.len());
    if ended || counted {
        Ok(handler)
    } else {
        Err(Refusal::Malformed("hdlr holds more than one name"))
    }
}

/// Reads `elst`: no edit, one media edit, or an empty edit and a media edit.
/// Adds how long the edits last, how long the media edit does, and what is
/// left of `played` where it starts.
fn read_elst(
    body: &[u8],
    movie_timescale: u32,
    played: Duration,
    durations: &mut Vec<Duration>,
) -> Result<Edit, Refusal> {
    let mut c = Cursor(body);
    let version = c.version(1)?;
    let count = if version == 0 {
        rows::<3>(c)?.len()
    } else {
        rows::<5>(c)?.len()
    };
    c.u32()?;
    let (mut whole, mut edit) = (0u64, Edit::WHOLE);
    for left in (0..count).rev() {
        let ticks = c.long(version)?;
        let start = c.long(version)?;
        let rate = c.u32()?;
        whole = whole.saturating_add(ticks);
        let empty = if version == 0 {
            u32::MAX.into()
        } else {
            u64::MAX
        };
        let media = u32::try_from(start)
            .ok()
            .filter(|start| *start <= i32::MAX.unsigned_abs());
        let lasts = match (left, media) {
            _ if rate != 0x0001_0000 => return Err(Refusal::UnsupportedEditList),
            (0, Some(start)) => {
                edit.start = start;
                edit.lasts = ticks;
                Duration::new(ticks, movie_timescale)?
            }
            (1, None) if start == empty => {
                edit.wait = Duration::new(ticks, movie_timescale)?.ticks;
                continue;
            }
            _ => return Err(Refusal::UnsupportedEditList),
        };
        let rest = played.ticks.saturating_sub(edit.start.into());
        durations.push(lasts);
        durations.push(Duration::new(whole, movie_timescale)?);
        durations.push(Duration::new(rest, played.timescale)?);
    }
    Ok(edit)
}
