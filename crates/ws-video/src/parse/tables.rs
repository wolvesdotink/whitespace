//! Sample table readers and validation.
//!
//! Each loop is bounded:
//! - `read_stsz`: iterates `count` entries, each 4 bytes; bounded by
//!   `check_table` (`count * 4 == remaining`, moov <= 4 MiB).
//! - `read_stts`: iterates `count` entries, each 8 bytes; same bound.
//! - `read_stsc`: iterates `count` entries, each 12 bytes; same bound.
//! - `read_chunks`: iterates `count` entries, each 4 or 8 bytes; same bound.
//! - `compute_chunk_ranges`: iterates chunks (bounded by chunk count);
//!   the `stsc` cursor advances at most `stsc_count` times total,
//!   giving O(chunks + stsc_count).
//! - `compute_sync_gap`: iterates `count` stss entries (bounded by
//!   `check_table`). For uniform stsz the gap between two sync samples
//!   is computed in O(1) by multiplication.
//! - `validate_stss`: iterates `count` entries; same bound.

use super::{Cursor, check_table, full_box_header};
use crate::error::Refusal;

// -- sample sizes ------------------------------------------------------------

/// Uniform or per-sample sizes from `stsz`.
pub(crate) enum SampleSizes {
    /// All samples have the same size.
    Uniform { size: u32, count: u32 },
    /// Each sample has its own size.
    PerSample(Vec<u32>),
}

impl SampleSizes {
    pub fn get(&self, index: u32) -> Option<u32> {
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

/// Read the `stsz` box body. Returns (sample_count, sizes).
pub(crate) fn read_stsz(body: &[u8]) -> Result<(u32, SampleSizes), Refusal> {
    let (_, data) = full_box_header(body)?;
    let mut c = Cursor::new(data);
    let uniform = c.read_u32()?;
    let count = c.read_u32()?;

    if uniform > 0 {
        c.finish()?;
        return Ok((
            count,
            SampleSizes::Uniform {
                size: uniform,
                count,
            },
        ));
    }

    let n = check_table(&c, count, 4)?;
    let mut sizes = Vec::new();
    sizes
        .try_reserve_exact(n)
        .map_err(|_| Refusal::Malformed("stsz allocation failed"))?;
    for _ in 0..n {
        sizes.push(c.read_u32()?);
    }
    Ok((count, SampleSizes::PerSample(sizes)))
}

// -- time-to-sample (stts) ---------------------------------------------------

/// Read `stts` and return (total_sample_count, duration_sum).
/// Duration sum is the sum of `sample_count * sample_delta` for each entry.
pub(crate) fn read_stts(body: &[u8]) -> Result<(u32, u64), Refusal> {
    let (_, data) = full_box_header(body)?;
    let mut c = Cursor::new(data);
    let entry_count = c.read_u32()?;
    let _n = check_table(&c, entry_count, 8)?;

    let mut total_samples: u32 = 0;
    let mut duration_sum: u64 = 0;

    for _ in 0..entry_count {
        let sample_count = c.read_u32()?;
        let delta = c.read_u32()?;
        total_samples = total_samples
            .checked_add(sample_count)
            .ok_or(Refusal::Malformed("stts sample count overflow"))?;
        let product = u64::from(sample_count)
            .checked_mul(u64::from(delta))
            .ok_or(Refusal::Malformed("stts duration overflow"))?;
        duration_sum = duration_sum
            .checked_add(product)
            .ok_or(Refusal::Malformed("stts duration overflow"))?;
    }

    Ok((total_samples, duration_sum))
}

// -- composition offset (ctts) -----------------------------------------------

/// Read `ctts` and consume the body exactly.
pub(crate) fn read_ctts(body: &[u8]) -> Result<(), Refusal> {
    let (_, data) = full_box_header(body)?;
    let mut c = Cursor::new(data);
    let entry_count = c.read_u32()?;
    let _n = check_table(&c, entry_count, 8)?;
    for _ in 0..entry_count {
        let _count = c.read_u32()?;
        let _offset = c.read_u32()?;
    }
    Ok(())
}

// -- sample-to-chunk (stsc) --------------------------------------------------

/// A validated stsc entry.
#[derive(Clone, Copy)]
pub(crate) struct StscEntry {
    pub first_chunk: u32,
    pub samples_per_chunk: u32,
}

/// Read and validate `stsc`. Requires: non-empty, starts at chunk 1,
/// `first_chunk` strictly increasing, `samples_per_chunk >= 1`,
/// `sample_description_index == 1`.
pub(crate) fn read_stsc(body: &[u8], total_chunks: u32) -> Result<Vec<StscEntry>, Refusal> {
    let (_, data) = full_box_header(body)?;
    let mut c = Cursor::new(data);
    let entry_count = c.read_u32()?;
    if entry_count == 0 {
        return Err(Refusal::Malformed("stsc is empty"));
    }
    let n = check_table(&c, entry_count, 12)?;

    let mut entries = Vec::new();
    entries
        .try_reserve_exact(n)
        .map_err(|_| Refusal::Malformed("stsc allocation failed"))?;
    let mut prev_first: u32 = 0;

    for _ in 0..n {
        let first_chunk = c.read_u32()?;
        let samples_per_chunk = c.read_u32()?;
        let desc_index = c.read_u32()?;

        if first_chunk == 0 {
            return Err(Refusal::Malformed("stsc first_chunk is zero"));
        }
        if first_chunk <= prev_first {
            return Err(Refusal::Malformed(
                "stsc first_chunk not strictly increasing",
            ));
        }
        if first_chunk > total_chunks {
            return Err(Refusal::Malformed("stsc first_chunk exceeds chunk count"));
        }
        if samples_per_chunk == 0 {
            return Err(Refusal::Malformed("stsc samples_per_chunk is zero"));
        }
        if desc_index != 1 {
            return Err(Refusal::Malformed("stsc description index is not 1"));
        }
        prev_first = first_chunk;
        entries.push(StscEntry {
            first_chunk,
            samples_per_chunk,
        });
    }
    Ok(entries)
}

// -- chunk offsets (stco / co64) ---------------------------------------------

/// Read `stco` offsets. Requires strictly increasing offsets.
pub(crate) fn read_stco(body: &[u8]) -> Result<Vec<u64>, Refusal> {
    let (_, data) = full_box_header(body)?;
    let mut c = Cursor::new(data);
    let count = c.read_u32()?;
    let n = check_table(&c, count, 4)?;
    read_chunk_offsets_32(&mut c, n)
}

/// Read `co64` offsets. Requires strictly increasing offsets.
pub(crate) fn read_co64(body: &[u8]) -> Result<Vec<u64>, Refusal> {
    let (_, data) = full_box_header(body)?;
    let mut c = Cursor::new(data);
    let count = c.read_u32()?;
    let n = check_table(&c, count, 8)?;
    read_chunk_offsets_64(&mut c, n)
}

fn read_chunk_offsets_32(c: &mut Cursor<'_>, n: usize) -> Result<Vec<u64>, Refusal> {
    let mut offsets = Vec::new();
    offsets
        .try_reserve_exact(n)
        .map_err(|_| Refusal::Malformed("chunk offset allocation failed"))?;
    let mut prev: u64 = 0;
    for _ in 0..n {
        let off = u64::from(c.read_u32()?);
        if !offsets.is_empty() && off <= prev {
            return Err(Refusal::Malformed("chunk offsets not strictly increasing"));
        }
        prev = off;
        offsets.push(off);
    }
    Ok(offsets)
}

fn read_chunk_offsets_64(c: &mut Cursor<'_>, n: usize) -> Result<Vec<u64>, Refusal> {
    let mut offsets = Vec::new();
    offsets
        .try_reserve_exact(n)
        .map_err(|_| Refusal::Malformed("chunk offset allocation failed"))?;
    let mut prev: u64 = 0;
    for _ in 0..n {
        let off = c.read_u64()?;
        if !offsets.is_empty() && off <= prev {
            return Err(Refusal::Malformed("chunk offsets not strictly increasing"));
        }
        prev = off;
        offsets.push(off);
    }
    Ok(offsets)
}

// -- compute chunk byte ranges -----------------------------------------------

/// Chunk byte range (file-level start, file-level end).
pub(crate) type ChunkRange = (u64, u64);

/// One pass over chunks with a cursor into stsc: O(chunks + stsc entries).
/// Returns the byte range of each chunk and the total sample bytes.
/// Also validates that the total samples equal `sample_count`.
pub(crate) fn compute_chunk_ranges(
    chunk_offsets: &[u64],
    stsc: &[StscEntry],
    sample_sizes: &SampleSizes,
    sample_count: u32,
    mdat_start: u64,
    mdat_end: u64,
) -> Result<(Vec<ChunkRange>, u64), Refusal> {
    let _total_chunks =
        u32::try_from(chunk_offsets.len()).map_err(|_| Refusal::Malformed("too many chunks"))?;

    let mut ranges: Vec<ChunkRange> = Vec::new();
    ranges
        .try_reserve_exact(chunk_offsets.len())
        .map_err(|_| Refusal::Malformed("chunk range allocation failed"))?;

    let mut sample_idx: u32 = 0;
    let mut total_bytes: u64 = 0;
    let mut stsc_cursor: usize = 0;
    let mut current_spc: u32 = stsc
        .first()
        .map(|e| e.samples_per_chunk)
        .ok_or(Refusal::Malformed("stsc is empty"))?;

    for (ci, &chunk_offset) in chunk_offsets.iter().enumerate() {
        let chunk_num = u32::try_from(ci)
            .map_err(|_| Refusal::Malformed("too many chunks"))?
            .checked_add(1)
            .ok_or(Refusal::Malformed("chunk number overflow"))?;

        // Advance the stsc cursor: if the next entry's first_chunk is this
        // chunk, switch to its samples_per_chunk.
        let next_idx = stsc_cursor
            .checked_add(1)
            .ok_or(Refusal::Malformed("overflow"))?;
        if let Some(next) = stsc.get(next_idx)
            && chunk_num >= next.first_chunk
        {
            current_spc = next.samples_per_chunk;
            stsc_cursor = next_idx;
        }

        // Sum the samples in this chunk.
        let mut chunk_bytes: u64 = 0;
        for _ in 0..current_spc {
            if sample_idx >= sample_count {
                return Err(Refusal::Malformed("stsc implies more samples than stsz"));
            }
            let sz = sample_sizes
                .get(sample_idx)
                .ok_or(Refusal::Malformed("sample index out of range"))?;
            chunk_bytes = chunk_bytes
                .checked_add(u64::from(sz))
                .ok_or(Refusal::Malformed("chunk byte sum overflow"))?;
            sample_idx = sample_idx
                .checked_add(1)
                .ok_or(Refusal::Malformed("sample overflow"))?;
        }

        let chunk_end = chunk_offset
            .checked_add(chunk_bytes)
            .ok_or(Refusal::Malformed("chunk range overflow"))?;
        if chunk_offset < mdat_start || chunk_end > mdat_end {
            return Err(Refusal::Malformed("a chunk byte range lies outside mdat"));
        }

        total_bytes = total_bytes
            .checked_add(chunk_bytes)
            .ok_or(Refusal::Malformed("total bytes overflow"))?;
        ranges.push((chunk_offset, chunk_end));
    }

    if sample_idx != sample_count {
        return Err(Refusal::Malformed(
            "stsc does not assign all samples to chunks",
        ));
    }

    Ok((ranges, total_bytes))
}

// -- merge and validate chunk ranges across tracks ---------------------------

/// Merge chunk ranges from all tracks, check that they do not overlap,
/// and check that the total sample bytes equal the mdat payload.
pub(crate) fn validate_mdat_coverage(
    all_ranges: &mut [ChunkRange],
    total_sample_bytes: u64,
    mdat_start: u64,
    mdat_end: u64,
) -> Result<(), Refusal> {
    all_ranges.sort_by_key(|r| r.0);

    let mut prev_end: u64 = 0;
    for &(start, end) in all_ranges.iter() {
        if start < prev_end {
            return Err(Refusal::Malformed("chunk ranges overlap between tracks"));
        }
        prev_end = end;
    }

    let mdat_payload = mdat_end
        .checked_sub(mdat_start)
        .ok_or(Refusal::Malformed("mdat range invalid"))?;
    if total_sample_bytes != mdat_payload {
        return Err(Refusal::Malformed("mdat does not hold exactly the samples"));
    }

    Ok(())
}

// -- sync sample table (stss) ------------------------------------------------

/// Read `stss`, validate, and return the sync sample count.
/// Requires: non-empty, starts at sample 1, strictly increasing,
/// each entry <= sample_count.
pub(crate) fn validate_stss(body: &[u8], sample_count: u32) -> Result<u32, Refusal> {
    let (_, data) = full_box_header(body)?;
    let mut c = Cursor::new(data);
    let count = c.read_u32()?;
    if count == 0 {
        return Err(Refusal::Malformed("stss has no entries"));
    }
    let _n = check_table(&c, count, 4)?;

    let mut prev: u32 = 0;
    for _ in 0..count {
        let sample_num = c.read_u32()?;
        if sample_num == 0 || sample_num > sample_count {
            return Err(Refusal::Malformed("stss entry out of range"));
        }
        if prev == 0 && sample_num != 1 {
            return Err(Refusal::Malformed("stss does not start at sample 1"));
        }
        if sample_num <= prev {
            return Err(Refusal::Malformed("stss entries not strictly increasing"));
        }
        prev = sample_num;
    }

    Ok(count)
}

// -- sync gap computation ----------------------------------------------------

/// Compute the largest gap between consecutive sync samples, in bytes.
/// For uniform stsz, each gap between two sync samples is computed in O(1).
pub(crate) fn compute_sync_gap(
    stss_body: &[u8],
    sample_sizes: &SampleSizes,
    sample_count: u32,
) -> Result<u64, Refusal> {
    let (_, data) = full_box_header(stss_body)?;
    let mut c = Cursor::new(data);
    let count = c.read_u32()?;
    // We already validated stss in validate_stss, so entries are valid.
    let _n = check_table(&c, count, 4)?;

    let mut sync_samples: Vec<u32> = Vec::new();
    sync_samples
        .try_reserve_exact(count as usize)
        .map_err(|_| Refusal::Malformed("stss allocation failed"))?;
    for _ in 0..count {
        sync_samples.push(c.read_u32()?);
    }

    let mut max_gap: u64 = 0;

    // Check gap from each sync sample to the next (inclusive of current sync,
    // exclusive of the next). The last gap goes to the end of all samples.
    for i in 0..sync_samples.len() {
        let start = sync_samples
            .get(i)
            .copied()
            .ok_or(Refusal::Malformed("stss"))?;
        let end_sample = sync_samples
            .get(i.checked_add(1).ok_or(Refusal::Malformed("overflow"))?)
            .copied()
            .unwrap_or(
                sample_count
                    .checked_add(1)
                    .ok_or(Refusal::Malformed("overflow"))?,
            );

        let gap = gap_bytes(sample_sizes, start, end_sample)?;
        if gap > max_gap {
            max_gap = gap;
        }
    }

    Ok(max_gap)
}

/// Sum of sample bytes from sample `start` (1-based, inclusive) to
/// `end` (1-based, exclusive). For uniform sizes this is O(1).
fn gap_bytes(sizes: &SampleSizes, start: u32, end: u32) -> Result<u64, Refusal> {
    let n = end
        .checked_sub(start)
        .ok_or(Refusal::Malformed("sync gap range invalid"))?;
    match sizes {
        SampleSizes::Uniform { size, .. } => u64::from(n)
            .checked_mul(u64::from(*size))
            .ok_or(Refusal::Malformed("sync gap overflow")),
        SampleSizes::PerSample(v) => {
            let mut total: u64 = 0;
            let idx_start = start
                .checked_sub(1)
                .ok_or(Refusal::Malformed("sync gap underflow"))?;
            for i in 0..n {
                let idx = idx_start
                    .checked_add(i)
                    .ok_or(Refusal::Malformed("sync gap overflow"))?;
                let sz = v
                    .get(idx as usize)
                    .copied()
                    .ok_or(Refusal::Malformed("sync gap sample out of range"))?;
                total = total
                    .checked_add(u64::from(sz))
                    .ok_or(Refusal::Malformed("sync gap overflow"))?;
            }
            Ok(total)
        }
    }
}
