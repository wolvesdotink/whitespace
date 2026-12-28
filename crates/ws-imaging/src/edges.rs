//! The picture inside plain edges, such as the black bars beside a photo in a
//! wide frame.

use std::iter;

use crate::raster::{Frame, Layout, Window};

/// The most levels by which a plain line differs from its edge's colour.
const PLAIN: u8 = 8;
/// JPEG lets a picture bleed into the edge up to the end of the block that
/// holds both: over at most this many lines, by at most [`BLED`] levels.
const BLOCK: usize = 16;
const BLED: u8 = 48;
/// The least pixels a side of the picture has: one for each column of the
/// grid a fingerprint is taken from.
const MIN_SIDE: u32 = 64;
/// The picture is at least this part of the whole. An upright photo of 9:16
/// that fills the height of a wide frame of 16:9 is nearly a third.
const MIN_PART: u64 = 8;
/// Edges narrower than this part of a side leave the fingerprint of the whole
/// close to that of the picture.
const MIN_EDGE: u32 = 100;

/// Where the picture of `frame` is, as stored, or `None` without plain edges
/// and where little is inside them: a few words on a white page are nothing to
/// compare.
///
/// An edge is made of whole rows or columns with the colour of the first pixel
/// of the frame or, if that one has none, of the last. So a white sky inside
/// black bars stays.
pub(crate) fn picture(frame: &Frame<'_>) -> Option<Window> {
    match frame.layout() {
        Layout::Grey => picture_of::<1>(frame, distance),
        Layout::GreyAlpha => picture_of(frame, |&[v, a], &[w, b]| seen(([v], a), ([w], b))),
        Layout::Rgb => picture_of::<3>(frame, distance),
        Layout::Rgba => picture_of(frame, |&[r, g, b, a], &[u, v, w, x]| {
            seen(([r, g, b], a), ([u, v, w], x))
        }),
    }
}

/// [`picture`] for pixels of `N` bytes, with the levels between two of them.
fn picture_of<const N: usize>(
    frame: &Frame<'_>,
    distance: impl Fn(&[u8; N], &[u8; N]) -> u8,
) -> Option<Window> {
    let whole = frame.window();
    let pixels = frame.pixels().as_chunks::<N>().0;
    let cut = |side: u32, of: u32| of.saturating_sub(side) > of / MIN_EDGE;
    let is_cut = |part: &Window| cut(part.width, whole.width) || cut(part.height, whole.height);
    let inside = |edge: &[u8; N]| within(frame, |pixel| distance(pixel, edge)).filter(is_cut);
    let found = inside(pixels.first()?).or_else(|| inside(pixels.last()?))?;
    let area = |part: Window| crate::limits::pixels(part.width, part.height);
    let is_large = found.width.min(found.height) >= MIN_SIDE
        && area(found).saturating_mul(MIN_PART) >= area(whole);
    is_large.then_some(found)
}

/// What the frame holds inside edges of one colour, from the levels between it
/// and a pixel, `None` for nothing.
fn within<const N: usize>(frame: &Frame<'_>, distance: impl Fn(&[u8; N]) -> u8) -> Option<Window> {
    let whole = frame.window();
    let farthest = |row: &[[u8; N]]| row.iter().map(&distance).max().unwrap_or(0);
    let above = edge(frame.rows(whole).map(farthest)).filter(|&above| above < whole.height)?;
    let below = edge(frame.rows(whole).rev().map(farthest))?;
    let rows = Window {
        top: above,
        height: whole.height.checked_sub(above)?.checked_sub(below)?,
        ..whole
    };
    // Most pictures have no plain column at the side, which a few rows show.
    let mut sides = [true; 2];
    for row in frame.rows(rows) {
        let pixels = [row.first()?, row.last()?];
        for (side, pixel) in sides.iter_mut().zip(pixels) {
            *side = *side && distance(pixel) <= PLAIN;
        }
        if sides == [false; 2] {
            return Some(rows);
        }
    }
    let mut left = vec![0; usize::try_from(whole.width).ok()?];
    let mut right = left.clone();
    for row in frame.rows(rows) {
        widen(&mut left, row.iter().map(&distance));
        widen(&mut right, row.iter().rev().map(&distance));
    }
    let (before, after) = (edge(left.into_iter())?, edge(right.into_iter())?);
    Some(Window {
        left: before,
        width: whole.width.checked_sub(before)?.checked_sub(after)?,
        ..rows
    })
}

/// Notes the farthest pixel of each column, up to the first that is no edge.
fn widen(columns: &mut [u8], row: impl Iterator<Item = u8>) {
    for (farthest, pixel) in columns.iter_mut().zip(row) {
        *farthest = pixel.max(*farthest);
        if *farthest > BLED {
            break;
        }
    }
}

/// How many lines belong to an edge, from the farthest pixel of each.
fn edge(lines: impl Iterator<Item = u8>) -> Option<u32> {
    let mut lines = lines.peekable();
    let plain = iter::from_fn(|| lines.next_if(|&line| line <= PLAIN)).count();
    let block = if plain == 0 { 0 } else { BLOCK };
    let bled = lines.take(block).take_while(|&line| line <= BLED).count();
    u32::try_from(plain.checked_add(bled)?).ok()
}

/// The most levels between two pixels in one channel.
fn distance<const N: usize>(a: &[u8; N], b: &[u8; N]) -> u8 {
    let levels = a.iter().zip(b).map(|(a, b)| a.abs_diff(*b));
    levels.max().unwrap_or(0)
}

/// [`distance`] of two pixels with alpha as they look over white or over black,
/// the larger of the two: a transparent pixel may hold any colour.
fn seen<const C: usize>((a, over_a): ([u8; C], u8), (b, over_b): ([u8; C], u8)) -> u8 {
    // 255 for each level, so at most 255 * 255, and nothing saturates.
    let times = |level: u8, by: u8| u16::from(level).saturating_mul(by.into());
    let (white_a, white_b) = (times(!over_a, 255), times(!over_b, 255));
    let levels = a.into_iter().zip(b).map(|(a, b)| {
        let (a, b) = (times(a, over_a), times(b, over_b));
        let white = (a.saturating_add(white_a)).abs_diff(b.saturating_add(white_b));
        a.abs_diff(b).max(white)
    });
    u8::try_from(levels.max().unwrap_or(0) / 255).unwrap_or(u8::MAX)
}
