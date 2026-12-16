//! Decoded pixels and the small working image the hints and the preview
//! come from.

use crate::Orientation;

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

/// One decoded frame, as stored, before the orientation.
pub(crate) struct Frame<'a> {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) layout: Layout,
    pub(crate) pixels: &'a [u8],
}

/// A small image in straight (not premultiplied) RGBA, as shown.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Working {
    pub(crate) width: u32,
    pub(crate) height: u32,
    pub(crate) pixels: Vec<[u8; 4]>,
}

/// The size of an image of `width` by `height` scaled down so that neither
/// side exceeds `max_side`, keeping the aspect ratio to the nearest pixel
/// and each side at least 1. An image that fits is not scaled.
pub(crate) fn fit(width: u32, height: u32, max_side: u32) -> (u32, u32) {
    if width <= max_side && height <= max_side {
        return (width, height);
    }
    let scale = |short: u32, long: u32| {
        let scaled =
            (u64::from(short) * u64::from(max_side) + u64::from(long) / 2) / u64::from(long);
        // At most `max_side`, because `short` is at most `long`.
        (scaled as u32).max(1)
    };
    if width >= height {
        (max_side, scale(height, width))
    } else {
        (scale(width, height), max_side)
    }
}

/// Applies the orientation and scales the frame down to fit in `max_side`
/// by averaging boxes of pixels, weighted by alpha.
///
/// Each stored pixel adds to exactly one box, so the work is one pass over
/// the frame. All arithmetic is on integers, so every platform gets the
/// same result.
pub(crate) fn downscale(frame: &Frame<'_>, orientation: Orientation, max_side: u32) -> Working {
    let (w, h) = (frame.width, frame.height);
    let (shown_w, shown_h) = if orientation.swaps_axes() {
        (h, w)
    } else {
        (w, h)
    };
    let (tw, th) = fit(shown_w, shown_h, max_side);
    let box_of = |pos: u32, shown: u32, target: u32| {
        (u64::from(pos) * u64::from(target) / u64::from(shown)) as u32
    };
    let col: Vec<u32> = (0..shown_w).map(|x| box_of(x, shown_w, tw)).collect();
    let row: Vec<u32> = (0..shown_h).map(|y| box_of(y, shown_h, th)).collect();

    // Per box: count, alpha sum, and red, green and blue weighted by alpha.
    let mut sums = vec![[0u64; 5]; tw as usize * th as usize];
    let channels = frame.layout.channels();
    let row_len = w as usize * channels;
    for (y, line) in frame
        .pixels
        .chunks_exact(row_len)
        .take(h as usize)
        .enumerate()
    {
        for (x, px) in line.chunks_exact(channels).enumerate() {
            let (r, g, b, a) = match frame.layout {
                Layout::Grey => (px[0], px[0], px[0], 255),
                Layout::GreyAlpha => (px[0], px[0], px[0], px[1]),
                Layout::Rgb => (px[0], px[1], px[2], 255),
                Layout::Rgba => (px[0], px[1], px[2], px[3]),
            };
            let (dx, dy) = orientation.display_position(x as u32, y as u32, w, h);
            let cell =
                &mut sums[row[dy as usize] as usize * tw as usize + col[dx as usize] as usize];
            let a = u64::from(a);
            cell[0] += 1;
            cell[1] += a;
            cell[2] += a * u64::from(r);
            cell[3] += a * u64::from(g);
            cell[4] += a * u64::from(b);
        }
    }

    let pixels = sums
        .iter()
        .map(|&[count, a, r, g, b]| {
            let alpha = div_round(a, count);
            if a == 0 {
                [0, 0, 0, 0]
            } else {
                [div_round(r, a), div_round(g, a), div_round(b, a), alpha]
            }
        })
        .collect();
    Working {
        width: tw,
        height: th,
        pixels,
    }
}

/// `n / d` rounded to the nearest integer, for results that fit in a byte.
fn div_round(n: u64, d: u64) -> u8 {
    if d == 0 {
        return 0;
    }
    ((n + d / 2) / d).min(255) as u8
}

/// Puts the image over an opaque background colour.
pub(crate) fn flatten(image: &Working, background: [u8; 3]) -> Vec<[u8; 3]> {
    image
        .pixels
        .iter()
        .map(|&[r, g, b, a]| {
            let over = |c: u8, bg: u8| {
                let (c, bg, a) = (u32::from(c), u32::from(bg), u32::from(a));
                ((c * a + bg * (255 - a) + 127) / 255) as u8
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
        assert_eq!(fit(10, 20, 128), (10, 20));
        assert_eq!(fit(4000, 3000, 128), (128, 96));
        assert_eq!(fit(3000, 4000, 128), (96, 128));
        assert_eq!(fit(1080, 1920, 128), (72, 128));
        assert_eq!(fit(16384, 1, 128), (128, 1));
        assert_eq!(fit(1, 16384, 128), (1, 128));
    }

    #[test]
    fn orientation_maps_are_bijections() {
        let (w, h) = (5u32, 3u32);
        for value in 1..=8 {
            let o = Orientation::from_exif(value).unwrap();
            let (sw, sh) = if o.swaps_axes() { (h, w) } else { (w, h) };
            let mut seen = vec![false; (w * h) as usize];
            for y in 0..h {
                for x in 0..w {
                    let (dx, dy) = o.display_position(x, y, w, h);
                    assert!(dx < sw && dy < sh, "{value}");
                    let i = (dy * sw + dx) as usize;
                    assert!(!seen[i], "{value}");
                    seen[i] = true;
                }
            }
        }
    }

    #[test]
    fn rotation_moves_the_corner() {
        // A 2 by 1 image: red at the left, blue at the right.
        let pixels = [255, 0, 0, 0, 0, 255];
        let frame = Frame {
            width: 2,
            height: 1,
            layout: Layout::Rgb,
            pixels: &pixels,
        };
        let out = downscale(&frame, Orientation::Rotate90, 128);
        // Turned clockwise, the image is 1 by 2 with red at the top.
        assert_eq!((out.width, out.height), (1, 2));
        assert_eq!(out.pixels, vec![[255, 0, 0, 255], [0, 0, 255, 255]]);
        let out = downscale(&frame, Orientation::Rotate270, 128);
        assert_eq!(out.pixels, vec![[0, 0, 255, 255], [255, 0, 0, 255]]);
    }

    #[test]
    fn averages_weight_by_alpha() {
        // A transparent red pixel and an opaque blue one, into one box.
        let pixels = [255, 0, 0, 0, 0, 0, 255, 255];
        let frame = Frame {
            width: 2,
            height: 1,
            layout: Layout::Rgba,
            pixels: &pixels,
        };
        let out = downscale(&frame, Orientation::Normal, 1);
        assert_eq!(out.pixels, vec![[0, 0, 255, 128]]);
    }
}
