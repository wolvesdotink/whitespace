//! The clean copy through the host, against the one `ws-video` writes.

#[cfg(target_arch = "wasm32")]
#[path = "../../../ws-video/tests/mp4/mod.rs"]
mod mp4;

use std::cell::{Cell, RefCell};

use ws_protocol::ContentId;
use ws_video::{POST_MAX_DURATION_SECS, audio};

use crate::clean::write;
use crate::{CleanFile, CleanVideo, CopyHost, CopyRefusal, clean_sound, clean_video};

const GOOD: &[u8] = include_bytes!("../../../ws-video/tests/fixtures/good.mp4");
const ROTATED: &[u8] = include_bytes!("../../../ws-video/tests/fixtures/rotated.mp4");
const SILENT: &[u8] = include_bytes!("../../../ws-video/tests/fixtures/no_audio.mp4");
const SOUND: &[u8] = include_bytes!("../../../ws-video/tests/fixtures/sound.m4a");
const HEVC: &[u8] = include_bytes!("../../../ws-video/tests/fixtures/hevc.mp4");
const HE_AAC: &[u8] = include_bytes!("../../../ws-video/tests/fixtures/he_aac.mp4");
const FRAGMENTED: &[u8] = include_bytes!("../../../ws-video/tests/fixtures/fragmented.mp4");
const LARGE: &[u8] = include_bytes!("../../../ws-video/tests/fixtures/over_dimension.mp4");

/// What a host does on its call `at`, counted from 0, and on every later one.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Fault {
    Fails,
    AnswersShort,
    /// It reads these bytes in place of the source from then on.
    Changes(&'static [u8]),
}

struct Host {
    source: &'static [u8],
    copy: RefCell<Vec<u8>>,
    fault: Option<(usize, Fault)>,
    calls: Cell<usize>,
}

impl Host {
    fn new(source: &'static [u8], fault: Option<(usize, Fault)>) -> Self {
        Self {
            source,
            copy: RefCell::default(),
            fault,
            calls: Cell::new(0),
        }
    }

    fn fault(&self) -> Option<Fault> {
        let call = self.calls.replace(self.calls.get() + 1);
        self.fault.filter(|(at, _)| call >= *at).map(|(_, f)| f)
    }
}

impl CopyHost for Host {
    fn source_len(&self) -> u64 {
        self.source.len() as u64
    }

    fn read_source(&self, offset: u64, length: u32) -> Option<Vec<u8>> {
        let (source, length) = match self.fault() {
            Some(Fault::Fails) => return None,
            Some(Fault::AnswersShort) => (self.source, length - 1),
            Some(Fault::Changes(source)) => (source, length),
            None => (self.source, length),
        };
        Some(source[offset as usize..][..length as usize].to_vec())
    }

    fn write_copy(&self, piece: &[u8]) -> bool {
        self.copy.borrow_mut().extend_from_slice(piece);
        !matches!(self.fault(), Some(Fault::Fails | Fault::AnswersShort))
    }
}

/// The copy of a video in blocks of this size.
fn video(host: &Host, block_bytes: usize) -> Result<(String, u64), CopyRefusal> {
    let made = write(host, block_bytes, |source, out| {
        ws_video::clean_copy(source, POST_MAX_DURATION_SECS, out)
    });
    made.map(|(_, id, size)| (id, size))
}

fn expected(source: &[u8]) -> Vec<u8> {
    let mut copy = Vec::new();
    ws_video::clean_copy(source, POST_MAX_DURATION_SECS, &mut copy).unwrap();
    copy
}

#[test]
fn a_copy_is_the_one_ws_video_writes_whatever_the_size_of_the_blocks() {
    for (name, source) in [("good", GOOD), ("rotated", ROTATED), ("silent", SILENT)] {
        let copy = expected(source);
        for block_bytes in [1, 7, 512, 4096, 1 << 20] {
            let host = Host::new(source, None);
            let stated = video(&host, block_bytes);
            let right = (ContentId::of(&copy).to_text(), copy.len() as u64);
            assert_eq!(stated, Ok(right), "{name} by {block_bytes}");
            assert!(*host.copy.borrow() == copy, "{name} by {block_bytes}");
        }
    }
}

#[test]
fn a_copy_says_what_it_plays() {
    let file = |copy: &[u8], duration_millis| CleanFile {
        content_id_text: ContentId::of(copy).to_text(),
        size: copy.len() as u64,
        duration_millis,
    };
    for (source, width, height, has_sound) in [
        (GOOD, 320, 240, true),
        (ROTATED, 320, 240, true),
        (SILENT, 320, 240, false),
    ] {
        let made = clean_video(&Host::new(source, None), 2);
        let file = file(&expected(source), 1000);
        let right = CleanVideo {
            file,
            width,
            height,
            has_sound,
            hidden_start: false,
        };
        assert_eq!(made, Ok(right));
    }
    let mut copy = Vec::new();
    let desc = audio::clean_copy(SOUND, &mut copy).unwrap();
    let millis = desc.duration_ticks * 1000 / u64::from(desc.timescale);
    let host = Host::new(SOUND, None);
    assert_eq!(clean_sound(&host), Ok(file(&copy, millis)));
    assert!(*host.copy.borrow() == copy);
}

#[test]
fn a_refused_file_names_its_fault_and_gets_no_copy() {
    use CopyRefusal as R;
    for (source, max_duration_secs, refusal) in [
        (&GOOD[..GOOD.len() - 1], 600, R::Truncated),
        (b"not a video at all", 600, R::Truncated),
        (GOOD, 0, R::OverDuration),
        (LARGE, 600, R::OverDimensions),
        (FRAGMENTED, 600, R::Fragmented),
        (HEVC, 600, R::UnsupportedCodec),
        (HE_AAC, 600, R::UnsupportedAudio),
        (SOUND, 600, R::NoVideoTrack),
    ] {
        let host = Host::new(source, None);
        assert_eq!(clean_video(&host, max_duration_secs), Err(refusal));
        assert!(host.copy.borrow().is_empty(), "{refusal:?}");
    }
    let refused = clean_sound(&Host::new(SILENT, None));
    assert_eq!(refused, Err(CopyRefusal::NoAudioTrack));
}

/// Whatever goes wrong at whichever call, there is no copy but the right one.
#[test]
fn a_file_that_fails_or_changes_on_the_way_gives_no_copy() {
    use CopyRefusal as R;
    const BLOCK: usize = 4096;
    let mut other = GOOD.to_vec();
    let payload = other.len() / 2;
    other[payload..].fill(0);
    let other: &'static [u8] = other.leak();

    let whole = Host::new(GOOD, None);
    let right = video(&whole, BLOCK).unwrap();
    let copy = expected(GOOD);
    let mut seen = Vec::new();
    for at in 0..whole.calls.get() {
        for fault in [Fault::Fails, Fault::AnswersShort] {
            let refusal = video(&Host::new(GOOD, Some((at, fault))), BLOCK).unwrap_err();
            assert!(
                matches!(refusal, R::Unreadable | R::NotWritten),
                "{at} {fault:?}: {refusal:?}"
            );
            seen.push(refusal);
        }
        let host = Host::new(GOOD, Some((at, Fault::Changes(other))));
        match video(&host, BLOCK) {
            // The change came after the last read of the source.
            Ok(made) => assert!(made == right && *host.copy.borrow() == copy, "{at}"),
            Err(refusal) => seen.push(refusal),
        }
    }
    for refusal in [R::Unreadable, R::NotWritten, R::Changed] {
        assert!(seen.contains(&refusal), "{refusal:?}");
    }
}

/// Only WebAssembly says how much memory it took, and it never gives any back.
#[cfg(target_arch = "wasm32")]
mod memory {
    use super::SILENT;
    use super::mp4::{Node, edited, word, words};
    use crate::{CopyHost, clean_video};

    const SAMPLES: u32 = 30;
    const SAMPLE_BYTES: u32 = 2 << 20;

    /// A video of 30 pictures of 2 MiB, of which only the start is held: each
    /// picture is one unit of zeros after its header.
    struct Long(Vec<u8>);

    const PAYLOAD: usize = (SAMPLES * SAMPLE_BYTES) as usize;

    impl CopyHost for Long {
        fn source_len(&self) -> u64 {
            (self.0.len() + PAYLOAD) as u64
        }

        fn read_source(&self, offset: u64, length: u32) -> Option<Vec<u8>> {
            let mut unit = (SAMPLE_BYTES - 4).to_be_bytes().to_vec();
            unit.push(0x65);
            let mut part = vec![0; length as usize];
            for (at, byte) in (offset as usize..).zip(&mut part) {
                *byte = match at.checked_sub(self.0.len()) {
                    None => self.0[at],
                    Some(at) => *unit.get(at % SAMPLE_BYTES as usize).unwrap_or(&0),
                };
            }
            Some(part)
        }

        fn write_copy(&self, _: &[u8]) -> bool {
            true
        }
    }

    #[test]
    fn a_copy_of_60_mib_takes_a_tenth_of_that_in_memory() {
        let mut head = edited(SILENT, |file| {
            file.at("stsz").data = words(&[0, SAMPLE_BYTES, SAMPLES]);
            // One second for each picture.
            let ticks = word(&file.at("mdhd").data, 12);
            file.at("stts").data = words(&[0, 1, SAMPLES, ticks]);
            file.at("mdhd").put(16, SAMPLES * ticks);
            let ticks = word(&file.at("mvhd").data, 12);
            for (path, at) in [("mvhd", 16), ("tkhd", 20), ("elst", 8)] {
                file.at(path).put(at, SAMPLES * ticks);
            }
        });
        let start = Node::file(&head).mdat_start();
        head.truncate(start);
        head[start - 8..start - 4].copy_from_slice(&(PAYLOAD as u32 + 8).to_be_bytes());
        let host = Long(head);

        let before = core::arch::wasm32::memory_size::<0>();
        let made = clean_video(&host, 600).unwrap();
        let pages = core::arch::wasm32::memory_size::<0>() - before;
        assert!(made.file.size > PAYLOAD as u64);
        assert!(pages * 65_536 <= PAYLOAD / 10, "{pages} pages");
    }
}
