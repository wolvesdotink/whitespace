//! The units inside the video samples, and which of them the clean copy
//! holds.
//!
//! One walk serves the first pass, which only learns the sizes, and the
//! second, which writes. The hub runs the first pass on a file it judges.

use core::ops::Range;
use std::collections::HashSet;

use crate::VideoInput;
use crate::error::{Limit, Refusal};
use crate::parse::{Format, Picture, Sample, Track, read_at};

/// The longest unit that is read whole. `avcC` states the length of a
/// parameter set in 16 bits, so a longer one equals none of its sets.
const MAX_UNIT_BYTES: u64 = 0xFFFF;

/// The fewest bytes to read at once: enough for the units before the slice of
/// a phone's picture, so that most samples take one read.
const WINDOW_BYTES: usize = 512;

const UNITS: Refusal = Refusal::Malformed("the units do not fill their sample");

/// A piece of a sample that stays.
pub(crate) enum Kept<'a> {
    /// These bytes of the source.
    Source(Range<u64>),
    /// Bytes that are not in the source.
    Written(&'a [u8]),
}

/// Walks every video sample and corrects what the tables said of it: how many
/// bytes the copy holds, and whether decoding can start there. Returns whether
/// anything differed.
///
/// The filter changed a sample exactly if the size differs. What stays is
/// copied, or written with no more escapes than it needs. Leaving out a
/// payload takes at least two bytes, and lets at most one new escape in.
pub(crate) fn filter(
    input: &(impl VideoInput + ?Sized),
    (track, picture): &mut (Track, Picture),
) -> Result<bool, Refusal> {
    let mut walk = Walk::new(input, &picture.format);
    let mut differs = false;
    for sample in &mut track.samples {
        let mut size = 0u64;
        let sync = walk.sample(sample, |kept| {
            size = size.saturating_add(match kept {
                Kept::Source(range) => range.end.saturating_sub(range.start),
                Kept::Written(bytes) => u64::try_from(bytes.len()).unwrap_or(u64::MAX),
            });
            Ok(())
        })?;
        let size = u32::try_from(size).map_err(|_| UNITS)?;
        differs |= (size, sync) != (sample.size, sample.sync);
        (sample.size, sample.sync) = (size, sync);
    }
    Ok(differs)
}

/// The walk over the samples of one track.
pub(crate) struct Walk<'a, I: ?Sized> {
    window: Window<'a, I>,
    /// How many bytes the length before a unit has.
    prefix: u8,
    /// The parameter sets of `avcC`.
    sets: HashSet<&'a [u8]>,
}

impl<'a, I: VideoInput + ?Sized> Walk<'a, I> {
    pub fn new(input: &'a I, format: &'a Format) -> Self {
        let sets = format.sequence_sets.iter().chain(&format.picture_sets);
        Self {
            window: Window {
                input,
                ahead: Vec::new(),
                used: 0,
                at: 0,
                end: 0,
            },
            prefix: format.length_size.saturating_add(1),
            sets: sets.map(Vec::as_slice).collect(),
        }
    }

    /// Gives `keep` the pieces of a sample that stay, in order. Returns
    /// whether decoding can start at the sample: all its slices are those of
    /// an instantaneous refresh.
    pub fn sample(
        &mut self,
        sample: &Sample,
        mut keep: impl FnMut(Kept<'_>) -> Result<(), Refusal>,
    ) -> Result<bool, Refusal> {
        let prefix = usize::from(self.prefix);
        let (mut slices, mut refreshes) = (0u32, 0u32);
        self.window.open(sample.source());
        while self.window.at < self.window.end {
            let [length @ .., header] = self.window.peek(prefix.saturating_add(1))? else {
                return Err(UNITS);
            };
            let len = length.iter().fold(0, |v, b| v << 8 | u64::from(*b));
            if header & 0x80 != 0 {
                return Err(Refusal::Malformed("a unit with the forbidden bit"));
            }
            let kind = header & 0x1F;
            let whole = len.saturating_add(self.prefix.into());
            let next = self.window.at.saturating_add(whole);
            if len == 0 || next > self.window.end {
                return Err(UNITS);
            }
            let unchanged = Kept::Source(self.window.at..next);
            match kind {
                1 | 5 => {
                    slices = slices.saturating_add(1);
                    refreshes = refreshes.saturating_add(u32::from(kind == 5));
                    keep(unchanged)?;
                }
                6..=8 => {
                    let whole = usize::try_from(whole)
                        .ok()
                        .filter(|_| len <= MAX_UNIT_BYTES)
                        .ok_or(Refusal::OverLimit(Limit::UnitSize))?;
                    let unit = self.window.peek(whole)?.get(prefix..).ok_or(UNITS)?;
                    if kind == 6 {
                        if let Some(unit) = filter_sei(unit)? {
                            let len = u32::try_from(unit.len()).map_err(|_| UNITS)?.to_be_bytes();
                            let unused = len.len().saturating_sub(prefix);
                            let bytes = len.into_iter().skip(unused).chain(unit);
                            keep(Kept::Written(&bytes.collect::<Vec<_>>()))?;
                        }
                    } else if self.sets.contains(unit) {
                        keep(unchanged)?;
                    } else {
                        return Err(Refusal::Malformed(
                            "a parameter set in a sample is not one of avcC",
                        ));
                    }
                }
                9 => keep(unchanged)?,
                _ => {}
            }
            self.window.skip(whole);
        }
        if slices == 0 {
            return Err(Refusal::Malformed("a sample without a slice"));
        }
        Ok(slices == refreshes)
    }
}

/// The part of a sample that is read. It only moves forwards, and no byte is
/// read twice.
struct Window<'a, I: ?Sized> {
    input: &'a I,
    /// Bytes that are read, of which the walk has passed the first `used`.
    ahead: Vec<u8>,
    used: usize,
    /// How far the walk is, and where the sample ends.
    at: u64,
    end: u64,
}

impl<I: VideoInput + ?Sized> Window<'_, I> {
    fn open(&mut self, sample: Range<u64>) {
        self.ahead.clear();
        self.used = 0;
        (self.at, self.end) = (sample.start, sample.end);
    }

    /// The next `n` bytes, which must lie in the sample.
    fn peek(&mut self, n: usize) -> Result<&[u8], Refusal> {
        let had = self.ahead.len().saturating_sub(self.used);
        if had < n {
            self.ahead = self.ahead.iter().copied().skip(self.used).collect();
            self.used = 0;
            let from = self.at.saturating_add(had as u64);
            let left = usize::try_from(self.end.saturating_sub(from)).unwrap_or(usize::MAX);
            let more = n.saturating_sub(had).max(WINDOW_BYTES).min(left);
            self.ahead.resize(had.saturating_add(more), 0);
            let (_, new) = self.ahead.split_at_mut_checked(had).ok_or(UNITS)?;
            read_at(self.input, from, new)?;
        }
        let end = self.used.saturating_add(n);
        self.ahead.get(self.used..end).ok_or(UNITS)
    }

    fn skip(&mut self, n: u64) {
        self.at = self.at.saturating_add(n);
        let n = usize::try_from(n).unwrap_or(usize::MAX);
        self.used = self.used.saturating_add(n);
    }
}

/// An SEI unit with only the payloads of the allowlist: buffering period (0)
/// and recovery point (6). `None` if none is left.
fn filter_sei(unit: &[u8]) -> Result<Option<Vec<u8>>, Refusal> {
    const PAYLOADS: Refusal = Refusal::Malformed("the payloads do not fill their SEI unit");
    let (header, rest) = unit.split_first().ok_or(PAYLOADS)?;
    let bytes = unescape(rest)?;
    let (mut rest, mut kept) = (bytes.as_slice(), Vec::new());
    // The bit that ends the unit, and the zeros that fill its byte.
    while rest != [0x80] {
        let (kind, payload) = read_number(rest).ok_or(PAYLOADS)?;
        let (size, payload) = read_number(payload).ok_or(PAYLOADS)?;
        let (_, next) = payload.split_at_checked(size).ok_or(PAYLOADS)?;
        if matches!(kind, 0 | 6) {
            let len = rest.len().saturating_sub(next.len());
            kept.extend(rest.iter().take(len));
        }
        rest = next;
    }
    if kept.is_empty() {
        return Ok(None);
    }
    kept.push(0x80);
    Ok(Some(escape(*header, &kept)))
}

/// Reads the type or the size of a payload: 255 for each byte `0xFF`, and the
/// first other byte. Returns what follows it too.
fn read_number(bytes: &[u8]) -> Option<(usize, &[u8])> {
    let full = bytes.iter().take_while(|byte| **byte == 0xFF).count();
    let (_, rest) = bytes.split_at_checked(full)?;
    let (last, rest) = rest.split_first()?;
    let number = full.checked_mul(0xFF)?.checked_add(usize::from(*last))?;
    Some((number, rest))
}

/// The bytes of a unit after its header, without its emulation prevention
/// bytes. Three bytes that would start or end a unit are refused: decoders
/// stop there.
pub(crate) fn unescape(unit: &[u8]) -> Result<Vec<u8>, Refusal> {
    let mut bytes = Vec::with_capacity(unit.len());
    let mut zeros = 0u8;
    for byte in unit {
        match (zeros, byte) {
            (2, 3) => {
                zeros = 0;
                continue;
            }
            (2, 0..=2) => return Err(Refusal::Malformed("a unit ends early")),
            (_, 0) => zeros = zeros.saturating_add(1),
            _ => zeros = 0,
        }
        bytes.push(*byte);
    }
    Ok(bytes)
}

/// The unit with this header and these bytes, with an emulation prevention
/// byte wherever [`unescape`] would refuse or drop one of them.
fn escape(header: u8, bytes: &[u8]) -> Vec<u8> {
    let mut unit = vec![header];
    let mut zeros = 0u8;
    for byte in bytes {
        if zeros == 2 && *byte <= 3 {
            unit.push(3);
            zeros = 0;
        }
        zeros = if *byte == 0 {
            zeros.saturating_add(1)
        } else {
            0
        };
        unit.push(*byte);
    }
    unit
}
