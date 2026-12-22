//! One `trak`: its times, its rotation, its sample tables and its codec.

use core::ops::Range;

use super::boxes::{Cursor, Kind, Noted, only_entry, rows, walk};
use super::tables::{Samples, Tables};
use super::{aac, avc};
use crate::error::Refusal;
use crate::{AudioInfo, Rotation};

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

/// What the tables of a video or an audio track say.
pub(crate) struct Track {
    /// The sum of the sample durations.
    pub played: Duration,
    /// The duration `mdhd` states.
    pub media: Duration,
    /// Every other duration of the track.
    pub others: Vec<Duration>,
    /// How long an empty edit makes the track wait at the start.
    pub wait: Option<Duration>,
    pub sample_count: u32,
    pub chunks: Vec<Range<u64>>,
}

/// What only a video track has.
pub(crate) struct Picture {
    pub rotation: Rotation,
    pub format: avc::Format,
    pub sync_sample_count: u32,
    pub largest_sync_gap_bytes: u64,
}

pub(crate) enum Stream {
    Video(Track, Picture),
    Audio(Track, AudioInfo),
    /// A track with another handler, of which nothing else is read.
    Other(Kind),
}

/// Reads one `trak`. `movie_timescale` is the unit of `tkhd` and `elst`.
pub(crate) fn read(
    trak: &[u8],
    movie_timescale: u32,
    mdat: &Range<u64>,
    noted: &mut Noted,
) -> Result<Stream, Refusal> {
    let ([tkhd, mdia], [edts]) = walk(trak, [b"tkhd", b"mdia"], [b"edts"], noted)?;
    let ([mdhd, hdlr, minf], []) = walk(mdia, [b"mdhd", b"hdlr", b"minf"], [], noted)?;
    let handler = read_hdlr(hdlr)?;
    let (header, header_len) = match &handler {
        b"vide" => (b"vmhd", 8),
        b"soun" => (b"smhd", 4),
        _ => return Ok(Stream::Other(handler)),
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
    let samples = Samples::read(
        &Tables {
            stts,
            ctts,
            stsc,
            stsz,
            stco,
            co64,
        },
        mdat,
    )?;

    let (header, rotation) = read_tkhd(tkhd, movie_timescale)?;
    let media = read_mdhd(mdhd)?;
    let played = Duration::new(samples.ticks, media.timescale)?;
    let mut others = vec![header];
    let mut wait = None;
    if let Some(edts) = edts {
        let ([elst], []) = walk(edts, [b"elst"], [], noted)?;
        wait = read_elst(elst, movie_timescale, played, &mut others)?;
    }
    let track = |samples: Samples<'_>| Track {
        played,
        media,
        others,
        wait,
        sample_count: samples.sizes.left,
        chunks: samples.chunks,
    };

    if handler == *b"soun" {
        if stss.is_some() {
            noted.add(*b"stss");
        }
        return Ok(Stream::Audio(track(samples), aac::read_stsd(stsd, noted)?));
    }
    let stss = stss.ok_or(Refusal::Malformed("missing required box"))?;
    let (sync_sample_count, largest_sync_gap_bytes) = samples.sync(stss)?;
    let picture = Picture {
        rotation,
        format: avc::read_stsd(stsd, noted)?,
        sync_sample_count,
        largest_sync_gap_bytes,
    };
    Ok(Stream::Video(track(samples), picture))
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

fn read_mdhd(body: &[u8]) -> Result<Duration, Refusal> {
    let mut c = Cursor(body);
    let duration = read_times(&mut c)?;
    c.bytes(4)?; // language, predefined
    c.finish()?;
    Ok(duration)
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
/// left of `played` where it starts. Returns the empty edit.
fn read_elst(
    body: &[u8],
    movie_timescale: u32,
    played: Duration,
    durations: &mut Vec<Duration>,
) -> Result<Option<Duration>, Refusal> {
    let mut c = Cursor(body);
    let version = c.version(1)?;
    let count = if version == 0 {
        rows::<3>(c)?.len()
    } else {
        rows::<5>(c)?.len()
    };
    c.u32()?;
    let (mut whole, mut wait) = (0u64, None);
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
        let media = start <= i32::MAX.unsigned_abs().into();
        if rate != 0x0001_0000 || !(left == 0 && media || left == 1 && start == empty) {
            return Err(Refusal::UnsupportedEditList);
        }
        let lasts = Duration::new(ticks, movie_timescale)?;
        if media {
            let rest = played.ticks.saturating_sub(start);
            durations.push(lasts);
            durations.push(Duration::new(whole, movie_timescale)?);
            durations.push(Duration::new(rest, played.timescale)?);
        } else {
            wait = Some(lasts);
        }
    }
    Ok(wait)
}
