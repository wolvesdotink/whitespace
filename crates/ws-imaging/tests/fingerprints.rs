//! The fingerprints by which a list of known pictures finds one again.
//!
//! The expected hashes are what PDQ's own C++ gives for the pixels of
//! [`drawn`], at commit 4a3c07fea52c6757823251070593be71fe10933e of
//! <https://github.com/facebook/ThreatExchange>: `pdqHash256FromFloatLuma`,
//! after the nearest pixels at 512 by 512 where a side is longer, as its
//! `pdqHash256FromFile` takes them.

mod common;

use common::*;
use ws_imaging::{ImageType, MediaProcessor, RustProcessor};

const AT_300_BY_200: &str = "e1a5e7bb874c8f200e1a1c5a387a78f231c26384c9bde7a7833cce714c5b8e33";

/// 24 discs over a gradient, the same picture at every size.
fn drawn(width: u32, height: u32) -> Vec<[u8; 3]> {
    let pixel = |x: u32, y: u32| {
        let (u, v) = (x * 1000 / width, y * 1000 / height);
        let disc = (0..24u32).rev().find(|i| {
            let (from_x, from_y) = ((i * 379 + 80) % 1000, (i * 617 + 230) % 1000);
            u.abs_diff(from_x).pow(2) + v.abs_diff(from_y).pow(2) < (60 + i * 97 % 160).pow(2)
        });
        let colour = disc.map_or([u / 5, v / 5, 90], |i| {
            [i * 83, i * 151 + 40, i * 199 + 90].map(|level| level % 256)
        });
        colour.map(|level| level as u8)
    };
    (0..height)
        .flat_map(|y| (0..width).map(move |x| pixel(x, y)))
        .collect()
}

fn of(bytes: &[u8], kind: ImageType) -> Vec<String> {
    let found = RustProcessor::default().derive(bytes, kind).unwrap();
    let hex = |hash: &[u8; 32]| hash.iter().map(|byte| format!("{byte:02x}")).collect();
    found.fingerprints.iter().map(hex).collect()
}

fn of_rgb(width: u32, height: u32, pixels: &[[u8; 3]]) -> Vec<String> {
    let png = png_rgb(width, height, pixels.as_flattened());
    of(&png, ImageType::Png)
}

/// The bits in which the only fingerprint differs from the expected one.
fn distance(found: &[String], expected: &str) -> u32 {
    let [found] = found else {
        panic!("not one fingerprint: {found:?}")
    };
    let digits = found.chars().zip(expected.chars());
    let differ = |(a, b): (char, char)| a.to_digit(16).unwrap() ^ b.to_digit(16).unwrap();
    digits.map(|pair| differ(pair).count_ones()).sum()
}

/// Up to 512 pixels the bits are the reference's. Above, PDQ accepts 10 bits
/// for another way to scale down.
#[test]
fn a_fingerprint_is_the_one_of_the_reference() {
    for (width, height, expected, within) in [
        (300, 200, AT_300_BY_200, 0),
        (
            129,
            65,
            "f0a5e1b187cdcf200f1a1c5a387a78f231c26384c9bde7a7833cce714c5b8e33",
            0,
        ),
        (
            512,
            512,
            "e1a5c7bb874c8f221e1a1c5a307a78f231c26384c9bde7a7823cce71cc5b8e33",
            0,
        ),
        (
            1500,
            1000,
            "e1a5c7bb874c8f221e1a1c5a307a78f231c26384c9bde7a7823cce71cc5b8e33",
            10,
        ),
    ] {
        let found = of_rgb(width, height, &drawn(width, height));
        let bits = distance(&found, expected);
        assert!(bits <= within, "{width} by {height}: {bits} bits");
    }
}

/// A photo stored on its side, with the orientation that turns it.
#[test]
fn a_photo_is_compared_as_shown() {
    let upright = drawn(300, 200);
    let stored: Vec<u8> = (0..300)
        .flat_map(|x| (0..200).map(move |y| (299 - x, y)))
        .flat_map(|(x, y)| upright[y * 300 + x])
        .collect();
    let mut jpeg = Vec::new();
    jpeg_encoder::Encoder::new(&mut jpeg, 90)
        .encode(&stored, 200, 300, jpeg_encoder::ColorType::Rgb)
        .unwrap();
    let turned = jpeg_with_exif(&jpeg, &exif_orientation(6));
    assert!(distance(&of(&turned, ImageType::Jpeg), AT_300_BY_200) <= 10);
}

/// A picture that is only in the transparency of one colour shows over white
/// or over black.
#[test]
fn a_picture_in_the_transparency_alone_is_found() {
    let levels: Vec<u8> = drawn(300, 200).iter().map(|&[red, ..]| red).collect();
    let grey: Vec<[u8; 3]> = levels.iter().map(|&level| [level; 3]).collect();
    let expected = of_rgb(300, 200, &grey);
    assert_eq!(expected.len(), 1);
    let inverse: Vec<u8> = levels.iter().map(|level| !level).collect();
    for (colour, alpha) in [(0, inverse), (255, levels)] {
        let pixels: Vec<u8> = alpha.iter().flat_map(|&a| [colour, a]).collect();
        let png = png_encode(300, 200, png::ColorType::GrayscaleAlpha, &pixels);
        assert_eq!(of(&png, ImageType::Png), expected, "drawn in {colour}");
    }
}

/// PDQ gives the picture a quality of 54 at half its contrast and of 34 at a
/// third, and advises against comparing below 50.
#[test]
fn a_picture_too_flat_or_too_narrow_has_none() {
    let faded = |by: u8| -> Vec<[u8; 3]> {
        let fade = |pixel: [u8; 3]| pixel.map(|level| level / by);
        drawn(300, 200).into_iter().map(fade).collect()
    };
    assert_eq!(of_rgb(300, 200, &faded(2)).len(), 1);
    assert!(of_rgb(300, 200, &faded(3)).is_empty());
    assert_eq!(of_rgb(300, 5, &drawn(300, 5)).len(), 1);
    assert!(of_rgb(300, 4, &drawn(300, 4)).is_empty());
}
