//! Property tests: arbitrary and mutated bytes never panic, never pass the
//! limits and never take long; every decoded frame holds exactly its
//! pixels, and the JPEG decoder refuses nothing the walk accepted (the
//! crate refuses either with a reason of its own, which no input may
//! reach), so a JPEG the walk refuses is refused before the decoder
//! allocates.
//!
//! The limits here are small, so that each case bounds the work: at most
//! 4096 pixels and 8 frames per input. Every call must return within a
//! generous wall-clock bound; a hang fails the test instead of stalling it
//! because the bounded work cannot take that long.

mod common;

use std::sync::OnceLock;
use std::time::{Duration, Instant};

use common::*;
use proptest::prelude::*;
use ws_imaging::{ImageType, Limits, MediaProcessor, PREVIEW_MAX_BYTES, Refusal, RustProcessor};

const LIMITS: Limits = Limits {
    max_input_bytes: 1 << 16,
    max_width: 128,
    max_height: 128,
    max_pixels: 4096,
    max_total_pixels: 4096 * 8,
    max_decoded_bytes: 1 << 20,
    max_frames: 8,
    max_metadata_bytes: 1 << 12,
};

const TIME_BOUND: Duration = Duration::from_secs(10);

/// Valid images of every decodable type, as seeds for mutation.
fn seeds() -> &'static [(ImageType, Vec<u8>)] {
    static SEEDS: OnceLock<Vec<(ImageType, Vec<u8>)>> = OnceLock::new();
    SEEDS.get_or_init(|| {
        let frames: Vec<Vec<u8>> = (0..3).map(|i| solid(8, 8, &[i * 60, 30, 200])).collect();
        vec![
            (ImageType::Jpeg, fixture("baseline.jpg")),
            (ImageType::Jpeg, fixture("grey.jpg")),
            (
                ImageType::Jpeg,
                jpeg_with_exif(&fixture("baseline.jpg"), &exif_orientation(6)),
            ),
            (ImageType::Png, png_rgb(16, 12, &gradient_rgb(16, 12))),
            (
                ImageType::Png,
                png_encode(5, 3, png::ColorType::Rgba, &solid(5, 3, &[1, 2, 3, 128])),
            ),
            (ImageType::Png, apng(8, 8, &frames)),
            (
                ImageType::Webp,
                webp_encode(16, 12, &gradient_rgb(16, 12), true, false),
            ),
            (
                ImageType::Webp,
                webp_encode(16, 12, &gradient_rgb(16, 12), false, false),
            ),
            (
                ImageType::Webp,
                webp_encode(5, 3, &solid(5, 3, &[1, 2, 3, 128]), false, true),
            ),
            (ImageType::Webp, animated_webp(8, 8, &frames)),
            // An extended still image with a raw alpha plane, and an
            // animation of a lossy frame, blended, and a lossless frame
            // inside the canvas, so mutations reach the bitstream headers,
            // the alpha header and the frame headers.
            (ImageType::Webp, {
                let mut alph = vec![0u8];
                alph.extend(std::iter::repeat_n(180, 8 * 6));
                riff(&[
                    (b"VP8X", vp8x(8, 6, 0x10)),
                    (b"ALPH", alph),
                    (b"VP8 ", webp_bitstream(8, 6, true).1),
                ])
            }),
            (ImageType::Webp, {
                let (lossy_kind, lossy) = webp_bitstream(6, 4, true);
                let (lossless_kind, lossless) = webp_bitstream(4, 6, false);
                riff(&[
                    (b"VP8X", vp8x(10, 8, 0x02)),
                    (b"ANIM", vec![0; 6]),
                    (b"ANMF", blended(anmf(2, 4, 6, 4, &[(&lossy_kind, lossy)]))),
                    (b"ANMF", anmf(6, 2, 4, 6, &[(&lossless_kind, lossless)])),
                ])
            }),
        ]
    })
}

/// The seeds, and images the walk refuses that mutations may turn into
/// others: a progressive JPEG, whose frame marker one bit away is a
/// baseline one with the scan headers of a progressive file; animations of
/// one and two frames of white with alpha 1 and blending on, which
/// image-webp 0.2.5 cannot blend over the empty canvas; and the JPEG cases
/// of the reference test, among them every accepted sampling and blocks
/// just inside and just outside each bound of the decoder.
fn mutation_seeds() -> &'static [(ImageType, Vec<u8>)] {
    static SEEDS: OnceLock<Vec<(ImageType, Vec<u8>)>> = OnceLock::new();
    SEEDS.get_or_init(|| {
        let mut all = seeds().to_vec();
        all.push((ImageType::Jpeg, fixture("progressive.jpg")));
        let white = |width: u32, height: u32| {
            let rgb = vec![255; (width * height * 3) as usize];
            let (_, vp8) = webp_chunks(&webp_encode(width, height, &rgb, true, false)).remove(0);
            let mut alpha = vec![0u8];
            alpha.extend(std::iter::repeat_n(1, (width * height) as usize));
            blended(anmf(
                0,
                0,
                width,
                height,
                &[(b"ALPH", alpha), (b"VP8 ", vp8)],
            ))
        };
        for frames in [vec![white(5, 9)], vec![white(5, 9), white(1, 15)]] {
            let mut chunks: Vec<(&[u8; 4], Vec<u8>)> =
                vec![(b"VP8X", vp8x(5, 15, 0x12)), (b"ANIM", vec![0; 6])];
            chunks.extend(frames.into_iter().map(|f| (b"ANMF", f)));
            all.push((ImageType::Webp, riff(&chunks)));
        }
        let cases = include_str!("fixtures/reference.txt");
        for line in cases.lines().filter(|l| l.starts_with("jpeg ")) {
            let hex = line.rsplit(' ').next().unwrap();
            let bytes = hex
                .as_bytes()
                .chunks(2)
                .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).unwrap(), 16).unwrap())
                .collect();
            all.push((ImageType::Jpeg, bytes));
        }
        all
    })
}

fn check(bytes: &[u8], kind: ImageType) {
    let processor = RustProcessor::new(LIMITS);
    let start = Instant::now();
    let inspected = processor.inspect(bytes, kind);
    let derived = processor.derive(bytes, kind);
    assert!(start.elapsed() < TIME_BOUND, "took {:?}", start.elapsed());

    match (&inspected, &derived) {
        (Ok(info), Ok(derived)) => {
            assert_eq!(info, &derived.info);
            assert_eq!(info.image_type, kind);
            assert!(info.width <= LIMITS.max_width && info.height <= LIMITS.max_height);
            assert!(u64::from(info.width) * u64::from(info.height) <= LIMITS.max_pixels);
            assert!(info.frames >= 1 && info.frames <= LIMITS.max_frames);
            assert_eq!(
                (derived.hints.width, derived.hints.height),
                info.display_size()
            );
            assert!(derived.hints.luminance <= 1000);
            assert!(derived.preview.bytes.len() <= PREVIEW_MAX_BYTES);
            // The preview is the shown image, at most 128 pixels on its
            // longer side.
            let (width, height) = info.display_size();
            let (preview_width, preview_height) = (derived.preview.width, derived.preview.height);
            assert_eq!(
                preview_width.max(preview_height),
                width.max(height).min(128)
            );
            assert!(preview_width >= 1 && preview_height >= 1);
        }
        (Err(a), Err(ws_imaging::DeriveError::Refused(b))) => assert_eq!(a, b),
        other => panic!("inspect and derive disagree: {other:?}"),
    }
    // The JPEG walk checks the decoded bytes at the frame header and reads
    // the whole file before the decoder allocates, so under a limit no
    // decode fits a JPEG it refuses is refused for that limit, or for the
    // same reason before the frame header.
    if kind == ImageType::Jpeg
        && let Err(refusal) = &inspected
    {
        let none = RustProcessor::new(Limits {
            max_decoded_bytes: 1,
            ..LIMITS
        });
        let over = Refusal::OverLimit(ws_imaging::Limit::DecodedBytes);
        let refused = none.inspect(bytes, kind);
        assert!(
            refused.as_ref() == Err(refusal) || refused.as_ref() == Err(&over),
            "{refused:?}"
        );
    }
    if let Err(refusal) = &inspected {
        // A state no input may reach: a decoder gave a frame of another
        // size than its header, or the JPEG decoder refused a file its walk
        // accepted or met a state the walk rules out.
        assert!(!matches!(refusal, Refusal::Defect(_)), "{refusal:?}");
        // Every refusal has one of the documented codes.
        assert!(matches!(
            refusal.code(),
            "type_mismatch"
                | "unsupported_type"
                | "over_limit"
                | "truncated"
                | "trailing_data"
                | "malformed"
                | "unsupported_orientation"
                | "location_metadata"
                | "personal_metadata"
        ));
    }
}

#[derive(Clone, Debug)]
enum Mutation {
    Flip { at: usize, mask: u8 },
    Set { at: usize, value: u8 },
    Insert { at: usize, bytes: Vec<u8> },
    Remove { at: usize, len: usize },
    Truncate { at: usize },
}

fn mutation() -> impl Strategy<Value = Mutation> {
    prop_oneof![
        4 => (any::<usize>(), 1u8..).prop_map(|(at, mask)| Mutation::Flip { at, mask }),
        2 => (any::<usize>(), prop_oneof![Just(0u8), Just(0xFF), Just(0x7F), any::<u8>()])
            .prop_map(|(at, value)| Mutation::Set { at, value }),
        1 => (any::<usize>(), proptest::collection::vec(any::<u8>(), 1..16))
            .prop_map(|(at, bytes)| Mutation::Insert { at, bytes }),
        1 => (any::<usize>(), 1usize..16).prop_map(|(at, len)| Mutation::Remove { at, len }),
        1 => any::<usize>().prop_map(|at| Mutation::Truncate { at }),
    ]
}

fn apply(bytes: &mut Vec<u8>, mutation: &Mutation) {
    if bytes.is_empty() {
        return;
    }
    let len = bytes.len();
    match mutation {
        Mutation::Flip { at, mask } => bytes[at % len] ^= mask,
        Mutation::Set { at, value } => bytes[at % len] = *value,
        Mutation::Insert { at, bytes: new } => {
            let at = at % (len + 1);
            bytes.splice(at..at, new.iter().copied());
        }
        Mutation::Remove { at, len: n } => {
            let at = at % len;
            let end = (at + n).min(len);
            bytes.drain(at..end);
        }
        Mutation::Truncate { at } => bytes.truncate(at % len),
    }
}

fn image_type() -> impl Strategy<Value = ImageType> {
    prop::sample::select(ImageType::ALL.to_vec())
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

    #[test]
    fn arbitrary_bytes(bytes in proptest::collection::vec(any::<u8>(), 0..2048), kind in image_type()) {
        check(&bytes, kind);
    }

    /// Arbitrary bytes behind a valid signature, so they reach the walks
    /// and the decoders.
    #[test]
    fn arbitrary_bytes_after_a_signature(
        tail in proptest::collection::vec(any::<u8>(), 0..2048),
        kind in prop::sample::select(vec![ImageType::Jpeg, ImageType::Png, ImageType::Webp]),
    ) {
        let mut bytes = match kind {
            ImageType::Jpeg => vec![0xFF, 0xD8, 0xFF],
            ImageType::Png => b"\x89PNG\r\n\x1a\n".to_vec(),
            _ => {
                let mut b = b"RIFF".to_vec();
                b.extend_from_slice(&((tail.len() + 4) as u32).to_le_bytes());
                b.extend_from_slice(b"WEBP");
                b
            }
        };
        bytes.extend_from_slice(&tail);
        check(&bytes, kind);
    }

    #[test]
    fn mutated_images(
        seed in 0..mutation_seeds().len(),
        mutations in proptest::collection::vec(mutation(), 1..6),
        declared_other in prop::bool::weighted(0.1),
        other in image_type(),
    ) {
        let (kind, original) = &mutation_seeds()[seed];
        let mut bytes = original.clone();
        for m in &mutations {
            apply(&mut bytes, m);
        }
        check(&bytes, if declared_other { other } else { *kind });
    }
}

#[test]
fn seeds_pass_unchanged() {
    let processor = RustProcessor::new(LIMITS);
    for (kind, bytes) in seeds() {
        processor.derive(bytes, *kind).unwrap();
    }
}

/// Every mutation seed holds the properties unchanged, also those the
/// walk refuses.
#[test]
fn mutation_seeds_hold_unchanged() {
    for (kind, bytes) in mutation_seeds() {
        check(bytes, *kind);
    }
}

#[test]
fn a_cut_seed_is_truncated() {
    let processor = RustProcessor::new(LIMITS);
    for (kind, bytes) in seeds() {
        assert_eq!(
            processor.inspect(&bytes[..bytes.len() / 2], *kind),
            Err(Refusal::Truncated)
        );
    }
}
