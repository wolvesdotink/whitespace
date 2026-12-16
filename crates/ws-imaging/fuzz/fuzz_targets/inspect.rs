//! Feeds arbitrary bytes to inspect and derive. The first byte picks the
//! declared type, the rest is the image.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ws_imaging::{ImageType, Limits, MediaProcessor, Refusal, RustProcessor};

/// Smaller than the hub's defaults, so each input stays fast and the
/// fuzzer explores more of them.
const LIMITS: Limits = Limits {
    max_input_bytes: 1 << 20,
    max_width: 4096,
    max_height: 4096,
    max_pixels: 1 << 20,
    max_total_pixels: 8 << 20,
    max_decoded_bytes: 16 << 20,
    max_frames: 16,
    max_metadata_bytes: 64 << 10,
};

fuzz_target!(|data: &[u8]| {
    let Some((&selector, bytes)) = data.split_first() else {
        return;
    };
    let declared = ImageType::ALL[usize::from(selector) % ImageType::ALL.len()];
    let processor = RustProcessor::new(LIMITS);
    let inspected = processor.inspect(bytes, declared);
    let derived = processor.derive(bytes, declared);
    if let (Ok(info), Ok(derived)) = (&inspected, &derived) {
        assert_eq!(info, &derived.info);
        assert!(info.width <= LIMITS.max_width && info.height <= LIMITS.max_height);
        assert!(info.frames <= LIMITS.max_frames);
    }
    assert_eq!(inspected.is_ok(), derived.is_ok());
    // A defect of the crate, which no input may reach.
    if let Err(refusal) = &inspected {
        assert!(!matches!(refusal, Refusal::Defect(_)), "{refusal:?}");
    }
});
