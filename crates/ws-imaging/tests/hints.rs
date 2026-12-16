//! Display hints and previews: known answers, the absence of metadata in
//! what the hub derives, and determinism.

mod common;

use common::*;
use ws_imaging::{
    Derived, ImageType, Limits, MediaProcessor, PREVIEW_MAX_BYTES, PREVIEW_MAX_SIDE, RustProcessor,
};

fn derive(bytes: &[u8], kind: ImageType) -> Derived {
    RustProcessor::default().derive(bytes, kind).unwrap()
}

fn rgba_png(width: u32, height: u32, pixels: &[[u8; 4]]) -> Vec<u8> {
    let data: Vec<u8> = pixels.iter().flatten().copied().collect();
    png_encode(width, height, png::ColorType::Rgba, &data)
}

/// A name, an image, its shown size, and the expected blurhash, dominant
/// colour and luminance.
type Case = (
    &'static str,
    Vec<u8>,
    (u32, u32),
    &'static str,
    [u8; 3],
    u16,
);

/// Known answers from `tests/fixtures/hints_reference.py`, an independent
/// implementation that uses the platform's cosine and power functions.
#[test]
fn known_answers() {
    let cases: Vec<Case> = vec![
        (
            "solid red 8x8",
            png_rgb(8, 8, &solid(8, 8, &[255, 0, 0])),
            (8, 8),
            "UfTI:j|cfQ|c|csUfQsUfQfQfQfQ|csUfQsU",
            [255, 0, 0],
            213,
        ),
        (
            "solid grey 6x4",
            png_rgb(6, 4, &solid(6, 4, &[128, 128, 128])),
            (6, 4),
            "LHEyb[?bfQ?b~qxufQxufQfQfQfQ",
            [128, 128, 128],
            216,
        ),
        (
            "gradient 32x24",
            png_rgb(32, 24, &gradient_rgb(32, 24)),
            (32, 24),
            "L$HewF2swxX8l}WDjte;gJfjfQfj",
            [4, 6, 128],
            309,
        ),
        (
            "gradient 24x32",
            png_rgb(24, 32, &gradient_rgb(24, 32)),
            (24, 32),
            "T$HoEv2swxl}WDjtgJfjfQnmWpjt",
            [6, 4, 128],
            308,
        ),
        (
            "blue and white 4x4",
            {
                let mut px = vec![[0, 0, 255, 255]; 12];
                px.extend([[255, 255, 255, 255]; 4]);
                rgba_png(4, 4, &px)
            },
            (4, 4),
            "U~F$Zg%QfQ%Q4+N5fQN5fQfQfQfQ_4xvfQxv",
            [0, 0, 255],
            304,
        ),
        (
            "transparent 4x4",
            rgba_png(4, 4, &[[200, 10, 10, 0]; 16]),
            (4, 4),
            "U00000fQfQfQfQfQfQfQfQfQfQfQfQfQfQfQ",
            [0, 0, 0],
            0,
        ),
        (
            "white and transparent 4x4",
            rgba_png(
                4,
                4,
                &(0..16)
                    .map(|i| {
                        if i % 4 < 2 {
                            [255, 255, 255, 255]
                        } else {
                            [0, 0, 0, 0]
                        }
                    })
                    .collect::<Vec<_>>(),
            ),
            (4, 4),
            "U~TSUA~qfQ~q~q%MfQ%MfQfQfQfQ~q%MfQ%M",
            [255, 255, 255],
            1000,
        ),
        (
            "gradient 256x192",
            png_rgb(256, 192, &gradient_rgb(256, 192)),
            (256, 192),
            "L%Heq12Y$5SghpazfQf7gcfQfQfQ",
            [8, 7, 128],
            304,
        ),
        (
            "grey gradient 32x24",
            png_encode(32, 24, png::ColorType::Grayscale, &grey_gradient(32, 24)),
            (32, 24),
            "LTG95C00t7ay00xuj[ayofj[fQfQ",
            [120, 120, 120],
            263,
        ),
        (
            "16-bit gradient 32x24",
            png_rgb16(32, 24, &gradient_rgb(32, 24)),
            (32, 24),
            "L$HewF2swxX8l}WDjte;gJfjfQfj",
            [4, 6, 128],
            309,
        ),
    ];
    for (name, png, size, blurhash, colour, luminance) in cases {
        let hints = derive(&png, ImageType::Png).hints;
        assert_eq!((hints.width, hints.height), size, "{name}");
        assert_eq!(hints.blurhash, blurhash, "{name}");
        assert_eq!(hints.dominant_colour, colour, "{name}");
        assert_eq!(hints.luminance, luminance, "{name}");
    }
}

/// A grey JPEG, from pixels that libjpeg and zune-jpeg decode alike.
#[test]
fn known_answer_for_a_grey_jpeg() {
    let derived = derive(&fixture("grey.jpg"), ImageType::Jpeg);
    assert_eq!((derived.hints.width, derived.hints.height), (16, 12));
    assert_eq!(derived.hints.blurhash, "LWG95CD%WBt700ofj[WBWBoffQfQ");
    assert_eq!(derived.hints.dominant_colour, [103, 103, 103]);
    assert_eq!(derived.hints.luminance, 262);
}

#[test]
fn luminance_of_primaries() {
    for (pixel, expected) in [
        ([255, 255, 255], 1000),
        ([0, 0, 0], 0),
        ([255, 0, 0], 213),
        ([0, 255, 0], 715),
        ([0, 0, 255], 72),
    ] {
        let hints = derive(&png_rgb(2, 2, &solid(2, 2, &pixel)), ImageType::Png).hints;
        assert_eq!(hints.luminance, expected, "{pixel:?}");
        assert_eq!(hints.dominant_colour, pixel);
    }
    let hints = derive(&png_rgb(1, 1, &[0x12, 0xab, 0x0f]), ImageType::Png).hints;
    assert_eq!(hints.dominant_colour_hex(), "#12ab0f");
}

#[test]
fn hints_follow_the_orientation() {
    // The fixture is 16 by 12, so turned a quarter it shows as 12 by 16.
    let jpeg = jpeg_with_exif(&fixture("baseline.jpg"), &exif_orientation(6));
    let derived = derive(&jpeg, ImageType::Jpeg);
    assert_eq!((derived.hints.width, derived.hints.height), (12, 16));
    assert_eq!((derived.preview.width, derived.preview.height), (12, 16));
    // 3 components across and 4 down: the size flag is (3 - 1) + (4 - 1) * 9.
    assert_eq!(
        derived.hints.blurhash.as_bytes()[0],
        b"0123456789ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz#$%*+,-.:;=?@[]^_{|}~"[29]
    );
}

/// Decodes a preview and lists its chunks.
fn check_preview(derived: &Derived) {
    let preview = &derived.preview;
    assert_eq!(preview.image_type, ImageType::Webp);
    assert!(preview.width.max(preview.height) <= PREVIEW_MAX_SIDE);
    assert!(preview.bytes.len() <= PREVIEW_MAX_BYTES);
    // The simple lossy format: one VP8 chunk and nothing else, so no EXIF,
    // XMP or ICC profile.
    let chunks = webp_chunks(&preview.bytes);
    assert_eq!(chunks.len(), 1);
    assert_eq!(&chunks[0].0, b"VP8 ");
    let mut decoder =
        image_webp::WebPDecoder::new(std::io::Cursor::new(&preview.bytes[..])).unwrap();
    assert_eq!(decoder.dimensions(), (preview.width, preview.height));
    let mut buf = vec![0; decoder.output_buffer_size().unwrap()];
    decoder.read_image(&mut buf).unwrap();
}

#[test]
fn previews_carry_no_metadata() {
    let base = fixture("baseline.jpg");
    let jpeg = jpeg_with_exif(
        &jpeg_insert(&base, 0xE2, b"ICC_PROFILE\0\x01\x01not a real profile"),
        &exif(&[(0x0112, 3)], &[0xA001], &[0]),
    );
    let jpeg = jpeg_insert(&jpeg, 0xFE, b"a comment");
    let derived = derive(&jpeg, ImageType::Jpeg);
    assert!(
        derived.info.metadata.exif && derived.info.metadata.text && derived.info.colour.icc_profile
    );
    check_preview(&derived);

    let png = png_insert(
        &png_rgb(300, 200, &gradient_rgb(300, 200)),
        b"tEXt",
        b"Comment\0hello",
    );
    let derived = derive(&png, ImageType::Png);
    assert_eq!((derived.preview.width, derived.preview.height), (128, 85));
    check_preview(&derived);

    let webp = webp_with(40, 30, &gradient_rgb(40, 30), true, false, |e| {
        e.set_icc_profile(b"profile".to_vec());
        e.set_exif_metadata(exif_orientation(1));
    });
    check_preview(&derive(&webp, ImageType::Webp));
}

#[test]
fn noise_stays_within_the_preview_limit() {
    // Pseudo-random pixels, the worst case for any encoder.
    let mut state = 0x2545_F491_4F6C_DD1Du64;
    let data: Vec<u8> = (0..128 * 128 * 3)
        .map(|_| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            state as u8
        })
        .collect();
    let derived = derive(&png_rgb(128, 128, &data), ImageType::Png);
    check_preview(&derived);
}

#[test]
fn animations_hint_from_the_first_frame() {
    let frames = vec![solid(4, 4, &[255, 0, 0]), solid(4, 4, &[0, 0, 255])];
    let limits = Limits {
        max_frames: 2,
        ..Limits::DEFAULT
    };
    let processor = RustProcessor::new(limits);
    for (kind, bytes) in [
        (ImageType::Png, apng(4, 4, &frames)),
        (ImageType::Webp, animated_webp(4, 4, &frames)),
    ] {
        let derived = processor.derive(&bytes, kind).unwrap();
        assert_eq!(derived.hints.dominant_colour, [255, 0, 0], "{kind}");
        assert_eq!(derived.info.frames, 2);
    }
}

/// The same input gives the same bytes on every run, and the values below
/// pin them so that a run on another platform or after a dependency update
/// shows any change.
#[test]
fn output_is_deterministic() {
    let inputs = [
        ("baseline.jpg", ImageType::Jpeg, fixture("baseline.jpg")),
        (
            "progressive.jpg",
            ImageType::Jpeg,
            fixture("progressive.jpg"),
        ),
        ("cmyk.jpg", ImageType::Jpeg, fixture("cmyk.jpg")),
        (
            "png 256x192",
            ImageType::Png,
            png_rgb(256, 192, &gradient_rgb(256, 192)),
        ),
        (
            "webp 200x150",
            ImageType::Webp,
            webp_encode(200, 150, &gradient_rgb(200, 150), true, false),
        ),
    ];
    let mut seen = Vec::new();
    for (name, kind, bytes) in &inputs {
        let first = derive(bytes, *kind);
        let second = derive(bytes, *kind);
        assert_eq!(first, second, "{name}");
        seen.push(format!(
            "{name}: {} {} {} {:016x}",
            first.hints.blurhash,
            first.hints.dominant_colour_hex(),
            first.hints.luminance,
            fnv1a(&first.preview.bytes)
        ));
    }
    let expected = [
        "baseline.jpg: LzHxyV2?wwoyqRWEjte=kUfjfQfj #050479 312 25f8e3b8acc4f8fa",
        "progressive.jpg: LzHxyV2?wwoyqRWEjte=kUfjfQfj #050479 312 25f8e3b8acc4f8fa",
        "cmyk.jpg: L$Hx+i2?wxoyqSR-jte=g0fjfQfj #000080 317 a6b1fdc8aa5634fe",
        "png 256x192: L%Heq12Y$5SghpazfQf7gcfQfQfQ #080780 304 99e721d5717653ae",
        "webp 200x150: L%HVCg2Y$5Sghpazjtf7c8jtfQfQ #18e882 305 a85812e7c33c4ae8",
    ];
    assert_eq!(seen, expected);
}
