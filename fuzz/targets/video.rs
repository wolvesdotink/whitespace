//! The reader of MP4 and QuickTime files, for videos and for sound.

#![no_main]

use libfuzzer_sys::fuzz_target;
use ws_video::{POST_MAX_DURATION_SECS as SECS, audio, clean_copy, convert, inspect, repackage};

fuzz_target!(|data: &[u8]| {
    let _ = inspect(data, SECS);
    let _ = audio::inspect(data);
    // The hub accepts what the client writes, and can stream it.
    let mut copy = Vec::new();
    if let Ok(video) = clean_copy(data, SECS, &mut copy) {
        assert_eq!(inspect(&copy, SECS).as_ref(), Ok(&video));
        let streamed = repackage(&copy, &[0; 33], SECS, |_| Ok([0; 33]));
        assert_eq!(streamed, Ok(video));
    }
    // A device gives these places to its own decoder.
    if let Ok(source) = convert::source(data, SECS) {
        let len = data.len() as u64;
        assert!(source.pictures.iter().all(|p| p.at + u64::from(p.size) <= len));
    }
    copy.clear();
    if let Ok(sound) = audio::clean_copy(data, &mut copy) {
        assert_eq!(audio::inspect(&copy).as_ref(), Ok(&sound));
        assert!(audio::frames(&copy).is_ok());
        let streamed = audio::repackage(&copy, &[0; 33], |_| Ok([0; 33]));
        assert_eq!(streamed, Ok(sound));
    }
});
