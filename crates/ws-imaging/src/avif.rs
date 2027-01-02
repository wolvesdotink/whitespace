//! The smaller versions of a photo as AVIF, and a photo that comes as one. An
//! AV1 encoder and a decoder do the rest: both are C and run in processes of
//! their own, see `docs/decisions/0017-modern-photo-formats.md`. The file around
//! the stream between them is that of `ws-avif`.

use ws_avif::{MAX_SIDE, Still};

use crate::raster::{Frame, Layout};
use crate::{
    Av1Decoder, Colour, ColourModel, ImageInfo, ImageType, Limit, Limits, Metadata, Orientation,
    Refusal, icc,
};

/// One picture in the form of YUV4MPEG2, as an encoder takes it from a pipe:
/// the planes of `ws-avif` after a line that says what they are.
pub(crate) fn picture(width: u32, height: u32, pixels: &[[u8; 3]]) -> Vec<u8> {
    let header = format!("YUV4MPEG2 W{width} H{height} F1:1 Ip C420jpeg XCOLORRANGE=FULL\nFRAME\n");
    [header.into_bytes(), ws_avif::planes(width, height, pixels)].concat()
}

/// Decodes the AVIF `bytes` with `av1` and hands the picture to `sink`.
pub(crate) fn decode(
    bytes: &[u8],
    limits: &Limits,
    av1: &dyn Av1Decoder,
    sink: &mut dyn FnMut(&Frame<'_>, Orientation),
) -> Result<ImageInfo, Refusal> {
    let form = || Refusal::Malformed("an AVIF in another form than ws-avif writes");
    let still = Still::find(bytes).ok_or_else(form)?;
    let Still { width, height, .. } = still;
    limits.check_metadata(still.profile.len() as u64)?;
    if !still.is_all_of(bytes) {
        return Err(form());
    }
    if width.max(height) > MAX_SIDE {
        return Err(Refusal::OverLimit(if width > MAX_SIDE {
            Limit::Width
        } else {
            Limit::Height
        }));
    }
    let count = crate::limits::pixels(width, height);
    // The planes that come back, two bytes a pixel at most, and the pixels.
    limits
        .check_frame(width, height, count.saturating_mul(5))
        .and_then(|()| limits.check_frames(1, count))
        .map_err(Refusal::OverLimit)?;
    if !still.profile.is_empty() {
        icc::check(still.profile)?;
    }

    let size = |side: u32| usize::try_from(side).map_err(|_| Refusal::OverLimit(Limit::Pixels));
    let (across, down) = (size(width)?, size(height)?);
    let colour = across.div_ceil(2).saturating_mul(down.div_ceil(2));
    let whole = colour.saturating_mul(2);
    let whole = whole.saturating_add(across.saturating_mul(down));
    let planes = shown(&still, whole, av1).ok_or(Refusal::NotDecoded)?;
    let pixels = pixels(&planes, across, down).ok_or(Refusal::NotDecoded)?;
    let frame = Frame::new(width, height, Layout::Rgb, &pixels)?.with_profile(still.profile);
    sink(&frame, Orientation::Normal);
    Ok(ImageInfo {
        image_type: ImageType::Avif,
        width,
        height,
        orientation: Orientation::Normal,
        has_alpha: false,
        frames: 1,
        colour: Colour {
            model: ColourModel::Rgb,
            bit_depth: 8,
            icc_profile: !still.profile.is_empty(),
        },
        metadata: Metadata::default(),
    })
}

/// The planes of `still`, which take `whole` bytes, or none if `av1` gives no
/// whole picture.
pub(crate) fn shown(still: &Still<'_>, whole: usize, av1: &dyn Av1Decoder) -> Option<Vec<u8>> {
    // A decoder takes a stream with the delimiter that a file leaves out.
    let stream = [&[0x12, 0], still.stream].concat();
    let planes = av1.decode(&stream, whole).ok();
    planes.filter(|planes| planes.len() == whole)
}

/// The side of the boxes in which [`alike`] compares two pictures.
const BOX: usize = 8;

/// The most that the mean of a box may move, of 255. In 274 pictures as our
/// encoder writes them, the hardest ones included, it moved by 4.2 at most.
const MEAN_MOVES: i64 = 8;

/// The most that the squares of the differences in a box may be on average,
/// beside a quarter of the variance of what was sent: fine detail goes first,
/// and nobody misses it where there is much. It was 35 at most in the same
/// pictures. `docs/decisions/0017-modern-photo-formats.md`, section 3, has
/// both measurements. Measure again before the encoder gets another level.
const SQUARES: i64 = 64;

/// Whether `shown`, the planes of a picture of `width` by `height` pixels, show
/// the picture of the planes `sent`, apart from what an encoder loses. Each box
/// counts for itself, so that no large picture hides a small swap.
pub(crate) fn alike(sent: &[u8], shown: &[u8], width: u32, height: u32) -> bool {
    let halves = (width.div_ceil(2), height.div_ceil(2));
    let (mut sent, mut shown) = (sent, shown);
    for (across, down) in [(width, height), halves, halves] {
        let (Ok(across), Ok(down)) = (usize::try_from(across), usize::try_from(down)) else {
            return false;
        };
        let mut boxes = vec![Differences::default(); across.div_ceil(BOX)];
        for y in 1..=down {
            let rows = (
                sent.split_at_checked(across),
                shown.split_at_checked(across),
            );
            let (Some((was, sent_rest)), Some((is, shown_rest))) = rows else {
                return false;
            };
            (sent, shown) = (sent_rest, shown_rest);
            let ((was, was_last), (is, is_last)) = (was.as_chunks::<BOX>(), is.as_chunks::<BOX>());
            let whole = was.iter().zip(is).map(|(was, is)| (&was[..], &is[..]));
            for (sums, (was, is)) in boxes.iter_mut().zip(whole.chain([(was_last, is_last)])) {
                sums.add(was, is);
            }
            if y % BOX == 0 || y == down {
                if !boxes.iter().all(Differences::are_loss) {
                    return false;
                }
                boxes.fill(Differences::default());
            }
        }
    }
    sent.is_empty() && shown.is_empty()
}

/// Sums over the pixels of one box: of what was sent, of what the picture shows
/// beside it, and of the squares of both. At most 64 pixels, so none saturates.
#[derive(Clone, Default)]
struct Differences {
    count: i64,
    sent: i64,
    sent_squares: i64,
    moved: i64,
    moved_squares: i64,
}

impl Differences {
    fn add(&mut self, sent: &[u8], shown: &[u8]) {
        for (&was, &is) in sent.iter().zip(shown) {
            let (was, is) = (i64::from(was), i64::from(is));
            let moved = is.saturating_sub(was);
            self.count = self.count.saturating_add(1);
            self.sent = self.sent.saturating_add(was);
            self.sent_squares = self.sent_squares.saturating_add(was.saturating_mul(was));
            self.moved = self.moved.saturating_add(moved);
            self.moved_squares = (self.moved_squares).saturating_add(moved.saturating_mul(moved));
        }
    }

    /// Whether an encoder loses as much. Both sides are multiplied by the
    /// count, or by its square, so there is no division.
    fn are_loss(&self) -> bool {
        let count = self.count;
        let varied = count.saturating_mul(self.sent_squares);
        let varied = varied.saturating_sub(self.sent.saturating_mul(self.sent));
        let most = SQUARES.saturating_mul(count).saturating_mul(count);
        self.moved.abs() <= MEAN_MOVES.saturating_mul(count)
            && count.saturating_mul(self.moved_squares) <= most.saturating_add(varied / 4)
    }
}

/// The pixels, red, green and blue, of the planes of a picture with sides of
/// `across` and `down`: a byte of brightness for each, then twice a colour for
/// each four. The inverse of [`ws_avif::planes`].
fn pixels(planes: &[u8], across: usize, down: usize) -> Option<Vec<u8>> {
    let narrow = across.div_ceil(2);
    let (bright, colours) = planes.split_at_checked(across.checked_mul(down)?)?;
    let (blues, reds) = colours.split_at_checked(narrow.checked_mul(down.div_ceil(2))?)?;
    let mut out = crate::allocate(bright.len().checked_mul(3)?).ok()?;
    let mut places = out.as_chunks_mut::<3>().0.iter_mut();
    for y in 0..down {
        let row = bright.get(y.checked_mul(across)?..)?.get(..across)?;
        let from = (y / 2).checked_mul(narrow)?;
        let blues = blues.get(from..)?.iter().flat_map(|blue| [blue; 2]);
        let reds = reds.get(from..)?.iter().flat_map(|red| [red; 2]);
        // The places come last: after the end of a row, `zip` takes none of the
        // next.
        let row = row.iter().zip(blues).zip(reds).zip(places.by_ref());
        for (((&bright, &blue), &red), place) in row {
            let middle = |colour: u8| i32::from(colour).saturating_sub(128);
            let (blue, red) = (middle(blue), middle(red));
            // BT.601 in parts of 65536, as libjpeg has it.
            let of = |from_blue: i32, from_red: i32| {
                let added = blue.saturating_mul(from_blue);
                let added = added.saturating_add(red.saturating_mul(from_red));
                let added = added.saturating_add(1 << 15) >> 16;
                let sum = i32::from(bright).saturating_add(added).clamp(0, 255);
                u8::try_from(sum).unwrap_or(u8::MAX)
            };
            *place = [of(0, 91_881), of(-22_554, -46_802), of(116_130, 0)];
        }
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::sync::Arc;

    use ws_avif::file;

    use super::*;
    use crate::{DeriveError, MediaProcessor, RustProcessor};

    /// What aomenc 3.13.1 writes for a picture of 720 by 108 pixels with the
    /// options of `deploy/files/ws-avif@.service`.
    const STREAM: &[u8] = include_bytes!("../tests/fixtures/still-720x108.obu");

    /// Answers with these planes, as if the stream showed them.
    #[derive(Debug)]
    struct Shows(Vec<u8>);

    impl Av1Decoder for Shows {
        fn decode(&self, stream: &[u8], most: usize) -> io::Result<Vec<u8>> {
            assert_eq!((stream, most), (STREAM, 720 * 108 * 3 / 2));
            Ok(self.0.clone())
        }
    }

    /// The planes of a picture of 720 by 108 pixels, half red and half blue.
    fn planes() -> Vec<u8> {
        let pixels = (0..720 * 108).map(|at| match at % 720 {
            0..360 => [200, 30, 40],
            _ => [20, 60, 210],
        });
        let made = picture(720, 108, &pixels.collect::<Vec<_>>());
        made[made.len() - 720 * 108 * 3 / 2..].to_vec()
    }

    fn hub(planes: Vec<u8>) -> RustProcessor {
        RustProcessor::default().with_av1(Arc::new(Shows(planes)))
    }

    fn refusal(hub: &RustProcessor, bytes: &[u8]) -> Option<Refusal> {
        hub.inspect(bytes, ImageType::Avif).err()
    }

    /// A profile of no tag, as the check of profiles takes it.
    fn profile() -> Vec<u8> {
        let mut profile = vec![0u8; 132];
        profile[3] = 132;
        profile[12..16].copy_from_slice(b"mntr");
        profile[36..40].copy_from_slice(b"acsp");
        profile
    }

    #[test]
    fn a_photo_that_comes_as_avif_is_read_as_any_other() {
        for profile in [vec![], profile()] {
            let photo = file(STREAM, 720, 108, &profile).unwrap();
            let hub = hub(planes());
            let derived = hub.derive(&photo, ImageType::Avif).unwrap();
            assert_eq!(derived.info.display_size(), (720, 108));
            assert_eq!(derived.info.colour.icc_profile, !profile.is_empty());
            let mut shown = Vec::new();
            let av1 = Shows(planes());
            let limits = Limits::DEFAULT;
            decode(&photo, &limits, &av1, &mut |frame, _| {
                assert_eq!(frame.profile(), profile);
                shown = frame.pixels().as_chunks::<3>().0.to_vec();
            })
            .unwrap();
            for (at, expected) in [(0, [200, 30, 40]), (720 * 108 - 1, [20, 60, 210])] {
                let near = shown[at].iter().zip(expected);
                let near = near.into_iter().all(|(&is, was)| is.abs_diff(was) < 3);
                assert!(near, "{:?} is not {expected:?}", shown[at]);
            }
        }
    }

    #[test]
    fn only_a_file_as_this_crate_writes_it_is_read() {
        let hub = hub(planes());
        let photo = file(STREAM, 720, 108, &profile()).unwrap();
        let before = photo.len() - STREAM.len() + 2;
        for at in 0..before {
            let mut other = photo.clone();
            other[at] ^= 1;
            // The bytes of the profile have a check of their own.
            let inside = photo.windows(4).position(|name| name == b"prof").unwrap() + 4;
            if !(inside..inside + 132).contains(&at) {
                assert!(refusal(&hub, &other).is_some(), "byte {at}");
            }
        }
        for end in 0..photo.len() {
            assert!(refusal(&hub, &photo[..end]).is_some(), "cut at {end}");
        }
        let place = b"\0\0\0\x0fExifa place";
        assert!(refusal(&hub, &[&photo[..], place].concat()).is_some());
        let located = [&photo[..32], place, &photo[32..]].concat();
        assert!(refusal(&hub, &located).is_some());
        let mut bad = profile();
        bad[12] = 0;
        let bad = file(STREAM, 720, 108, &bad).unwrap();
        assert!(refusal(&hub, &bad).is_some(), "a profile of no display");
    }

    #[test]
    fn a_decoder_that_gives_no_whole_picture_is_no_verdict() {
        let photo = file(STREAM, 720, 108, &[]).unwrap();
        for answer in [vec![], planes()[1..].to_vec()] {
            assert_eq!(refusal(&hub(answer), &photo), Some(Refusal::NotDecoded));
        }
        let without = RustProcessor::default().renditions(&photo, ImageType::Avif);
        let refused = Refusal::UnsupportedType(ImageType::Avif);
        assert_eq!(without, Err(DeriveError::Refused(refused)));
    }

    #[test]
    fn a_version_has_to_show_the_picture_that_was_encoded() {
        let photo = file(STREAM, 720, 108, &[]).unwrap();
        // Grain on the left half, which is half red, and one colour on the right.
        let mut sent = planes();
        for (at, value) in sent[..720 * 108].iter_mut().enumerate() {
            if at % 720 < 360 {
                *value = value.wrapping_add((at * 7919 % 81) as u8);
            }
        }
        let picture = |shown: &[u8]| {
            let still = Still::find(&photo).unwrap();
            let shown = super::shown(&still, sent.len(), &Shows(shown.to_vec()));
            shown.is_some_and(|shown| alike(&sent, &shown, 720, 108))
        };
        /// The picture with `change` made to a square of its plane at `from`.
        fn with(sent: &[u8], from: usize, side: usize, change: fn(usize, u8) -> u8) -> Vec<u8> {
            let mut other = sent.to_vec();
            let across = if from < 720 * 108 { 720 } else { 360 };
            for (y, x) in (0..side).flat_map(|y| (0..side).map(move |x| (y, x))) {
                let place = &mut other[from + y * across + x];
                *place = change(x + y, *place);
            }
            other
        }
        let (blue, last) = (720 * 108, 720 * 108 * 3 / 2 - 1 - 3 * 361);
        for (case, shown, expected) in [
            ("the same", sent.clone(), true),
            (
                "a little brighter",
                with(&sent, 0, 100, |_, was| was + 6),
                true,
            ),
            (
                "half the grain",
                with(&sent, 0, 100, |_, was| was / 2 + 61),
                true,
            ),
            ("no grain", with(&sent, 0, 8, |_, _| 122), false),
            (
                "brighter grain",
                with(&sent, 0, 8, |_, was| was + 12),
                false,
            ),
            (
                "lines",
                with(&sent, 496, 8, |at, was| was + 20 * (at % 2) as u8 - 10),
                false,
            ),
            (
                "another blue",
                with(&sent, blue, 8, |_, was| was + 20),
                false,
            ),
            (
                "the last corner",
                with(&sent, last, 4, |_, was| was - 20),
                false,
            ),
            ("no whole picture", sent[1..].to_vec(), false),
        ] {
            assert_eq!(picture(&shown), expected, "{case}");
        }
    }

    /// The last boxes of a picture are smaller where eight does not divide its
    /// sides, and its colours have one more value where two does not.
    #[test]
    fn a_changed_pixel_shows_at_every_place_of_an_odd_picture() {
        for (width, height, values) in [(17, 17, 289 + 2 * 81), (5, 3, 15 + 2 * 6)] {
            let sent = vec![100; values];
            assert!(alike(&sent, &sent, width, height), "{width}");
            for at in 0..values {
                let mut shown = sent.clone();
                shown[at] = 200;
                assert!(!alike(&sent, &shown, width, height), "{width}: {at}");
            }
        }
    }

    #[test]
    fn a_picture_larger_than_the_app_writes_is_not_decoded() {
        // 2161 by 1 pixels: 12 bits for the width and one for the height.
        let bits = format!("0001100000{:04b}{:04b}{:012b}0", 11, 0, 2160);
        let bits = bits + "000000" + "000100" + "001";
        let bits = format!("{bits:0<48}");
        let byte = |at: usize| u8::from_str_radix(&bits[at..at + 8], 2).unwrap();
        let header: Vec<u8> = (0..48).step_by(8).map(byte).collect();
        let stream = [&[0x0a, 6], &header[..], &[0x32, 1, 0]].concat();
        let photo = file(&stream, 2161, 1, &[]).unwrap();
        let wide = Refusal::OverLimit(Limit::Width);
        assert_eq!(refusal(&hub(vec![]), &photo), Some(wide));
    }
}
