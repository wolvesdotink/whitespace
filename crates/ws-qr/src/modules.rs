//! From the modules of a code to its text. Section numbers are those of
//! ISO/IEC 18004:2015.

use crate::{ALPHABET, SIDE, correct::correct};

/// The blocks that the codewords are dealt to in turn, and the codewords and
/// the data codewords of each.
const BLOCKS: usize = 4;
const BLOCK_LEN: usize = 43;
const BLOCK_DATA_LEN: usize = 27;

/// The most wrong bits in the two copies of the 15 that name the error
/// correction and the mask. Any two of these names differ in 7 of the 15.
const MAX_WRONG_BITS: usize = 6;

/// The modules on a side, in the type of a coordinate.
pub(crate) const END: u8 = 41;

/// The modules of a code, `true` for a dark one, row by row.
pub(crate) struct Modules(Vec<bool>);

impl Modules {
    pub(crate) fn from_fn(dark: impl Fn(u8, u8) -> bool) -> Self {
        let dark = &dark;
        Self(
            (0..END)
                .flat_map(|y| (0..END).map(move |x| dark(x, y)))
                .collect(),
        )
    }

    fn is_dark(&self, x: u8, y: u8) -> bool {
        let index = usize::from(y).saturating_mul(SIDE).saturating_add(x.into());
        self.0.get(index).copied().unwrap_or(false)
    }

    /// The text, once every block is corrected.
    pub(crate) fn text(&self) -> Option<String> {
        let codewords = self.codewords(self.mask()?);
        let mut bits = Vec::new();
        for block in 0..BLOCKS {
            let block = codewords.iter().skip(block).step_by(BLOCKS);
            let block: Vec<u8> = block.copied().take(BLOCK_LEN).collect();
            for byte in correct(block)?.into_iter().take(BLOCK_DATA_LEN) {
                bits.extend(
                    (0..8u32)
                        .rev()
                        .map(|bit| byte.checked_shr(bit).unwrap_or(0) & 1 == 1),
                );
            }
        }
        text(&bits)
    }

    /// The codewords in the order of the code, without its mask (7.7.3).
    fn codewords(&self, mask: u8) -> Vec<u8> {
        let mut bytes = Vec::new();
        let (mut byte, mut count) = (0u8, 0u8);
        // Pairs of columns from the right, up and down in turn, past the
        // column of the timing pattern.
        let lefts = (7..END).rev().step_by(2).chain([5, 3, 1]);
        for (pair, right) in lefts.enumerate() {
            for step in 0..END {
                let y = if pair & 1 == 0 {
                    END.saturating_sub(1).saturating_sub(step)
                } else {
                    step
                };
                for x in [right, right.saturating_sub(1)] {
                    if is_pattern(x, y) {
                        continue;
                    }
                    let bit = self.is_dark(x, y) != is_masked(mask, x, y);
                    byte = byte << 1 | u8::from(bit);
                    count = count.saturating_add(1);
                    if count == 8 {
                        bytes.push(byte);
                        count = 0;
                    }
                }
            }
        }
        bytes
    }

    /// The mask whose two copies in the code fit best (7.9). `None` if neither
    /// fits well, as in a code with another level of error correction, whose
    /// blocks are others.
    fn mask(&self) -> Option<u8> {
        let last = |i: u8| END.saturating_sub(1).saturating_sub(i);
        // The places of each bit of both copies, the lowest bit first.
        let places = (0..15u8).map(|i| {
            let first = match i {
                0..=5 => (8, i),
                6 | 7 => (8, i.saturating_add(1)),
                8 => (7, 8),
                _ => (14u8.saturating_sub(i), 8),
            };
            let second = if i < 8 {
                (last(i), 8)
            } else {
                (8, last(14u8.saturating_sub(i)))
            };
            (i, [first, second])
        });
        let wrong = |mask: u8| {
            let expected = format_bits(mask);
            let places = places
                .clone()
                .flat_map(|(i, places)| places.map(|at| (i, at)));
            places
                .filter(|(i, (x, y))| {
                    let bit = expected.checked_shr((*i).into()).unwrap_or(0) & 1 == 1;
                    self.is_dark(*x, *y) != bit
                })
                .count()
        };
        (0..8)
            .map(|mask| (wrong(mask), mask))
            .min()
            .filter(|(wrong, _)| *wrong <= MAX_WRONG_BITS)
            .map(|(_, mask)| mask)
    }
}

/// The 15 bits that name error correction M, which is 00, and `mask`.
fn format_bits(mask: u8) -> u32 {
    let rest = (0..10).fold(u32::from(mask), |rest, _| {
        let next = rest << 1;
        if next & 0x400 == 0 {
            next
        } else {
            next ^ 0x537
        }
    });
    (u32::from(mask) << 10 | rest) ^ 0x5412
}

/// Whether a module belongs to the patterns, which hold no codeword.
fn is_pattern(x: u8, y: u8) -> bool {
    let (first, last) = (0..9, 33..END);
    let small = 32..37;
    x == 6
        || y == 6
        || first.contains(&x) && (first.contains(&y) || last.contains(&y))
        || last.contains(&x) && first.contains(&y)
        || small.contains(&x) && small.contains(&y)
}

/// Whether `mask` turns the module (7.8.2).
fn is_masked(mask: u8, x: u8, y: u8) -> bool {
    let (x, y) = (u32::from(x), u32::from(y));
    let (sum, product) = (x.saturating_add(y), x.saturating_mul(y));
    let both = (product % 2).saturating_add(product % 3);
    let rest = match mask {
        0 => sum % 2,
        1 => y % 2,
        2 => x % 3,
        3 => sum % 3,
        4 => (x / 3).saturating_add(y / 2) % 2,
        5 => both,
        6 => both % 2,
        _ => (sum % 2).saturating_add(product % 3) % 2,
    };
    rest == 0
}

/// The one segment of alphanumeric characters (7.4.4), up to the terminator
/// (7.4.9). `None` if another segment follows.
fn text(bits: &[bool]) -> Option<String> {
    let mut bits = bits.iter();
    let mut number = |len: u32| {
        (0..len).try_fold(0u32, |number, _| {
            Some(number << 1 | u32::from(*bits.next()?))
        })
    };
    if number(4)? != 2 {
        return None;
    }
    let len = number(9)?;
    let mut text = String::new();
    let mut push = |value: u32| {
        text.push(ALPHABET.chars().nth(usize::try_from(value).ok()?)?);
        Some(())
    };
    for _ in 0..len / 2 {
        let pair = number(11)?;
        push(pair / 45)?;
        push(pair % 45)?;
    }
    if len % 2 == 1 {
        push(number(6)?)?;
    }
    (number(4)? == 0).then_some(text)
}
