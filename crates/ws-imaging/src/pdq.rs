//! The fingerprint by which a list of known pictures finds one again: PDQ,
//! 256 bits that stay nearly the same when a picture is resized or saved
//! again.
//!
//! The steps, their constants and the order of their sums follow the C++ at
//! <https://github.com/facebook/ThreatExchange/tree/main/pdq>, whose licence
//! is in `licenses/pdq`, so a picture of at most [`MAX_SIDE`] pixels on its
//! longer side gets the bits the C++ gives it.

use std::iter;
use std::num::NonZeroU32;

use crate::hints::cos_pi_ratio;
use crate::raster::{self, Frame, Working};
use crate::{DeriveError, Orientation, edges};

/// The longer side a larger picture is scaled to first.
const MAX_SIDE: u32 = 512;
/// The shortest side of a picture that has a fingerprint.
const MIN_SIDE: u32 = 5;
/// The columns and rows the picture is blurred down to.
const GRID: usize = 64;
/// The waves along each side whose strengths give the bits.
const WAVES: u64 = 16;
/// The steps in brightness between neighbours of the grid, in hundredths of
/// the way from black to white, below which the picture is too flat to tell
/// it from others. PDQ calls it a quality of 50, a ninetieth.
const MIN_STEPS: f32 = 50.0 * 90.0;

/// The fingerprints of the frame as shown and of the [picture](edges::picture)
/// inside its plain edges, if it has any. Each over white and, if a part of it
/// is transparent, over black too, since a picture drawn in transparency alone
/// may show over one of them only. Without those too flat to compare, so there
/// may be none.
pub(crate) fn fingerprints(
    frame: &Frame<'_>,
    orientation: Orientation,
) -> Result<Vec<[u8; 32]>, DeriveError> {
    let mut found = Vec::new();
    for part in iter::once(frame.window()).chain(edges::picture(frame)) {
        let image = raster::downscale_part(frame, part, orientation, MAX_SIDE)?;
        if image.width.min(image.height) < MIN_SIDE {
            continue;
        }
        found.extend(over(&image, u8::MAX)?);
        if image.pixels.iter().any(|&[.., alpha]| alpha < u8::MAX) {
            found.extend(over(&image, 0)?);
        }
    }
    Ok(found)
}

/// The fingerprint of the image over a grey of this level.
fn over(image: &Working, level: u8) -> Result<Option<[u8; 32]>, DeriveError> {
    let width = usize::try_from(image.width).map_err(|_| raster::unreachable())?;
    let mut pixels = raster::flatten(image, [level; 3]).into_iter();
    let mut rows: Vec<Vec<f32>> = (0..image.height)
        .map(|_| pixels.by_ref().take(width).map(luma).collect())
        .collect();
    for _ in 0..2 {
        rows = blurred_and_turned(&blurred_and_turned(&rows));
    }
    let grid = grid(&rows).ok_or_else(raster::unreachable)?;
    Ok((steps(&grid) >= MIN_STEPS).then(|| bits(&grid)))
}

fn luma([r, g, b]: [u8; 3]) -> f32 {
    0.299 * f32::from(r) + 0.587 * f32::from(g) + 0.114 * f32::from(b)
}

/// Each value replaced by the mean of the ones around it in its row, over half
/// the width of a cell of the grid, with rows and columns exchanged.
fn blurred_and_turned(rows: &[Vec<f32>]) -> Vec<Vec<f32>> {
    let width = rows.first().map_or(0, Vec::len);
    let window = width.div_ceil(2 * GRID);
    let ahead = window / 2;
    let behind = window.saturating_sub(ahead).saturating_sub(1);
    let mut columns = vec![Vec::with_capacity(rows.len()); width];
    for row in rows {
        let (mut enter, mut leave) = (row.iter(), row.iter());
        let (mut sum, mut count) = (0.0f32, 0.0f32);
        for value in enter.by_ref().take(ahead) {
            sum += value;
            count += 1.0;
        }
        for (at, column) in columns.iter_mut().enumerate() {
            if let Some(value) = enter.next() {
                sum += value;
                count += 1.0;
            }
            if at > behind
                && let Some(value) = leave.next()
            {
                sum -= value;
                count -= 1.0;
            }
            column.push(sum / count);
        }
    }
    columns
}

/// The value in the middle of each cell of the grid. `None` only for rows of
/// different lengths or none, which no image has.
fn grid(rows: &[Vec<f32>]) -> Option<Vec<Vec<f32>>> {
    // The middle of cell `at` along a side, below `side`.
    let middle = |at: usize, side: usize| {
        let halves = at.saturating_mul(2).saturating_add(1);
        halves.saturating_mul(side) / (2 * GRID)
    };
    (0..GRID)
        .map(|y| {
            let row = rows.get(middle(y, rows.len()))?;
            (0..GRID)
                .map(|x| row.get(middle(x, row.len())).copied())
                .collect()
        })
        .collect()
}

/// The steps in brightness between neighbours, each cut to whole hundredths.
fn steps(grid: &[Vec<f32>]) -> f32 {
    let step = |a: &f32, b: &f32| ((a - b) * 100.0 / 255.0).abs().trunc();
    let down = grid.iter().zip(grid.iter().skip(1));
    let down = down.flat_map(|(row, next)| row.iter().zip(next));
    let across = grid
        .iter()
        .flat_map(|row| row.iter().zip(row.iter().skip(1)));
    down.chain(across).fold(0.0, |sum, (a, b)| sum + step(a, b))
}

/// For each pair of waves, whether the picture holds more of it than of the
/// median one. The last pair is the first bit, as PDQ writes it.
fn bits(grid: &[Vec<f32>]) -> [u8; 32] {
    const SIDE: NonZeroU32 = NonZeroU32::MIN.saturating_add(127);
    // The cosine transform without its scale, which moves no bit.
    let waves: Vec<Vec<f64>> = (1..=WAVES)
        .map(|wave| {
            let halves = (1u64..).step_by(2).take(GRID);
            halves
                .map(|half| cos_pi_ratio(wave.saturating_mul(half), SIDE))
                .collect()
        })
        .collect();
    let mut strengths = Vec::new();
    for down in &waves {
        let mut sums = [0.0f64; GRID];
        for (row, cosine) in grid.iter().zip(down) {
            for (sum, &value) in sums.iter_mut().zip(row) {
                *sum += cosine * f64::from(value);
            }
        }
        for across in &waves {
            let products = sums.iter().zip(across).map(|(sum, cosine)| sum * cosine);
            strengths.push(products.fold(0.0, |total, product| total + product));
        }
    }
    let mut sorted = strengths.clone();
    sorted.sort_by(f64::total_cmp);
    let median = sorted.get(127).copied().unwrap_or_default();
    let mut bytes = [0u8; 32];
    for (byte, eight) in bytes
        .iter_mut()
        .zip(strengths.as_chunks::<8>().0.iter().rev())
    {
        for &strength in eight.iter().rev() {
            *byte = (*byte << 1) | u8::from(strength > median);
        }
    }
    bytes
}
