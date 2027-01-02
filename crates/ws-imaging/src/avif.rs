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
    // A decoder takes a stream with the delimiter that a file leaves out.
    let stream = [&[0x12, 0], still.stream].concat();
    let planes = av1.decode(&stream, whole).ok();
    let planes = planes.filter(|planes| planes.len() == whole);
    let planes = planes.ok_or(Refusal::NotDecoded)?;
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
