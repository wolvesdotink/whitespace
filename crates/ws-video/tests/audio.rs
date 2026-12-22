#![allow(missing_docs, reason = "test binary, not a public API")]

mod mp4;

use mp4::{Node, edited, fixture, resampled, samples};
use ws_video::audio::{AudioDesc, clean_copy, describe, inspect};
use ws_video::{AudioInfo, Limit, Refusal};

fn copied(file: &[u8]) -> Result<(Vec<u8>, AudioDesc), Refusal> {
    let mut copy = Vec::new();
    clean_copy(file, &mut copy).map(|desc| (copy, desc))
}

/// The bits of `text`, which may hold spaces, then zeros up to a whole byte.
fn bits(text: &str) -> Vec<u8> {
    let bits: Vec<_> = text.bytes().filter(|byte| *byte != b' ').collect();
    let byte = |bits: &[u8]| (0..8).fold(0, |n, at| n << 1 | u8::from(bits.get(at) == Some(&b'1')));
    bits.chunks(8).map(byte).collect()
}

#[test]
fn the_copy_holds_the_sound_and_nothing_else() {
    let file = fixture("sound.m4a");
    let source = describe(&file).unwrap();
    let info = AudioInfo {
        sample_rate: 48_000,
        channels: 2,
    };
    assert_eq!((source.sound, source.timescale), (info, 48_000));
    assert!(source.non_allowlist_boxes.contains(b"udta"));
    // The sound of a video, whose pictures are a track of another kind.
    let video = describe(&fixture("good.mp4")).unwrap();
    assert_eq!(
        (video.disallowed_tracks, video.non_allowlist_boxes),
        (1, vec![*b"vide"])
    );

    for (name, trak) in [("sound.m4a", "trak"), ("good.mp4", "trak:1")] {
        let file = fixture(name);
        let (copy, desc) = copied(&file).unwrap();
        assert_eq!(Node::file(&copy).at("moov").kids.len(), 2, "{name}");
        for trace in ["mark", "Lav", "PNG", "earth", "Handler"] {
            let mut windows = copy.windows(trace.len());
            assert!(
                !windows.any(|bytes| bytes == trace.as_bytes()),
                "{name}: {trace}"
            );
        }
        let [old, new] = [samples(&file, trak), samples(&copy, "trak")];
        assert_eq!(old.len(), new.len(), "{name}");
        // The first frame starts with the name of the encoder.
        assert!(
            old[1..] == new[1..] && old[0][17..] == new[0][17..],
            "{name}"
        );
        assert_eq!(inspect(&copy).as_ref(), Ok(&desc), "{name}");
        assert!(copied(&copy) == Ok((copy, desc)), "{name}: twice");
    }
}

#[rustfmt::skip]
#[test]
fn what_stands_before_the_sound_of_a_frame_is_blank_in_the_copy() {
    let (copy, _) = copied(&fixture("sound.m4a")).unwrap();
    let ones = |n: usize| "1".repeat(n);
    let zeros = |n: usize| "0".repeat(n);
    // One channel, a pair, and a frame that ends at once.
    for sound in ["000 1011", "001 1011", "111"] {
        for (label, element, blank) in [
            ("a fill element", format!("110 0010 {}", ones(16)), format!("110 0010 {}", zeros(16))),
            ("a long one", format!("110 1111 00000010 {}", ones(128)), format!("110 1111 00000010 {}", zeros(128))),
            ("data", format!("100 0101 0 00000001 {}", ones(8)), format!("100 0101 0 00000001 {}", zeros(8))),
            ("much data", format!("100 0000 0 11111111 00000001 {}", ones(2048)), format!("100 0000 0 11111111 00000001 {}", zeros(2048))),
            ("data from a whole byte on", format!("110 0000 100 0000 1 00000001 {}", ones(9)), format!("110 0000 100 0000 1 00000001 {}", zeros(9))),
            ("nothing to blank", "110 0000".into(), "110 0000".into()),
        ] {
            let [old, new] = [element, blank].map(|front| bits(&format!("{front} {front} {sound}")));
            let file = resampled(&copy, |_, _| old.clone());
            let expected = resampled(&copy, |_, _| new.clone());
            assert!(copied(&file).unwrap().0 == expected, "{label}, {sound}");
            let judged = inspect(&file).map(drop);
            assert_eq!(judged, if old == new { Ok(()) } else { Err(Refusal::NotACleanCopy) }, "{label}, {sound}");
        }
    }
}

const FRAME: Refusal = Refusal::Malformed("the elements do not fit their frame");
const CHANNELS: Refusal = Refusal::UnsupportedAudio("a frame with an element of other channels");

#[rustfmt::skip]
#[test]
fn a_file_that_is_no_plain_sound_is_refused() {
    let (copy, _) = copied(&fixture("sound.m4a")).unwrap();
    let with = |frame: Vec<u8>| resampled(&copy, move |_, _| frame.clone());
    for (label, refusal, file) in [
        ("a coupling channel", CHANNELS, with(bits("010"))),
        ("a bass channel", CHANNELS, with(bits("011"))),
        ("a program config, which may hold a comment", CHANNELS, with(bits("101"))),
        ("a fill element past the frame", FRAME, with(bits("110 0010 00000000"))),
        ("data past the frame", FRAME, with(bits("100 0000 1 00000001"))),
        ("an empty frame", FRAME, with(Vec::new())),
        ("a frame with an ADTS header", FRAME, with(vec![0xFF, 0xF1, 0x50, 0x80, 0x01, 0x7F, 0xFC, 0x21])),
        ("a frame over the room of a decoder", Refusal::OverLimit(Limit::UnitSize), with(vec![0; 2 * 768 + 1])),
        ("no sound", Refusal::NoAudioTrack, fixture("no_audio.mp4")),
        ("two sounds", Refusal::MultipleAudioTracks, edited(&copy, |f| f.at("moov").repeat(b"trak"))),
        ("Apple Lossless", Refusal::UnsupportedAudio("not mp4a"), edited(&copy, |f| f.at("mp4a").kind = *b"alac")),
    ] {
        assert_eq!(copied(&file).map(drop), Err(refusal.clone()), "{label}");
        assert_eq!(inspect(&file).map(drop), Err(refusal), "{label}");
    }
    copied(&with(vec![0; 2 * 768])).unwrap();
    // Seventeen minutes: sound may last longer than a video.
    let long = edited(&copy, |f| {
        f.at("trak").remove(b"edts");
        f.at("mdhd").put(12, 48);
        f.at("mvhd").put(12, 1);
    });
    copied(&long).unwrap();
    // The hub takes no pictures as audio.
    let video = mp4::clean(&fixture("good.mp4"), |_| ());
    assert_eq!(inspect(&video), Err(Refusal::DisallowedTrack));
}
