//! Compares the pixels the crate decodes with those of a second decoder,
//! exactly.
//!
//! The hub scans and derives hints and previews from the pixels its
//! decoders give, so these must be the pixels viewers show. The cases in
//! `tests/fixtures/reference.txt` cover each kind of image the walk
//! accepts, and some it refuses. `tests/fixtures/make_reference.py` made
//! them with Pillow 12.1.1, which decodes with libjpeg-turbo 2.1.5 in its
//! default path, libpng's rules and libwebp, as browsers do; its header
//! says what each check means. Pillow is not needed here.
//!
//! The comparison is exact for every format: each case stores a hash of
//! Pillow's pixels, and the crate's must hash the same, every pixel of
//! every row and column. For JPEG this holds because the crate's decoder
//! computes what libjpeg-turbo computes (`src/baseline.rs`) and the walk
//! refuses every block outside the bounds where libjpeg-turbo's own C and
//! SIMD routines agree: a DC coefficient outside 11 bits, a dequantised
//! coefficient or a 16-bit lane of the inverse DCT outside 16 bits, and an
//! output of the inverse DCT outside -512 to 511 before the range limit.
//! Cases just inside each bound pass here, and cases just outside are
//! refused.
//!
//! The cases are a sample of a larger comparison, run with
//! `tests/fixtures/sweep.py` on 2026-12-16; the crate README gives its
//! numbers. [`sweep`] is the crate's side of it.

use crate::raster::{Frame, Layout};
use crate::{ImageType, Limits, MediaProcessor, Orientation, Refusal, RustProcessor};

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
        .pixels()
        .chunks_exact(frame.layout().channels())
        .flat_map(|px| {
            let rgba = match frame.layout() {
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
        out = Some((frame.width(), frame.height(), expand(frame, channels)));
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
            "same" | "spec" => {
                let (w, h, ours) =
                    decode(&input, kind, 4).unwrap_or_else(|e| panic!("{name}: {e}"));
                assert_eq!((w, h), size, "{name}");
                assert_eq!(format!("{:016x}", fnv1a(&ours)), expected, "{name}");
            }
            "refused" => {
                let refusal = decode(&input, kind, 4).err();
                assert_eq!(refusal.map(|r| r.code()), Some(expected), "{name}");
                // The walk refuses it before the decoder allocates. For
                // JPEG the decoder refuses nothing the walk accepted
                // (`jpeg::decode` would return a refusal of its own,
                // `Refusal::Defect`, which the property tests check no case
                // gets), and the walk checks the decoded bytes at the frame
                // header: under a limit no decode fits, a JPEG is refused
                // for that limit there, or for the same reason before it.
                // PNG and WebP keep their reason.
                let none = RustProcessor::new(Limits {
                    max_frames: 2,
                    max_decoded_bytes: 1,
                    ..Limits::DEFAULT
                });
                let refusal = none.inspect(&input, kind).err();
                let over = Some(Refusal::OverLimit(crate::Limit::DecodedBytes));
                if kind != ImageType::Jpeg || refusal != over {
                    assert_eq!(refusal.map(|r| r.code()), Some(expected), "{name}");
                }
            }
            _ => panic!("an unknown check in {name}"),
        }
        cases += 1;
    }
    assert_eq!(cases, 284);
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
    let frame = Frame::new(3, 2, Layout::Grey, &pixels).unwrap();
    for (value, (size, levels)) in (1..=8).zip(expected) {
        let orientation = Orientation::from_exif(value).unwrap();
        let shown = crate::raster::downscale(&frame, orientation, 128).unwrap();
        assert_eq!((shown.width, shown.height), size, "{value}");
        let grey: Vec<u8> = shown.pixels.iter().map(|p| p[0]).collect();
        assert_eq!(grey, levels, "{value}");
    }
}

/// Decodes every `.jpg`, `.png` and `.webp` file of the directory named by
/// `WS_IMAGING_SWEEP` and writes, beside each, a `.out` file with the RGB
/// pixels of its first frame, or `refused <code>: <reason>`, and for a JPEG
/// whose walk passes the scan a `.peaks` file with the largest dequantised
/// coefficient, 16-bit lane and output its inverse DCT reaches.
/// `tests/fixtures/sweep.py` builds the files and compares the output with
/// Pillow's. Run it with
/// `cargo test --release -p ws-imaging --lib reference::sweep -- --ignored`.
#[test]
#[ignore = "a tool for the comparison with Pillow, run by tests/fixtures/sweep.py"]
fn sweep() {
    let Ok(dir) = std::env::var("WS_IMAGING_SWEEP") else {
        return;
    };
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        let kind = match path.extension().and_then(|e| e.to_str()) {
            Some("jpg") => ImageType::Jpeg,
            Some("png") => ImageType::Png,
            Some("webp") => ImageType::Webp,
            _ => continue,
        };
        let input = std::fs::read(&path).unwrap();
        let out = match decode(&input, kind, 3) {
            Ok((_, _, pixels)) => pixels,
            Err(refusal) => format!("refused {}: {refusal}", refusal.code()).into_bytes(),
        };
        std::fs::write(path.with_extension("out"), out).unwrap();
        if let Some([dequantised, lane, output]) = crate::jpeg::peaks(&input) {
            let peaks = format!("{dequantised} {lane} {output}");
            std::fs::write(path.with_extension("peaks"), peaks).unwrap();
        }
    }
}
