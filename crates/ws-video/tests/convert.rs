#![allow(missing_docs, reason = "test binary, not a public API")]

mod mp4;

use mp4::{Node, copied, edited, fixture, places, samples};
use ws_video::convert::{Encoded, EncodedPicture, Source, SourcePicture, clean_copy, source};
use ws_video::{ColourDesc, Limit, POST_MAX_DURATION_SECS, Refusal, Rotation, inspect};

const SECS: u32 = POST_MAX_DURATION_SECS;

#[test]
fn a_decoder_learns_what_the_file_holds_in_h264_and_hevc() {
    let hevc = fixture("hevc.mp4");
    let read = source(&hevc, SECS).unwrap();
    let kind = String::from_utf8(Node::file(&hevc).at("stsd").kids[0].kind.to_vec()).unwrap();
    assert_eq!(read.codec, format!("{kind}.1.6.L60.90"));
    assert_eq!(read.description[..2], [1, 1]);
    assert_eq!((read.width, read.height), (320, 240));
    assert_eq!(
        (read.deep, read.colour, read.micros),
        (false, None, 1_000_000)
    );
    let laid = places(&hevc, "trak").into_iter();
    let laid: Vec<_> = laid.map(|p| (p.start as u64, p.len() as u32)).collect();
    let listed: Vec<_> = read.pictures.iter().map(|p| (p.at, p.size)).collect();
    assert_eq!(listed, laid);
    // B-frames: the second in the file is the fifth on the screen.
    let times: Vec<_> = read.pictures[..4].iter().map(|p| p.micros).collect();
    assert_eq!(times, [0, 133_333, 66_666, 33_333]);
    assert!(read.pictures[0].key && !read.pictures[1].key);

    let turned = source(&fixture("rotated.mp4"), SECS).unwrap();
    assert!(turned.codec.starts_with("avc1.6400"), "{}", turned.codec);
    assert_eq!((turned.width, turned.height), (240, 320));
    assert_eq!(turned.rotation, Rotation::Cw90);

    let labelled = source(&fixture("colours_beside.mp4"), SECS).unwrap();
    let older = ColourDesc {
        primaries: 6,
        transfer: 6,
        matrix: 6,
        full_range: Some(false),
    };
    assert_eq!(labelled.colour, Some(older));
}

#[test]
fn what_no_browser_converts_rightly_is_refused_or_named() {
    let patched = |from: &[u8], to: &[u8]| {
        let mut file = fixture("hevc.mp4");
        let at = file.windows(from.len()).position(|bytes| bytes == from);
        let at = at.unwrap();
        file[at..at + to.len()].copy_from_slice(to);
        source(&file, SECS)
    };
    let config = b"hvcC\x01\x01\x60\0\0\0\x90";
    let half = patched(config, b"hvcC\x01\x01\x60\0\0\0\x40");
    assert_eq!(half, Err(Refusal::UnsupportedProfile("interlaced")));
    // Dolby Vision without a picture that other decoders can show.
    let kind = Node::file(&fixture("hevc.mp4")).at("stsd").kids[0].kind;
    assert_eq!(patched(&kind, b"dvh1"), Err(Refusal::UnsupportedCodec));
    let deep = patched(&[0xFC, 0xFD, 0xF8, 0xF8], &[0xFC, 0xFD, 0xFA, 0xFA]);
    assert!(deep.unwrap().deep);
    assert_eq!(
        source(&fixture("rendition.mp4"), 9),
        Err(Refusal::OverLimit(Limit::Duration)),
    );
    // The last frame of the sound ends a little after the pictures do.
    assert_eq!(
        source(&fixture("good.mp4"), 1),
        Err(Refusal::OverLimit(Limit::Duration)),
    );
    // Times that the copy would keep and the hub refuse: the track starts two
    // seconds after the other one.
    for track in ["trak:0/elst", "trak:1/elst"] {
        let late = edited(&fixture("good.mp4"), |file| {
            let edit = file.at(track);
            let plays = edit.data.split_off(8);
            edit.put(4, 2);
            edit.data
                .extend([88_200, u32::MAX, 0x1_0000].map(u32::to_be_bytes).concat());
            edit.data.extend(plays);
        });
        let apart = Err(Refusal::Malformed("the durations disagree"));
        assert_eq!(source(&late, SECS), apart, "{track}");
    }
}

/// The pictures of `good.mp4` as an encoder gives them, and their bytes: with
/// B-frames, as the one of Firefox writes them.
fn encoded() -> (Encoded, Vec<u8>) {
    let good = fixture("good.mp4");
    let Source {
        pictures,
        description,
        ..
    } = source(&good, SECS).unwrap();
    let made = |p: &SourcePicture| EncodedPicture {
        size: p.size,
        micros: p.micros.unsigned_abs(),
    };
    let encoded = Encoded {
        description,
        width: 320,
        height: 240,
        colour: None,
        pictures: pictures.iter().map(made).collect(),
    };
    (encoded, samples(&good, "trak:0").concat())
}

fn converted(from: &[u8], encoded: &Encoded, bytes: &[u8]) -> Result<Vec<u8>, Refusal> {
    let mut copy = Vec::new();
    let both = [from, bytes].concat();
    let desc = clean_copy(&both, from.len() as u64, encoded, SECS, &mut copy)?;
    assert_eq!(inspect(&copy, SECS), Ok(desc), "the hub");
    Ok(copy)
}

#[test]
fn a_converted_video_has_the_new_pictures_and_the_sound_and_the_turn_of_its_source() {
    let (encoded, bytes) = encoded();
    let turned = fixture("rotated.mp4");
    let copy = converted(&turned, &encoded, &bytes).unwrap();
    let [good, sound] = [fixture("good.mp4"), turned].map(|file| copied(&file).unwrap().0);
    assert!(
        samples(&copy, "trak:0") == samples(&good, "trak:0"),
        "pictures"
    );
    assert!(
        samples(&copy, "trak:1") == samples(&sound, "trak:1"),
        "sound"
    );
    let [mut copy, mut good, mut sound] = [copy, good, sound].map(|file| Node::file(&file));
    for times in ["trak:0/elst", "trak:0/stts", "trak:0/ctts", "trak:0/stss"] {
        assert!(copy.at(times) == good.at(times), "{times}");
    }
    for same in ["trak:1/elst", "trak:1/stts"] {
        assert!(copy.at(same) == sound.at(same), "{same}");
    }
    assert!(copy.at("trak:0/tkhd").data[40..76] != good.at("trak:0/tkhd").data[40..76]);

    // An edit that lasts a tenth of a second longer than the pictures do.
    let longer = edited(&fixture("good.mp4"), |file| {
        let edit = file.at("trak:0/elst");
        let lasts = mp4::word(&edit.data, 8);
        edit.put(8, lasts + 4_410);
    });
    let plain = inspect(&copied(&longer).unwrap().0, SECS).unwrap();
    let copy = converted(&longer, &encoded, &bytes).unwrap();
    assert_eq!(
        inspect(&copy, SECS).unwrap().duration_ticks,
        plain.duration_ticks
    );
}

#[test]
fn a_trim_leaves_no_picture_from_before_it_and_the_second_sound_of_an_iphone_goes() {
    // The first ten of thirty pictures are cut away.
    let source_file = edited(&fixture("good.mp4"), |file| {
        let edit = file.at("trak:0/elst");
        let start = mp4::word(&edit.data, 12);
        edit.put(12, start + 5120);
        // In the 44,100 ticks a second of the movie.
        edit.put(8, 29_400);
        file.at("moov").repeat(b"trak");
        let again = file.at("trak:1").clone();
        *file.at("trak:2") = again;
    });
    let read = source(&source_file, SECS).unwrap();
    let before = read.pictures.iter().filter(|p| p.micros < 0).count();
    assert_eq!((before, read.micros), (10, 666_666));

    let (mut encoded, _) = encoded();
    let good = fixture("good.mp4");
    let bytes: Vec<_> = samples(&good, "trak:0").into_iter().take(20).collect();
    // The encoder gives them one by one.
    encoded.pictures = (0..)
        .zip(&bytes)
        .map(|(number, picture)| EncodedPicture {
            size: picture.len() as u32,
            micros: number * 33_333,
        })
        .collect();
    let copy = converted(&source_file, &encoded, &bytes.concat()).unwrap();
    let desc = inspect(&copy, SECS).unwrap();
    assert_eq!((desc.sample_count, desc.hidden_start), (20, false));
    assert_eq!(desc.extra_audio_tracks, 0);

    let twice = Encoded {
        pictures: vec![encoded.pictures[0]; 2],
        ..encoded.clone()
    };
    let times = Refusal::Malformed("the pictures do not follow each other");
    assert_eq!(converted(&good, &twice, &[]), Err(times));
    let short = Refusal::Malformed("the pictures do not fill their file");
    assert_eq!(converted(&good, &encoded, &[0]), Err(short));
}

#[test]
fn a_label_that_the_parameter_set_contradicts_is_refused() {
    let (encoded, bytes) = encoded();
    // From Chrome 159, whose parameter set states BT.709. A player goes by that.
    let chrome = b"\x01\x64\x0c\x28\xff\xe1\0\x14\x67\x64\x0c\x28\xac\x18\xd0\x0f\0\x44\xfc\xb3\x50\x10\x10\x10\x78\x44\x23\x50\x01\0\x04\x68\xce\x3c\x80\xfd\xf8\xf8\0";
    let labelled = |description: &[u8], [width, height]: [u32; 2], matrix| {
        let encoded = Encoded {
            description: description.to_vec(),
            width,
            height,
            colour: Some(ColourDesc {
                primaries: 1,
                transfer: 1,
                matrix,
                full_range: Some(false),
            }),
            ..encoded.clone()
        };
        converted(&fixture("good.mp4"), &encoded, &bytes).map(drop)
    };
    let silent = &encoded.description;
    assert_eq!(labelled(silent, [320, 240], 6), Ok(()));
    assert_eq!(labelled(chrome, [1920, 1080], 1), Ok(()));
    let two = Refusal::Malformed("the encoder states two matrices");
    assert_eq!(labelled(chrome, [1920, 1080], 6), Err(two));
}
