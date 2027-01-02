//! AVIF without an AV1 encoder or decoder: what each reads, what it answers,
//! and the file around the stream between them. Both are C and run in processes
//! of their own, see `docs/decisions/0017-modern-photo-formats.md`. So their
//! answers are read here as bytes from a stranger: whole, of the kind and the
//! size that was asked for.

use crate::raster::{Frame, Layout, div_round};
use crate::{
    Av1Decoder, Colour, ColourModel, ImageInfo, ImageType, Limit, Limits, Metadata, Orientation,
    Refusal, icc,
};

/// The longer side of an AVIF that the hub takes, in pixels: the longest that
/// the app writes (`PUBLISH_LONG_SIDE` in `apps/mobile/src/photos/plan.ts`). It
/// bounds what the decoder needs, far below what a stream can name.
pub(crate) const MAX_SIDE: u32 = 2160;

/// What one in the fixed-point arithmetic of the colours stands for.
const ONE: u64 = 1 << 16;

/// Sums of red, green and blue over the pixels of one cell, and how many.
type Cell = ([u64; 3], u64);

/// One picture in the form of YUV4MPEG2, as an encoder takes it from a pipe:
/// 8 bits, full range, with the matrix of BT.601, as in a JPEG, and a colour
/// for each four pixels, their mean.
pub(crate) fn picture(width: u32, height: u32, pixels: &[[u8; 3]]) -> Vec<u8> {
    let header = format!("YUV4MPEG2 W{width} H{height} F1:1 Ip C420jpeg XCOLORRANGE=FULL\nFRAME\n");
    let mut out = header.into_bytes();
    out.extend(pixels.iter().map(|pixel| {
        let [red, green, blue] = pixel.map(u64::from);
        let sum = weighted(red, 19_595)
            .saturating_add(weighted(green, 38_470))
            .saturating_add(weighted(blue, 7_471));
        div_round(sum, ONE)
    }));
    let across = width.div_ceil(2);
    let places = (0..height).flat_map(|y| {
        let row = u64::from(y / 2).saturating_mul(across.into());
        (0..width).map(move |x| row.saturating_add(u64::from(x / 2)))
    });
    let count = u64::from(across).saturating_mul(height.div_ceil(2).into());
    let mut cells: Vec<Cell> = (0..count).map(|_| Cell::default()).collect();
    for (place, pixel) in places.zip(pixels) {
        let cell = usize::try_from(place).ok().and_then(|at| cells.get_mut(at));
        if let Some((sums, count)) = cell {
            for (sum, &value) in sums.iter_mut().zip(pixel) {
                *sum = sum.saturating_add(value.into());
            }
            *count = count.saturating_add(1);
        }
    }
    let blue = |&([r, g, b], count): &Cell| chroma(b, [(r, 11_059), (g, 21_709)], count);
    let red = |&([r, g, b], count): &Cell| chroma(r, [(g, 27_439), (b, 5_329)], count);
    out.extend(cells.iter().map(blue));
    out.extend(cells.iter().map(red));
    out
}

const fn weighted(value: u64, weight: u64) -> u64 {
    value.saturating_mul(weight)
}

/// How far `own` stands out from the two `others` in a cell of `count` pixels,
/// around 128.
fn chroma(own: u64, others: [(u64, u64); 2], count: u64) -> u8 {
    let middle = weighted(count, 128 * ONE).saturating_add(weighted(own, ONE / 2));
    let sum = others.iter().fold(middle, |sum, &(value, weight)| {
        sum.saturating_sub(weighted(value, weight))
    });
    div_round(sum, weighted(count, ONE))
}

/// Decodes the AVIF `bytes` with `av1` and hands the picture to `sink`.
pub(crate) fn decode(
    bytes: &[u8],
    limits: &Limits,
    av1: &dyn Av1Decoder,
    sink: &mut dyn FnMut(&Frame<'_>, Orientation),
) -> Result<ImageInfo, Refusal> {
    let form = || Refusal::Malformed("an AVIF in another form than this crate writes");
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
/// each four. The inverse of [`picture`].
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

/// What a file of [`file`] holds.
struct Still<'a> {
    width: u32,
    height: u32,
    level: u8,
    stream: &'a [u8],
    profile: &'a [u8],
}

impl<'a> Still<'a> {
    /// The picture that `bytes` seem to hold. Only [`is_all_of`](Self::is_all_of)
    /// says whether they are such a file.
    fn find(bytes: &'a [u8]) -> Option<Self> {
        // The kind of the file comes first and always takes 32 bytes.
        let boxes = bytes.get(32..)?;
        let size = usize::try_from(u32::from_be_bytes(*boxes.first_chunk()?)).ok()?;
        let (meta, data) = boxes.split_at_checked(size)?;
        let mut still = Still {
            width: 0,
            height: 0,
            level: 0,
            stream: data.get(8..)?,
            profile: &[],
        };
        let sequence = Sequence::of(still.stream)?;
        (still.width, still.height) = (sequence.width, sequence.height);
        still.level = sequence.level;
        // A profile adds a box of 12 bytes with it, and a byte that names it.
        // After it comes the box of the names alone, 24 bytes.
        let plain = still.before()?.len().checked_add(still.stream.len())?;
        let more = bytes.len().checked_sub(plain)?;
        if more > 0 {
            let (before, _) = meta.split_last_chunk::<24>()?;
            still.profile = before.get(before.len().checked_sub(more.checked_sub(13)?)?..)?;
        }
        Some(still)
    }

    /// Whether `bytes` are to the byte what [`file`] writes of this picture. So a
    /// file has no place for a second picture, an animation, a grid, Exif, XMP or
    /// anything that this crate does not know.
    fn is_all_of(&self, bytes: &[u8]) -> bool {
        let before = self.before();
        before.is_some_and(|before| bytes.strip_prefix(&before[..]) == Some(self.stream))
    }

    /// What stands before the stream in the file of this picture.
    fn before(&self) -> Option<Vec<u8>> {
        let sides = [
            &[0; 4],
            &self.width.to_be_bytes()[..],
            &self.height.to_be_bytes(),
        ]
        .concat();
        // Version 1, profile 0, 8 bits, one colour for each four pixels.
        let config = [0x81, self.level, 0b0000_1100, 0];
        // The primaries and the curve of sRGB, or "see the profile".
        let (primaries, curve) = if self.profile.is_empty() {
            (1, 13)
        } else {
            (2, 2)
        };
        let colours = [b"nclx", &[0, primaries, 0, curve, 0, 6, 0x80][..]].concat();
        let mut properties = vec![
            part(b"ispe", &[&sides])?,
            part(b"pixi", &[&[0, 0, 0, 0, 3, 8, 8, 8]])?,
            part(b"av1C", &[&config])?,
            part(b"colr", &[&colours])?,
        ];
        if !self.profile.is_empty() {
            properties.push(part(b"colr", &[b"prof", self.profile])?);
        }
        // Each property is one of the picture, and no reader may skip av1C.
        let named =
            (1..=u8::try_from(properties.len()).ok()?).map(|at| at | u8::from(at == 3) << 7);
        let named: Vec<u8> = named.collect();
        let count = [u8::try_from(named.len()).ok()?];
        let properties = [
            part(b"ipco", &[&properties.concat()])?,
            part(b"ipma", &[&[0, 0, 0, 0, 0, 0, 0, 1, 0, 1], &count, &named])?,
        ];
        let kind = part(b"ftyp", &[b"avif\0\0\0\0avifmif1miafMA1B"])?;
        let size = u32::try_from(self.stream.len()).ok()?;
        // The place of the picture in the file stands before it, in four bytes
        // whatever it is.
        let meta = |place: u32| {
            part(
                b"meta",
                &[
                    &[0; 4],
                    &part(b"hdlr", &[&[0; 8], b"pict", &[0; 13]])?,
                    &part(b"pitm", &[&[0, 0, 0, 0, 0, 1]])?,
                    &part(
                        b"iloc",
                        &[
                            &[0, 0, 0, 0, 0x44, 0, 0, 1, 0, 1, 0, 0, 0, 1],
                            &place.to_be_bytes(),
                            &size.to_be_bytes(),
                        ],
                    )?,
                    &part(
                        b"iinf",
                        &[
                            &[0, 0, 0, 0, 0, 1],
                            &part(b"infe", &[&[2, 0, 0, 0, 0, 1, 0, 0], b"av01\0"])?,
                        ],
                    )?,
                    &part(b"iprp", &[&properties.concat()])?,
                ],
            )
        };
        let before = [kind.len(), meta(0)?.len(), 8];
        let place = before.iter().try_fold(0usize, |sum, &n| sum.checked_add(n));
        let meta = meta(u32::try_from(place?).ok()?)?;
        let data = size.checked_add(8)?.to_be_bytes();
        Some([&kind, &meta, &data[..], b"mdat"].concat())
    }
}

/// The AVIF file of the still picture `av1`, a stream as an encoder writes it,
/// with the ICC profile `profile`, if it is not empty. None unless the stream
/// is one whole picture of `width` by `height` pixels in the form of
/// [`picture`]. What the picture shows is not read.
pub(crate) fn file(av1: &[u8], width: u32, height: u32, profile: &[u8]) -> Option<Vec<u8>> {
    // The delimiter between pictures has no place in a file of one.
    let stream = av1.strip_prefix(&[0x12, 0]).unwrap_or(av1);
    let sequence = Sequence::of(stream)?;
    if (sequence.width, sequence.height) != (width, height) {
        return None;
    }
    let still = Still {
        width,
        height,
        level: sequence.level,
        stream,
        profile,
    };
    Some([&still.before()?, stream].concat())
}

/// One box of a file: its size, its name and what it holds.
fn part(name: &[u8; 4], holds: &[&[u8]]) -> Option<Vec<u8>> {
    let holds = holds.concat();
    let size = u32::try_from(holds.len().checked_add(8)?).ok()?;
    Some([&size.to_be_bytes(), &name[..], &holds].concat())
}

/// What the first unit of `stream` holds, if it is one of `kind` that states
/// its size, and what comes after it.
fn unit(stream: &[u8], kind: u8) -> Option<(&[u8], &[u8])> {
    let (&head, mut rest) = stream.split_first()?;
    if head != kind << 3 | 2 {
        return None;
    }
    let mut size = 0usize;
    for shift in [0, 7, 14, 21] {
        let (&byte, after) = rest.split_first()?;
        rest = after;
        size |= usize::from(byte & 0x7f) << shift;
        if byte & 0x80 == 0 {
            // A size in more bytes than it needs is another form of the same.
            if byte == 0 && shift > 0 {
                return None;
            }
            return rest.split_at_checked(size);
        }
    }
    None
}

/// The bits of `bytes`, the highest of each byte first.
fn bits(bytes: &[u8]) -> impl Iterator<Item = u8> {
    let bits = |byte: &u8| {
        let byte = *byte;
        (0..8u8).rev().map(move |at| byte >> at & 1)
    };
    bytes.iter().flat_map(bits)
}

/// The number in the next `count` of `bits`.
fn number(bits: &mut impl Iterator<Item = u8>, count: u32) -> Option<u32> {
    (0..count).try_fold(0u32, |value, _| Some(value << 1 | u32::from(bits.next()?)))
}

/// What the sequence header of a stream states.
struct Sequence {
    level: u8,
    width: u32,
    height: u32,
}

impl Sequence {
    /// The header of `stream`, if that is one whole picture in the form of
    /// [`picture`].
    fn of(stream: &[u8]) -> Option<Self> {
        let (sequence, rest) = unit(stream, 1)?;
        let (frame, rest) = unit(rest, 6)?;
        let sequence = Self::read(sequence)?;
        // The picture could name another size to show it in, which some decoders
        // follow and others, like the one of the hub, do not. Before that bit
        // stands whether the probabilities stay as they are, and whether it uses
        // the tools for screens, which bring a bit of their own.
        let mut bits = bits(frame);
        number(&mut bits, 1)?;
        if number(&mut bits, 1)? == 1 {
            number(&mut bits, 1)?;
        }
        let resized = number(&mut bits, 1)? == 1;
        (rest.is_empty() && !resized).then_some(sequence)
    }

    /// The header `bytes`, if it is that of one still picture in the form of
    /// [`picture`], without grain that a decoder would draw over it, and nothing
    /// follows it.
    fn read(bytes: &[u8]) -> Option<Self> {
        let mut bits = bits(bytes);
        let mut read = |count: u32| number(&mut bits, count);
        // Profile 0, a still picture, with the short header of one.
        if read(5)? != 0b00011 {
            return None;
        }
        let level = u8::try_from(read(5)?).ok()?;
        let (across, down) = (read(4)?.checked_add(1)?, read(4)?.checked_add(1)?);
        let (width, height) = (read(across)?.checked_add(1)?, read(down)?.checked_add(1)?);
        // Of the tools that the picture may use, one stores it narrower than it
        // shows. The encoder leaves that out. The others say nothing of its form.
        let narrower = read(6)? & 0b100;
        // 8 bits and in colour. The encoder names no colours, which the file
        // does: some of them would mean another form of picture.
        let (deep, grey, named) = (read(1)?, read(1)?, read(1)?);
        let (full_range, place) = (read(1)?, read(2)?);
        // Whether the two colours have steps of their own says nothing either.
        read(1)?;
        let (grain, end) = (read(1)?, read(1)?);
        let form = [narrower, deep, grey, named, full_range, place, grain, end];
        // Up to the next whole byte there are zeros.
        let filled = bits.by_ref().take(7).all(|bit| bit == 0) && bits.next().is_none();
        (form == [0, 0, 0, 0, 1, 0, 0, 1] && filled).then_some(Self {
            level,
            width,
            height,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::sync::Arc;

    use super::*;
    use crate::{DeriveError, MediaProcessor, RustProcessor};

    /// What aomenc 3.13.1 writes for a picture of 720 by 108 pixels with the
    /// options of `deploy/files/ws-avif@.service`.
    const STREAM: &[u8] = include_bytes!("../tests/fixtures/still-720x108.obu");

    #[test]
    fn a_picture_has_the_colours_of_a_jpeg_and_a_colour_for_four_pixels() {
        // Red and blue share a cell, white stands alone on the odd side.
        let made = picture(3, 1, &[[255, 0, 0], [0, 0, 255], [255; 3]]);
        let (header, planes) = made.split_at(made.len() - 7);
        assert_eq!(
            header,
            b"YUV4MPEG2 W3 H1 F1:1 Ip C420jpeg XCOLORRANGE=FULL\nFRAME\n"
        );
        assert_eq!(planes, [76, 29, 255, 170, 128, 181, 128]);
    }

    #[test]
    fn a_file_holds_the_whole_stream_where_it_says_and_the_profile() {
        let made = file(STREAM, 720, 108, b"a profile").unwrap();
        let place = made.windows(4).position(|name| name == b"iloc").unwrap() + 18;
        let number = |at: usize| u32::from_be_bytes(made[at..at + 4].try_into().unwrap()) as usize;
        let (from, size) = (number(place), number(place + 4));
        assert_eq!(made[from..from + size], STREAM[2..]);
        assert_eq!(from + size, made.len());
        assert!(made.windows(13).any(|part| part == b"profa profile"));
    }

    #[test]
    fn only_one_whole_picture_of_the_size_asked_for_makes_a_file() {
        assert!(file(STREAM, 720, 108, &[]).is_some());
        assert!(file(STREAM, 108, 720, &[]).is_none(), "another size");
        let twice = [STREAM, &STREAM[2..]].concat();
        assert!(file(&twice, 720, 108, &[]).is_none(), "two pictures");
        for end in 0..STREAM.len() {
            let cut = file(&STREAM[..end], 720, 108, &[]);
            assert!(cut.is_none(), "cut after {end} bytes");
        }
        // Bits of the sequence header: profile 1, a picture stored narrower than
        // it shows, colours of its own, limited range, colours that stand elsewhere between the pixels, grain, no
        // end, and something after the end.
        for (at, bit) in [
            (4, 0x20),
            (8, 0x02),
            (9, 0x10),
            (9, 0x08),
            (9, 0x04),
            (10, 0x80),
            (10, 0x40),
            (10, 0x01),
        ] {
            let mut other = STREAM.to_vec();
            other[at] ^= bit;
            assert!(file(&other, 720, 108, &[]).is_none(), "byte {at}");
        }
        let longer = [&STREAM[..3], &[8], &STREAM[4..11], &[0], &STREAM[11..]].concat();
        assert!(file(&longer, 720, 108, &[]).is_none(), "a longer header");
        let padded = [&STREAM[..3], &[0x87, 0], &STREAM[4..]].concat();
        assert!(
            file(&padded, 720, 108, &[]).is_none(),
            "a size in two bytes"
        );
    }

    /// The stream with its picture shown in 65,536 by 65,536 pixels, which
    /// aomdec decodes to the same planes as the stream.
    fn resized() -> Vec<u8> {
        let (frame, rest) = unit(&STREAM[11..], 6).unwrap();
        assert!(rest.is_empty());
        let mut bits: Vec<u8> = bits(frame).collect();
        let at = 2 + usize::from(bits[1]);
        assert_eq!(bits[at], 0);
        bits[at] = 1;
        bits.splice(at + 1..at + 1, [1; 32]);
        let bytes = bits.as_chunks::<8>().0;
        let bytes = bytes
            .iter()
            .map(|bits| bits.iter().fold(0, |byte, bit| byte << 1 | bit));
        let bytes: Vec<u8> = bytes.collect();
        let size = [bytes.len() as u8 & 0x7f | 0x80, (bytes.len() >> 7) as u8];
        [&STREAM[..11], &[0x32], &size, &bytes].concat()
    }

    #[test]
    fn a_picture_that_names_another_size_to_show_it_in_makes_no_file() {
        assert!(file(&resized(), 720, 108, &[]).is_none());
    }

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
        let place = part(b"Exif", &[b"a place"]).unwrap();
        assert!(refusal(&hub, &[&photo[..], &place].concat()).is_some());
        let located = [&photo[..32], &place, &photo[32..]].concat();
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
