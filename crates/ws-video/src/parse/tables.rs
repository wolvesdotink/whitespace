//! The sample tables of one track. Every loop here runs over the rows of a
//! table, so its length is bounded by the size of `moov`.

use core::ops::Range;

use super::boxes::{Cursor, Rows, rows};
use crate::error::Refusal;

/// The bodies of a track's sample tables.
pub(crate) struct Tables<'a> {
    pub stts: &'a [u8],
    pub ctts: Option<&'a [u8]>,
    pub stsc: &'a [u8],
    pub stsz: &'a [u8],
    pub stco: Option<&'a [u8]>,
    pub co64: Option<&'a [u8]>,
}

/// What the sample tables of one track say.
pub(crate) struct Samples<'a> {
    pub sizes: Sizes<'a>,
    /// The sum of the sample durations.
    pub ticks: u64,
    /// Where each chunk lies in the file, in order and without overlap.
    pub chunks: Vec<Range<u64>>,
}

/// The sizes of the samples not taken yet, from `stsz`.
#[derive(Clone, Copy)]
pub(crate) struct Sizes<'a> {
    pub left: u32,
    /// The size of every sample; 0 when `each` lists them.
    uniform: u32,
    each: Rows<'a, 1>,
}

impl<'a> Sizes<'a> {
    fn read(body: &'a [u8]) -> Result<Self, Refusal> {
        let mut c = Cursor(body);
        c.version(0)?;
        let uniform = c.u32()?;
        let left = Cursor(c.0).u32()?;
        let each = if uniform == 0 {
            rows(c)?
        } else {
            c.u32()?;
            c.finish()?;
            &[]
        };
        Ok(Self {
            left,
            uniform,
            each,
        })
    }

    /// Takes the next `n` samples and returns their bytes together. A uniform
    /// size takes one step however large `n` is, because `n` is then bounded
    /// by no table.
    fn take(&mut self, n: u32) -> Result<u64, Refusal> {
        const TOO_MANY: Refusal = Refusal::Malformed("a table names more samples than stsz");
        self.left = self.left.checked_sub(n).ok_or(TOO_MANY)?;
        if self.uniform > 0 {
            return Ok(u64::from(n).saturating_mul(self.uniform.into()));
        }
        let n = usize::try_from(n).map_err(|_| TOO_MANY)?;
        let (taken, rest) = self.each.split_at_checked(n).ok_or(TOO_MANY)?;
        self.each = rest;
        Ok(taken.iter().fold(0, |sum, [size]| {
            sum.saturating_add(u32::from_be_bytes(*size).into())
        }))
    }
}

impl<'a> Samples<'a> {
    /// Reads the tables and holds them against each other and against the
    /// payload of `mdat`.
    pub fn read(tables: &Tables<'a>, mdat: &Range<u64>) -> Result<Self, Refusal> {
        let sizes = Sizes::read(tables.stsz)?;
        let ticks = run_ticks(tables.stts, 0, sizes.left)?;
        if let Some(ctts) = tables.ctts {
            run_ticks(ctts, 1, sizes.left)?;
        }
        let offsets: Vec<u64> = match (tables.stco, tables.co64) {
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
        let chunks = chunks(table(tables.stsc, 0)?, &offsets, sizes, mdat)?;
        Ok(Self {
            sizes,
            ticks,
            chunks,
        })
    }

    /// Reads `stss`: the number of sync samples, and the most bytes from one
    /// sync sample up to the next or to the end of the track.
    pub fn sync(&self, stss: &[u8]) -> Result<(u32, u64), Refusal> {
        const ORDER: Refusal = Refusal::Malformed("stss does not list samples in order from 1");
        let mut sizes = self.sizes;
        let (mut count, mut previous, mut gap) = (0u32, 1, 0);
        for [number] in table(stss, 0)? {
            let number = u32::from_be_bytes(*number);
            let step = number.checked_sub(previous).ok_or(ORDER)?;
            if (step == 0) != (count == 0) {
                return Err(ORDER);
            }
            gap = sizes.take(step)?.max(gap);
            previous = number;
            count = count.saturating_add(1);
        }
        if count == 0 || sizes.left == 0 {
            return Err(ORDER);
        }
        Ok((count, sizes.take(sizes.left)?.max(gap)))
    }
}

fn table<const N: usize>(body: &[u8], highest_version: u8) -> Result<Rows<'_, N>, Refusal> {
    let mut c = Cursor(body);
    c.version(highest_version)?;
    rows(c)
}

/// Reads `stts` or `ctts`, rows of a sample count and a value that holds for
/// each of them. The counts must add up to `samples`; returns the values
/// added up, which are ticks in `stts` and mean nothing in `ctts`.
fn run_ticks(body: &[u8], highest_version: u8, samples: u32) -> Result<u64, Refusal> {
    let (mut left, mut ticks) = (samples, 0u64);
    for [count, value] in table(body, highest_version)? {
        let (count, value) = (u32::from_be_bytes(*count), u32::from_be_bytes(*value));
        left = left
            .checked_sub(count)
            .ok_or(Refusal::Malformed("stts or ctts disagrees with stsz"))?;
        ticks = ticks.saturating_add(u64::from(count).saturating_mul(value.into()));
    }
    if left != 0 {
        return Err(Refusal::Malformed("stts or ctts disagrees with stsz"));
    }
    Ok(ticks)
}

/// The byte range of each chunk, in one pass over the offsets and the `stsc`
/// runs. All samples lie in a chunk, and all chunks in `mdat`.
fn chunks(
    stsc: Rows<'_, 3>,
    offsets: &[u64],
    mut sizes: Sizes<'_>,
    mdat: &Range<u64>,
) -> Result<Vec<Range<u64>>, Refusal> {
    let mut runs = stsc
        .iter()
        .map(|run| run.map(u32::from_be_bytes))
        .peekable();
    let mut samples = 0;
    let mut free = mdat.start;
    let mut chunks = Vec::with_capacity(offsets.len());
    for (number, start) in (1u32..).zip(offsets) {
        if let Some([_, per_chunk, entry]) = runs.next_if(|[first, ..]| *first == number) {
            if per_chunk == 0 || entry != 1 {
                return Err(Refusal::Malformed("a stsc run without samples or entry"));
            }
            samples = per_chunk;
        }
        if samples == 0 {
            return Err(Refusal::Malformed("stsc does not start at chunk 1"));
        }
        let end = start.saturating_add(sizes.take(samples)?);
        if *start < mdat.start || end > mdat.end {
            return Err(Refusal::Malformed("a chunk lies outside mdat"));
        }
        if *start < free {
            return Err(Refusal::Malformed("chunks out of order or overlapping"));
        }
        free = end;
        chunks.push(*start..end);
    }
    if runs.next().is_some() {
        return Err(Refusal::Malformed(
            "stsc runs out of order or past the chunks",
        ));
    }
    if sizes.left != 0 {
        return Err(Refusal::Malformed("samples outside every chunk"));
    }
    Ok(chunks)
}

/// Refuses an `mdat` whose payload is not the chunks of all tracks end to
/// end: bytes between them would be stored and served, and seen by nobody.
pub(crate) fn check_cover(mut chunks: Vec<Range<u64>>, mdat: &Range<u64>) -> Result<(), Refusal> {
    chunks.sort_by_key(|chunk| (chunk.start, chunk.end));
    let mut free = mdat.start;
    for chunk in chunks {
        if chunk.start < free {
            return Err(Refusal::Malformed("chunks of two tracks overlap"));
        }
        if chunk.start > free {
            return Err(Refusal::Malformed("mdat holds bytes outside the samples"));
        }
        free = chunk.end;
    }
    if free != mdat.end {
        return Err(Refusal::Malformed("mdat holds bytes outside the samples"));
    }
    Ok(())
}
