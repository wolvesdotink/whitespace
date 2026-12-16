//! Compares the pixels the crate decodes with those of a second decoder.
//!
//! The hub scans and derives hints and previews from the pixels its
//! decoders give, so these must be the pixels viewers show. The cases in
//! `tests/fixtures/reference.txt` cover each kind of image the walk
//! accepts, and some it refuses because the decoders disagree on them.
//! `tests/fixtures/make_reference.py` made them with Pillow 12.1.1, which
//! decodes with libjpeg-turbo, libpng's rules and libwebp, as browsers do;
//! its header says what each check means. Pillow is not needed here.
//!
//! JPEG decoders may differ a little: zune-jpeg and libjpeg-turbo round
//! the inverse DCT, the chroma upsampling and the colour conversion
//! differently. The cases allow 4 levels per channel. Over 695 JPEG, PNG
//! and WebP files of every accepted kind, the largest difference found
//! was 2 levels in grey and at 4:4:4, and 4 where chroma is upsampled;
//! the kinds the walk refuses for disagreeing reached up to 255 levels.
//! PNG and WebP decoding is exact.

use crate::raster::{Frame, Layout};
use crate::{ImageType, Limits, Orientation, Refusal, RustProcessor};

const CASES: &str = include_str!("../tests/fixtures/reference.txt");

fn hex(text: &str) -> Vec<u8> {
    text.as_bytes()
        .chunks(2)
        .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
        .collect()
}

fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |hash, &b| {
        (hash ^ u64::from(b)).wrapping_mul(0x0000_0100_0000_01B3)
    })
}

/// The pixels of a frame with `channels` 3 (RGB) or 4 (RGBA).
fn expand(frame: &Frame<'_>, channels: usize) -> Vec<u8> {
    frame
        .pixels
        .chunks_exact(frame.layout.channels())
        .flat_map(|px| {
            let rgba = match frame.layout {
                Layout::Grey => [px[0], px[0], px[0], 255],
                Layout::GreyAlpha => [px[0], px[0], px[0], px[1]],
                Layout::Rgb => [px[0], px[1], px[2], 255],
                Layout::Rgba => [px[0], px[1], px[2], px[3]],
            };
            rgba.into_iter().take(channels)
        })
        .collect()
}

/// Decodes as the hub does and returns the first frame in `channels`.
fn decode(bytes: &[u8], kind: ImageType, channels: usize) -> Result<(u32, u32, Vec<u8>), Refusal> {
    // Animations are compared by their first frame.
    let processor = RustProcessor::new(Limits {
        max_frames: 2,
        ..Limits::DEFAULT
    });
    let mut out = None;
    processor.run(bytes, kind, &mut |frame, _| {
        out = Some((frame.width, frame.height, expand(frame, channels)));
    })?;
    Ok(out.expect("a decoded frame"))
}

#[test]
fn pixels_match_the_reference_decoder() {
    let mut cases = 0;
    for line in CASES.lines() {
        let fields: Vec<&str> = line.split(' ').collect();
        let [kind, name, check, width, height, input] = fields[..] else {
            panic!("a bad line: {line}");
        };
        let kind = match kind {
            "jpeg" => ImageType::Jpeg,
            "png" => ImageType::Png,
            _ => ImageType::Webp,
        };
        let size: (u32, u32) = (width.parse().unwrap(), height.parse().unwrap());
        let input = hex(input);
        let (rule, expected) = check.split_once(':').unwrap();
        match rule {
            "near" => {
                let (tolerance, pixels) = expected.split_once(':').unwrap();
                let tolerance: u8 = tolerance.parse().unwrap();
                let (w, h, ours) =
                    decode(&input, kind, 3).unwrap_or_else(|e| panic!("{name}: {e}"));
                assert_eq!((w, h), size, "{name}");
                let theirs = hex(pixels);
                assert_eq!(ours.len(), theirs.len(), "{name}");
                let largest = ours
                    .iter()
                    .zip(&theirs)
                    .map(|(a, b)| a.abs_diff(*b))
                    .max()
                    .unwrap_or(0);
                assert!(largest <= tolerance, "{name}: differs by {largest}");
            }
            "same" | "spec" => {
                let (w, h, ours) =
                    decode(&input, kind, 4).unwrap_or_else(|e| panic!("{name}: {e}"));
                assert_eq!((w, h), size, "{name}");
                assert_eq!(format!("{:016x}", fnv1a(&ours)), expected, "{name}");
            }
            "refused" => {
                let refusal = decode(&input, kind, 4).err();
                assert_eq!(refusal.map(|r| r.code()), Some(expected), "{name}");
            }
            _ => panic!("an unknown check in {name}"),
        }
        cases += 1;
    }
    assert_eq!(cases, 94);
}

/// The orientation maps against Pillow's `ImageOps.exif_transpose`, which
/// turned a 3 by 2 grey image of the levels 0 to 5 into these, for the EXIF
/// orientations 1 to 8.
#[test]
fn orientations_match_the_reference() {
    let expected: [((u32, u32), [u8; 6]); 8] = [
        ((3, 2), [0, 1, 2, 3, 4, 5]),
        ((3, 2), [2, 1, 0, 5, 4, 3]),
        ((3, 2), [5, 4, 3, 2, 1, 0]),
        ((3, 2), [3, 4, 5, 0, 1, 2]),
        ((2, 3), [0, 3, 1, 4, 2, 5]),
        ((2, 3), [3, 0, 4, 1, 5, 2]),
        ((2, 3), [5, 2, 4, 1, 3, 0]),
        ((2, 3), [2, 5, 1, 4, 0, 3]),
    ];
    let pixels = [0, 1, 2, 3, 4, 5];
    let frame = Frame {
        width: 3,
        height: 2,
        layout: Layout::Grey,
        pixels: &pixels,
    };
    for (value, (size, levels)) in (1..=8).zip(expected) {
        let orientation = Orientation::from_exif(value).unwrap();
        let shown = crate::raster::downscale(&frame, orientation, 128);
        assert_eq!((shown.width, shown.height), size, "{value}");
        let grey: Vec<u8> = shown.pixels.iter().map(|p| p[0]).collect();
        assert_eq!(grey, levels, "{value}");
    }
}
