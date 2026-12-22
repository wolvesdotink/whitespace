//! The sample tables of one track, read into one [`Sample`] each. Every loop
//! here runs over the rows of a table, whose length `moov` bounds, or over
//! the samples, of which there are at most [`MAX_SAMPLES`].

use core::iter::repeat_n;
use core::ops::Range;

use super::boxes::{Cursor, Rows, rows};
use crate::MAX_MOOV_BYTES;
use crate::error::{Limit, Refusal};

/// The most samples of a track: the clean copy lists the size of each in 4
/// bytes of a `moov` that is no larger than this allows.
const MAX_SAMPLES: usize = MAX_MOOV_BYTES / 4;

/// One sample of a track.
#[derive(Clone, Copy)]
pub(crate) struct Sample {
    /// Where its bytes start in the file that is read.
    pub at: u64,
    /// How many bytes it has there.
    pub source_size: u32,
    /// How many bytes it has in the copy.
    pub size: u32,
    /// When it is decoded: the durations of the samples before it added up,
    /// below 2^52.
    pub time: i64,
    /// How long it lasts.
    pub ticks: u32,
    /// How long after its decoding it is shown.
    pub shift: i32,
    /// Whether decoding can start here.
    pub sync: bool,
}

impl Sample {
    /// Its bytes in the file that is read.
    pub fn source(&self) -> Range<u64> {
        self.at..self.at.saturating_add(self.source_size.into())
    }

    /// When it is shown.
    pub fn shown(&self) -> i64 {
        self.time.saturating_add(self.shift.into())
    }

    /// When the next sample is decoded.
    pub fn end(&self) -> i64 {
        self.time.saturating_add(self.ticks.into())
    }
}

/// The bodies of a track's sample tables.
pub(crate) struct Tables<'a> {
    pub stts: &'a [u8],
    pub ctts: Option<&'a [u8]>,
    pub stsc: &'a [u8],
    pub stsz: &'a [u8],
    pub stco: Option<&'a [u8]>,
    pub co64: Option<&'a [u8]>,
    /// `None` for a track of which each sample is a sync sample.
    pub stss: Option<&'a [u8]>,
}

impl Tables<'_> {
    /// Reads the tables and holds them against each other and against the
    /// payload of `mdat`.
    pub fn samples(&self, mdat: &Range<u64>) -> Result<Vec<Sample>, Refusal> {
        const DISAGREE: Refusal = Refusal::Malformed("stts or ctts disagrees with stsz");
        let sizes = sizes(self.stsz)?;
        let mut ticks = values(table(self.stts, 0)?);
        let (shifts, unshifted) = match self.ctts {
            Some(ctts) => (table(ctts, 1)?, 0),
            None => (Rows::default(), sizes.len()),
        };
        let mut shifts = values(shifts).chain(repeat_n(0, unshifted));
        let mut samples = Vec::with_capacity(sizes.len());
        let mut time = 0;
        for size in sizes {
            let (ticks, shift) = ticks.next().zip(shifts.next()).ok_or(DISAGREE)?;
            let sample = Sample {
                at: 0,
                source_size: size,
                size,
                time,
                ticks,
                // QuickTime files hold negative numbers in version 0 too.
                shift: i32::from_be_bytes(shift.to_be_bytes()),
                sync: self.stss.is_none(),
            };
            time = sample.end();
            samples.push(sample);
        }
        if ticks.next().or(shifts.next()).is_some() {
            return Err(DISAGREE);
        }
        let offsets: Vec<u64> = match (self.stco, self.co64) {
            (Some(stco), None) => table::<1>(stco, 0)?
                .iter()
                .map(|[offset]| u32::from_be_bytes(*offset).into())
                .collect(),
            (None, Some(co64)) => table::<2>(co64, 0)?
                .iter()
                .map(|row| {
                    row.as_flattened()
                        .iter()
                        .fold(0, |v, b| v << 8 | u64::from(*b))
                })
                .collect(),
            _ => return Err(Refusal::Malformed("not exactly one of stco and co64")),
        };
        place(&mut samples, table(self.stsc, 0)?, &offsets, mdat)?;
        if let Some(stss) = self.stss {
            mark_sync(&mut samples, stss)?;
        }
        Ok(samples)
    }
}

fn sizes(stsz: &[u8]) -> Result<Vec<u32>, Refusal> {
    let mut c = Cursor(stsz);
    c.version(0)?;
    let uniform = c.u32()?;
    if uniform == 0 {
        let rows = rows(c)?.iter();
        return Ok(rows.map(|[size]| u32::from_be_bytes(*size)).collect());
    }
    let count = usize::try_from(c.u32()?)
        .ok()
        .filter(|count| *count <= MAX_SAMPLES)
        .ok_or(Refusal::OverLimit(Limit::MoovSize))?;
    c.finish()?;
    Ok(vec![uniform; count])
}

fn table<const N: usize>(body: &[u8], highest_version: u8) -> Result<Rows<'_, N>, Refusal> {
    let mut c = Cursor(body);
    c.version(highest_version)?;
    rows(c)
}

/// The value of each sample from the rows of `stts` or `ctts`, which hold a
/// sample count and a value.
fn values(rows: Rows<'_, 2>) -> impl Iterator<Item = u32> {
    rows.iter()
        .map(|row| row.map(u32::from_be_bytes))
        .flat_map(|[count, value]| (0..count).map(move |_| value))
}

/// Finds the bytes of each sample, in one pass over the chunk offsets and the
/// `stsc` runs. All samples lie in a chunk, and all chunks in `mdat`, in order
/// and without overlap.
fn place(
    mut samples: &mut [Sample],
    stsc: Rows<'_, 3>,
    offsets: &[u64],
    mdat: &Range<u64>,
) -> Result<(), Refusal> {
    let mut runs = stsc
        .iter()
        .map(|run| run.map(u32::from_be_bytes))
        .peekable();
    let mut count = 0;
    let mut free = mdat.start;
    for (number, start) in (1u32..).zip(offsets) {
        if let Some([_, per_chunk, entry]) = runs.next_if(|[first, ..]| *first == number) {
            if per_chunk == 0 || entry != 1 {
                return Err(Refusal::Malformed("a stsc run without samples or entry"));
            }
            count = per_chunk;
        }
        if count == 0 {
            return Err(Refusal::Malformed("stsc does not start at chunk 1"));
        }
        let (chunk, rest) = usize::try_from(count)
            .ok()
            .and_then(|count| samples.split_at_mut_checked(count))
            .ok_or(Refusal::Malformed("a table names more samples than stsz"))?;
        samples = rest;
        let mut end = *start;
        for sample in chunk {
            sample.at = end;
            end = sample.source().end;
        }
        if *start < mdat.start || end > mdat.end {
            return Err(Refusal::Malformed("a chunk lies outside mdat"));
        }
        if *start < free {
            return Err(Refusal::Malformed("chunks out of order or overlapping"));
        }
        free = end;
    }
    if runs.next().is_some() {
        return Err(Refusal::Malformed(
            "stsc runs out of order or past the chunks",
        ));
    }
    if !samples.is_empty() {
        return Err(Refusal::Malformed("samples outside every chunk"));
    }
    Ok(())
}

fn mark_sync(samples: &mut [Sample], stss: &[u8]) -> Result<(), Refusal> {
    const ORDER: Refusal = Refusal::Malformed("stss does not list samples in order from 1");
    let mut last = 0;
    for [number] in table(stss, 0)? {
        let number = u32::from_be_bytes(*number);
        if number <= last || (last == 0 && number != 1) {
            return Err(ORDER);
        }
        last = number;
        usize::try_from(number)
            .ok()
            .and_then(|number| samples.get_mut(number.checked_sub(1)?))
            .ok_or(ORDER)?
            .sync = true;
    }
    if last == 0 { Err(ORDER) } else { Ok(()) }
}
