//! AVIF without an AV1 encoder: what one reads, and the file around what one
//! wrote. The encoder is C and runs in a process of its own, see
//! `docs/decisions/0017-modern-photo-formats.md`. So its answer is read here as
//! bytes from a stranger: whole, of the kind and the size that was asked for.

use crate::raster::div_round;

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

/// The AVIF file of the still picture `av1`, a stream as an encoder writes it,
/// with the ICC profile `profile`, if it is not empty. None unless the stream
/// is one whole picture of `width` by `height` pixels in the form of
/// [`picture`]. What the picture shows is not read.
pub(crate) fn file(av1: &[u8], width: u32, height: u32, profile: &[u8]) -> Option<Vec<u8>> {
    // The delimiter between pictures has no place in a file of one.
    let av1 = av1.strip_prefix(&[0x12, 0]).unwrap_or(av1);
    let (sequence, rest) = unit(av1, 1)?;
    let (_, rest) = unit(rest, 6)?;
    if !rest.is_empty() {
        return None;
    }
    let level = level(sequence, width, height)?;

    let sides = [&[0; 4], &width.to_be_bytes()[..], &height.to_be_bytes()].concat();
    // Version 1, profile 0, 8 bits, one colour for each four pixels.
    let config = [0x81, level, 0b0000_1100, 0];
    // The primaries and the curve of sRGB, or "see the profile".
    let (primaries, curve) = if profile.is_empty() { (1, 13) } else { (2, 2) };
    let colours = [b"nclx", &[0, primaries, 0, curve, 0, 6, 0x80][..]].concat();
    let mut properties = vec![
        part(b"ispe", &[&sides])?,
        part(b"pixi", &[&[0, 0, 0, 0, 3, 8, 8, 8]])?,
        part(b"av1C", &[&config])?,
        part(b"colr", &[&colours])?,
    ];
    if !profile.is_empty() {
        properties.push(part(b"colr", &[b"prof", profile])?);
    }
    // Each property is one of the picture, and no reader may skip av1C.
    let named = (1..=u8::try_from(properties.len()).ok()?).map(|at| at | u8::from(at == 3) << 7);
    let named: Vec<u8> = named.collect();
    let count = [u8::try_from(named.len()).ok()?];
    let properties = [
        part(b"ipco", &[&properties.concat()])?,
        part(b"ipma", &[&[0, 0, 0, 0, 0, 0, 0, 1, 0, 1], &count, &named])?,
    ];
    let kind = part(b"ftyp", &[b"avif\0\0\0\0avifmif1miafMA1B"])?;
    let size = u32::try_from(av1.len()).ok()?.to_be_bytes();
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
                        &size,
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
    Some(
        [
            kind,
            meta(u32::try_from(place?).ok()?)?,
            part(b"mdat", &[av1])?,
        ]
        .concat(),
    )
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
            return rest.split_at_checked(size);
        }
    }
    None
}

/// The level that the sequence header `bytes` states, if it is that of one
/// still picture of `width` by `height` pixels in the form of [`picture`].
fn level(bytes: &[u8], width: u32, height: u32) -> Option<u8> {
    let mut bits = bytes
        .iter()
        .flat_map(|byte| (0..8u8).rev().map(move |at| byte >> at & 1));
    let mut read = |count: u32| {
        (0..count).try_fold(0u32, |value, _| Some(value << 1 | u32::from(bits.next()?)))
    };
    // Profile 0, a still picture, with the short header of one.
    if read(5)? != 0b00011 {
        return None;
    }
    let level = u8::try_from(read(5)?).ok()?;
    let (across, down) = (read(4)?.checked_add(1)?, read(4)?.checked_add(1)?);
    let sides = [read(across)?.checked_add(1)?, read(down)?.checked_add(1)?];
    // The tools that the picture may use say nothing of its form.
    read(6)?;
    // 8 bits and in colour. The encoder names no colours, which the file does:
    // some of them would mean another form of picture.
    let (deep, grey, named) = (read(1)?, read(1)?, read(1)?);
    let (full_range, place) = (read(1)?, read(2)?);
    let form = [deep, grey, named, full_range, place];
    (sides == [width, height] && form == [0, 0, 0, 1, 0]).then_some(level)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        // Bits of the sequence header: profile 1, colours of its own, limited
        // range, and colours that stand elsewhere between the pixels.
        for (at, bit) in [(4, 0x20), (9, 0x10), (9, 0x08), (9, 0x04)] {
            let mut other = STREAM.to_vec();
            other[at] ^= bit;
            assert!(file(&other, 720, 108, &[]).is_none(), "byte {at}");
        }
    }
}
