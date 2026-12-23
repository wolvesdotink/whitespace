#![allow(missing_docs, reason = "test binary, not a public API")]

mod mp4;

use std::cell::Cell;
use std::ops::Range;

use mp4::{Node, clean, copied, edited, fixture, leaf, refresh, samples, unit, units, word, words};
use ws_video::{
    Limit, POST_MAX_DURATION_SECS, Refusal, VideoDesc, VideoInput, clean_copy, describe, inspect,
};

type Edit = fn(&mut Node);

const APART: Refusal = Refusal::Malformed("the durations disagree");

#[test]
fn a_copy_plays_what_its_source_plays() {
    for (name, tracks) in [
        ("good.mp4", 2),
        ("quicktime.mov", 2),
        ("with_udta.mp4", 2),
        ("rotated.mp4", 2),
        ("no_audio.mp4", 1),
        ("co64.mp4", 1),
    ] {
        let source = fixture(name);
        let (copy, desc) = copied(&source).unwrap_or_else(|e| panic!("{name}: {e}"));
        let expected = VideoDesc {
            // The copy has fewer bytes.
            average_bitrate_bps: copy.len() as u64 * 8,
            largest_sync_gap_bytes: desc.largest_sync_gap_bytes,
            non_allowlist_boxes: Vec::new(),
            ..describe(&source).unwrap()
        };
        assert_eq!(desc, expected, "{name}");
        let accepted = inspect(&copy, POST_MAX_DURATION_SECS);
        assert_eq!(accepted.as_ref(), Ok(&desc), "{name}");
        assert!(copied(&copy) == Ok((copy.clone(), desc)), "{name}: twice");
        // The reader of this test does not know co64.
        if name != "co64.mp4" {
            for trak in ["trak:0", "trak:1"].iter().take(tracks) {
                let mut source = samples(&source, trak);
                if *trak == "trak:0" {
                    // x264 writes its settings before the first slice.
                    let slice = units(&source[0])[1].to_vec();
                    source[0] = slice;
                } else {
                    // The encoder of ffmpeg writes its name before the sound.
                    source[0][2..17].fill(0);
                }
                assert!(samples(&copy, trak) == source, "{name}: {trak}");
            }
        }
        // A player that reads forward finds the boxes, then for each half
        // second the video and the sound.
        let mut file = Node::file(&copy);
        assert_eq!(file.kids[1].kind, *b"moov", "{name}");
        let mut chunks = |trak| file.at(trak).at("stco").data[8..].to_vec();
        if tracks == 2 {
            let (video, audio) = (chunks("trak:0"), chunks("trak:1"));
            let [v, a] = [video, audio].map(|c| [word(&c, 0), word(&c, 4)]);
            assert!(v[0] < a[0] && a[0] < v[1] && v[1] < a[1], "{name}");
        }
    }
}

/// Four bytes that stand for a place, a name or a device.
const MARK: [u8; 4] = *b"mark";

/// Puts the mark into every box and field that players pass over.
fn mark(file: &mut Node) {
    let word = u32::from_be_bytes(MARK);
    file.at("ftyp").data = [&MARK[..], &MARK, b"isom", &MARK].concat();
    #[rustfmt::skip]
    let fields = [
        ("mvhd", vec![4, 8, 20, 24, 28, 32, 60, 64, 72, 76, 80, 84, 88, 92, 96]),
        ("tkhd", vec![4, 8, 12, 16, 24, 28, 32, 36, 64, 68, 76, 80]),
        ("mdhd", vec![4, 8, 20]),
        ("hdlr", vec![4, 12, 16, 20, 24]),
        ("avc1", vec![0, 8, 12, 16, 20, 28, 32, 36, 42, 46, 50, 54, 58, 62, 66, 70, 74]),
        ("vmhd", vec![4, 8]),
        ("trak:1/tkhd", vec![4, 8, 12, 16, 24, 28, 32, 36, 64, 68, 76, 80]),
        ("trak:1/mdhd", vec![4, 8, 20]),
        ("trak:1/hdlr", vec![4, 12, 16, 20, 24]),
        ("trak:1/smhd", vec![4]),
        ("mp4a", vec![0, 10, 20]),
        ("esds", vec![22, 26]),
    ];
    for (path, places) in fields {
        for at in places {
            file.at(path).put(at, word);
        }
    }
    // The sound track in the form of QuickTime, with a box in it.
    let mp4a = file.at("mp4a");
    let esds = mp4a.kids.pop().unwrap();
    mp4a.kids.push(Node {
        kids: vec![leaf(b"frma", &MARK), esds],
        ..leaf(b"wave", &[])
    });
    // A track of timed metadata, whose samples lie behind the others.
    let mut places = file.at("trak:1").clone();
    places.at("hdlr").data[8..12].copy_from_slice(b"meta");
    file.at("moov").kids.push(places);
    file.at("mdat").data.extend(MARK);
    for path in [
        "",
        "moov",
        "trak",
        "edts",
        "mdia",
        "minf",
        "dinf",
        "stbl",
        "avc1",
        "trak:1",
        "trak:1/edts",
        "trak:1/mdia",
        "trak:1/minf",
        "trak:1/dinf",
        "trak:1/stbl",
        "mp4a",
        "wave",
    ] {
        for kind in [b"udta", b"meta", b"uuid", b"free"] {
            file.at(path).kids.push(leaf(kind, &MARK));
        }
    }
}

#[test]
fn nothing_the_parser_passes_over_reaches_the_copy() {
    let good = fixture("good.mp4");
    let copy = clean(&good, mark);
    assert!(!copy.windows(4).any(|bytes| bytes == MARK));
    assert!(copy == clean(&good, |_| ()));
}

/// Sets the edit list of a track: how long in 44,100ths of a second, and from
/// which of its own ticks.
fn trim(file: &mut Node, trak: &str, lasts: u32, start: u32) {
    file.at(&format!("{trak}/elst")).data = words(&[0, 1, lasts, start, 1 << 16]);
}

/// Shows each picture when it is decoded. A picture lasts 512 ticks of
/// 15,360, a frame of sound 1024 of 44,100.
fn without_b_frames(file: &mut Node) {
    file.at("stbl").remove(b"ctts");
}

/// What a trim leaves: the pictures, the start of the edit in them, the
/// frames of sound and the start of the edit in these.
type Left = (Range<usize>, u32, Range<usize>, u32);

#[rustfmt::skip]
const TRIMMED: &[(&str, Left, Edit)] = &[
    ("nothing", (0..30, 1024, 0..45, 1024), |_| ()),
    ("the end", (0..15, 0, 0..23, 1024), |f| { without_b_frames(f); trim(f, "trak", 22050, 0); trim(f, "trak:1", 22050, 1024); }),
    ("the start, in the middle of a picture", (10..30, 612, 19..45, 1029), |f| { without_b_frames(f); trim(f, "trak", 44100, 11 * 512 + 100); trim(f, "trak:1", 44100, 20 * 1024 + 5); }),
    ("the start, at a sync sample", (10..30, 0, 19..45, 1024), |f| { without_b_frames(f); trim(f, "trak", 44100, 10 * 512); trim(f, "trak:1", 44100, 20 * 1024); }),
    ("both", (10..20, 512, 9..30, 1024), |f| { without_b_frames(f); trim(f, "trak", 13230, 11 * 512); trim(f, "trak:1", 20000, 10 * 1024); }),
    // The third and the fourth picture shown before the end need the second
    // one, which is shown after it.
    ("the end, among B-frames", (0..4, 1024, 0..45, 1024), |f| trim(f, "trak", 2943, 1024)),
    ("the start, before the first picture", (0..30, 0, 0..45, 1024), |f| trim(f, "trak", 50000, 0)),
    ("pictures shown before they are decoded", (0..30, 512, 0..45, 1024), |f| { f.at("ctts").data = words(&[0, 2, 1, 0, 29, 512u32.wrapping_neg()]); trim(f, "trak", 44100, 0); }),
];

#[test]
fn what_an_edit_list_cuts_away_is_not_in_the_copy() {
    let mut good = clean(&fixture("good.mp4"), |_| ());
    // `stss` names the first sample alone: where a cut starts follows from
    // the slices.
    refresh(&mut good, &[11, 21]);
    let [pictures, sound] = ["trak", "trak:1"].map(|trak| samples(&good, trak));
    for (label, (video, video_start, audio, audio_start), edit) in TRIMMED {
        let (copy, desc) = copied(&edited(&good, edit)).unwrap_or_else(|e| panic!("{label}: {e}"));
        assert!(
            samples(&copy, "trak") == pictures[video.clone()],
            "{label}: video"
        );
        assert!(
            samples(&copy, "trak:1") == sound[audio.clone()],
            "{label}: audio"
        );
        assert_eq!(desc.duration_ticks, video.len() as u64 * 512, "{label}");
        // The copies whose edit starts a picture or more after their first one.
        let hides = ["the start, in the middle of a picture", "both"].contains(label);
        assert_eq!(desc.hidden_start, hides, "{label}");
        let mut file = Node::file(&copy);
        let starts = ["trak/elst", "trak:1/elst"].map(|path| word(&file.at(path).data, 12));
        assert_eq!(starts, [*video_start, *audio_start], "{label}");
        assert!(copied(&copy) == Ok((copy, desc)), "{label}: twice");
    }
}

/// Makes the file without sound last ten seconds, of which the edit leaves
/// out the first `start` ticks of 1536 a second.
fn ten_seconds(file: &mut Node, start: u32) {
    file.at("mdhd").put(12, 1536);
    trim(file, "trak", 441_000 - start * 44_100 / 1536, start);
}

#[rustfmt::skip]
#[test]
fn a_file_without_a_copy_is_refused_before_a_byte_is_written() {
    let (good, silent) = (fixture("good.mp4"), fixture("no_audio.mp4"));
    for (label, refusal, source) in [
        ("a second video track", Refusal::MultipleVideoTracks, edited(&good, |f| f.at("moov").repeat(b"trak"))),
        ("a second audio track", Refusal::MultipleAudioTracks, edited(&good, |f| { let audio = f.at("trak:1").clone(); f.at("moov").kids.push(audio); })),
        ("more than a second before the start", APART, edited(&silent, |f| ten_seconds(f, 1537))),
        ("an edit shorter than a tick", Refusal::Malformed("the edit shows no sample"), edited(&good, |f| trim(f, "trak", 1, 1024))),
        ("a time over 32 bits", Refusal::OverLimit(Limit::Duration), edited(&silent, |f| { f.at("mdhd").put(12, u32::MAX); f.at("stts").data = words(&[0, 1, 30, u32::MAX / 15]); f.at("trak").remove(b"edts"); })),
        ("over the limit of the caller", Refusal::OverLimit(Limit::Duration), edited(&silent, |f| { f.at("mdhd").put(12, 15); trim(f, "trak", 1024 * 44_100, 0); })),
        ("cut short", Refusal::Truncated, good[..good.len() - 1].to_vec()),
    ] {
        let mut out = Vec::new();
        assert_eq!(clean_copy(&source, POST_MAX_DURATION_SECS, &mut out), Err(refusal), "{label}");
        assert!(out.is_empty(), "{label}");
    }
    // A second is still a remainder.
    copied(&edited(&silent, |f| ten_seconds(f, 1536))).unwrap();
}

/// The matrix and the size of a track: quarter turns move the picture back to
/// the corner.
fn turn(file: &mut Node, turned: [u32; 4], moved: [u32; 2], size: [u32; 2]) {
    let ([a, b, c, d], [x, y]) = (turned, moved);
    let fields = words(&[a, b, 0, c, d, 0, x, y, 1 << 30, size[0], size[1]]);
    file.at("tkhd").data.splice(40.., fields).for_each(drop);
}

#[rustfmt::skip]
const KEPT: &[(&str, &str, Edit)] = &[
    ("a language", "mdhd", |f| f.at("mdhd").put(20, 0x10B5_0000)),
    ("colours with a range", "colr", |f| f.at("avc1").kids.push(leaf(b"colr", b"nclx\0\x01\0\x01\0\x01\x80"))),
    ("colours without a range", "colr", |f| f.at("avc1").kids.push(leaf(b"colr", b"nclc\0\x01\0\x01\0\x01"))),
    ("the shape of the pixels", "pasp", |f| f.at("pasp").data = words(&[4, 3])),
    ("the parameter sets", "avcC", |_| ()),
    ("a wait", "elst", |f| f.at("elst").data = words(&[0, 2, 441, u32::MAX, 1 << 16, 44100, 1024, 1 << 16])),
    ("pictures of several durations", "stts", |f| f.at("stts").data = words(&[0, 3, 10, 500, 19, 512, 1, 632])),
    ("the size, stretched by the pixels", "tkhd", |f| { f.at("pasp").data = words(&[3, 2]); f.at("tkhd").put(76, 480 << 16); }),
    ("a half turn", "tkhd", |f| turn(f, [u32::MAX << 16, 0, 0, u32::MAX << 16], [320 << 16, 240 << 16], [320 << 16, 240 << 16])),
    ("a quarter turn", "tkhd", |f| turn(f, [0, 1 << 16, u32::MAX << 16, 0], [240 << 16, 0], [320 << 16, 240 << 16])),
    ("three quarter turns", "tkhd", |f| turn(f, [0, u32::MAX << 16, 1 << 16, 0], [0, 320 << 16], [320 << 16, 240 << 16])),
];

#[test]
fn what_a_player_needs_is_in_the_copy_as_it_was() {
    let good = fixture("good.mp4");
    for (label, path, edit) in KEPT {
        let source = edited(&good, edit);
        let [old, new] = [source.clone(), clean(&source, |_| ())]
            .map(|file| Node::file(&file).at(path).data.clone());
        assert_eq!(old, new, "{label}");
    }
}

/// Players show such pixels as squares, so a copy says nothing of them.
#[test]
fn pixels_without_a_side_are_squares() {
    let copy = |shape: [u32; 2]| {
        clean(
            &edited(&fixture("good.mp4"), |f| f.at("pasp").data = words(&shape)),
            |_| (),
        )
    };
    assert!(copy([1, 1]).windows(4).any(|name| name == b"pasp"));
    for shape in [[0, 1], [1, 0]] {
        assert!(!copy(shape).windows(4).any(|name| name == b"pasp"));
    }
}

/// Adds to one field.
fn add(file: &mut Node, path: &str, at: usize, by: u32) {
    let old = word(&file.at(path).data, at);
    file.at(path).put(at, old.wrapping_add(by));
}

#[rustfmt::skip]
const NOT_COPIES: &[(&str, Edit)] = &[
    ("another brand", |f| f.at("ftyp").data[..4].copy_from_slice(b"qt  ")),
    ("a version of the brand", |f| f.at("ftyp").put(4, 0x200)),
    ("one more brand", |f| f.at("ftyp").data.extend(b"iso2")),
    ("moov after mdat", |f| f.kids.swap(1, 2)),
    ("the sound before the video", |f| f.at("moov").kids.swap(1, 2)),
    ("a creation time of the movie", |f| f.at("mvhd").put(4, 1)),
    ("a modification time of the movie", |f| f.at("mvhd").put(8, 1)),
    ("a rate of the movie", |f| f.at("mvhd").put(20, 0x2_0000)),
    ("a predefined field of the movie", |f| f.at("mvhd").put(72, 1)),
    ("a next track id", |f| f.at("mvhd").put(96, 9)),
    ("a creation time of a track", |f| f.at("tkhd").put(4, 1)),
    ("a modification time of a track", |f| f.at("trak:1/tkhd").put(8, 1)),
    ("a track that is not enabled", |f| f.at("tkhd").put(0, 2)),
    ("a track id", |f| f.at("tkhd").put(12, 7)),
    ("a layer", |f| f.at("tkhd").put(32, 1 << 16)),
    ("a moved picture", |f| f.at("tkhd").put(64, 1)),
    ("a stretched picture", |f| f.at("tkhd").put(76, 640 << 16)),
    ("a creation time of the media", |f| f.at("mdhd").put(4, 1)),
    ("a modification time of the media", |f| f.at("trak:1/mdhd").put(8, 1)),
    ("a language that is none", |f| f.at("mdhd").put(20, 0)),
    ("a predefined field of the media", |f| add(f, "mdhd", 20, 1)),
    ("a name of a handler", |f| f.at("hdlr").data.splice(24.., *b"Core Media Video\0").for_each(drop)),
    ("a reserved field of a handler", |f| f.at("trak:1/hdlr").put(12, 1)),
    ("a graphics mode", |f| f.at("vmhd").put(4, 1)),
    ("a balance", |f| f.at("trak:1/smhd").put(4, 1)),
    ("a reserved field of avc1", |f| f.at("avc1").put(8, 1)),
    ("a compressor name", |f| f.at("avc1").data[42..47].copy_from_slice(b"\x04Lavc")),
    ("a reserved bit of avcC", |f| f.at("avcC").data[4] &= 0x7F),
    ("a reserved field of mp4a", |f| f.at("mp4a").put(8, 1)),
    ("a stream id", |f| f.at("esds").data[7] = 1),
    ("a bitrate", |f| f.at("esds").put(20, 64_000)),
    ("no edit list", |f| f.at("trak").remove(b"edts")),
    ("a table with a row for nothing", |f| { add(f, "ctts", 4, 1); f.at("ctts").data.extend(words(&[0, 9])); }),
    ("the boxes of a table in another order", |f| f.at("stbl").kids.swap(0, 1)),
    ("bytes after the samples", |f| f.at("mdat").data.push(0)),
    ("bytes between the samples", |f| add(f, "stsz", 12, u32::MAX)),
    ("bytes before the samples", |f| { add(f, "stsz", 12, u32::MAX); add(f, "stco", 8, 1); }),
    ("two tracks on the same bytes", |f| add(f, "trak:1/stco", 8, u32::MAX)),
];

#[test]
fn inspect_accepts_only_what_the_copy_writes() {
    let copy = clean(&fixture("good.mp4"), |_| ());
    inspect(&copy, POST_MAX_DURATION_SECS).unwrap();
    for (label, edit) in NOT_COPIES {
        let changed = WithoutSamples(edited(&copy, edit));
        let refused = inspect(&changed, POST_MAX_DURATION_SECS);
        assert_eq!(refused, Err(Refusal::NotACleanCopy), "{label}");
    }
}

/// A file whose samples cannot be read.
struct WithoutSamples(Vec<u8>);

impl VideoInput for WithoutSamples {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), std::io::Error> {
        let start = Node::file(&self.0).mdat_start();
        let size = word(&self.0, start - 8) as usize;
        let from = offset as usize;
        if from < start - 8 + size && start < from + buf.len() {
            return Err(std::io::Error::other("a sample was read"));
        }
        self.0.read_at(offset, buf)
    }

    fn len(&self) -> u64 {
        self.0.len() as u64
    }
}

/// `head`, then `sample` and zeros in each 100,000 bytes up to `len`, of which
/// none can be read from `ends`.
struct Large {
    head: Vec<u8>,
    sample: Vec<u8>,
    len: u64,
    ends: u64,
    most: Cell<usize>,
}

impl VideoInput for Large {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), std::io::Error> {
        if offset + buf.len() as u64 > self.ends {
            return Err(std::io::Error::other("the disk is gone"));
        }
        self.most.set(self.most.get().max(buf.len()));
        for (at, byte) in (offset as usize..).zip(buf) {
            let after = at.checked_sub(self.head.len());
            let byte_there = match after {
                None => self.head.get(at),
                Some(after) => self.sample.get(after % 100_000),
            };
            *byte = byte_there.copied().unwrap_or(0);
        }
        Ok(())
    }

    fn len(&self) -> u64 {
        self.len
    }
}

#[test]
fn samples_pass_through_a_small_buffer() {
    let mut head = edited(&fixture("no_audio.mp4"), |f| {
        f.at("stsz").data = words(&[0, 100_000, 30]);
    });
    let start = Node::file(&head).mdat_start();
    head.truncate(start);
    head[start - 8..start - 4].copy_from_slice(&3_000_008u32.to_be_bytes());
    let len = start as u64 + 3_000_000;
    // Filler, which goes, before the slice.
    let slice = [&99_986u32.to_be_bytes()[..], &[0x65]].concat();
    let mut input = Large {
        head,
        sample: [unit(&[12; 6]), slice].concat(),
        len,
        ends: len,
        most: Cell::new(0),
    };
    let (copy, desc) = copied(&input).unwrap();
    assert_eq!(inspect(&copy, POST_MAX_DURATION_SECS), Ok(desc));
    let payload = copy.len() - Node::file(&copy).mdat_start();
    assert_eq!(payload, 30 * 99_990);
    assert!(input.most.get() <= 64 * 1024, "{} bytes", input.most.get());
    // The file ends before the length it states.
    input.ends = len - 1;
    assert_eq!(copied(&input), Err(Refusal::Io("the disk is gone".into())));
}
