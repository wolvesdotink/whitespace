#![allow(missing_docs, reason = "test binary, not a public API")]

use ws_video::{
    H264Profile, POST_MAX_DURATION_SECS, Rotation, STORY_MAX_DURATION_SECS, describe, inspect,
};

fn fixture(name: &str) -> Vec<u8> {
    let path = format!("{}/tests/fixtures/{name}", env!("CARGO_MANIFEST_DIR"));
    std::fs::read(&path).unwrap_or_else(|e| panic!("{path}: {e}"))
}

// -- describe: good files ----------------------------------------------------

#[test]
fn a_valid_mp4_is_described() {
    let data = fixture("good.mp4");
    let desc = describe(&data).unwrap();
    assert_eq!(desc.coded_width, 320);
    assert_eq!(desc.coded_height, 240);
    assert_eq!(desc.display_width, 320);
    assert_eq!(desc.display_height, 240);
    assert_eq!(desc.rotation, Rotation::None);
    assert_eq!(desc.profile, H264Profile::High);
    assert!(desc.timescale > 0);
    assert!(desc.duration_ticks > 0);
    assert!(desc.audio.is_some());
    let audio = desc.audio.unwrap();
    assert_eq!(audio.sample_rate, 44100);
    assert!(audio.channels > 0);
    assert!(desc.sample_count > 0);
    assert!(desc.sync_sample_count > 0);
    assert!(desc.non_allowlist_boxes.is_empty());
    assert_eq!(desc.extra_video_tracks, 0);
    assert_eq!(desc.extra_audio_tracks, 0);
    assert_eq!(desc.disallowed_tracks, 0);
}

#[test]
fn a_rotated_file_reports_swapped_display_dimensions() {
    let data = fixture("rotated.mp4");
    let desc = describe(&data).unwrap();
    assert_eq!(desc.rotation, Rotation::Cw90);
    assert_eq!(desc.coded_width, 240);
    assert_eq!(desc.coded_height, 320);
    assert_eq!(desc.display_width, 320);
    assert_eq!(desc.display_height, 240);
}

#[test]
fn a_file_without_audio_is_described() {
    let data = fixture("no_audio.mp4");
    let desc = describe(&data).unwrap();
    assert!(desc.audio.is_none());
}

#[test]
fn a_quicktime_file_is_described() {
    let data = fixture("quicktime.mov");
    let desc = describe(&data).unwrap();
    assert_eq!(desc.coded_width, 320);
    assert!(desc.audio.is_some());
}

#[test]
fn a_file_with_co64_is_described() {
    let data = fixture("co64.mp4");
    let desc = describe(&data).unwrap();
    assert_eq!(desc.coded_width, 320);
}

#[test]
fn a_file_with_udta_reports_non_allowlist_boxes() {
    let data = fixture("with_udta.mp4");
    let desc = describe(&data).unwrap();
    assert!(!desc.non_allowlist_boxes.is_empty());
}

// -- inspect: acceptance -----------------------------------------------------

#[test]
fn inspect_accepts_a_clean_file() {
    let data = fixture("good.mp4");
    inspect(&data, POST_MAX_DURATION_SECS).unwrap();
}

#[test]
fn inspect_accepts_all_clean_fixtures() {
    for name in &["good.mp4", "no_audio.mp4", "rotated.mp4", "co64.mp4"] {
        let data = fixture(name);
        inspect(&data, POST_MAX_DURATION_SECS).unwrap_or_else(|e| panic!("{name}: {e}"));
    }
}

// -- table-driven refusals (S10) ---------------------------------------------

fn patch_u32(data: &mut [u8], offset: usize, value: u32) {
    data[offset..offset + 4].copy_from_slice(&value.to_be_bytes());
}

fn make_box(box_type: &[u8; 4], body: &[u8]) -> Vec<u8> {
    let size = (8u32).checked_add(body.len() as u32).unwrap();
    let mut out = Vec::with_capacity(size as usize);
    out.extend_from_slice(&size.to_be_bytes());
    out.extend_from_slice(box_type);
    out.extend_from_slice(body);
    out
}

/// Find a box by searching for the 4CC in the byte stream. Returns the
/// offset of the box header (the size field, 4 bytes before the 4CC).
/// This is a simple pattern search, not a structure walk, so it works
/// for unique box types at any nesting depth.
fn find_box(data: &[u8], target: &[u8; 4]) -> Option<usize> {
    // Search for the 4CC and check that the preceding 4 bytes form a valid size
    let mut pos = 4;
    while pos + 4 <= data.len() {
        if data.get(pos..pos + 4)? == target {
            let box_start = pos.checked_sub(4)?;
            let sz = u32::from_be_bytes([
                data[box_start],
                data[box_start + 1],
                data[box_start + 2],
                data[box_start + 3],
            ]) as usize;
            if sz >= 8 && box_start + sz <= data.len() {
                return Some(box_start);
            }
        }
        pos += 1;
    }
    None
}

struct RefusalCase {
    label: &'static str,
    code: &'static str,
    make: fn() -> Vec<u8>,
}

fn refusal_cases() -> Vec<RefusalCase> {
    vec![
        // truncated: file cut off before box structure ends
        RefusalCase {
            label: "truncated at top level",
            code: "truncated",
            make: || {
                let data = fixture("good.mp4");
                data[..7].to_vec()
            },
        },
        RefusalCase {
            label: "truncated 64-bit extended header",
            code: "truncated",
            make: || {
                let mut data = Vec::new();
                data.extend_from_slice(&make_box(b"ftyp", b"isom\x00\x00\x02\x00"));
                data.extend_from_slice(&1u32.to_be_bytes());
                data.extend_from_slice(b"moov");
                data.extend_from_slice(&0xFFFF_FFFF_FFFF_FFFFu64.to_be_bytes());
                data
            },
        },
        // malformed: bad box size
        RefusalCase {
            label: "box size smaller than header",
            code: "malformed",
            make: || {
                let mut data = Vec::new();
                data.extend_from_slice(&make_box(b"ftyp", b"isom\x00\x00\x02\x00"));
                data.extend_from_slice(&4u32.to_be_bytes());
                data.extend_from_slice(b"moov");
                data
            },
        },
        RefusalCase {
            label: "box size past parent",
            code: "malformed",
            make: || {
                let mut data = fixture("good.mp4");
                let moov_pos = find_box(&data, b"moov").unwrap();
                patch_u32(&mut data, moov_pos + 8, 0x7FFF_FFFF);
                data
            },
        },
        RefusalCase {
            label: "stsz shorter than its count",
            code: "malformed",
            make: || {
                let mut data = fixture("good.mp4");
                let stsz_pos = find_box(&data, b"stsz").unwrap();
                patch_u32(&mut data, stsz_pos + 8 + 4 + 4, 1000);
                data
            },
        },
        RefusalCase {
            label: "stco offset past the file",
            code: "malformed",
            make: || {
                let mut data = fixture("good.mp4");
                let stco_pos = find_box(&data, b"stco").unwrap();
                patch_u32(&mut data, stco_pos + 8 + 4 + 4, 0x7FFF_FFFF);
                data
            },
        },
        RefusalCase {
            label: "no ftyp box",
            code: "malformed",
            make: || {
                let data = fixture("good.mp4");
                // Skip ftyp (first box)
                let ftyp_size = u32::from_be_bytes([data[0], data[1], data[2], data[3]]) as usize;
                data[ftyp_size..].to_vec()
            },
        },
        RefusalCase {
            label: "SPS cut short",
            code: "malformed",
            make: || {
                let mut data = fixture("good.mp4");
                let avcc_pos = find_box(&data, b"avcC").unwrap();
                let body_start = avcc_pos + 8;
                let sps_len_pos = body_start + 6;
                data[sps_len_pos] = 0xFF;
                data[sps_len_pos + 1] = 0xFF;
                data
            },
        },
        // fragmented
        RefusalCase {
            label: "fragmented file (moof)",
            code: "fragmented",
            make: || fixture("fragmented.mp4"),
        },
        // no_video_track
        RefusalCase {
            label: "no video track",
            code: "no_video_track",
            make: || {
                // Change the video track's hdlr from vide to text so it
                // becomes a non-video, non-audio track (classified as Other).
                // The audio track still parses but no video track exists.
                let mut data = fixture("good.mp4");
                let hdlr_pos = find_box(&data, b"hdlr").unwrap();
                let body_start = hdlr_pos + 8 + 4 + 4;
                data[body_start..body_start + 4].copy_from_slice(b"text");
                data
            },
        },
        // unsupported_codec (not avc1)
        RefusalCase {
            label: "HEVC codec",
            code: "unsupported_codec",
            make: || fixture("hevc.mp4"),
        },
        // unsupported_rotation (bad matrix)
        RefusalCase {
            label: "non-rotation matrix",
            code: "unsupported_rotation",
            make: || {
                let mut data = fixture("good.mp4");
                let tkhd_pos = find_box(&data, b"tkhd").unwrap();
                let version = data[tkhd_pos + 8];
                let matrix_offset = tkhd_pos + 8 + 4 + (if version == 0 { 36 } else { 48 });
                // Set a=2 (not a valid rotation)
                patch_u32(&mut data, matrix_offset, 0x0002_0000);
                data
            },
        },
        // unsupported_audio (not AAC-LC)
        RefusalCase {
            label: "HE-AAC",
            code: "unsupported_audio",
            make: || fixture("he_aac.mp4"),
        },
        // non_allowlist_boxes (inspect only)
        RefusalCase {
            label: "non-allowlist boxes (udta)",
            code: "non_allowlist_boxes",
            make: || fixture("with_udta.mp4"),
        },
        // over_limit: dimensions
        RefusalCase {
            label: "over dimension limit",
            code: "over_limit",
            make: || fixture("over_dimension.mp4"),
        },
        // over_limit: duration (1 tick over the limit)
        RefusalCase {
            label: "duration one tick over story limit",
            code: "over_limit",
            make: || {
                let mut data = fixture("good.mp4");
                // Set mdhd duration to 60 * timescale + 1
                let mdhd_pos = find_box(&data, b"mdhd").unwrap();
                let body_start = mdhd_pos + 8;
                let version = data[body_start];
                // Read timescale
                let ts_offset = body_start + 4 + (if version == 0 { 8 } else { 16 });
                let ts = u32::from_be_bytes([
                    data[ts_offset],
                    data[ts_offset + 1],
                    data[ts_offset + 2],
                    data[ts_offset + 3],
                ]);
                // Set duration to 60 * ts + 1
                let dur = u64::from(STORY_MAX_DURATION_SECS)
                    .checked_mul(u64::from(ts))
                    .unwrap()
                    + 1;
                let dur_offset = ts_offset + 4;
                if version == 0 {
                    patch_u32(&mut data, dur_offset, dur as u32);
                } else {
                    data[dur_offset..dur_offset + 8].copy_from_slice(&dur.to_be_bytes());
                }
                data
            },
        },
    ]
}

#[test]
fn refusal_codes_match() {
    for case in refusal_cases() {
        let data = (case.make)();
        // Most codes come from describe, except non_allowlist_boxes and over_limit
        let result = if case.code == "non_allowlist_boxes" || case.code == "over_limit" {
            let max_dur = if case.label.contains("story") {
                STORY_MAX_DURATION_SECS
            } else {
                POST_MAX_DURATION_SECS
            };
            inspect(&data, max_dur).map(|_| ())
        } else if case.code == "multiple_video_tracks"
            || case.code == "multiple_audio_tracks"
            || case.code == "disallowed_track"
        {
            inspect(&data, POST_MAX_DURATION_SECS).map(|_| ())
        } else {
            describe(&data).map(|_| ())
        };
        let err = result.unwrap_err_or_else(case.label);
        assert_eq!(
            err.code(),
            case.code,
            "case {:?}: expected code {:?}, got {:?} ({err})",
            case.label,
            case.code,
            err.code()
        );
    }
}

trait UnwrapErrOrElse<T, E> {
    fn unwrap_err_or_else(self, label: &str) -> E;
}

impl<T: core::fmt::Debug, E> UnwrapErrOrElse<T, E> for Result<T, E> {
    fn unwrap_err_or_else(self, label: &str) -> E {
        match self {
            Err(e) => e,
            Ok(v) => panic!("case {label:?}: expected Err, got Ok({v:?})"),
        }
    }
}

// -- property test (S15: mutate a valid fixture) -----------------------------

use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig { cases: 512, ..ProptestConfig::default() })]

    #[test]
    fn mutated_fixture_gives_description_or_refusal(
        seed in 0u64..10000,
        action in 0u8..4,
        pos_frac in 0.0f64..1.0,
        value in any::<u8>(),
    ) {
        let base = fixture("good.mp4");
        let mut data = base.clone();
        let pos = (pos_frac * (data.len() as f64)) as usize;
        let pos = pos.min(data.len().saturating_sub(1));
        let _ = seed;

        match action {
            0 => {
                // truncate
                data.truncate(pos.max(1));
            }
            1 => {
                // flip a byte
                if !data.is_empty() {
                    data[pos] ^= 0xFF;
                }
            }
            2 => {
                // set a byte
                if !data.is_empty() {
                    data[pos] = value;
                }
            }
            _ => {
                // perturb a 4-byte size field near pos
                let aligned = pos & !3;
                if aligned + 4 <= data.len() {
                    let v = u32::from_be_bytes([
                        data[aligned],
                        data[aligned + 1],
                        data[aligned + 2],
                        data[aligned + 3],
                    ]);
                    let new_v = v.wrapping_add(u32::from(value));
                    data[aligned..aligned + 4].copy_from_slice(&new_v.to_be_bytes());
                }
            }
        }
        // Must not panic
        let _ = describe(&data);
    }
}

// -- small test: no_input_panics --------------------------------------------

#[test]
fn no_input_panics() {
    let cases: &[&[u8]] = &[
        &[],
        &[0],
        &[0, 0, 0, 8, b'f', b't', b'y', b'p'],
        &[0xFF; 32],
    ];
    for (i, data) in cases.iter().enumerate() {
        let result = describe(*data);
        assert!(result.is_err(), "case {i} should fail");
    }
}
