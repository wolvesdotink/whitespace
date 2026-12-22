#![allow(missing_docs, reason = "test binary, not a public API")]

mod mp4;

use std::cell::RefCell;

use mp4::{
    Node, clean, copied, edited, fixture, refresh, resampled, samples, sei, sps, unit, units, words,
};
use ws_video::{Limit, POST_MAX_DURATION_SECS, Refusal, VideoInput, describe, inspect};

/// Bytes that stand for a place, a name or a device.
const MARK: &[u8] = b"mark";

/// A clean copy of 30 pictures, each of one slice, without sound.
fn base() -> Vec<u8> {
    clean(&fixture("no_audio.mp4"), |_| ())
}

fn judged(file: &impl VideoInput) -> Result<(), Refusal> {
    inspect(file, POST_MAX_DURATION_SECS).map(drop)
}

/// Checks that `file` is not a clean copy, and that its copy is `expected`.
fn becomes(label: &str, file: &[u8], expected: &[u8]) {
    let (copy, _) = copied(file).unwrap_or_else(|e| panic!("{label}: {e}"));
    assert!(copy == expected, "{label}: the copy");
    assert_eq!(judged(&copy), Ok(()), "{label}");
    let refused = judged(&file.to_vec());
    assert_eq!(refused, Err(Refusal::NotACleanCopy), "{label}");
}

#[test]
fn no_other_unit_or_payload_is_in_the_copy() {
    let base = base();
    let kinds = [0, 2, 3, 4].into_iter().chain(10..=31);
    let dropped_units = kinds.map(|kind| (format!("unit {kind}"), unit(&[&[kind], MARK].concat())));
    let kinds = (1..=5).chain(7..=520);
    let payloads = kinds.map(|kind| (format!("payload {kind}"), sei(&[(kind, MARK)])));
    for (label, extra) in dropped_units.chain(payloads) {
        let file = resampled(&base, |_, sample| [&extra, sample, &extra].concat());
        becomes(&label, &file, &base);
    }
}

/// The two parameter sets of `avcC`, as units.
fn sets(file: &[u8]) -> [Vec<u8>; 2] {
    let avcc = Node::file(file).at("avcC").data.clone();
    let (len, rest) = avcc[6..].split_first_chunk().unwrap();
    let (sequence, rest) = rest.split_at(u16::from_be_bytes(*len).into());
    let (len, rest) = rest[1..].split_first_chunk().unwrap();
    [sequence, &rest[..u16::from_be_bytes(*len).into()]].map(unit)
}

#[test]
fn a_sample_of_the_units_that_stay_is_left_as_it_is() {
    let base = base();
    let [sequence, picture] = sets(&base);
    for (label, extra) in [
        ("a delimiter", unit(&[9, 0xF0])),
        ("a parameter set of each kind", [sequence, picture].concat()),
        ("a buffering period", sei(&[(0, &[0, 0])])),
        ("escapes at the edges", sei(&[(6, &[0, 0, 1, 7, 0, 0, 3])])),
        ("two payloads", sei(&[(0, &[0; 300]), (6, &[0, 0, 0])])),
    ] {
        let file = resampled(&base, |_, sample| [&extra, sample, sample].concat());
        assert_eq!(judged(&file), Ok(()), "{label}");
        assert!(copied(&file).unwrap().0 == file, "{label}");
    }
}

/// The file with two bytes of length before each unit.
fn short(file: &[u8]) -> Vec<u8> {
    let file = resampled(file, |_, sample| {
        units(sample)
            .iter()
            .flat_map(|unit| &unit[2..])
            .copied()
            .collect()
    });
    edited(&file, |f| f.at("avcC").data[4] = 0xFD)
}

#[test]
fn an_sei_unit_keeps_the_payloads_of_the_list() {
    let base = base();
    for (label, from, to) in [
        (
            "between others",
            sei(&[
                (5, MARK),
                (0, &[0, 0]),
                (1, MARK),
                (6, &[1, 0, 0]),
                (300, MARK),
            ]),
            sei(&[(0, &[0, 0]), (6, &[1, 0, 0])]),
        ),
        (
            "two that need an escape once they touch",
            sei(&[(0, &[0, 0]), (5, &[]), (0, &[0])]),
            sei(&[(0, &[0, 0]), (0, &[0])]),
        ),
        (
            "an escape that nothing needs",
            unit(&[6, 6, 3, 0, 0, 3, 9, 0x80]),
            sei(&[(6, &[0, 0, 9])]),
        ),
    ] {
        let [file, expected] =
            [from, to].map(|sei| resampled(&base, |_, sample| [&sei, sample].concat()));
        becomes(label, &file, &expected);
        becomes(label, &short(&file), &short(&expected));
    }
}

const UNITS: Refusal = Refusal::Malformed("the units do not fill their sample");
const PAYLOADS: Refusal = Refusal::Malformed("the payloads do not fill their SEI unit");
const OTHER_SET: Refusal = Refusal::Malformed("a parameter set in a sample is not one of avcC");
const NO_SLICE: Refusal = Refusal::Malformed("a sample without a slice");

#[rustfmt::skip]
#[test]
fn a_sample_that_does_not_hold_together_is_refused() {
    let base = base();
    let slice = samples(&base, "trak")[7].clone();
    let after = |bytes: &[u8]| [&slice, bytes].concat();
    let other_size = sps([100, 0, 13], "u19 u14", "u159 u89");
    for (label, refusal, sample) in [
        ("a unit past its sample", UNITS, after(&[0, 0, 0, 3, 0x41, 1])),
        ("a unit of 4 GiB", UNITS, after(&[0xFF, 0xFF, 0xFF, 0xFF, 0x41])),
        ("an SEI unit past its sample", UNITS, after(&[0, 0, 0, 9, 6, 5, 0, 0x80])),
        ("an empty unit", UNITS, [&unit(&[]), &slice[..]].concat()),
        ("a byte left over", UNITS, after(&[0])),
        ("half a length", UNITS, after(&[0, 0, 0])),
        ("a length and no unit", UNITS, after(&[0, 0, 0, 1])),
        ("the forbidden bit", Refusal::Malformed("a unit with the forbidden bit"), after(&unit(&[0x8C]))),
        ("a delimiter alone", NO_SLICE, unit(&[9, 0xF0])),
        ("a slice of another profile alone", NO_SLICE, unit(&[2, 1])),
        ("no bytes", NO_SLICE, vec![]),
        ("another size in a parameter set", OTHER_SET, after(&unit(&other_size))),
        ("another picture parameter set", OTHER_SET, after(&unit(&[0x68, 0xEB]))),
        ("a long SEI unit", Refusal::OverLimit(Limit::UnitSize), after(&sei(&[(5, &[1; 0xFFFF])]))),
        ("an SEI unit without payloads or end", PAYLOADS, after(&unit(&[6]))),
        ("an SEI unit without end", PAYLOADS, after(&unit(&[6, 5, 1, 9]))),
        ("a byte after the end", PAYLOADS, after(&unit(&[6, 5, 1, 9, 0x80, 1]))),
        ("a payload one byte too long", PAYLOADS, after(&unit(&[6, 6, 2, 9, 0x80]))),
        ("a payload of 16 MB", PAYLOADS, after(&unit(&[&[6, 5][..], &[0xFF; 65_000], &[1, 0x80]].concat()))),
        ("a type without end", PAYLOADS, after(&unit(&[&[6][..], &[0xFF; 65_000]].concat()))),
        ("a start code in an SEI unit", Refusal::Malformed("a unit ends early"), after(&unit(&[6, 5, 4, 0, 0, 1, 7, 0x80]))),
    ] {
        let file = resampled(&base, |number, old| if number == 8 { sample.clone() } else { old.to_vec() });
        assert_eq!(copied(&file), Err(refusal.clone()), "{label}");
        assert_eq!(judged(&file), Err(refusal), "{label}");
        // Only the walk sees it.
        describe(&file).unwrap();
    }
}

#[test]
fn decoding_can_start_only_at_a_refresh_picture() {
    let base = base();
    let mut refreshed = base.clone();
    refresh(&mut refreshed, &[11]);
    // Its second slice is not one of a refresh picture.
    let mixed = resampled(&refreshed, |number, sample| {
        let rest: &[u8] = if number == 11 {
            &[0, 0, 0, 2, 0x41, 1]
        } else {
            &[]
        };
        [sample, rest].concat()
    });
    for (label, file, named, starts) in [
        (
            "one that stss leaves out",
            &refreshed,
            &[1][..],
            &[1, 11][..],
        ),
        (
            "others that stss names",
            &refreshed,
            &[1, 5, 11, 12],
            &[1, 11],
        ),
        ("half a refresh picture", &mixed, &[1, 11], &[1]),
    ] {
        let [file, expected] = [named, starts].map(|numbers| {
            let table = [&[0, numbers.len() as u32], numbers].concat();
            edited(file, |f| f.at("stss").data = words(&table))
        });
        becomes(label, &file, &expected);
        let desc = describe(&expected).unwrap();
        assert_eq!(desc.sync_sample_count as usize, starts.len(), "{label}");
    }
}

/// A file that notes where it is read.
struct Watched(Vec<u8>, RefCell<Vec<(usize, usize)>>);

impl VideoInput for Watched {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), std::io::Error> {
        self.1.borrow_mut().push((offset as usize, buf.len()));
        self.0.read_at(offset, buf)
    }

    fn len(&self) -> u64 {
        self.0.len() as u64
    }
}

#[test]
fn inspect_reads_forwards_and_not_the_slices() {
    let base = base();
    let before = [unit(&[9, 0xF0]), sei(&[(0, &[1; 60]), (6, &[1])])].concat();
    let large = unit(&[&[0x41][..], &[1; 50_000]].concat());
    let first = unit(&[&[0x65][..], &[1; 50_000]].concat());
    let pictures = resampled(&base, |number, _| {
        [&before[..], if number == 1 { &first } else { &large }].concat()
    });
    let tiny = resampled(&base, |_, _| unit(&[0x65]).repeat(400_000 / 30));
    let tiny = edited(&tiny, |f| {
        f.at("stss").data = words(&[0, 30].into_iter().chain(1..=30).collect::<Vec<_>>());
    });
    // Two million bytes, 512 at a time, and the rest of each sample.
    let sound = clean(&fixture("good.mp4"), |_| ());
    for (label, file, most) in [
        ("pictures", pictures, 30),
        ("tiny units", tiny, 30 * 131),
        ("pictures and sound", sound, 30 + 45),
    ] {
        let start = Node::file(&file).mdat_start();
        let input = Watched(file, RefCell::default());
        assert_eq!(judged(&input), Ok(()), "{label}");
        let reads = input.1.into_inner();
        let of_samples: Vec<_> = reads.iter().filter(|(at, _)| *at >= start).collect();
        assert!(
            of_samples.len() <= most,
            "{label}: {} reads",
            of_samples.len()
        );
        assert!(of_samples.iter().all(|(_, len)| *len <= 512), "{label}");
        let forwards = of_samples
            .windows(2)
            .all(|two| two[0].0 + two[0].1 <= two[1].0);
        assert!(forwards, "{label}");
        let last = reads.iter().rposition(|(at, _)| *at < start);
        assert_eq!(last, Some(reads.len() - of_samples.len() - 1), "{label}");
    }
}
