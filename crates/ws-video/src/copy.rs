//! The clean copy: what of a file it keeps, in which order, and where from.
//!
//! [`plan`] is a function of the parsed file alone, and the plan of a clean
//! copy is that copy again. So the copy is written from the plan, and the hub
//! compares a file with its own plan instead of holding a list of rules.

use core::mem::{replace, take};
use core::ops::Range;
use std::io::Write;

use crate::error::Refusal;
use crate::parse::{Codec, Movie, Sample, Track, read_at};
use crate::units::{Kept, Walk};
use crate::{VideoInput, moov};

/// How many bytes of `mdat` are in memory at once.
const BUFFER_BYTES: usize = 64 * 1024;

/// How many chunks a track has for each second: a player reads each track at
/// most half a second ahead of the other.
const CHUNKS_PER_SECOND: i64 = 2;

/// Samples of one track that follow each other in the file.
pub(crate) struct Chunk<'a> {
    /// The number of the track in the copy, from 1.
    pub track: u32,
    codec: &'a Codec,
    /// Which half second they are in.
    slot: Option<i64>,
    /// Where its bytes start in the payload of `mdat`.
    pub offset: u64,
    pub samples: &'a [Sample],
}

/// A clean copy that is not written yet.
///
/// As a [`VideoInput`] it reads up to the header of `mdat`, which is all the
/// parser looks at.
pub(crate) struct Plan<'a> {
    /// Every byte before the samples.
    head: Vec<u8>,
    /// The samples in the order of the copy.
    chunks: Vec<Chunk<'a>>,
    /// How the first track is decoded.
    main: &'a Codec,
    len: u64,
}

/// Cuts the tracks of a parsed file and plans the copy of what is left, with
/// the sizes and the sync samples the tracks state.
pub(crate) fn plan(movie: &mut Movie) -> Result<Plan<'_>, Refusal> {
    let timescale = movie.timescale;
    for track in movie.tracks_mut() {
        let lead = match track.codec {
            Codec::Picture(_) => 0,
            // The decoder of AAC needs the frame before the first one heard.
            Codec::Sound(_) => 1,
        };
        cut(track, timescale, lead)?;
    }
    let (chunks, payload) = lay_out(movie);
    // The size of the head does not depend on the offsets in it.
    let start = moov::head(movie, &chunks, 0, payload)?.len() as u64;
    let head = moov::head(movie, &chunks, start, payload)?;

    Ok(Plan {
        head,
        chunks,
        main: &movie.main.codec,
        len: start.saturating_add(payload),
    })
}

/// Leaves of a track what its edit shows and what a decoder needs for that:
/// the samples from the last sync sample at or before the start, and `lead`
/// more, up to the last one in decoding order that is shown before the end.
pub(crate) fn cut<C>(
    track: &mut Track<C>,
    movie_timescale: u32,
    lead: usize,
) -> Result<(), Refusal> {
    const NOTHING: Refusal = Refusal::Malformed("the edit shows no sample");
    let (timescale, start) = (track.played.timescale, i64::from(track.edit.start));
    // Rounding down here and up below gives the same edit when the copy is
    // read again.
    let lasts = rescale(track.edit.lasts, movie_timescale, timescale, false);
    let end = start.saturating_add_unsigned(lasts);
    let last = track.samples.iter().rposition(|s| s.shown() < end);
    track
        .samples
        .truncate(last.ok_or(NOTHING)?.saturating_add(1));
    let first = track
        .samples
        .iter()
        .rposition(|s| s.sync && s.shown() <= start)
        .unwrap_or(0)
        .saturating_sub(lead);
    let kept = || track.samples.iter().skip(first);

    // Times count from the first sample kept, and no sample is shown before
    // it is decoded.
    let time = kept().next().map_or(0, |s| s.time);
    let shift = kept().map(|s| s.shift).min().unwrap_or(0).min(0);
    let zero = time.saturating_add(shift.into());
    // A last sample of no length is still shown.
    let shown_to = kept().map(|s| s.shown().saturating_add(s.ticks.max(1).into()));
    let lasts = shown_to.max().unwrap_or(0).min(end).saturating_sub(start);
    let lasts = u64::try_from(lasts).ok().filter(|lasts| *lasts > 0);
    let samples = kept()
        .map(|s| {
            Some(Sample {
                time: s.time.saturating_sub(time),
                shift: s.shift.checked_sub(shift)?,
                ..*s
            })
        })
        .collect::<Option<_>>();

    track.samples = samples.ok_or(Refusal::Malformed("a ctts offset over 32 bits"))?;
    track.edit.lasts = rescale(lasts.ok_or(NOTHING)?, timescale, movie_timescale, true);
    track.edit.start = u32::try_from(start.saturating_sub(zero))
        .ok()
        .filter(|start| *start <= i32::MAX.unsigned_abs())
        .ok_or(Refusal::UnsupportedEditList)?;
    Ok(())
}

/// Ticks of one timescale in another, rounded down or up to a whole one.
/// Neither timescale is 0: [`crate::parse::Duration`] refuses it.
pub(crate) fn rescale(ticks: u64, from: u32, to: u32, up: bool) -> u64 {
    let more = if up { from.saturating_sub(1) } else { 0 };
    u128::from(ticks)
        .saturating_mul(to.into())
        .saturating_add(more.into())
        .checked_div(from.into())
        .and_then(|ticks| u64::try_from(ticks).ok())
        .unwrap_or(u64::MAX)
}

/// Puts the samples of every track into chunks in the order a player needs
/// them, the video of each half second before its sound. Returns the chunks
/// and how many bytes they hold.
fn lay_out(movie: &Movie) -> (Vec<Chunk<'_>>, u64) {
    let mut chunks = Vec::new();
    for (number, track) in (1..).zip(movie.tracks()) {
        let slot = |sample: &Sample| {
            let slots = sample.time.saturating_mul(CHUNKS_PER_SECOND);
            slots.checked_div(track.played.timescale.into())
        };
        for samples in track.samples.chunk_by(|a, b| slot(a) == slot(b)) {
            let slot = samples.first().and_then(slot);
            chunks.push(Chunk {
                track: number,
                codec: &track.codec,
                slot,
                offset: 0,
                samples,
            });
        }
    }
    // The sort is stable: the video stays before the sound of its slot.
    chunks.sort_by_key(|chunk| chunk.slot);
    let mut payload = 0u64;
    for chunk in &mut chunks {
        chunk.offset = payload;
        let sizes = chunk.samples.iter().map(|s| u64::from(s.size));
        payload = sizes.fold(payload, u64::saturating_add);
    }
    (chunks, payload)
}

impl Plan<'_> {
    /// Whether `input` is this copy, up to what the samples hold. Its samples
    /// start at `payload_start`, and nothing from there on is read.
    pub fn is(
        &self,
        input: &(impl VideoInput + ?Sized),
        payload_start: u64,
    ) -> Result<bool, Refusal> {
        if self.len != input.len() || u64::try_from(self.head.len()) != Ok(payload_start) {
            return Ok(false);
        }
        let mut head = vec![0; self.head.len()];
        read_at(input, 0, &mut head)?;
        Ok(head == self.head)
    }

    /// Writes the copy of `input`, the file this plan was made of.
    pub fn write<W: Write + ?Sized>(
        &self,
        input: &(impl VideoInput + ?Sized),
        out: &mut W,
    ) -> Result<(), Refusal> {
        let failed = |error: std::io::Error| Refusal::Io(error.to_string());
        out.write_all(&self.head).map_err(failed)?;
        let mut buffer = Vec::new();
        let mut copy =
            |part, out: &mut W| copy_bytes(input, part, &mut buffer, out).map_err(failed);
        // Parts of the source that touch are copied as one.
        let mut waiting = 0..0;
        let mut keep = |kept: Kept<'_>| match kept {
            Kept::Source(part) if part.start == waiting.end => {
                waiting.end = part.end;
                Ok(())
            }
            Kept::Source(part) => copy(replace(&mut waiting, part), out),
            Kept::Written(bytes) => {
                copy(take(&mut waiting), out)?;
                out.write_all(bytes).map_err(failed)
            }
        };
        let mut walk = Walk::new(input, self.main);
        for chunk in &self.chunks {
            for sample in chunk.samples {
                match chunk.codec {
                    // Only the filter makes the two differ.
                    Codec::Picture(_) if sample.size == sample.source_size => {
                        keep(Kept::Source(sample.source()))?;
                    }
                    codec @ (Codec::Picture(_) | Codec::Sound(_)) => {
                        walk.sample(codec, sample, &mut keep)?;
                    }
                }
            }
        }
        copy(waiting, out)?;
        out.flush().map_err(failed)
    }
}

/// Copies these bytes of `input` to `out`, of which `buffer` holds at most
/// [`BUFFER_BYTES`] at once.
pub(crate) fn copy_bytes(
    input: &(impl VideoInput + ?Sized),
    part: Range<u64>,
    buffer: &mut Vec<u8>,
    out: &mut (impl Write + ?Sized),
) -> std::io::Result<()> {
    for at in part.clone().step_by(BUFFER_BYTES) {
        let left = usize::try_from(part.end.saturating_sub(at)).unwrap_or(BUFFER_BYTES);
        buffer.resize(left.min(BUFFER_BYTES), 0);
        input.read_at(at, buffer)?;
        out.write_all(buffer)?;
    }
    Ok(())
}

impl VideoInput for Plan<'_> {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), std::io::Error> {
        self.head.read_at(offset, buf)
    }

    fn len(&self) -> u64 {
        self.len
    }
}
