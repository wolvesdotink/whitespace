//! Feeds arbitrary bytes to the reader of a photo that comes as AVIF, and to
//! the check of what the AV1 encoder answered, for a picture of 720 by 108
//! pixels.

#![no_main]

use std::io;
use std::sync::{Arc, LazyLock};

use libfuzzer_sys::fuzz_target;
use ws_imaging::{Av1Decoder, ImageType, MediaProcessor, Picture, Refusal, RustProcessor};

static PICTURE: LazyLock<Picture> = LazyLock::new(ws_fuzz::picture);
static READER: LazyLock<RustProcessor> =
    LazyLock::new(|| RustProcessor::default().with_av1(Arc::new(Flat)));

/// Stands for the process that decodes: every picture is the one of `PICTURE`,
/// in one shade of grey.
#[derive(Debug)]
struct Flat;

impl Av1Decoder for Flat {
    fn decode(&self, _: &[u8], most: usize) -> io::Result<Vec<u8>> {
        let bright = most / 3 * 2;
        Ok([vec![90; bright], vec![128; most - bright]].concat())
    }
}

fuzz_target!(|data: &[u8]| {
    if let Ok(version) = PICTURE.avif(data, &Flat) {
        let stream = data.strip_prefix(&[0x12, 0]).unwrap_or(data);
        assert!(version.bytes.ends_with(stream));
    }
    // What a device asks of the photo of a message, which the hub never reads.
    let is_photo = ws_avif::is_photo(data);
    match READER.inspect(data, ImageType::Avif) {
        Ok(info) => assert!(is_photo && info.width.max(info.height) <= 2160 && info.frames == 1),
        // No input may reach a defect, and this decoder answers as asked.
        Err(why) => assert!(
            !matches!(why, Refusal::Defect(_) | Refusal::NotDecoded),
            "{why:?}"
        ),
    }
});
