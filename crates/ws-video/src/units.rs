//! What the samples hold, and what of it the clean copy does: units in those
//! of the video, elements in the frames of the sound.
//!
//! One walk serves the first pass, which only learns the sizes, and the
//! second, which writes. The hub runs the first pass on a file it judges.

use core::ops::Range;
use std::collections::HashSet;
use std::sync::Arc;

use crate::VideoInput;
use crate::error::{Limit, Refusal};
use crate::parse::{Codec, Movie, Sample, Sound, read_at};

/// The longest unit that is read whole. `avcC` states the length of a
/// parameter set in 16 bits, so a longer one equals none of its sets.
const MAX_UNIT_BYTES: u64 = 0xFFFF;

/// How many bytes to read at least: enough for the few short units that come
/// before the slice of a picture, so that most samples take one read.
const WINDOW_BYTES: usize = 512;

/// The most bytes of a frame of AAC for each of its channels: 6,144 bits, what
/// a decoder has room for.
const FRAME_BYTES: u64 = 768;

const UNITS: Refusal = Refusal::Malformed("the units do not fill their sample");

/// A piece of a sample that stays.
pub(crate) enum Kept<'a> {
    /// These bytes of the source.
    Source(Range<u64>),
    /// Bytes written anew.
    Written(&'a [u8]),
}

/// Walks every sample and corrects what the tables said of those of the video:
/// how many bytes the copy holds, and whether decoding can start there. Returns
/// whether the copy differs in anything. It reads forwards, whatever the order
/// of the tracks.
///
/// The filter changed a sample of the video exactly if the size differs. What
/// stays is copied, or written with no more escapes than it needs. Leaving out
/// a payload takes at least two bytes, and lets at most one new escape in.
pub(crate) fn filter(
    input: &(impl VideoInput + ?Sized),
    movie: &mut Movie,
) -> Result<bool, Refusal> {
    let mut samples = Vec::new();
    let Movie { main, sound, .. } = movie;
    let codec = &main.codec;
    let mut walk = Walk::new(input, codec);
    samples.extend(main.samples.iter_mut().map(|sample| (codec, sample)));
    if let Some(track) = sound.as_mut().map(Arc::make_mut) {
        let codec = &track.codec;
        samples.extend(track.samples.iter_mut().map(|sample| (codec, sample)));
        samples.sort_by_key(|(_, sample)| sample.at);
    }
    let mut differs = false;
    for (codec, sample) in samples {
        let mut size = 0u64;
        let walked = walk.sample(codec, sample, |kept| {
            size = size.saturating_add(match kept {
                Kept::Source(range) => range.end.saturating_sub(range.start),
                Kept::Written(bytes) => u64::try_from(bytes.len()).unwrap_or(u64::MAX),
            });
            Ok(())
        })?;
        let size = u32::try_from(size).map_err(|_| UNITS)?;
        differs |= walked.blanked || (size, walked.sync) != (sample.size, sample.sync);
        (sample.size, sample.sync) = (size, walked.sync);
    }
    Ok(differs)
}

/// What the walk learned of a sample.
pub(crate) struct Walked {
    /// Whether decoding can start there.
    sync: bool,
    /// Whether elements of a frame of sound were blanked.
    blanked: bool,
}

/// The walk over the samples of a file.
pub(crate) struct Walk<'a, I: ?Sized> {
    window: Window<'a, I>,
    /// How many bytes the length before a unit has.
    prefix: u8,
    /// The parameter sets of `avcC`.
    sets: HashSet<&'a [u8]>,
}

impl<'a, I: VideoInput + ?Sized> Walk<'a, I> {
    /// `main` is how the first track of the file is decoded.
    pub fn new(input: &'a I, main: &'a Codec) -> Self {
        let (prefix, sets) = match main {
            Codec::Picture(picture) => {
                let format = &picture.format;
                let sets = format.sequence_sets.iter().chain(&format.picture_sets);
                let sets = sets.map(Vec::as_slice).collect();
                (format.length_size.saturating_add(1), sets)
            }
            Codec::Sound(_) => (0, HashSet::new()),
        };
        Self {
            window: Window {
                input,
                ahead: Vec::new(),
                used: 0,
                at: 0,
                end: 0,
            },
            prefix,
            sets,
        }
    }

    /// Gives `keep` the pieces of a sample that stay, in order.
    pub fn sample(
        &mut self,
        codec: &Codec,
        sample: &Sample,
        keep: impl FnMut(Kept<'_>) -> Result<(), Refusal>,
    ) -> Result<Walked, Refusal> {
        self.window.open(sample.source());
        Ok(match codec {
            Codec::Picture(_) => Walked {
                sync: self.picture(keep)?,
                blanked: false,
            },
            Codec::Sound(sound) => Walked {
                sync: true,
                blanked: self.frame(sound, sample, keep)?,
            },
        })
    }

    /// Reads a frame of sound, blanks what stands before the sound in it, and
    /// returns whether there was anything to blank.
    fn frame(
        &mut self,
        sound: &Sound,
        sample: &Sample,
        mut keep: impl FnMut(Kept<'_>) -> Result<(), Refusal>,
    ) -> Result<bool, Refusal> {
        let most = FRAME_BYTES.saturating_mul(sound.info.channels.into());
        let size = usize::try_from(sample.source_size)
            .ok()
            .filter(|_| u64::from(sample.source_size) <= most)
            .ok_or(Refusal::OverLimit(Limit::UnitSize))?;
        let frame = self.window.peek(size)?;
        let mut blank = frame.to_vec();
        blank_front(&mut blank)?;
        let differs = frame != blank;
        if differs {
            keep(Kept::Written(&blank))?;
        } else {
            keep(Kept::Source(sample.source()))?;
        }
        Ok(differs)
    }

    /// Reads a sample of the video. Returns whether decoding can start there:
    /// all its slices are those of an instantaneous refresh.
    fn picture(
        &mut self,
        mut keep: impl FnMut(Kept<'_>) -> Result<(), Refusal>,
    ) -> Result<bool, Refusal> {
        let prefix = usize::from(self.prefix);
        let (mut slices, mut refreshes) = (0u32, 0u32);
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

/// Writes zeros over what the elements before the sound of a frame hold: fill
/// elements, where an encoder writes its name, and data stream elements. Their
/// lengths stay, so nothing behind them moves. A frame of one or two channels
/// starts with no other element.
fn blank_front(frame: &mut [u8]) -> Result<(), Refusal> {
    let mut at = 0usize;
    loop {
        let kind = number(frame, &mut at, 3)?;
        let bytes = match kind {
            // One channel, or a pair of channels.
            0 | 1 => return Ok(()),
            // The end, with nothing behind it but the bits up to the next
            // byte. A frame with an ADTS header reads as one with more.
            7 => {
                let rest = at.next_multiple_of(8).saturating_sub(at);
                if at.saturating_add(rest) != frame.len().saturating_mul(8) {
                    return Err(FRAME);
                }
                return blank(frame, &mut at, rest);
            }
            4 => {
                number(frame, &mut at, 4)?; // which stream
                let aligned = number(frame, &mut at, 1)? == 1;
                let mut bytes = number(frame, &mut at, 8)?;
                if bytes == 0xFF {
                    bytes = bytes.saturating_add(number(frame, &mut at, 8)?);
                }
                if aligned {
                    let to_byte = at.next_multiple_of(8).saturating_sub(at);
                    blank(frame, &mut at, to_byte)?;
                }
                bytes
            }
            6 => {
                let mut bytes = number(frame, &mut at, 4)?;
                if bytes == 15 {
                    bytes = number(frame, &mut at, 8)?.saturating_add(14);
                }
                bytes
            }
            _ => {
                return Err(Refusal::UnsupportedAudio(
                    "a frame with an element of other channels",
                ));
            }
        };
        blank(frame, &mut at, bytes.saturating_mul(8))?;
    }
}

const FRAME: Refusal = Refusal::Malformed("the elements do not fit their frame");

/// Which byte the bit `at` is in, and its mask there.
fn bit(at: usize) -> Result<(usize, u8), Refusal> {
    let shift = u32::try_from(at % 8).ok();
    let mask = shift.and_then(|shift| 0x80u8.checked_shr(shift));
    Ok((at / 8, mask.ok_or(FRAME)?))
}

/// Reads this many bits at `at`, the highest first, and moves past them.
fn number(frame: &[u8], at: &mut usize, bits: usize) -> Result<usize, Refusal> {
    let mut number = 0;
    for _ in 0..bits {
        let (byte, mask) = bit(*at)?;
        let set = frame.get(byte).ok_or(FRAME)? & mask != 0;
        number = number << 1 | usize::from(set);
        *at = at.saturating_add(1);
    }
    Ok(number)
}

/// Sets this many bits at `at` to 0, and moves past them.
fn blank(frame: &mut [u8], at: &mut usize, bits: usize) -> Result<(), Refusal> {
    for _ in 0..bits {
        let (byte, mask) = bit(*at)?;
        *frame.get_mut(byte).ok_or(FRAME)? &= !mask;
        *at = at.saturating_add(1);
    }
    Ok(())
}
