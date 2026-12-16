//! The display hints of posts section 10.4: blurhash, dominant colour and
//! luminance.
//!
//! Every step is deterministic. Sums run in a fixed order, the sRGB curve
//! comes from tables, and the cosine is computed here from additions and
//! multiplications only, which IEEE 754 defines exactly. The platform's
//! `cos` and `powf` are not used, because their results differ between C
//! libraries.

use std::num::{NonZeroU32, NonZeroU64};

use crate::DeriveError;
use crate::raster::Working;
use crate::srgb::{ENCODE_THRESHOLD, LINEAR};
use crate::table::by_byte;

/// The display hints the hub supplies for an image (posts section 10.4).
///
/// A viewer uses them only to draw a placeholder until the verified image
/// is there and to choose a scrim and text colour over the image. They are
/// hub data, outside the creator's signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DisplayHints {
    /// Width in pixels as a viewer shows the image, after the orientation.
    pub width: u32,
    /// Height in pixels as a viewer shows the image, after the orientation.
    pub height: u32,
    /// The blurhash of the image, with the components the crate
    /// documentation gives under "Display hints".
    pub blurhash: String,
    /// The dominant colour in sRGB, see [`DisplayHints::dominant_colour_hex`].
    pub dominant_colour: [u8; 3],
    /// The mean relative luminance in thousandths: 0 is black, 1000 is
    /// white.
    pub luminance: u16,
}

impl DisplayHints {
    /// The dominant colour as `#rrggbb` with lower-case hex digits, the text
    /// form for APIs.
    pub fn dominant_colour_hex(&self) -> String {
        let [r, g, b] = self.dominant_colour;
        format!("#{r:02x}{g:02x}{b:02x}")
    }
}

/// The blurhash components for an image shown as `width` by `height`: 4
/// along the longer side and 3 along the shorter, 4 by 4 for a square.
pub(crate) const fn components(width: u32, height: u32) -> (u32, u32) {
    if width > height {
        (4, 3)
    } else if height > width {
        (3, 4)
    } else {
        (4, 4)
    }
}

/// The dominant colour and the mean relative luminance of the image.
///
/// The dominant colour is the mean colour of the most common of 4096 colour
/// cells, 16 levels per channel, counting each pixel by its alpha. Ties go
/// to the cell with the lowest index (red, then green, then blue, most
/// significant first). An image with no visible pixel has black as its
/// dominant colour and luminance 0.
pub(crate) fn colour_and_luminance(image: &Working) -> Result<([u8; 3], u16), DeriveError> {
    // Per cell: weight, and red, green and blue weighted by alpha. The
    // working image has at most 128 by 128 pixels, each adding at most 255
    // * 255, so no sum comes near `u64::MAX` and none saturates.
    let mut cells = vec![[[[0u64; 4]; 16]; 16]; 16];
    let mut weight = 0u64;
    let mut luminance = 0.0f64;
    for &[r, g, b, a] in &image.pixels {
        let a64 = u64::from(a);
        // The high nibble of a byte is below 16, the length of each level.
        let cell = cells
            .get_mut(usize::from(r >> 4))
            .and_then(|reds| reds.get_mut(usize::from(g >> 4)))
            .and_then(|greens| greens.get_mut(usize::from(b >> 4)))
            .ok_or_else(|| defect("a colour cell outside the table"))?;
        let [cell_weight, red, green, blue] = cell;
        *cell_weight = cell_weight.saturating_add(a64);
        *red = red.saturating_add(a64.saturating_mul(u64::from(r)));
        *green = green.saturating_add(a64.saturating_mul(u64::from(g)));
        *blue = blue.saturating_add(a64.saturating_mul(u64::from(b)));
        weight = weight.saturating_add(a64);
        let y = 0.2126 * by_byte(&LINEAR, r)
            + 0.7152 * by_byte(&LINEAR, g)
            + 0.0722 * by_byte(&LINEAR, b);
        luminance += y * f64::from(a);
    }
    if weight == 0 {
        return Ok(([0, 0, 0], 0));
    }
    // The first cell of the greatest weight, in index order.
    let mut best: Option<&[u64; 4]> = None;
    for cell in cells.iter().flatten().flatten() {
        if best.is_none_or(|b| cell[0] > b[0]) {
            best = Some(cell);
        }
    }
    let &[w, r, g, b] = best.ok_or_else(|| defect("no colour cell"))?;
    // Some pixel has weight, so the cell of the greatest weight has some.
    let w = NonZeroU64::new(w).ok_or_else(|| defect("a dominant cell without weight"))?;
    let mean = |c: u64| u8::try_from(c.saturating_add(w.get() / 2) / w).unwrap_or(u8::MAX);
    let permille = floor_within(luminance / weight as f64 * 1000.0 + 0.5, 1000);
    Ok(([mean(r), mean(g), mean(b)], permille))
}

/// The largest whole number from 0 to `max` that is at most `x`: `x` cut
/// to a whole number and clamped to 0 to `max`, and 0 for NaN, as the cast
/// `(x as u16).min(max)` gives it, without a cast that truncates.
fn floor_within(x: f64, max: u16) -> u16 {
    if x.is_nan() || x < 0.0 {
        return 0;
    }
    let (mut low, mut high) = (0u16, max);
    // f64::from(low) <= x holds throughout; find the largest such value.
    // `low < high` inside the loop, so `middle` lies above `low` and the
    // subtractions stay at or above 0.
    while low < high {
        let middle = high.saturating_sub(high.saturating_sub(low) / 2);
        if f64::from(middle) <= x {
            low = middle;
        } else {
            high = middle.saturating_sub(1);
        }
    }
    low
}

/// The blurhash of an opaque image, by the reference algorithm at
/// <https://github.com/woltapp/blurhash/blob/master/Algorithm.md>.
pub(crate) fn blurhash(
    pixels: &[[u8; 3]],
    width: u32,
    height: u32,
    cx: u32,
    cy: u32,
) -> Result<String, DeriveError> {
    let (w, h) = (width as usize, height as usize);
    let basis = |count: u32, size: u32| -> Result<Vec<Vec<f64>>, DeriveError> {
        let size = NonZeroU32::new(size).ok_or_else(|| defect("an image side of 0"))?;
        // `i` is below 9 and `x` below 2^32, so the product is exact.
        Ok((0..u64::from(count))
            .map(|i| {
                (0..u64::from(size.get()))
                    .map(|x| cos_pi_ratio(i.saturating_mul(x), size))
                    .collect()
            })
            .collect())
    };
    let bx = basis(cx, width)?;
    let by = basis(cy, height)?;

    let mut factors = Vec::with_capacity(bx.len().saturating_mul(by.len()));
    // `w` by `h` is at most 128 by 128, so the product is exact.
    let scale = 1.0 / w.saturating_mul(h) as f64;
    for (j, basis_y) in by.iter().enumerate() {
        for (i, basis_x) in bx.iter().enumerate() {
            let normalisation = if i == 0 && j == 0 { 1.0 } else { 2.0 };
            let mut sum = [0.0f64; 3];
            // The pixels run row by row, `w` to a row and `h` rows, as the
            // basis values do.
            let cosines = basis_y
                .iter()
                .flat_map(|&cos_y| basis_x.iter().map(move |&cos_x| (cos_x, cos_y)));
            for (px, (cos_x, cos_y)) in pixels.iter().zip(cosines) {
                let basis = normalisation * cos_x * cos_y;
                for (total, &level) in sum.iter_mut().zip(px) {
                    *total += basis * by_byte(&LINEAR, level);
                }
            }
            factors.push([sum[0] * scale, sum[1] * scale, sum[2] * scale]);
        }
    }

    let mut hash = String::with_capacity(factors.len().saturating_mul(2).saturating_add(4));
    // `cx` and `cy` are 3 or 4.
    let size_flag = cx
        .saturating_sub(1)
        .saturating_add(cy.saturating_sub(1).saturating_mul(9));
    encode83(u64::from(size_flag), 1, &mut hash)?;
    let Some((dc, ac)) = factors.split_first() else {
        return Err(defect("a blurhash without components"));
    };
    let maximum = if ac.is_empty() {
        encode83(0, 1, &mut hash)?;
        1.0
    } else {
        let actual = ac.iter().flatten().fold(0.0f64, |m, v| m.max(v.abs()));
        let quantised = floor_within(actual * 166.0 - 0.5, 82);
        encode83(u64::from(quantised), 1, &mut hash)?;
        (f64::from(quantised) + 1.0) / 166.0
    };
    let dc_value = (u64::from(encode_srgb(dc[0])) << 16)
        | (u64::from(encode_srgb(dc[1])) << 8)
        | u64::from(encode_srgb(dc[2]));
    encode83(dc_value, 4, &mut hash)?;
    for component in ac {
        let quantise = |v: f64| {
            let signed_sqrt = (v / maximum).abs().sqrt().copysign(v);
            u64::from(floor_within(signed_sqrt * 9.0 + 9.5, 18))
        };
        // Each digit is at most 18, so the value is below 19^3.
        let value = quantise(component[0])
            .saturating_mul(19 * 19)
            .saturating_add(quantise(component[1]).saturating_mul(19))
            .saturating_add(quantise(component[2]));
        encode83(value, 2, &mut hash)?;
    }
    Ok(hash)
}

/// A linear-light value as an 8-bit sRGB level, rounded in sRGB space.
fn encode_srgb(value: f64) -> u8 {
    // At most the 255 thresholds lie below the value.
    u8::try_from(ENCODE_THRESHOLD.partition_point(|&t| t <= value)).unwrap_or(u8::MAX)
}

const BASE83: &[u8; 83] =
    b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz#$%*+,-.:;=?@[]^_{|}~";

/// Appends the last `length` base-83 digits of `value`, most significant
/// first.
fn encode83(mut value: u64, length: u32, out: &mut String) -> Result<(), DeriveError> {
    let mut digits = Vec::new();
    for _ in 0..length {
        // A remainder of 83 is below 83, the length of the alphabet.
        let digit = usize::try_from(value % 83)
            .ok()
            .and_then(|d| BASE83.get(d))
            .ok_or_else(|| defect("a base-83 digit outside the alphabet"))?;
        digits.push(char::from(*digit));
        value /= 83;
    }
    out.extend(digits.iter().rev());
    Ok(())
}

/// `cos(pi * n / d)`, from additions, multiplications and one division.
///
/// The angle is reduced exactly in integers to the range 0 to pi/4, where a
/// Taylor polynomial of cosine or sine is accurate to about 1e-16. `d` is
/// below 2^32, so twice or four times it, and `n` reduced below it, are
/// exact in a `u64`.
pub(crate) fn cos_pi_ratio(n: u64, d: NonZeroU32) -> f64 {
    let d64 = u64::from(d.get());
    let twice = NonZeroU64::from(d).saturating_mul(TWO);
    // cos has period 2 pi and is even.
    let mut n = n % twice;
    if n > d64 {
        n = twice.get().saturating_sub(n);
    }
    // Now 0 <= n/d <= 1. cos(pi - t) = -cos(t).
    if n.saturating_mul(2) > d64 {
        return -cos_pi_ratio(d64.saturating_sub(n), d);
    }
    // Now 0 <= n/d <= 1/2. cos(t) = sin(pi/2 - t).
    if n.saturating_mul(4) > d64 {
        // pi/2 - pi n/d = pi (d - 2n) / (2d), at most pi/4.
        let numerator = d64.saturating_sub(n.saturating_mul(2));
        return sin_small(std::f64::consts::PI * numerator as f64 / twice.get() as f64);
    }
    cos_small(std::f64::consts::PI * n as f64 / d64 as f64)
}

const TWO: NonZeroU64 = NonZeroU64::MIN.saturating_add(1);

/// Cosine for `0 <= x <= pi/4` from its Taylor series.
fn cos_small(x: f64) -> f64 {
    let x2 = x * x;
    // 1 - x²/2! + x⁴/4! - ... up to x²⁰/20!, in Horner form. Each
    // denominator is a small whole number, exact in an f64.
    let mut term = 1.0;
    for k in (1..=10u32).rev() {
        let k = f64::from(k);
        let denominator = (2.0 * k - 1.0) * (2.0 * k);
        term = 1.0 - x2 / denominator * term;
    }
    term
}

/// Sine for `0 <= x <= pi/4` from its Taylor series.
fn sin_small(x: f64) -> f64 {
    let x2 = x * x;
    let mut term = 1.0;
    for k in (1..=10u32).rev() {
        let k = f64::from(k);
        let denominator = (2.0 * k) * (2.0 * k + 1.0);
        term = 1.0 - x2 / denominator * term;
    }
    x * term
}

/// The error for a state of the hints that no image reaches.
fn defect(what: &str) -> DeriveError {
    DeriveError::Preview(format!("the display hints could not be computed: {what}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cosine_matches_the_platform_closely() {
        // The platform's error grows with the angle, because it gets pi n / d
        // already rounded. Ours reduces the angle exactly first.
        for d in 1..40u32 {
            for n in 0..200u64 {
                let expected = (std::f64::consts::PI * n as f64 / f64::from(d)).cos();
                let got = cos_pi_ratio(n, NonZeroU32::new(d).unwrap());
                assert!(
                    (got - expected).abs() < 2e-13,
                    "{n}/{d}: {got} vs {expected}"
                );
            }
        }
        let seven = NonZeroU32::new(7).unwrap();
        assert_eq!(cos_pi_ratio(0, seven), 1.0);
        assert_eq!(cos_pi_ratio(7, seven), -1.0);
    }

    #[test]
    fn encode_srgb_inverts_the_table() {
        for (level, &value) in LINEAR.iter().enumerate() {
            assert_eq!(usize::from(encode_srgb(value)), level);
        }
        assert_eq!(encode_srgb(-1.0), 0);
        assert_eq!(encode_srgb(2.0), 255);
    }

    #[test]
    fn components_follow_the_long_side() {
        assert_eq!(components(400, 300), (4, 3));
        assert_eq!(components(300, 400), (3, 4));
        assert_eq!(components(300, 300), (4, 4));
    }
}
