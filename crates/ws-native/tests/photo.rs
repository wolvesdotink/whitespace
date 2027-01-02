//! A photo of the phone app as AVIF. With the encoder, which `WS_LIBAOM_DIR`
//! brings in (`libaom/build.sh`), the hub's own reader takes the file, and
//! `aomdec` of the package `aom-tools` decodes what is inside, as on the hub.

use ws_ffi::ErrorCode;
use ws_native::{PHOTO_PROFILE_MAX, PhotoEncoding};

/// A photo of `width` by `height` pixels: soft colours with a fine texture.
fn photo(width: u32, height: u32) -> Vec<u8> {
    let pixel = |x: u32, y: u32| {
        let grain = (x * 7 + y * 13) % 11;
        [
            40 + x * 150 / width + grain,
            90 + y * 100 / height + grain,
            200 - x * 90 / width - grain,
        ]
    };
    let pixels = (0..height).flat_map(|y| (0..width).flat_map(move |x| pixel(x, y)));
    pixels.map(|value| value as u8).collect()
}

fn refusal(pixels: Vec<u8>, sides: (u32, u32), profile: usize) -> String {
    let refused = PhotoEncoding::start(pixels, sides.0, sides.1, vec![0; profile]).err();
    refused.expect("it began").to_string()
}

#[test]
fn what_the_hub_would_refuse_is_refused_before_it_is_encoded() {
    let over = ErrorCode::OverLimit.to_string();
    let invalid = ErrorCode::InvalidInput.to_string();
    for (sides, bytes, profile, expected) in [
        ((2161, 1), 2161 * 3, 0, &over),
        ((1, 2161), 2161 * 3, 0, &over),
        ((u32::MAX, u32::MAX), 3, 0, &over),
        ((2, 2), 12, PHOTO_PROFILE_MAX + 1, &over),
        ((0, 2), 0, 0, &invalid),
        ((2, 2), 11, 0, &invalid),
        ((2, 2), 13, 0, &invalid),
        ((2, 2), 15, 0, &invalid),
    ] {
        let code = refusal(vec![0; bytes], sides, profile);
        assert_eq!(&code, expected, "{sides:?}, {bytes} bytes, {profile}");
    }
    let hub = ws_imaging::Limits::DEFAULT.max_metadata_bytes;
    assert_eq!(PHOTO_PROFILE_MAX as u64, hub);
}

/// So the app can tell a build without the encoder from one that failed.
#[cfg(not(ws_libaom))]
#[test]
fn a_library_without_the_encoder_says_so() {
    // Whoever names the encoder wants the tests below.
    let named = std::env::var_os("WS_LIBAOM_DIR");
    assert_eq!(
        named, None,
        "WS_LIBAOM_DIR is set, and the encoder is not built in"
    );
    let code = ErrorCode::MediaTypeNotSupported.to_string();
    assert_eq!(refusal(photo(4, 4), (4, 4), 0), code);
}

#[cfg(any(ws_libaom, clippy))]
mod encoded {
    use std::io::{self, Write};
    use std::process::{Command, Stdio};
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::{Duration, Instant};

    use ws_imaging::{Av1Decoder, ImageType, MediaProcessor, RustProcessor};

    use super::*;

    /// Decodes as the hub does, and keeps the planes.
    #[derive(Debug, Default)]
    struct Aomdec(Mutex<Vec<u8>>);

    impl Av1Decoder for Aomdec {
        fn decode(&self, stream: &[u8], most: usize) -> io::Result<Vec<u8>> {
            let mut aomdec = Command::new("aomdec")
                .args(["--codec=av1", "--rawvideo", "-o", "-", "-"])
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()
                .expect("this test needs aomdec, of the package aom-tools");
            let sent = aomdec.stdin.take().unwrap().write_all(stream);
            let planes = aomdec.wait_with_output()?.stdout;
            sent?;
            assert_eq!(planes.len(), most);
            self.0.lock().unwrap().clone_from(&planes);
            Ok(planes)
        }
    }

    fn encode(pixels: Vec<u8>, width: u32, height: u32, profile: &[u8]) -> Vec<u8> {
        let encoding = PhotoEncoding::start(pixels, width, height, profile.to_vec());
        file_of(&encoding.unwrap())
    }

    fn file_of(encoding: &PhotoEncoding) -> Vec<u8> {
        let deadline = Instant::now() + Duration::from_secs(120);
        loop {
            if let Some(file) = encoding.take().unwrap() {
                assert_eq!(encoding.take().unwrap(), None, "it comes once");
                return file;
            }
            assert!(Instant::now() < deadline, "no end after two minutes");
            thread::sleep(Duration::from_millis(5));
        }
    }

    /// A profile of no tag, as the hub's check of profiles takes it.
    fn profile() -> Vec<u8> {
        let mut profile = vec![0; 132];
        profile[3] = 132;
        profile[12..16].copy_from_slice(b"mntr");
        profile[36..40].copy_from_slice(b"acsp");
        profile
    }

    #[test]
    fn the_hub_reads_the_file_and_its_decoder_shows_the_photo() {
        for (width, height, profile) in [
            (1, 1, vec![]),
            (1, 64, profile()),
            (35, 17, vec![]),
            (641, 427, profile()),
            (2160, 1215, vec![]),
        ] {
            let case = format!("{width} by {height}");
            let pixels = photo(width, height);
            let wanted = ws_avif::planes(width, height, pixels.as_chunks().0);
            let file = encode(pixels, width, height, &profile);
            assert!(file.len() < wanted.len() + 1000, "{case}");

            let aomdec = Arc::new(Aomdec::default());
            let hub = RustProcessor::default().with_av1(aomdec.clone());
            let info = hub.inspect(&file, ImageType::Avif).expect(&case);
            assert_eq!(info.display_size(), (width, height), "{case}");
            assert_eq!(info.colour.icc_profile, !profile.is_empty(), "{case}");
            let still = ws_avif::Still::find(&file).unwrap();
            assert_eq!(still.profile, profile, "{case}");

            let shown = aomdec.0.lock().unwrap();
            let apart = |(is, was): (&u8, &u8)| u64::from(is.abs_diff(*was));
            let apart: u64 = shown.iter().zip(&wanted).map(apart).sum();
            let mean = apart as f64 / wanted.len() as f64;
            assert!(mean < 2.0, "{case}: {mean} steps of 255 apart");
        }
    }

    #[test]
    fn a_photo_stopped_behind_another_gives_no_file() {
        let large = PhotoEncoding::start(photo(1200, 900), 1200, 900, vec![]).unwrap();
        let waits = PhotoEncoding::start(photo(8, 8), 8, 8, vec![]).unwrap();
        waits.stop();
        file_of(&large);
        // By the end of another one, its turn is over too.
        encode(photo(640, 480), 640, 480, &[]);
        assert_eq!(waits.take().unwrap(), None);
    }
}
