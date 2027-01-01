//! Feeds arbitrary bytes to the check of what the AV1 encoder answered, for a
//! picture of 720 by 108 pixels.

#![no_main]

use std::sync::LazyLock;

use libfuzzer_sys::fuzz_target;
use ws_imaging::{MediaProcessor, Picture, RustProcessor};

static PICTURE: LazyLock<Picture> = LazyLock::new(|| {
    let mut photo = Vec::new();
    jpeg_encoder::Encoder::new(&mut photo, 50)
        .encode(&[90; 800 * 120 * 3], 800, 120, jpeg_encoder::ColorType::Rgb)
        .expect("a photo");
    let pictures = RustProcessor::default().renditions(&photo);
    pictures.expect("a photo the hub takes").remove(0)
});

fuzz_target!(|data: &[u8]| {
    if let Ok(version) = PICTURE.avif(data) {
        let stream = data.strip_prefix(&[0x12, 0]).unwrap_or(data);
        assert!(version.bytes.ends_with(stream));
    }
});
