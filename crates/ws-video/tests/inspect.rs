#![allow(missing_docs, reason = "test binary, not a public API")]

mod mp4;

use std::{cell::Cell, sync::LazyLock};

use mp4::{
    Node, avcc, clean, copied, edited, fixture, leaf, resampled, sei, sps, unit, word, words,
};
use proptest::prelude::*;
use ws_video::{
    ColourDesc, H264Profile, Limit, MAX_FILE_BYTES, MAX_MOOV_BYTES, POST_MAX_DURATION_SECS,
    Refusal, Rotation, STORY_MAX_DURATION_SECS, VideoDesc, VideoInput, audio, describe, inspect,
    repackage,
};

type Edit = fn(&mut Node);
type Says = fn(&VideoDesc) -> bool;
type Kinds = &'static [&'static [u8; 4]];

const HIGH: [u8; 3] = [100, 0, 31];

#[rustfmt::skip]
#[test]
fn a_clean_file_is_accepted_and_described() {
    let good = ((320, 240), (320, 240), Rotation::None, H264Profile::High);
    let turned = ((240, 320), (320, 240), Rotation::Cw90, H264Profile::High);
    // The last number is the sync gap: with one sync sample, the video track.
    for (name, picture, level, audio, gap) in [
        ("good.mp4", good, 31, Some((44100, 1)), 6523),
        ("quicktime.mov", good, 13, Some((44100, 1)), 6523),
        ("rotated.mp4", turned, 13, Some((44100, 1)), 5652),
        ("no_audio.mp4", good, 13, None, 6523),
        ("co64.mp4", good, 13, None, 6523),
    ] {
        let file = clean(&fixture(name), |_| ());
        let d = inspect(&file, POST_MAX_DURATION_SECS).unwrap_or_else(|e| panic!("{name}: {e}"));
        let coded = (d.coded_width, d.coded_height);
        let displayed = (d.display_width, d.display_height);
        assert_eq!((coded, displayed, d.rotation, d.profile), picture, "{name}");
        assert_eq!((d.level, d.audio.map(|a| (a.sample_rate, a.channels))), (level, audio), "{name}");
        assert_eq!((d.duration_ticks, d.timescale, d.sample_count), (15360, 15360, 30), "{name}");
        assert_eq!((d.sync_sample_count, d.largest_sync_gap_bytes), (1, gap), "{name}");
        assert_eq!(d.average_bitrate_bps, file.len() as u64 * 8, "{name}");
        assert_eq!(describe(&file), Ok(d), "{name}");
    }
}

fn set(file: &mut Node, path: &str, values: &[u32]) {
    file.at(path).data = words(values);
}

/// Replaces the parameter set by one that differs in some fields.
fn picture(file: &mut Node, from: &str, to: &str) {
    file.at("avcC").data = avcc(HIGH, &[sps(HIGH, from, to)]);
}

/// Replaces `esds`; `middle` follows the audio config inside its parent.
fn esds(file: &mut Node, flags: u8, object: u8, config: &[u8], middle: &[u8], end: &[u8]) {
    let descriptor = |tag: u8, body: &[u8]| [&[tag, body.len() as u8], body].concat();
    let fixed = [&[object, 0x15], &[0; 11][..]].concat();
    let config = [&fixed, &descriptor(5, config)[..], middle].concat();
    let stream = [&[0, 2, flags], &descriptor(4, &config)[..], end].concat();
    file.at("esds").data = [&[0; 4], &descriptor(3, &stream)[..]].concat();
}

fn config(file: &mut Node, config: &[u8]) {
    esds(file, 0, 0x40, config, &[], &[6, 1, 2]);
}

#[rustfmt::skip]
const ACCEPTED: &[(&str, Edit, Says)] = &[
    ("a cropped picture", |f| { picture(f, "u19 u14 1 1 0", "u119 u67 1 1 1 u0 u0 u0 u4"); f.at("avc1").put(24, 1920 << 16 | 1080); }, |d| (d.coded_width, d.coded_height) == (1920, 1080)),
    ("cropping on every side", |f| { picture(f, "1 1 0", "1 1 1 u1 u2 u3 u4"); f.at("avc1").put(24, 314 << 16 | 226); }, |d| (d.coded_width, d.coded_height) == (314, 226)),
    ("a scaling list before the size", |f| picture(f, "0 0 u0", "0 1 1 1111111111111111 0000000 u0"), |d| d.coded_width == 320),
    ("escaped bytes before the size", |f| picture(f, "u4", "u16777216"), |d| d.coded_width == 320),
    ("Baseline", |f| { let base = [66, 0xC0, 30]; f.at("avcC").data = avcc(base, &[sps(base, "u0 u1 u0 u0 0 0", "u0")]); }, |d| (d.profile, d.level) == (H264Profile::Baseline, 30)),
    ("an escape byte right after the level", |f| { let base = [66, 0, 0]; let mut set = sps(base, "u0 u1 u0 u0 0 0", "u0"); set.insert(4, 3); f.at("avcC").data = avcc(base, &[set]); }, |d| (d.coded_width, d.level) == (320, 0)),
    ("96 kHz, which mp4a cannot state", |f| { config(f, &[0x10, 0x08]); f.at("mp4a").put(24, 48000 << 16); }, |d| d.audio.is_some_and(|a| a.sample_rate == 96000)),
    ("stereo without an extension", |f| { config(f, &[0x11, 0x90]); f.at("mp4a").put(16, 2 << 16 | 16); f.at("mp4a").put(24, 48000 << 16); }, |d| d.audio.is_some_and(|a| (a.sample_rate, a.channels) == (48000, 2))),
    ("colour codes", |f| f.at("avc1").kids.push(leaf(b"colr", b"nclx\0\x01\0\x0D\0\x06\x80")), |d| d.colour == Some(ColourDesc { primaries: 1, transfer: 13, matrix: 6, full_range: Some(true) })),
    ("64-bit times", |f| { set(f, "mdhd", &[1 << 24, 0, 0, 0, 0, 15360, 0, 15360, 0]); set(f, "elst", &[1 << 24, 1, 0, 44100, 0, 1024, 1 << 16]); }, |d| d.duration_ticks == 15360),
    ("an empty edit first", |f| set(f, "elst", &[0, 2, 441, u32::MAX, 1 << 16, 44100, 1024, 1 << 16]), |_| true),
    ("an edit list without edits", |f| set(f, "elst", &[0, 0]), |_| true),
    ("no edit list", |f| f.at("trak").remove(b"edts"), |_| true),
    ("exactly 60 seconds in each place", |f| stretch(f, 60), |d| d.duration_ticks == 60 * 15360),
];

#[test]
fn what_a_player_decodes_is_what_the_description_says() {
    let good = fixture("good.mp4");
    for (label, edit, says) in ACCEPTED {
        let copy = clean(&good, edit);
        let desc = inspect(&copy, STORY_MAX_DURATION_SECS);
        assert!(desc.as_ref().is_ok_and(says), "{label}: {desc:?}");
    }
    // The last box may end with the file, or state its size in 64 bits. The
    // 8 bytes that takes come out of the brands, so no chunk moves.
    let (boxes, samples) = good.split_at(Node::file(&good).mdat_start());
    let (boxes, size) = (&boxes[..boxes.len() - 8], samples.len() as u64 + 16);
    let to_the_end = [boxes, b"\0\0\0\0mdat", samples].concat();
    let long = [b"\0\0\0\x01mdat", &size.to_be_bytes()[..], samples].concat();
    let long = [b"\0\0\0\x18", &boxes[4..24], &boxes[32..], &long].concat();
    for file in [to_the_end, long] {
        describe(&file).unwrap();
    }
}

#[test]
fn describe_reads_a_recording_that_inspect_refuses() {
    let recording = edited(&fixture("good.mp4"), |f| {
        f.at("trak:1/hdlr").data[8..12].copy_from_slice(b"meta");
        f.at("moov").kids.push(leaf(b"udta", b"place"));
        f.kids.insert(1, leaf(b"free", b""));
    });
    let desc = describe(&recording).unwrap();
    assert_eq!(desc.non_allowlist_boxes, [*b"free", *b"udta", *b"meta"]);
    assert_eq!((desc.disallowed_tracks, desc.audio), (1, None));
}

const MISSING: Refusal = Refusal::Malformed("missing required box");
const LEFT_OVER: Refusal = Refusal::Malformed("bytes left over in a box");
const TOO_MANY: Refusal = Refusal::Malformed("a table names more samples than stsz");
const DISAGREE: Refusal = Refusal::Malformed("stts or ctts disagrees with stsz");
const RUNS: Refusal = Refusal::Malformed("stsc runs out of order or past the chunks");
const NO_RUN: Refusal = Refusal::Malformed("stsc does not start at chunk 1");
const OUTSIDE: Refusal = Refusal::Malformed("a chunk lies outside mdat");
const SYNC: Refusal = Refusal::Malformed("stss does not list samples in order from 1");
const SMALL: Refusal = Refusal::Malformed("box size smaller than its header");
const OTHER_SIZE: Refusal = Refusal::Malformed("the parameter set and avc1 state another size");
const DEPTH: Refusal = Refusal::UnsupportedProfile("not 8-bit 4:2:0");
const HDR: Refusal = Refusal::UnsupportedProfile("high dynamic range");
const EXTENSION: Refusal = Refusal::UnsupportedAudio("AudioSpecificConfig extension");
const GA_BITS: Refusal = Refusal::UnsupportedAudio("GASpecificConfig bits");
const EDITS: Refusal = Refusal::UnsupportedEditList;
const ZERO: Refusal = Refusal::Malformed("a duration or a timescale is zero");
const APART: Refusal = Refusal::Malformed("the durations disagree");
const OVER: Refusal = Refusal::OverLimit(Limit::Duration);
const NOTED: Refusal = Refusal::NonAllowlistBoxes;

#[rustfmt::skip]
const REFUSED: &[(&str, Refusal, Edit)] = &[
    ("pixels too narrow to show", Refusal::Malformed("pixels of an impossible shape"), |f| set(f, "pasp", &[1, 0xFFFF])),
    ("pixels too wide to show", Refusal::Malformed("pixels of an impossible shape"), |f| set(f, "pasp", &[0xFFFF, 1])),
    // The sample tables.
    ("empty stsc", NO_RUN, |f| set(f, "stsc", &[0, 0])),
    ("stsc from chunk 2", NO_RUN, |f| set(f, "stsc", &[0, 1, 2, 1, 1])),
    ("stsc from chunk 0", NO_RUN, |f| set(f, "stsc", &[0, 2, 0, 2, 1, 1, 1, 1])),
    ("stsc out of order", RUNS, |f| set(f, "stsc", &[0, 4, 1, 2, 1, 2, 1, 1, 29, 1, 1, 28, 1, 1])),
    ("stsc past the chunks", RUNS, |f| set(f, "stsc", &[0, 3, 1, 2, 1, 2, 1, 1, 30, 1, 1])),
    ("stsc run of 0 samples", Refusal::Malformed("a stsc run without samples or entry"), |f| set(f, "stsc", &[0, 1, 1, 0, 1])),
    ("stsc with a second entry", Refusal::Malformed("a stsc run without samples or entry"), |f| set(f, "stsc", &[0, 1, 1, 2, 2])),
    ("stsc with too many samples", TOO_MANY, |f| set(f, "stsc", &[0, 3, 1, 2, 1, 2, 1, 1, 29, 2, 1])),
    ("stsc with too few samples", Refusal::Malformed("samples outside every chunk"), |f| { f.at("stco").put(4, 28); f.at("stco").data.truncate(120); }),
    ("no chunks", RUNS, |f| set(f, "stco", &[0, 0])),
    ("a chunk before mdat", OUTSIDE, |f| f.at("stco").put(8, 40)),
    ("a chunk past mdat", OUTSIDE, |f| f.at("trak:1/stco").put(8 + 28 * 4, 17_600)),
    ("a co64 chunk past every file", OUTSIDE, |f| { to_co64(f); f.at("co64").put(8, u32::MAX); }),
    ("overlapping chunks in a track", Refusal::Malformed("chunks out of order or overlapping"), |f| f.at("stco").put(12, 2312)),
    ("stts for fewer samples", DISAGREE, |f| set(f, "stts", &[0, 1, 29, 530])),
    ("stts counts that wrap", DISAGREE, |f| set(f, "stts", &[0, 2, u32::MAX, 0, 31, 512])),
    ("ctts for more samples", DISAGREE, |f| set(f, "ctts", &[0, 1, 31, 0])),
    ("audio stts for fewer samples", DISAGREE, |f| set(f, "trak:1/stts", &[0, 1, 44, 1024])),
    ("empty stss", SYNC, |f| set(f, "stss", &[0, 0])),
    ("stss from sample 2", SYNC, |f| set(f, "stss", &[0, 1, 2])),
    ("stss with sample 0", SYNC, |f| set(f, "stss", &[0, 2, 0, 1])),
    ("stss with a repeat", SYNC, |f| set(f, "stss", &[0, 3, 1, 5, 5])),
    ("stss one past the samples", SYNC, |f| set(f, "stss", &[0, 2, 1, 31])),
    ("stss far past the samples", SYNC, |f| set(f, "stss", &[0, 2, 1, 32])),
    // What is not a duration by itself but moves one.
    ("an edit that starts late", APART, |f| { stretch(f, 5); f.at("elst").put(12, 15361); }),
    ("an edit that starts after the end", ZERO, |f| f.at("elst").put(12, 15360)),
    ("an empty edit of 3 seconds", APART, |f| set(f, "elst", &[0, 2, 132_300, u32::MAX, 1 << 16, 44100, 0, 1 << 16])),
    ("an empty edit over a second", APART, |f| { stretch(f, 10); set(f, "elst", &[0, 2, 44101, u32::MAX, 1 << 16, 9 * 44100, 0, 1 << 16]); }),
    ("an empty edit of 0 ticks", ZERO, |f| set(f, "elst", &[0, 2, 0, u32::MAX, 1 << 16, 44100, 0, 1 << 16])),
    ("movie timescale 0", ZERO, |f| f.at("mvhd").put(12, 0)),
    ("media timescale 0", ZERO, |f| f.at("mdhd").put(12, 0)),
    ("an edit at half speed", EDITS, |f| f.at("elst").put(16, 0x8000)),
    ("an edit from a negative time", EDITS, |f| f.at("elst").put(12, u32::MAX - 1)),
    ("only an empty edit", EDITS, |f| f.at("elst").put(12, u32::MAX)),
    ("two media edits", EDITS, |f| set(f, "elst", &[0, 2, 1, 0, 1 << 16, 44100, 0, 1 << 16])),
    ("three edits", EDITS, |f| set(f, "elst", &[0, 3, 1, u32::MAX, 1 << 16, 1, u32::MAX, 1 << 16, 44100, 0, 1 << 16])),
    // Boxes and bytes outside the list. The loops of the test
    // `every_box_is_there_once_and_holds_its_fields` cover the rest.
    ("stco and co64", Refusal::Malformed("not exactly one of stco and co64"), |f| { let old = f.at("stco").clone(); to_co64(f); f.at("stbl").kids.push(old); }),
    ("neither stco nor co64", Refusal::Malformed("not exactly one of stco and co64"), |f| f.at("stbl").remove(b"stco")),
    ("esds and wave", Refusal::Malformed("not exactly one of esds and wave"), |f| { let esds = f.at("esds").clone(); f.at("mp4a").kids.push(Node { kids: vec![esds], ..leaf(b"wave", &[]) }); }),
    ("stss in the audio track", NOTED, |f| f.at("trak:1/stbl").kids.push(leaf(b"stss", b"hidden"))),
    ("smhd in the video track", NOTED, |f| f.at("minf").kids.push(leaf(b"smhd", &[0; 8]))),
    ("smhd for vmhd", MISSING, |f| f.at("vmhd").kind = *b"smhd"),
    ("samples in another file", Refusal::Malformed("dref does not point at this file"), |f| f.at("dref").kids = vec![leaf(b"url ", b"\0\0\0\0http://a\0")]),
    ("a dref entry of another type", Refusal::Malformed("dref does not point at this file"), |f| f.at("url ").kind = *b"alis"),
    ("no dref entry", Refusal::Malformed("not exactly one entry"), |f| { f.at("dref").put(4, 0); f.at("dref").kids.clear(); }),
    ("two sample entries", Refusal::Malformed("not exactly one entry"), |f| { f.at("stsd").put(4, 2); f.at("stsd").repeat(b"avc1"); }),
    ("an uncounted sample entry", LEFT_OVER, |f| f.at("stsd").kids.push(leaf(b"encv", &[]))),
    ("a version 1 stsd", Refusal::Malformed("unknown box version"), |f| f.at("trak:1/stsd").put(0, 1 << 24)),
    ("a version 2 mvhd", Refusal::Malformed("unknown box version"), |f| f.at("mvhd").put(0, 2 << 24)),
    ("an ICC profile", Refusal::Malformed("colr holds no colour codes"), |f| f.at("avc1").kids.push(leaf(b"colr", b"prof..."))),
    ("a colr with more", LEFT_OVER, |f| f.at("avc1").kids.push(leaf(b"colr", b"nclc1122334"))),
    ("ftyp of any length", Refusal::Malformed("ftyp is not a list of brands"), |f| f.at("ftyp").data.extend([0; 200])),
    ("256 more boxes", Refusal::Malformed("too many boxes"), |f| f.kids.extend(vec![leaf(b"free", &[]); 256])),
    ("a nested box to the end", SMALL, |f| f.at("moov").data = words(&[0, u32::from_be_bytes(*b"free")])),
    ("a nested box of 64 bits", SMALL, |f| f.at("moov").data = words(&[1, u32::from_be_bytes(*b"free"), 0, 16])),
    ("a nested box past its parent", Refusal::Malformed("box larger than its parent"), |f| f.at("stbl").data = words(&[90_000, 0])),
    ("a nested header cut short", Refusal::Truncated, |f| *f.at("dinf") = leaf(b"dinf", &[0; 4])),
    ("hdlr and a byte", Refusal::Malformed("hdlr holds more than one name"), |f| f.at("hdlr").data.push(b'x')),
    ("a uniform stsz and a byte", LEFT_OVER, |f| f.at("stsz").data = [words(&[0, 9, 30]), vec![0]].concat()),
    ("mvex", Refusal::Fragmented, |f| f.at("moov").kids.push(leaf(b"mvex", &[]))),
    ("moof", Refusal::Fragmented, |f| f.kids.push(leaf(b"moof", &[]))),
    // Tracks.
    ("two video tracks", Refusal::MultipleVideoTracks, |f| f.at("moov").repeat(b"trak")),
    // The tables of one more track are not read, so these are no fault.
    ("two audio tracks", Refusal::MultipleAudioTracks, |f| { let mut audio = f.at("trak:1").clone(); audio.at("stbl").kids.clear(); f.at("moov").kids.push(audio); }),
    ("a text track", Refusal::DisallowedTrack, |f| f.at("trak:1/hdlr").data[8..12].copy_from_slice(b"text")),
    ("no video track", Refusal::NoVideoTrack, |f| f.at("hdlr").data[8..12].copy_from_slice(b"text")),
    ("a scaled picture", Refusal::UnsupportedRotation, |f| f.at("tkhd").put(40, 0x2_0000)),
    ("a projected picture", Refusal::UnsupportedRotation, |f| f.at("tkhd").put(48, 1)),
    ("a movie that turns its tracks", Refusal::UnsupportedRotation, |f| { f.at("mvhd").put(36, 0xFFFF_0000); f.at("mvhd").put(52, 0xFFFF_0000); }),
    // The parameter sets against the sample entry.
    ("another size", OTHER_SIZE, |f| picture(f, "u19 u14", "u159 u89")),
    ("another cropping", OTHER_SIZE, |f| picture(f, "1 1 0 01", "1 1 1 u0 u0 u0 u4 01")),
    ("cropping of everything", Refusal::Malformed("the parameter set has no picture"), |f| picture(f, "1 1 0 01", "1 1 1 u80 u80 u0 u0 01")),
    ("another size in a second set", OTHER_SIZE, |f| f.at("avcC").data = avcc(HIGH, &[sps(HIGH, "", ""), sps(HIGH, "u19 u14", "u159 u89")])),
    ("another level", Refusal::UnsupportedProfile("the parameter set and avcC state another profile or level"), |f| f.at("avcC").data = avcc(HIGH, &[sps([100, 0, 51], "", "")])),
    ("another profile", Refusal::UnsupportedProfile("the parameter set and avcC state another profile or level"), |f| f.at("avcC").data = avcc(HIGH, &[sps([77, 0, 31], "", "")])),
    ("High 10", Refusal::UnsupportedProfile("not Baseline, Main or High"), |f| f.at("avcC").data[1] = 110),
    ("interlaced", Refusal::UnsupportedProfile("interlaced"), |f| picture(f, "u14 1 1", "u7 0 0 1")),
    ("4:2:2", DEPTH, |f| picture(f, "u1 u0 u0", "u2 u0 u0")),
    ("10-bit luma", DEPTH, |f| picture(f, "u1 u0 u0", "u1 u2 u0")),
    ("10-bit chroma", DEPTH, |f| picture(f, "u1 u0 u0", "u1 u0 u2")),
    ("10-bit in avcC", Refusal::UnsupportedProfile("avcC is not 8-bit 4:2:0"), |f| { let data = &mut f.at("avcC").data; let at = data.len() - 3; data[at] |= 2; }),
    ("avcC of version 2", Refusal::Malformed("unknown avcC version"), |f| f.at("avcC").data[0] = 2),
    ("no parameter set", Refusal::Malformed("avcC without parameter sets"), |f| f.at("avcC").data = avcc(HIGH, &[])),
    ("a slice as a parameter set", Refusal::Malformed("not a sequence parameter set"), |f| f.at("avcC").data[8] = 0x65),
    ("a parameter set with the forbidden bit", Refusal::Malformed("not a sequence parameter set"), |f| f.at("avcC").data[8] = 0xE7),
    ("a picture order count type of 3", Refusal::Malformed("unknown picture order count type"), |f| picture(f, "u0 u0 u2 u4", "u0 u3 u4")),
    ("PQ colours", HDR, |f| f.at("avc1").kids.push(leaf(b"colr", b"nclx\0\x09\0\x10\0\x09\0"))),
    ("HLG colours", HDR, |f| f.at("avc1").kids.push(leaf(b"colr", b"nclc\0\x09\0\x12\0\x09"))),
    ("a parameter set past avcC", Refusal::Truncated, |f| f.at("avcC").data[6] = 0xFF),
    ("a parameter set that ends early", Refusal::Malformed("a unit ends early"), |f| f.at("avcC").data = avcc(HIGH, &[vec![0x67, 100, 0, 31, 0, 0, 1, 0x80]])),
    ("a parameter set number of 33 bits", Refusal::Malformed("a parameter set number over 32 bits"), |f| f.at("avcC").data = avcc(HIGH, &[vec![0x67, 100, 0, 31, 0, 0, 3, 0, 0, 3, 0, 0x80]])),
    ("a slice as a picture parameter set", Refusal::Malformed("not a picture parameter set"), |f| f.at("avcC").data[36] = 0x65),
    // The audio configuration. 0x1208 is AAC-LC, 44,100 Hz, mono.
    ("HE-AAC with an explicit rate", EXTENSION, |f| config(f, &[0x17, 0x80, 0x2E, 0xE0, 0x08, 0x56, 0xE5, 0x98])),
    ("HE-AAC behind a core coder", EXTENSION, |f| config(f, &[0x13, 0x0A, 0, 0, 0x56, 0xE5, 0x98])),
    ("HE-AAC", EXTENSION, |f| config(f, &[0x12, 0x08, 0x56, 0xE5, 0x80])),
    ("parametric stereo as type 29", EXTENSION, |f| config(f, &[0x12, 0x10, 0x56, 0xFD, 0])),
    ("parametric stereo after SBR", EXTENSION, |f| config(f, &[0x12, 0x08, 0x56, 0xE5, 0xA5, 0x48, 0x80])),
    ("a config of 1 byte", EXTENSION, |f| config(f, &[0x10])),
    ("a config with zeros after it", EXTENSION, |f| config(f, &[0x12, 0x08, 0])),
    ("SBR as the object type", Refusal::UnsupportedAudio("not AAC-LC"), |f| config(f, &[0x2A, 0x08])),
    ("an explicit rate", Refusal::UnsupportedAudio("sample rate not in the table"), |f| config(f, &[0x17, 0x88])),
    ("a reserved rate", Refusal::UnsupportedAudio("sample rate not in the table"), |f| config(f, &[0x16, 0x88])),
    ("channels in an element", Refusal::UnsupportedAudio("not mono or stereo"), |f| config(f, &[0x12, 0x00])),
    ("six channels", Refusal::UnsupportedAudio("not mono or stereo"), |f| config(f, &[0x12, 0x30])),
    ("frames of 960 samples", GA_BITS, |f| config(f, &[0x12, 0x0C])),
    ("a core coder", GA_BITS, |f| config(f, &[0x12, 0x0A])),
    ("extension flag", GA_BITS, |f| config(f, &[0x12, 0x09])),
    ("another rate than mp4a", Refusal::Malformed("mp4a disagrees with the AudioSpecificConfig"), |f| config(f, &[0x13, 0x08])),
    ("other channels than mp4a", Refusal::Malformed("mp4a disagrees with the AudioSpecificConfig"), |f| config(f, &[0x12, 0x10])),
    ("mp4a of version 2", Refusal::UnsupportedAudio("mp4a version above 1"), |f| f.at("mp4a").data[9] = 2),
    ("AC-3", Refusal::UnsupportedAudio("not mp4a"), |f| f.at("mp4a").kind = *b"ac-3"),
    ("MP3 in mp4a", Refusal::UnsupportedAudio("object type is not MPEG-4 audio"), |f| esds(f, 0, 0x6B, &[0x12, 0x08], &[], &[6, 1, 2])),
    ("a URL in esds", Refusal::UnsupportedAudio("ES descriptor flags"), |f| esds(f, 0x40, 0x40, &[0x12, 0x08], &[], &[6, 1, 2])),
    ("bytes after the audio config", LEFT_OVER, |f| esds(f, 0, 0x40, &[0x12, 0x08], &[1], &[6, 1, 2])),
    ("bytes after the last descriptor", LEFT_OVER, |f| esds(f, 0, 0x40, &[0x12, 0x08], &[], &[6, 1, 2, 9])),
    ("no sync layer config", Refusal::Malformed("unexpected descriptor in esds"), |f| esds(f, 0, 0x40, &[0x12, 0x08], &[], &[7, 1, 2])),
    ("another sync layer config", Refusal::Malformed("sync layer config is not predefined"), |f| esds(f, 0, 0x40, &[0x12, 0x08], &[], &[6, 2, 2, 0])),
    ("a descriptor length without end", Refusal::Malformed("descriptor length above four bytes"), |f| f.at("esds").data[8] = 0xA5),
];

fn to_co64(file: &mut Node) {
    let table = file.at("stco");
    let count = table.data[4..8].to_vec();
    let wide = table.data[8..]
        .chunks(4)
        .flat_map(|low| [&[0; 4], low].concat());
    let data = [vec![0; 4], count, wide.collect()].concat();
    *table = leaf(b"co64", &data);
}

/// Checks that `inspect` refuses the file for exactly this reason.
fn refused(label: &str, file: &impl VideoInput, refusal: &Refusal) {
    let result = inspect(file, STORY_MAX_DURATION_SECS);
    assert_eq!(result.as_ref(), Err(refusal), "{label}");
}

#[test]
fn each_way_past_the_parser_is_refused() {
    let good = fixture("good.mp4");
    for (label, refusal, edit) in REFUSED {
        refused(label, &edited(&good, edit), refusal);
    }
}

#[rustfmt::skip]
#[test]
fn a_file_of_another_kind_or_cut_short_is_refused() {
    let good = fixture("good.mp4");
    let after_ftyp = |bytes: &[u8]| [&good[..32], bytes].concat();
    let over = edited(&fixture("over_dimension.mp4"), |f| f.at("avc1").put(24, 320 << 16 | 240));
    for (label, refusal, file) in [
        ("fragmented", Refusal::Fragmented, fixture("fragmented.mp4")),
        ("HEVC", Refusal::UnsupportedCodec, fixture("hevc.mp4")),
        ("HE-AAC", Refusal::UnsupportedAudio("not AAC-LC"), fixture("he_aac.mp4")),
        ("udta", NOTED, fixture("with_udta.mp4")),
        ("1440 lines", Refusal::OverLimit(Limit::Dimensions), fixture("over_dimension.mp4")),
        ("1440 lines that avc1 hides", OTHER_SIZE, over),
        ("no bytes", MISSING, vec![]),
        ("one byte short", Refusal::Truncated, good[..good.len() - 1].to_vec()),
        ("3 bytes too many", Refusal::Truncated, [&good[..], b"XYZ"].concat()),
        ("half a 64-bit size", Refusal::Truncated, after_ftyp(b"\0\0\0\x01moov\0\0\0\0")),
        ("a 64-bit size that wraps", Refusal::Truncated, after_ftyp(b"\0\0\0\x01moov\xFF\xFF\xFF\xFF\xFF\xFF\xFF\xFF")),
        ("a 64-bit size below 16", SMALL, after_ftyp(b"\0\0\0\x01moov\0\0\0\0\0\0\0\x0F")),
        ("a size of 4", SMALL, after_ftyp(b"\0\0\0\x04moov")),
    ] {
        refused(label, &file, &refusal);
    }
}

/// The children a container must hold, then those it may hold.
#[rustfmt::skip]
const CONTAINERS: [(&str, Kinds, Kinds); 13] = [
    ("", &[b"ftyp", b"moov", b"mdat"], &[]),
    ("moov", &[b"mvhd"], &[]),
    ("trak", &[b"tkhd", b"mdia"], &[b"edts"]),
    ("mdia", &[b"mdhd", b"hdlr", b"minf"], &[]),
    ("minf", &[b"vmhd", b"dinf", b"stbl"], &[]),
    ("dinf", &[b"dref"], &[]),
    ("edts", &[b"elst"], &[]),
    ("stbl", &[b"stsd", b"stts", b"stsc", b"stsz", b"stss"], &[b"ctts", b"stco"]),
    ("avc1", &[b"avcC"], &[b"pasp"]),
    ("mp4a", &[], &[b"esds"]),
    ("trak:1/mdia", &[], &[]), ("trak:1/minf", &[], &[]), ("trak:1/stbl", &[], &[]),
];

/// The sample tables, and where each keeps its row count.
#[rustfmt::skip]
const TABLES: [(&str, usize); 12] = [
    ("stts", 4), ("ctts", 4), ("stsc", 4), ("stsz", 8), ("stco", 4), ("co64", 4), ("stss", 4), ("elst", 4),
    ("trak:1/stts", 4), ("trak:1/stsc", 4), ("trak:1/stsz", 8), ("trak:1/stco", 4),
];

#[rustfmt::skip]
#[test]
fn every_box_is_there_once_and_holds_its_fields() {
    let good = fixture("good.mp4");
    let check = |label: String, refusal: Refusal, edit: &dyn Fn(&mut Node)| {
        refused(&label, &edited(&good, edit), &refusal);
    };
    for (path, required, optional) in CONTAINERS {
        for kind in required.iter().chain(optional) {
            check(format!("two {}", kind.escape_ascii()), Refusal::Malformed("duplicate box"), &|f| f.at(path).repeat(kind));
        }
        for kind in required {
            check(format!("no {}", kind.escape_ascii()), MISSING, &|f| f.at(path).remove(kind));
        }
        for kind in [b"free", b"udta", b"uuid"] {
            check(format!("{} in {path}", kind.escape_ascii()), NOTED, &|f| f.at(path).kids.push(leaf(kind, b"hidden")));
        }
    }
    for path in ["mvhd", "tkhd", "mdhd", "vmhd", "trak:1/smhd", "avcC", "pasp", "esds"] {
        check(format!("{path} and a byte"), LEFT_OVER, &|f| f.at(path).data.push(0));
        check(format!("{path} less a byte"), Refusal::Truncated, &|f| { f.at(path).data.pop(); });
    }
    for (path, count_at) in TABLES {
        // A count above the rows, or bytes after them that no count names.
        for extra in [0, 1, 4] {
            check(format!("{path}: {extra} more bytes"), Refusal::Malformed("a table does not fill its box"), &|f| {
                if path == "co64" { to_co64(f); }
                f.at(path).data.extend(vec![0; extra]);
                if extra == 0 { f.at(path).put(count_at, 300_000_000); }
            });
        }
    }
}

/// Each place that states a duration: the movie, then four in each track.
#[rustfmt::skip]
const DURATIONS: [&str; 9] = [
    "mvhd", "trak/tkhd", "trak/elst", "trak/mdhd", "trak/stts",
    "trak:1/tkhd", "trak:1/elst", "trak:1/mdhd", "trak:1/stts",
];

/// Makes one place state `seconds` and `more` ticks of its own timescale.
fn set_duration(file: &mut Node, path: &str, seconds: u32, more: u32) {
    let clock = match path.split_once('/') {
        Some((trak, "mdhd" | "stts")) => format!("{trak}/mdhd"),
        _ => "mvhd".into(),
    };
    let timescale = word(&file.at(&clock).data, 12);
    let ticks = seconds * timescale + more;
    let place = file.at(path);
    match &place.kind {
        b"tkhd" => place.put(20, ticks),
        b"elst" => place.put(8, ticks),
        b"stts" => {
            let samples = word(&place.data, 8);
            let each = ticks / samples;
            let last = ticks - (samples - 1) * each;
            place.data = words(&[0, 2, samples - 1, each, 1, last]);
        }
        _ => place.put(16, ticks),
    }
}

/// Makes every place state `seconds`.
fn stretch(file: &mut Node, seconds: u32) {
    let tracks = file.at("moov").kids.len() - 1;
    for path in &DURATIONS[..1 + 4 * tracks] {
        set_duration(file, path, seconds, 0);
    }
}

#[test]
fn every_stated_duration_is_judged() {
    let good = fixture("good.mp4");
    for path in DURATIONS {
        for (seconds, more, refusal) in [(0, 0, ZERO), (60, 1, OVER), (3, 0, APART)] {
            let file = edited(&good, |f| set_duration(f, path, seconds, more));
            refused(
                &format!("{path}: {seconds} s, {more} ticks"),
                &file,
                &refusal,
            );
        }
    }
}

/// A file whose bytes after `head` are zeros, which counts what is read.
#[derive(Default)]
struct Virtual {
    head: Vec<u8>,
    len: u64,
    broken: bool,
    calls: Cell<usize>,
    bytes: Cell<usize>,
}

impl VideoInput for Virtual {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), std::io::Error> {
        if self.broken {
            return Err(std::io::Error::other("the disk is gone"));
        }
        self.calls.set(self.calls.get() + 1);
        self.bytes.set(self.bytes.get() + buf.len());
        assert!(offset + buf.len() as u64 <= self.len, "a read past the end");
        buf.fill(0);
        let rest = self.head.iter().skip(offset as usize);
        buf.iter_mut().zip(rest).for_each(|(to, from)| *to = *from);
        Ok(())
    }

    fn len(&self) -> u64 {
        self.len
    }
}

/// The file without audio after `edit`, with an `mdat` of `payload` zeros.
fn virtual_file(payload: u32, edit: impl FnOnce(&mut Node)) -> Virtual {
    let mut head = edited(&fixture("no_audio.mp4"), edit);
    let start = Node::file(&head).mdat_start();
    head.truncate(start);
    head[start - 8..start - 4].copy_from_slice(&(payload + 8).to_be_bytes());
    let len = start as u64 + u64::from(payload);
    Virtual {
        head,
        len,
        ..Virtual::default()
    }
}

#[rustfmt::skip]
#[test]
fn a_file_over_a_limit_is_refused() {
    let uniform = |bytes: u32, seconds: u32| {
        virtual_file(30 * bytes, |f| {
            set(f, "stsz", &[0, bytes, 30]);
            stretch(f, seconds);
        })
    };
    let mut large_moov = virtual_file(MAX_MOOV_BYTES as u32 + 1, |f| drop(f.kids.remove(1)));
    large_moov.head[36..].copy_from_slice(b"moov");
    let huge = Virtual { len: MAX_FILE_BYTES + 1, ..Virtual::default() };
    let broken = Virtual { len: 100, broken: true, ..Virtual::default() };
    for (label, refusal, file) in [
        ("1 GiB and a byte", Refusal::OverLimit(Limit::FileSize), huge),
        ("a moov over 4 MiB", Refusal::OverLimit(Limit::MoovSize), large_moov),
        ("28.8 Mbit/s", Refusal::OverLimit(Limit::Bitrate), uniform(120_000, 1)),
        ("a failed read", Refusal::Io("the disk is gone".into()), broken),
    ] {
        refused(label, &file, &refusal);
        assert!(file.bytes.get() < 2048, "{label}: read {} bytes", file.bytes.get());
    }
}

/// `n` samples of 1 byte in one chunk, played at `timescale` a second.
fn many(n: u32, timescale: u32, edit: fn(&mut Node, u32)) -> Virtual {
    virtual_file(n, |f| {
        f.at("stbl").remove(b"ctts");
        set(f, "stts", &[0, 1, n, 1]);
        set(f, "stsz", &[0, 1, n]);
        set(f, "stsc", &[0, 1, 1, n, 1]);
        f.at("mdhd").put(12, timescale);
        f.at("mdhd").put(16, n);
        // The movie counts in milliseconds.
        let movie = (u64::from(n) * 1000 / u64::from(timescale)) as u32;
        for (path, at) in [("mvhd", 16), ("tkhd", 20), ("elst", 8)] {
            f.at(path).put(at, movie);
        }
        edit(f, n);
    })
}

/// Fills a table with `n` rows after its first words.
fn fill(file: &mut Node, path: &str, first: &[u32], rows: impl Iterator<Item = u32>) {
    set(
        file,
        path,
        &first.iter().copied().chain(rows).collect::<Vec<_>>(),
    );
}

/// Puts each sample in a chunk of its own.
fn scatter(file: &mut Node, n: u32) {
    let start = word(&file.at("stco").data, 8);
    fill(file, "stco", &[0, n], start..start + n);
    set(file, "stsc", &[0, 1, 1, 1, 1]);
}

#[rustfmt::skip]
#[test]
fn the_largest_tables_are_read_once() {
    // As many rows as fit in moov beside the other boxes.
    let most = (MAX_MOOV_BYTES - 2048) as u32;
    for (label, n, input) in [
        ("sizes", most / 4, many(most / 4, 15360, |f, n| fill(f, "stsz", &[0, 0, n], (0..n).map(|_| 1)))),
        ("sync samples", most / 4, many(most / 4, 15360, |f, n| fill(f, "stss", &[0, n], 1..=n))),
        ("chunks", most / 4, many(most / 4, 15360, scatter)),
        ("runs", most / 16, many(most / 16, 15360, |f, n| {
            scatter(f, n);
            fill(f, "stsc", &[0, n], (1..=n).flat_map(|chunk| [chunk, 1, 1]));
        })),
        ("samples of one size", most / 4, many(most / 4, 15360, |_, _| ())),
    ] {
        let desc = describe(&input);
        assert!(desc.as_ref().is_ok_and(|d| d.sample_count == n), "{label}: {desc:?}");
        // The headers of three boxes, and moov.
        assert_eq!(input.calls.get(), 4, "{label}");
        assert!(input.bytes.get() <= input.head.len(), "{label}: {} bytes", input.bytes.get());
    }
    // No table bounds the count of samples of one size.
    let input = many(1_000_000_000, 2_000_000, |_, _| ());
    assert_eq!(describe(&input), Err(Refusal::OverLimit(Limit::MoovSize)));
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 2048, ..ProptestConfig::default() })]

    /// Changes one to four bytes of the boxes before `mdat`, in a recording
    /// and in a clean copy, or anywhere in a file of small units or of sound
    /// alone. No entry point panics, `inspect` describes what it accepts as
    /// `describe` does, it accepts every copy, and what it accepts can be
    /// repackaged.
    #[test]
    fn a_changed_file_gives_a_description_or_a_refusal(
        changes in prop::collection::vec((any::<prop::sample::Index>(), any::<u8>()), 1..5),
        which in 0..4usize,
    ) {
        static FILES: LazyLock<[Vec<u8>; 4]> = LazyLock::new(|| {
            let good = fixture("good.mp4");
            let payloads = sei(&[(0, &[0, 0]), (5, b"mark"), (6, &[0])]);
            let sample = [unit(&[9, 0xF0]), payloads, unit(&[0x65, 1])].concat();
            let small = resampled(&clean(&fixture("no_audio.mp4"), |_| ()), |_, _| sample.clone());
            let mut sound = Vec::new();
            audio::clean_copy(&fixture("sound.m4a"), &mut sound).unwrap();
            [clean(&good, |_| ()), good, small, sound]
        });
        let mut file = FILES[which].clone();
        let end = if which >= 2 { file.len() } else { Node::file(&file).mdat_start() };
        for (at, value) in changes {
            file[at.index(end)] = value;
        }
        let described = audio::describe(&file);
        if let Ok(accepted) = audio::inspect(&file) {
            prop_assert_eq!(&described, &Ok(accepted));
            prop_assert_eq!(audio::repackage(&file, &[1; 33], |_| Ok([1; 33])), described);
        }
        let mut copy = Vec::new();
        match audio::clean_copy(&file, &mut copy) {
            Ok(desc) => prop_assert_eq!(audio::inspect(&copy), Ok(desc)),
            Err(refusal) => prop_assert_ne!(refusal, Refusal::NotACleanCopy),
        }
        let described = describe(&file);
        if let Ok(accepted) = inspect(&file, POST_MAX_DURATION_SECS) {
            prop_assert_eq!(&described, &Ok(accepted));
            let repackaged = repackage(&file, &[1; 33], POST_MAX_DURATION_SECS, |object| {
                let mut bytes = Vec::new();
                object.write_to(&mut bytes)?;
                assert_eq!(bytes.len() as u64, object.size());
                Ok([1; 33])
            });
            prop_assert_eq!(repackaged, described);
        }
        match copied(&file) {
            Ok((copy, desc)) => {
                prop_assert_eq!(inspect(&copy, POST_MAX_DURATION_SECS), Ok(desc.clone()));
                prop_assert_eq!(copied(&copy), Ok((copy, desc)));
            }
            Err(refusal) => prop_assert_ne!(refusal, Refusal::NotACleanCopy),
        }
    }
}
