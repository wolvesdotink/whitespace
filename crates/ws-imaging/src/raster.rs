//! Decoded pixels and the small working image the hints and the preview
//! come from.

use std::num::NonZeroU64;

use crate::{DeriveError, Orientation};

/// The channels of a decoded pixel, 8 bits each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Layout {
    Grey,
    GreyAlpha,
    Rgb,
    Rgba,
}

impl Layout {
    pub(crate) const fn channels(self) -> usize {
        match self {
            Self::Grey => 1,
            Self::GreyAlpha => 2,
            Self::Rgb => 3,
            Self::Rgba => 4,
        }
    }

    /// The layout with `channels` bytes per pixel.
    pub(crate) const fn from_channels(channels: usize) -> Option<Self> {
        match channels {
            1 => Some(Self::Grey),
            2 => Some(Self::GreyAlpha),
            3 => Some(Self::Rgb),
            4 => Some(Self::Rgba),
            _ => None,
        }
    }
}

/// One decoded frame, as stored, before the orientation. [`Frame::new`]
/// refuses pixels of another length than the size and layout give, so
/// every frame holds exactly its pixels.
pub(crate) struct Frame<'a> {
    width: u32,
    height: u32,
    layout: Layout,
    pixels: &'a [u8],
    profile: &'a [u8],
}

impl<'a> Frame<'a> {
    /// A frame of `width` by `height` pixels in `layout`, or a refusal if
    /// `pixels` does not hold exactly that many. The decoders give exactly
    /// that many, so the refusal names a defect in the crate; the property
    /// tests check that no input reaches it.
    pub(crate) fn new(
        width: u32,
        height: u32,
        layout: Layout,
        pixels: &'a [u8],
    ) -> Result<Self, crate::Refusal> {
        let expected = u64::try_from(layout.channels())
            .ok()
            .and_then(|channels| crate::limits::pixels(width, height).checked_mul(channels));
        if expected != u64::try_from(pixels.len()).ok() {
            return Err(WRONG_SIZE);
        }
        Ok(Frame {
            width,
            height,
            layout,
            pixels,
            profile: &[],
        })
    }

    /// The frame of an image that embeds the ICC profile `profile`.
    pub(crate) const fn with_profile(self, profile: &'a [u8]) -> Self {
        Self { profile, ..self }
    }

    /// The ICC profile of a JPEG or an AVIF, empty for none. No other decoder
    /// gives it.
    pub(crate) const fn profile(&self) -> &'a [u8] {
        self.profile
    }

    pub(crate) const fn width(&self) -> u32 {
        self.width
    }

    pub(crate) const fn height(&self) -> u32 {
        self.height
    }

    pub(crate) const fn layout(&self) -> Layout {
        self.layout
    }

    pub(crate) const fn pixels(&self) -> &'a [u8] {
        self.pixels
    }

    /// The whole frame.
    pub(crate) const fn window(&self) -> Window {
        Window {
            left: 0,
            top: 0,
            width: self.width,
            height: self.height,
        }
    }

    /// The rows of `window`, for the layout with `N` channels.
    pub(crate) fn rows<const N: usize>(
        &self,
        window: Window,
    ) -> impl DoubleEndedIterator<Item = &'a [[u8; N]]> + use<'a, N> {
        let pixels = self.pixels.as_chunks::<N>().0;
        let (row, left) = (self.width as usize, window.left as usize);
        let bottom = window.top.saturating_add(window.height);
        // [`Frame::new`] checked that every pixel has a place in memory, so
        // the place of none saturates.
        (window.top as usize..bottom as usize).filter_map(move |y| {
            let from = y.saturating_mul(row).saturating_add(left);
            pixels.get(from..)?.get(..window.width as usize)
        })
    }
}

/// A part of a frame, as stored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Window {
    pub(crate) left: u32,
    pub(crate) top: u32,
    pub(crate) width: u32,
    pub(crate) height: u32,
}

/// The refusal for a decoded frame whose pixels do not match its size,
/// which no input may reach (see [`Frame::new`]).
pub(crate) const WRONG_SIZE: crate::Refusal =
    crate::Refusal::Defect("a decoded frame that does not hold exactly its pixels");

/// A small image in straight (not premultiplied) RGBA, as shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Working {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixels: Vec<[u8; 4]>,
}

/// The error for a state of the scaling that no frame reaches: every
/// position lies inside its frame and every box inside the working image.
const UNREACHABLE: &str = "the image could not be scaled";

pub(crate) fn unreachable() -> DeriveError {
    DeriveError::Preview(UNREACHABLE.into())
}

/// The size of an image of `width` by `height` scaled down so that neither
/// side exceeds `max_side`, keeping the aspect ratio to the nearest pixel
/// and each side at least 1. An image that fits is not scaled. `None` only
/// for a side of 0, which no frame has.
pub(crate) fn fit(width: u32, height: u32, max_side: u32) -> Option<(u32, u32)> {
    if width <= max_side && height <= max_side {
        return Some((width, height));
    }
    let scale = |short: u32, long: u32| {
        // `short` times `max_side` fits in a u64, and the quotient is at
        // most `max_side`, because `short` is at most `long`.
        let scaled = u64::from(short)
            .saturating_mul(u64::from(max_side))
            .checked_add(u64::from(long) / 2)?
            .checked_div(u64::from(long))?;
        u32::try_from(scaled).ok().map(|s| s.max(1))
    };
    if width >= height {
        Some((max_side, scale(height, width)?))
    } else {
        Some((scale(width, height)?, max_side))
    }
}

/// Applies the orientation and scales the frame down to fit in `max_side`
/// by averaging boxes of pixels, weighted by alpha.
///
/// Each stored pixel adds to exactly one box, so the work is one pass over
/// the frame. All arithmetic is on integers, so every platform gets the
/// same result.
pub(crate) fn downscale(
    frame: &Frame<'_>,
    orientation: Orientation,
    max_side: u32,
) -> Result<Working, DeriveError> {
    downscale_part(frame, frame.window(), orientation, max_side)
}

/// [`downscale`] of a part of the frame, as if it were a frame of its own.
pub(crate) fn downscale_part(
    frame: &Frame<'_>,
    part: Window,
    orientation: Orientation,
    max_side: u32,
) -> Result<Working, DeriveError> {
    let to = (orientation, max_side);
    match frame.layout {
        Layout::Grey => scale::<1>(frame, part, to, |&[v]| (v, v, v, 255)),
        Layout::GreyAlpha => scale::<2>(frame, part, to, |&[v, a]| (v, v, v, a)),
        Layout::Rgb => scale::<3>(frame, part, to, |&[r, g, b]| (r, g, b, 255)),
        Layout::Rgba => scale::<4>(frame, part, to, |&[r, g, b, a]| (r, g, b, a)),
    }
}

/// [`downscale_part`] for pixels of `N` bytes, which `rgba` reads.
fn scale<const N: usize>(
    frame: &Frame<'_>,
    part: Window,
    (orientation, max_side): (Orientation, u32),
    rgba: impl Fn(&[u8; N]) -> (u8, u8, u8, u8),
) -> Result<Working, DeriveError> {
    let (w, h) = (part.width, part.height);
    let (shown_w, shown_h) = if orientation.swaps_axes() {
        (h, w)
    } else {
        (w, h)
    };
    let (tw, th) = fit(shown_w, shown_h, max_side).ok_or_else(unreachable)?;
    // The box of each shown column and row: `pos * target / shown`, below
    // `target` because `pos` is below `shown`.
    let boxes = |shown: u32, target: u32| -> Result<Vec<usize>, DeriveError> {
        (0..shown)
            .map(|pos| {
                u64::from(pos)
                    .saturating_mul(u64::from(target))
                    .checked_div(u64::from(shown))
                    .and_then(|b| usize::try_from(b).ok())
                    .ok_or_else(unreachable)
            })
            .collect()
    };
    let col = boxes(shown_w, tw)?;
    let row = boxes(shown_h, th)?;
    let (tw_usize, th_usize) = (
        usize::try_from(tw).map_err(|_| unreachable())?,
        usize::try_from(th).map_err(|_| unreachable())?,
    );

    // Per box: count, alpha sum, and red, green and blue weighted by alpha.
    // A frame has at most 2^32 by 2^32 pixels, each adding at most 255 *
    // 255 to a sum, so no sum overflows a u64 and no addition saturates.
    let mut sums = vec![vec![[0u64; 5]; tw_usize]; th_usize];
    // Each row of the part holds exactly its `w` pixels.
    let rows = (0..h).zip(frame.rows::<N>(part));
    let pixels = rows.flat_map(|(y, line)| (0..w).zip(line).map(move |(x, px)| (x, y, px)));
    for (x, y, px) in pixels {
        let (r, g, b, a) = rgba(px);
        let (dx, dy) = orientation
            .display_position(x, y, w, h)
            .ok_or_else(unreachable)?;
        let (Some(&bx), Some(&by)) = (col.get(dx as usize), row.get(dy as usize)) else {
            return Err(unreachable());
        };
        let cell = sums
            .get_mut(by)
            .and_then(|line| line.get_mut(bx))
            .ok_or_else(unreachable)?;
        let a = u64::from(a);
        let [count, alpha, red, green, blue] = cell;
        *count = count.saturating_add(1);
        *alpha = alpha.saturating_add(a);
        *red = red.saturating_add(a.saturating_mul(u64::from(r)));
        *green = green.saturating_add(a.saturating_mul(u64::from(g)));
        *blue = blue.saturating_add(a.saturating_mul(u64::from(b)));
    }

    let pixels = sums
        .iter()
        .flatten()
        .map(|&[count, a, r, g, b]| {
            let alpha = div_round(a, count);
            if a == 0 {
                [0, 0, 0, 0]
            } else {
                [div_round(r, a), div_round(g, a), div_round(b, a), alpha]
            }
        })
        .collect();
    Ok(Working {
        width: tw,
        height: th,
        pixels,
    })
}

/// `n / d` rounded to the nearest integer, at most 255, and 0 for `d` 0.
/// The sums it divides stay far below `u64::MAX`, so the addition does not
/// saturate.
pub(crate) fn div_round(n: u64, d: u64) -> u8 {
    let Some(divisor) = NonZeroU64::new(d) else {
        return 0;
    };
    u8::try_from(n.saturating_add(d / 2) / divisor).unwrap_or(u8::MAX)
}

/// Puts the image over an opaque background colour.
pub(crate) fn flatten(image: &Working, background: [u8; 3]) -> Vec<[u8; 3]> {
    image
        .pixels
        .iter()
        .map(|&[r, g, b, a]| {
            // (c a + bg (255 - a) + 127) / 255, with `!a` for 255 - a: at
            // most 255 * 255 + 127 before the division, so nothing
            // saturates and the quotient fits in a byte.
            let over = |c: u8, bg: u8| {
                let (c, bg, a, rest) = (u32::from(c), u32::from(bg), u32::from(a), u32::from(!a));
                let sum = (c.saturating_mul(a))
                    .saturating_add(bg.saturating_mul(rest))
                    .saturating_add(127);
                u8::try_from(sum / 255).unwrap_or(u8::MAX)
            };
            [
                over(r, background[0]),
                over(g, background[1]),
                over(b, background[2]),
            ]
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fit_keeps_ratio_and_small_images() {
        assert_eq!(fit(10, 20, 128), Some((10, 20)));
        assert_eq!(fit(4000, 3000, 128), Some((128, 96)));
        assert_eq!(fit(3000, 4000, 128), Some((96, 128)));
        assert_eq!(fit(1080, 1920, 128), Some((72, 128)));
        assert_eq!(fit(16384, 1, 128), Some((128, 1)));
        assert_eq!(fit(1, 16384, 128), Some((1, 128)));
        // Sides that do not scale to whole pixels round to the nearest,
        // halves up, and to at least 1: 2999 * 128 / 4000 is 95.97,
        // 2000 * 128 / 3000 is 85.33, 1001 * 128 / 2560 is 50.05 and
        // 1010 * 128 / 2560 is 50.5; 1 * 128 / 129 is 0.99, 1 * 128 / 256
        // is 0.5, 3 * 128 / 256 is 1.5 and 5 * 128 / 256 is 2.5.
        assert_eq!(fit(4000, 2999, 128), Some((128, 96)));
        assert_eq!(fit(2999, 4000, 128), Some((96, 128)));
        assert_eq!(fit(3000, 2000, 128), Some((128, 85)));
        assert_eq!(fit(2560, 1001, 128), Some((128, 50)));
        assert_eq!(fit(2560, 1010, 128), Some((128, 51)));
        assert_eq!(fit(129, 128, 128), Some((128, 127)));
        assert_eq!(fit(129, 1, 128), Some((128, 1)));
        assert_eq!(fit(256, 1, 128), Some((128, 1)));
        assert_eq!(fit(256, 3, 128), Some((128, 2)));
        assert_eq!(fit(256, 5, 128), Some((128, 3)));
    }

    /// A position outside the stored image has no place in the shown one:
    /// none of the orientations maps it to an edge.
    #[test]
    fn positions_outside_the_image_map_nowhere() {
        let (w, h) = (5u32, 3u32);
        for value in 1..=8 {
            let o = Orientation::from_exif(value).unwrap();
            for (x, y) in [(w, 0), (0, h), (w, h), (u32::MAX, 1), (1, u32::MAX)] {
                assert_eq!(o.display_position(x, y, w, h), None, "{value} {x} {y}");
            }
            assert!(o.display_position(w - 1, h - 1, w, h).is_some(), "{value}");
            assert_eq!(o.display_position(0, 0, 0, 0), None, "{value}");
        }
    }

    #[test]
    fn averages_weight_by_alpha() {
        // A transparent red pixel and an opaque blue one, into one box.
        let pixels = [255, 0, 0, 0, 0, 0, 255, 255];
        let frame = Frame::new(2, 1, Layout::Rgba, &pixels).unwrap();
        let out = downscale(&frame, Orientation::Normal, 1).unwrap();
        assert_eq!(out.pixels, vec![[0, 0, 255, 128]]);
    }
}
