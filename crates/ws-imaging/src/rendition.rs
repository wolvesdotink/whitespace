//! Smaller versions of a photo: JPEG from the pixels as shown, so without an
//! orientation, and with the photo's ICC profile.

use crate::raster::{self, Frame, Layout};
use crate::{DeriveError, Orientation, RENDITION_QUALITY, RENDITION_SIDES, Rendition};

fn failed(reason: impl ToString) -> DeriveError {
    DeriveError::Rendition(reason.to_string())
}

/// The versions of `frame`, the largest first: for each of [`RENDITION_SIDES`]
/// the frame exceeds, one of fewer than `original` bytes, if there is one.
pub(crate) fn all(
    frame: &Frame<'_>,
    orientation: Orientation,
    original: usize,
) -> Result<Vec<Rendition>, DeriveError> {
    let mut made = Vec::new();
    for side in RENDITION_SIDES {
        if frame.width().max(frame.height()) <= side {
            continue;
        }
        let version = match frame.layout() {
            Layout::Grey => encode::<1>(frame, orientation, side, jpeg_encoder::ColorType::Luma)?,
            Layout::Rgb => encode::<3>(frame, orientation, side, jpeg_encoder::ColorType::Rgb)?,
            Layout::GreyAlpha | Layout::Rgba => return Err(failed("a JPEG with an alpha channel")),
        };
        if version.bytes.len() < original {
            made.push(version);
        }
    }
    Ok(made)
}

fn encode<const N: usize>(
    frame: &Frame<'_>,
    orientation: Orientation,
    side: u32,
    colour: jpeg_encoder::ColorType,
) -> Result<Rendition, DeriveError> {
    let (width, height, pixels) = scale::<N>(frame, orientation, side)?;
    let mut bytes = Vec::new();
    // The encoder's own tables: for others it writes a scan for each
    // component, which this crate refuses.
    let mut encoder = jpeg_encoder::Encoder::new(&mut bytes, RENDITION_QUALITY);
    encoder.set_chroma_subsampling_method(jpeg_encoder::ChromaSubsamplingMethod::Average);
    encoder.add_icc_profile(frame.profile()).map_err(failed)?;
    let sides = (u16::try_from(width), u16::try_from(height));
    let (Ok(w), Ok(h)) = sides else {
        return Err(failed("a side above 65535 pixels"));
    };
    encoder.encode(&pixels, w, h, colour).map_err(failed)?;
    Ok(Rendition {
        width,
        height,
        bytes,
    })
}

/// How the pixel at one place of a side is shared between two boxes, in parts
/// of a box: `first` to the one being filled, and if that `ends` there, `rest`
/// to the next.
struct Share {
    first: u64,
    rest: u64,
    ends: bool,
}

/// The shares along a side of `source` pixels scaled to `target`, which is not
/// larger: a pixel covers `target` parts and a box takes `source`, so none
/// reaches a third box.
fn shares(source: u32, target: u32) -> Vec<Share> {
    let (source, target) = (u64::from(source), u64::from(target));
    let mut filled = 0u64;
    (0..source)
        .map(|_| {
            let first = target.min(source.saturating_sub(filled));
            let rest = target.saturating_sub(first);
            let ends = filled.saturating_add(first) == source;
            filled = if ends {
                rest
            } else {
                filled.saturating_add(first)
            };
            Share { first, rest, ends }
        })
        .collect()
}

/// Adds `share` parts of `value` to the sums of a box. A frame has at most
/// 65535 pixels on a side, so a sum is at most 255 * 2^32 and none saturates.
fn add<const N: usize>(sums: &mut [u64; N], value: [u64; N], share: u64) {
    for (sum, value) in sums.iter_mut().zip(value) {
        *sum = sum.saturating_add(value.saturating_mul(share));
    }
}

/// The frame as shown, scaled down to `side` pixels on its longer side: its
/// size and its pixels of `N` bytes. Each is the mean of the area it covers, a
/// pixel on an edge counted by its part on each side of it. Averaging whole
/// pixels, as [`raster::downscale`] does for a preview, would mix one and two
/// of them in turn at these sizes and break thin lines.
fn scale<const N: usize>(
    frame: &Frame<'_>,
    orientation: Orientation,
    side: u32,
) -> Result<(u32, u32, Vec<u8>), DeriveError> {
    let unreached = || failed("the photo could not be scaled");
    let (w, h) = (frame.width(), frame.height());
    let (tw, th) = raster::fit(w, h, side).ok_or_else(unreached)?;
    let (width, height) = if orientation.swaps_axes() {
        (th, tw)
    } else {
        (tw, th)
    };
    let size = |side: u32| usize::try_from(side).map_err(failed);
    let line = size(width)?;
    let mut out = vec![0u8; line.saturating_mul(size(height)?).saturating_mul(N)];
    let area = u64::from(w).saturating_mul(u64::from(h));

    let (columns, rows) = (shares(w, tw), shares(h, th));
    let empty = vec![[0u64; N]; size(tw)?];
    let (mut across, mut down) = (empty.clone(), empty.clone());
    let mut y = 0u32;
    let mut pixels = frame.pixels().as_chunks::<N>().0.iter();
    for row in &rows {
        let mut cells = across.iter_mut();
        let mut sums = [0u64; N];
        // The columns come first: after the last one, `zip` takes no pixel of
        // the next line.
        for (column, pixel) in columns.iter().zip(pixels.by_ref()) {
            let pixel = pixel.map(u64::from);
            add(&mut sums, pixel, column.first);
            if column.ends {
                *cells.next().ok_or_else(unreached)? = sums;
                sums = [0; N];
                add(&mut sums, pixel, column.rest);
            }
        }
        for (sums, &cell) in down.iter_mut().zip(&across) {
            add(sums, cell, row.first);
        }
        if !row.ends {
            continue;
        }
        for (x, sums) in (0..tw).zip(&down) {
            let (sx, sy) = orientation
                .display_position(x, y, tw, th)
                .ok_or_else(unreached)?;
            let at = size(sy)?.saturating_mul(line).saturating_add(size(sx)?);
            let place = out.as_chunks_mut::<N>().0.get_mut(at);
            *place.ok_or_else(unreached)? = sums.map(|sum| raster::div_round(sum, area));
        }
        y = y.saturating_add(1);
        down.clone_from(&empty);
        for (sums, &cell) in down.iter_mut().zip(&across) {
            add(sums, cell, row.rest);
        }
    }
    Ok((width, height, out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ImageType, Limits, MediaProcessor, RustProcessor, jpeg};

    #[test]
    fn a_pixel_on_an_edge_counts_on_each_side_by_its_part() {
        // Three pixels to two: each box is one and a half of them.
        let row = [0, 90, 180];
        let frame = Frame::new(3, 1, Layout::Grey, &row).unwrap();
        let (w, h, out) = scale::<1>(&frame, Orientation::Normal, 2).unwrap();
        assert_eq!((w, h, &out[..]), (2, 1, &[30, 150][..]));
        // Turned, with both sides scaled: 3 by 3 to 2 by 2.
        let square = [0, 0, 0, 0, 0, 0, 0, 0, 180];
        let frame = Frame::new(3, 3, Layout::Grey, &square).unwrap();
        let (.., out) = scale::<1>(&frame, Orientation::Rotate90, 2).unwrap();
        assert_eq!(out, [0, 0, 80, 0]);
    }

    /// A photo of `width` by `height`: red to the right, blue to the bottom,
    /// under grain that a smaller version does not have.
    fn photo(width: u16, height: u16, extra: &[(u8, Vec<u8>)]) -> Vec<u8> {
        let ramp = |at: u16, side: u16| u32::from(at) * 200 / u32::from(side);
        let pixels = (0..height).flat_map(|y| {
            (0..width).flat_map(move |x| {
                let grain = (u32::from(x) * 7919 + u32::from(y) * 104_729) % 41;
                [ramp(x, width) + grain, 60 + grain, ramp(y, height) + grain].map(|v| v as u8)
            })
        });
        let mut bytes = Vec::new();
        let mut encoder = jpeg_encoder::Encoder::new(&mut bytes, 90);
        for (number, data) in extra {
            encoder.add_app_segment(*number, data.clone()).unwrap();
        }
        let pixels: Vec<u8> = pixels.collect();
        encoder
            .encode(&pixels, width, height, jpeg_encoder::ColorType::Rgb)
            .unwrap();
        bytes
    }

    fn sizes(bytes: &[u8]) -> Vec<(u32, u32)> {
        let made = RustProcessor::default().renditions(bytes).unwrap();
        assert!(made.iter().all(|version| version.bytes.len() < bytes.len()));
        made.iter().map(|v| (v.width, v.height)).collect()
    }

    #[test]
    fn only_smaller_versions_are_made() {
        assert_eq!(sizes(&photo(1600, 200, &[])), [(1440, 180), (720, 90)]);
        assert_eq!(sizes(&photo(1440, 200, &[])), [(720, 100)]);
        assert_eq!(sizes(&photo(720, 200, &[])), []);
        // An original already packed more tightly than a version would be.
        let grain: Vec<u8> = (0..721 * 8u32).map(|at| (at * 37 % 251) as u8).collect();
        let mut tight = Vec::new();
        jpeg_encoder::Encoder::new(&mut tight, 1)
            .encode(&grain, 721, 8, jpeg_encoder::ColorType::Luma)
            .unwrap();
        assert_eq!(sizes(&tight), []);
    }

    #[test]
    fn a_version_shows_the_photo_turned_and_with_its_profile() {
        // A big-endian TIFF block with the orientation 6 alone.
        let turned = b"Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01\0\x06\0\0\0\0\0\0";
        let mut profile = vec![0u8; 132];
        profile[3] = 132;
        profile[12..16].copy_from_slice(b"mntr");
        profile[36..40].copy_from_slice(b"acsp");
        let piece = [b"ICC_PROFILE\0\x01\x01", &profile[..]].concat();
        let original = photo(1600, 800, &[(1, turned.to_vec()), (2, piece)]);

        let hub = RustProcessor::default();
        let made = hub.renditions(&original).unwrap();
        assert_eq!(made, hub.renditions(&original).unwrap());
        assert_eq!(made.len(), 2);
        for version in &made {
            // The stored left is the shown top and the stored bottom the
            // shown left: blue falls to the right and red grows downwards.
            let mut corners = Vec::new();
            let info = jpeg::decode(&version.bytes, &Limits::default(), &mut |frame, _| {
                assert_eq!(frame.profile(), profile);
                let (w, h) = (frame.width() as usize, frame.height() as usize);
                let pixels = frame.pixels().as_chunks::<3>().0;
                corners = [0, w - 1, w * (h - 1), w * h - 1]
                    .map(|at| pixels[at])
                    .to_vec();
            })
            .unwrap();
            assert_eq!(info.orientation, Orientation::Normal);
            assert!(!info.metadata.exif);
            assert_eq!((info.width, info.height), (version.width, version.height));
            assert_eq!(info.width * 2, info.height);
            let expected = [[20, 80, 220], [20, 80, 20], [220, 80, 220], [220, 80, 20]];
            for (corner, expected) in corners.iter().zip(expected) {
                let near = corner.iter().zip(expected).all(|(c, e)| c.abs_diff(e) < 45);
                assert!(near, "{corner:?} is not {expected:?}");
            }
        }
        // It is a photo the hub accepts, as any other.
        assert!(hub.inspect(&made[0].bytes, ImageType::Jpeg).is_ok());
    }
}
