//! The display hints of posts section 10.4: blurhash, dominant colour and
//! luminance.
//!
//! Every step is deterministic. Sums run in a fixed order, the sRGB curve
//! comes from tables, and the cosine is computed here from additions and
//! multiplications only, which IEEE 754 defines exactly. The platform's
//! `cos` and `powf` are not used, because their results differ between C
//! libraries.

use crate::raster::Working;
use crate::srgb::{ENCODE_THRESHOLD, LINEAR};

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
pub(crate) fn colour_and_luminance(image: &Working) -> ([u8; 3], u16) {
    // Per cell: weight, and red, green and blue weighted by alpha.
    let mut cells = vec![[0u64; 4]; 4096];
    let mut weight = 0u64;
    let mut luminance = 0.0f64;
    for &[r, g, b, a] in &image.pixels {
        let a64 = u64::from(a);
        let cell = &mut cells
            [(usize::from(r >> 4) << 8) | (usize::from(g >> 4) << 4) | usize::from(b >> 4)];
        cell[0] += a64;
        cell[1] += a64 * u64::from(r);
        cell[2] += a64 * u64::from(g);
        cell[3] += a64 * u64::from(b);
        weight += a64;
        let y = 0.2126 * LINEAR[usize::from(r)]
            + 0.7152 * LINEAR[usize::from(g)]
            + 0.0722 * LINEAR[usize::from(b)];
        luminance += y * f64::from(a);
    }
    if weight == 0 {
        return ([0, 0, 0], 0);
    }
    let mut best = 0;
    for (i, cell) in cells.iter().enumerate() {
        if cell[0] > cells[best][0] {
            best = i;
        }
    }
    let [w, r, g, b] = cells[best];
    let mean = |c: u64| ((c + w / 2) / w).min(255) as u8;
    let permille = (luminance / weight as f64 * 1000.0 + 0.5) as u16;
    ([mean(r), mean(g), mean(b)], permille.min(1000))
}

/// The blurhash of an opaque image, by the reference algorithm at
/// <https://github.com/woltapp/blurhash/blob/master/Algorithm.md>.
pub(crate) fn blurhash(pixels: &[[u8; 3]], width: u32, height: u32, cx: u32, cy: u32) -> String {
    let (w, h) = (width as usize, height as usize);
    let basis = |count: u32, size: usize| -> Vec<Vec<f64>> {
        (0..u64::from(count))
            .map(|i| {
                (0..size as u64)
                    .map(|x| cos_pi_ratio(i * x, size as u64))
                    .collect()
            })
            .collect()
    };
    let bx = basis(cx, w);
    let by = basis(cy, h);

    let mut factors = Vec::with_capacity((cx * cy) as usize);
    for (j, basis_y) in by.iter().enumerate() {
        for (i, basis_x) in bx.iter().enumerate() {
            let normalisation = if i == 0 && j == 0 { 1.0 } else { 2.0 };
            let mut sum = [0.0f64; 3];
            for (row, &cos_y) in pixels.chunks_exact(w).zip(basis_y) {
                for (px, &cos_x) in row.iter().zip(basis_x) {
                    let basis = normalisation * cos_x * cos_y;
                    for (total, &level) in sum.iter_mut().zip(px) {
                        *total += basis * LINEAR[usize::from(level)];
                    }
                }
            }
            let scale = 1.0 / (w * h) as f64;
            factors.push([sum[0] * scale, sum[1] * scale, sum[2] * scale]);
        }
    }

    let mut hash = String::with_capacity(4 + 2 * factors.len());
    encode83(u64::from((cx - 1) + (cy - 1) * 9), 1, &mut hash);
    let (dc, ac) = factors.split_first().expect("at least one component");
    let maximum = if ac.is_empty() {
        encode83(0, 1, &mut hash);
        1.0
    } else {
        let actual = ac.iter().flatten().fold(0.0f64, |m, v| m.max(v.abs()));
        let quantised = (actual * 166.0 - 0.5).floor().clamp(0.0, 82.0);
        encode83(quantised as u64, 1, &mut hash);
        (quantised + 1.0) / 166.0
    };
    let dc_value = (u64::from(encode_srgb(dc[0])) << 16)
        | (u64::from(encode_srgb(dc[1])) << 8)
        | u64::from(encode_srgb(dc[2]));
    encode83(dc_value, 4, &mut hash);
    for component in ac {
        let quantise = |v: f64| {
            let signed_sqrt = (v / maximum).abs().sqrt().copysign(v);
            (signed_sqrt * 9.0 + 9.5).floor().clamp(0.0, 18.0) as u64
        };
        let value =
            quantise(component[0]) * 19 * 19 + quantise(component[1]) * 19 + quantise(component[2]);
        encode83(value, 2, &mut hash);
    }
    hash
}

/// A linear-light value as an 8-bit sRGB level, rounded in sRGB space.
fn encode_srgb(value: f64) -> u8 {
    ENCODE_THRESHOLD.partition_point(|&t| t <= value) as u8
}

const BASE83: &[u8; 83] =
    b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz#$%*+,-.:;=?@[]^_{|}~";

fn encode83(value: u64, length: u32, out: &mut String) {
    for i in (0..length).rev() {
        let digit = (value / 83u64.pow(i)) % 83;
        out.push(char::from(BASE83[digit as usize]));
    }
}

/// `cos(pi * n / d)`, from additions, multiplications and one division.
///
/// The angle is reduced exactly in integers to the range 0 to pi/4, where a
/// Taylor polynomial of cosine or sine is accurate to about 1e-16.
pub(crate) fn cos_pi_ratio(n: u64, d: u64) -> f64 {
    debug_assert!(d > 0);
    // cos has period 2 pi and is even.
    let mut n = n % (2 * d);
    if n > d {
        n = 2 * d - n;
    }
    // Now 0 <= n/d <= 1. cos(pi - t) = -cos(t).
    if 2 * n > d {
        return -cos_pi_ratio(d - n, d);
    }
    // Now 0 <= n/d <= 1/2. cos(t) = sin(pi/2 - t).
    if 4 * n > d {
        // pi/2 - pi n/d = pi (d - 2n) / (2d), at most pi/4.
        return sin_small(std::f64::consts::PI * (d - 2 * n) as f64 / (2 * d) as f64);
    }
    cos_small(std::f64::consts::PI * n as f64 / d as f64)
}

/// Cosine for `0 <= x <= pi/4` from its Taylor series.
fn cos_small(x: f64) -> f64 {
    let x2 = x * x;
    // 1 - x²/2! + x⁴/4! - ... up to x²⁰/20!, in Horner form.
    let mut term = 1.0;
    for k in (1..=10u32).rev() {
        let denominator = f64::from((2 * k - 1) * (2 * k));
        term = 1.0 - x2 / denominator * term;
    }
    term
}

/// Sine for `0 <= x <= pi/4` from its Taylor series.
fn sin_small(x: f64) -> f64 {
    let x2 = x * x;
    let mut term = 1.0;
    for k in (1..=10u32).rev() {
        let denominator = f64::from((2 * k) * (2 * k + 1));
        term = 1.0 - x2 / denominator * term;
    }
    x * term
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cosine_matches_the_platform_closely() {
        // The platform's error grows with the angle, because it gets pi n / d
        // already rounded. Ours reduces the angle exactly first.
        for d in 1..40u64 {
            for n in 0..200u64 {
                let expected = (std::f64::consts::PI * n as f64 / d as f64).cos();
                let got = cos_pi_ratio(n, d);
                assert!(
                    (got - expected).abs() < 2e-13,
                    "{n}/{d}: {got} vs {expected}"
                );
            }
        }
        assert_eq!(cos_pi_ratio(0, 7), 1.0);
        assert_eq!(cos_pi_ratio(7, 7), -1.0);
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
