#![allow(missing_docs, reason = "test binary, not a public API")]

mod mp4;

use mp4::{Node, clean, copied, edited, fixture, refresh, resampled, samples, unit, word, words};
use ws_video::{
    Limit, MAX_OBJECTS, MAX_SEGMENT_BYTES, Object, ObjectKind, POST_MAX_DURATION_SECS, Refusal,
    Rendition, VideoInput, audio, clean_copy, cuts, describe, repackage, repackage_with,
};

type Edit = fn(&mut Node);

/// Stands for the content id of the file that is repackaged.
const ORIGINAL: [u8; 33] = [1; 33];

/// An id that differs with the bytes: FNV-1a stands in for BLAKE3.
fn id(bytes: &[u8]) -> [u8; 33] {
    let hash = bytes.iter().fold(0xCBF2_9CE4_8422_2325u64, |hash, byte| {
        (hash ^ u64::from(*byte)).wrapping_mul(0x100_0000_01B3)
    });
    let mut id = [0; 33];
    id[0] = 1;
    id[25..].copy_from_slice(&hash.to_be_bytes());
    id
}

/// The objects of a file, each with the text form of its id.
#[derive(PartialEq)]
struct Package(Vec<(String, ObjectKind, Vec<u8>)>);

impl Package {
    fn new(file: &[u8]) -> Self {
        Self::of(file, &ORIGINAL)
    }

    fn of(file: &[u8], original: &[u8; 33]) -> Self {
        let mut objects = Vec::new();
        let store = Self::store(&mut objects);
        let desc = repackage(file, original, POST_MAX_DURATION_SECS, store);
        assert_eq!(desc, describe(file));
        Self(objects)
    }

    fn with(file: &[u8], renditions: &[Rendition<'_, [u8]>]) -> Result<Self, Refusal> {
        let mut objects = Vec::new();
        let store = Self::store(&mut objects);
        repackage_with(file, &ORIGINAL, POST_MAX_DURATION_SECS, renditions, store)?;
        Ok(Self(objects))
    }

    /// The objects of each version, and last the multivariant playlist.
    fn versions(&self) -> Vec<Self> {
        let ends = |object: &(_, ObjectKind, _)| object.1 == ObjectKind::MediaPlaylist;
        let versions = self.0.split_inclusive(ends);
        versions.map(|objects| Self(objects.to_vec())).collect()
    }

    fn of_sound(file: &[u8]) -> Self {
        let mut objects = Vec::new();
        let desc = audio::repackage(file, &ORIGINAL, Self::store(&mut objects));
        assert_eq!(desc, audio::describe(file));
        Self(objects)
    }

    fn store(
        objects: &mut Vec<(String, ObjectKind, Vec<u8>)>,
    ) -> impl FnMut(&Object<'_, [u8]>) -> std::io::Result<[u8; 33]> {
        |object| {
            let mut bytes = Vec::new();
            object.write_to(&mut bytes)?;
            assert_eq!(bytes.len() as u64, object.size());
            let id = id(&bytes);
            let text = id.map(|byte| format!("{byte:02x}")).concat();
            objects.push((text, object.kind(), bytes));
            Ok(id)
        }
    }

    fn all(&self, kind: ObjectKind) -> Vec<&[u8]> {
        let objects = self.0.iter().filter(|(_, other, _)| *other == kind);
        objects.map(|(_, _, bytes)| bytes.as_slice()).collect()
    }

    fn text(&self, kind: ObjectKind) -> &str {
        str::from_utf8(self.all(kind)[0]).unwrap()
    }

    /// Checks a playlist by storage section 9.3, and that its target duration
    /// is right for every segment. Returns the duration of each segment.
    fn checked(&self, playlist: ObjectKind) -> Vec<&str> {
        const TAGS: &str = " EXTM3U EXT-X-VERSION EXT-X-INDEPENDENT-SEGMENTS EXT-X-START \
            EXT-X-TARGETDURATION EXT-X-MEDIA-SEQUENCE EXT-X-DISCONTINUITY-SEQUENCE \
            EXT-X-PLAYLIST-TYPE EXT-X-ENDLIST EXT-X-I-FRAMES-ONLY EXTINF EXT-X-BYTERANGE \
            EXT-X-DISCONTINUITY EXT-X-PROGRAM-DATE-TIME EXT-X-GAP EXT-X-BITRATE ";
        let (mut durations, mut target, mut next) = (Vec::new(), 0, None);
        let names = |id: &str, kind| {
            let mut objects = self.0.iter();
            assert!(
                objects.any(|object| (object.0.as_str(), object.1) == (id, kind)),
                "{id}"
            );
        };
        for line in self.text(playlist).lines() {
            let Some(tag) = line.strip_prefix('#') else {
                names(line, next.take().unwrap());
                continue;
            };
            let (tag, value) = tag.split_once(':').unwrap_or((tag, ""));
            match tag {
                "EXT-X-STREAM-INF" => next = Some(ObjectKind::MediaPlaylist),
                "EXT-X-MAP" => {
                    let id = value.split('"').nth(1).unwrap();
                    names(id, ObjectKind::InitialisationSegment);
                }
                _ => assert!(TAGS.contains(&format!(" {tag} ")), "{tag}"),
            }
            if tag == "EXT-X-TARGETDURATION" {
                target = value.parse().unwrap();
            } else if tag == "EXTINF" {
                next = Some(ObjectKind::MediaSegment);
                let duration = value.strip_suffix(',').unwrap();
                let micros: u64 = duration.replace('.', "").parse().unwrap();
                assert!((micros + 500_000) / 1_000_000 <= target, "{line}");
                durations.push(duration);
            }
        }
        durations
    }
}

/// A sample as a player gets it. Times are in ticks of its track.
#[derive(Clone, PartialEq)]
struct Played {
    bytes: Vec<u8>,
    decoded: i64,
    ticks: u32,
    shift: u32,
    sync: bool,
}

/// The samples of a track in a media segment, at the times it states itself.
fn fragment(segment: &[u8], track: u32) -> Vec<Played> {
    let mut found = Vec::new();
    // Offsets count from the `moof`, after the box that names the original.
    let (_, segment) = segment.split_at(41);
    for traf in Node::file(segment).at("moof").kids.iter_mut().skip(1) {
        if word(&traf.at("tfhd").data, 4) != track {
            continue;
        }
        // Times have 64 bits, and each sample
        // states its duration, size, flags and shift.
        assert_eq!(word(&traf.at("tfhd").data, 0), 0x2_0000);
        assert_eq!(word(&traf.at("tfdt").data, 0), 0x0100_0000);
        let mut decoded = i64::from_be_bytes(traf.at("tfdt").data[4..].try_into().unwrap());
        let trun = &traf.at("trun").data;
        assert_eq!(word(trun, 0), 0xF01);
        assert_eq!(word(trun, 4) as usize, trun[12..].len() / 16);
        let mut at = word(trun, 8) as usize;
        for row in trun[12..].chunks(16) {
            let [ticks, size, flags, shift] = [0, 4, 8, 12].map(|field| word(row, field));
            let bytes = segment[at..at + size as usize].to_vec();
            let sync = flags & 0x1_0000 == 0;
            found.push(Played {
                bytes,
                decoded,
                ticks,
                shift,
                sync,
            });
            at += size as usize;
            decoded += i64::from(ticks);
        }
    }
    found
}

/// The samples of a track of a clean copy, by its tables.
fn listed(copy: &[u8], trak: &str) -> Vec<Played> {
    let stbl = Node::file(copy).at(&format!("{trak}/stbl")).clone();
    let table = |kind: &[u8; 4]| -> Option<Vec<u32>> {
        let table = stbl.kids.iter().find(|kid| kid.kind == *kind)?;
        Some(
            (8..table.data.len())
                .step_by(4)
                .map(|at| word(&table.data, at))
                .collect(),
        )
    };
    let runs = |kind| -> Option<Vec<u32>> {
        let table = table(kind)?;
        Some(
            table
                .chunks(2)
                .flat_map(|run| vec![run[1]; run[0] as usize])
                .collect(),
        )
    };
    let syncs = table(b"stss");
    let ticks = runs(b"stts").unwrap();
    let shifts = runs(b"ctts").unwrap_or(vec![0; ticks.len()]);
    let mut time = 0;
    let samples = samples(copy, trak).into_iter().zip(ticks).zip(shifts);
    let samples = (1..).zip(samples).map(|(number, ((bytes, ticks), shift))| {
        let sync = syncs.as_ref().is_none_or(|list| list.contains(&number));
        let decoded = time;
        time += i64::from(ticks);
        Played {
            bytes,
            decoded,
            ticks,
            shift,
            sync,
        }
    });
    samples.collect()
}

/// The clean copy of a fixture, played 10 times slower and with every `step`th
/// picture a sync sample, after `edit`. A picture lasts a third of a second
/// (512 of 1536 ticks), a frame of sound 1024 of 4410; the movie counts 4410.
fn slow(name: &str, step: usize, edit: Edit) -> Vec<u8> {
    slow_from(name, &(1..=30).step_by(step).collect::<Vec<_>>(), edit)
}

/// The same with the pictures of these numbers as the sync samples.
fn slow_from(name: &str, syncs: &[usize], edit: Edit) -> Vec<u8> {
    let mut file = clean(&fixture(name), |f| {
        for kid in 1..f.at("moov").kids.len() {
            slower(f.at(&format!("trak:{}/mdhd", kid - 1)));
        }
        slower(f.at("mvhd"));
    });
    refresh(&mut file, syncs);
    clean(&file, edit)
}

fn slower(times: &mut Node) {
    times.put(12, word(&times.data, 12) / 10);
}

/// Sets how long a track waits, and where it then starts.
fn edit(file: &mut Node, trak: &str, wait: u32, start: u32) {
    let one = 1 << 16;
    file.at(&format!("{trak}/elst")).data = match wait {
        0 => words(&[0, 1, 44_100, start, one]),
        _ => words(&[0, 2, wait, u32::MAX, one, 44_100, start, one]),
    };
}

/// The label, the fixture, how many pictures from one sync sample to the next,
/// the edit; the seconds each segment plays and where the player starts.
#[rustfmt::skip]
const CASES: &[(&str, &str, usize, Edit, &str, &str)] = &[
    ("a sync sample every second", "good.mp4", 3, |_| (), "6.000000 4.000000", ""),
    ("one every 4 s", "no_audio.mp4", 12, |_| (), "4.000000 6.000000", ""),
    ("one alone", "rotated.mp4", 30, |_| (), "10.000000", ""),
    ("6.2 s, which count as 6", "no_audio.mp4", 3, |f| f.at("mdhd").put(12, 1480), "6.227027 3.805405", ""),
    ("video that waits", "good.mp4", 3, |f| edit(f, "trak", 2646, 1024), "5.600000 5.000000", ""),
    ("sound that waits", "good.mp4", 3, |f| edit(f, "trak:1", 2646, 1024), "6.000000 4.000000", ""),
    ("pictures before the start", "good.mp4", 3, |f| edit(f, "trak", 0, 1024 + 384), "6.000000 4.000000", "0.250000"),
    ("both", "good.mp4", 3, |f| edit(f, "trak", 441, 1024 + 384), "6.000000 4.000000", "0.150000"),
    ("nothing to skip", "good.mp4", 3, |f| { f.at("stbl").remove(b"ctts"); edit(f, "trak", 0, 0); edit(f, "trak:1", 0, 0); }, "6.000000 4.000000", ""),
];

#[rustfmt::skip]
#[test]
fn the_segments_play_the_samples_of_the_source_at_their_times() {
    for (label, name, step, edit, durations, start) in CASES {
        let copy = slow(name, *step, *edit);
        let package = Package::new(&copy);
        package.checked(ObjectKind::MultivariantPlaylist);
        assert_eq!(package.checked(ObjectKind::MediaPlaylist).join(" "), *durations, "{label}");
        let tag = "#EXT-X-START:TIME-OFFSET=";
        let mut lines = package.text(ObjectKind::MediaPlaylist).lines();
        let found = lines.find_map(|line| line.strip_prefix(tag)?.strip_suffix(",PRECISE=YES"));
        assert_eq!(found.unwrap_or(""), *start, "{label}");

        let mut source = Node::file(&copy);
        let mut init = Node::file(package.all(ObjectKind::InitialisationSegment)[0]);
        let movie = i64::from(word(&source.at("mvhd").data, 12));
        let (mut firsts, mut moved) = (Vec::new(), Vec::new());
        let tracks = source.at("moov").kids.len() - 1;
        for (number, trak) in (1..).zip(["trak:0", "trak:1"]).take(tracks) {
            // A fragmented file states no duration here.
            source.at(&format!("{trak}/tkhd")).put(20, 0);
            for path in ["tkhd", "hdlr", "stsd"] {
                let [a, b] = [&mut source, &mut init].map(|f| f.at(&format!("{trak}/{path}")).clone());
                assert!(a == b, "{label}: {trak}/{path}");
            }
            let clock = i64::from(word(&init.at(&format!("{trak}/mdhd")).data, 12));
            let expected = listed(&copy, trak);
            let segments = package.all(ObjectKind::MediaSegment);
            let segments: Vec<_> = segments.iter().map(|segment| fragment(segment, number)).collect();
            let played = segments.concat();
            let by = played[0].decoded - expected[0].decoded;
            let back = played.iter().map(|sample| Played { decoded: sample.decoded - by, ..sample.clone() });
            assert!(back.eq(expected), "{label}: {trak}");
            // Without the edit list, the times themselves say when it starts.
            let elst = &source.at(&format!("{trak}/elst")).data;
            let wait = if word(elst, 4) == 2 { i64::from(word(elst, 8)) * clock / movie } else { 0 };
            moved.push((by + i64::from(word(elst, elst.len() - 8)) - wait, clock));

            let shown = |sample: &Played| sample.decoded + i64::from(sample.shift);
            if number == 1 {
                assert!(segments.iter().all(|samples| samples[0].sync), "{label}");
                firsts = segments.iter().map(|samples| (shown(&samples[0]), clock)).collect();
            }
            // Sound lies in the segment of the pictures it is heard with.
            for (pair, (first, per_second)) in segments.windows(2).zip(firsts.iter().skip(1)) {
                let [before, after] = [pair[0].last().unwrap(), &pair[1][0]].map(|s| shown(s) * per_second);
                assert!(number == 1 || before < first * clock && first * clock <= after, "{label}");
            }
        }
        // Both tracks move by the same number of whole seconds.
        let seconds = moved[0].0 / moved[0].1;
        assert!(moved.iter().all(|(ticks, clock)| *ticks == seconds * clock), "{label}: {moved:?}");
        assert!(!init.at("moov/trak").kids.iter().any(|kid| kid.kind == *b"edts"), "{label}");
    }
}

#[test]
fn the_playlists_and_through_their_ids_every_byte_stay_the_same() {
    let copy = slow("rotated.mp4", 3, |f| f.at("pasp").data = words(&[3, 2]));
    let turned = Package::new(&copy);
    let shown = describe(&copy).map(|desc| (desc.display_width, desc.display_height));
    assert_eq!(shown, Ok((320, 360)));
    let expected = "\
#EXTM3U
#EXT-X-VERSION:6
#EXT-X-INDEPENDENT-SEGMENTS
#EXT-X-STREAM-INF:BANDWIDTH=13640,AVERAGE-BANDWIDTH=12334,CODECS=\"avc1.64000d,mp4a.40.2\",RESOLUTION=320x360,CLOSED-CAPTIONS=NONE
01000000000000000000000000000000000000000000000000c205b561880afea7
";
    assert_eq!(turned.text(ObjectKind::MultivariantPlaylist), expected);
    let expected = "\
#EXTM3U
#EXT-X-VERSION:6
#EXT-X-INDEPENDENT-SEGMENTS
#EXT-X-TARGETDURATION:6
#EXT-X-PLAYLIST-TYPE:VOD
#EXT-X-MAP:URI=\"01000000000000000000000000000000000000000000000000d29a912f54985896\"
#EXTINF:6.000000,
01000000000000000000000000000000000000000000000000be6659c75a786853
#EXTINF:4.000000,
01000000000000000000000000000000000000000000000000375484d2d615d6d7
#EXT-X-ENDLIST
";
    assert_eq!(turned.text(ObjectKind::MediaPlaylist), expected);
    // The last segment is large and too short to be the peak alone. With the
    // one before it, it lasts within one and a half target durations, or longer.
    let cases: [(usize, Edit, &str); 2] = [
        (29, |_| (), "BANDWIDTH=8935,AVERAGE-BANDWIDTH=8935,"),
        (
            21,
            |f| f.at("mdhd").put(12, 1678),
            "BANDWIDTH=9597,AVERAGE-BANDWIDTH=9597,",
        ),
    ];
    for (step, edit, rates) in cases {
        let silent = slow("no_audio.mp4", step, edit);
        let silent = Package::new(&resampled(&silent, |number, sample| {
            if number == step + 1 {
                unit(&[0x65; 4000])
            } else {
                sample.to_vec()
            }
        }));
        let playlist = silent.text(ObjectKind::MultivariantPlaylist);
        assert!(playlist.contains(rates), "{playlist}");
    }
}

#[test]
fn sound_alone_streams_in_segments_of_half_a_minute() {
    // 48 frames of 1024 ticks, 480 a second in place of 48,000.
    let source = edited(&fixture("sound.m4a"), |f| {
        f.at("trak").remove(b"edts");
        for times in ["mvhd", "mdhd"] {
            let clock = word(&f.at(times).data, 12) / 100;
            f.at(times).put(12, clock);
        }
    });
    let mut copy = Vec::new();
    audio::clean_copy(&source, &mut copy).unwrap();
    let package = Package::of_sound(&copy);
    let segments = package.all(ObjectKind::MediaSegment);
    let segments: Vec<_> = segments.iter().map(|bytes| fragment(bytes, 1)).collect();
    let mut played = segments.concat();
    let zero = played[0].decoded;
    played.iter_mut().for_each(|frame| frame.decoded -= zero);
    assert!(played == listed(&copy, "trak"));
    let durations = package.checked(ObjectKind::MediaPlaylist).join(" ");
    assert_eq!(durations, "29.866666 29.866667 29.866667 12.800000");
    package.checked(ObjectKind::MultivariantPlaylist);
    let playlist = package.text(ObjectKind::MultivariantPlaylist);
    let rendition = "#EXT-X-STREAM-INF:BANDWIDTH=783,AVERAGE-BANDWIDTH=682,CODECS=\"mp4a.40.2\"";
    assert_eq!(playlist.lines().nth(3), Some(rendition));
}

#[test]
fn two_originals_share_no_object() {
    let file = slow("good.mp4", 3, |_| ());
    let [one, other] = [[1; 33], [2; 33]].map(|original| Package::of(&file, &original));
    for (id, kind, _) in &one.0 {
        assert!(other.0.iter().all(|object| object.0 != *id), "{kind:?}");
    }
}

/// Repackages a file and says how many objects came of it, and the size of the
/// largest.
fn counted(file: &[u8], seconds: u32) -> (Result<(), Refusal>, usize, u64) {
    let (mut count, mut largest) = (0, 0);
    let result = repackage(file, &ORIGINAL, seconds, |object| {
        (count, largest) = (count + 1, object.size().max(largest));
        Ok([1; 33])
    });
    (result.map(drop), count, largest)
}

#[test]
fn a_file_that_does_not_fit_is_refused_before_the_first_object() {
    let too_large = Refusal::OverLimit(Limit::SyncGap);
    // Eleven seconds, or the bitrate is too high.
    let base = slow("no_audio.mp4", 3, |f| {
        f.at("mdhd").put(12, 1400);
        edit(f, "trak", 0, 1024);
    });
    // The first three pictures and their boxes fill a segment, so the next
    // three do not join them.
    let room = MAX_SEGMENT_BYTES as usize - (137 + 3 * 16);
    let rest: usize = samples(&base, "trak")[1..3].iter().map(Vec::len).sum();
    let sized = |more: usize| {
        resampled(&base, |number, sample| match number {
            1 => unit(&[vec![0x65], vec![1; room - rest - 5 + more]].concat()),
            _ => sample.to_vec(),
        })
    };
    let most = counted(&sized(0), POST_MAX_DURATION_SECS);
    assert_eq!(most, (Ok(()), 6, MAX_SEGMENT_BYTES));
    let file = sized(1);
    let refused = counted(&file, POST_MAX_DURATION_SECS);
    assert_eq!(refused, (Err(too_large.clone()), 0, 0));
    // The device learns it before the upload.
    assert_eq!(copied(&file).map(drop), Err(too_large));

    // One sync sample every 7 seconds.
    let long = |n: u32| {
        let source = edited(&fixture("no_audio.mp4"), |f| {
            f.at("stbl").remove(b"ctts");
            f.at("trak").remove(b"edts");
            f.at("mdhd").data = words(&[0, 0, 0, 1, 7 * n, 0x55C4_0000]);
            f.at("mvhd").data[12..20].copy_from_slice(&words(&[1, 7 * n]));
            f.at("tkhd").put(20, 7 * n);
            f.at("stts").data = words(&[0, 1, n, 7]);
            f.at("stsz").data = words(&[0, 6, n]);
            f.at("stsc").data = words(&[0, 1, 1, n, 1]);
            f.at("stco").data.truncate(12);
            f.at("stco").put(4, 1);
            f.at("mdat").data = unit(&[0x65, 1]).repeat(n as usize);
        });
        let mut copy = Vec::new();
        clean_copy(&source, u32::MAX, &mut copy).map(|_| copy)
    };
    let segments = MAX_OBJECTS as u32 - 3;
    let (result, count, _) = counted(&long(segments).unwrap(), u32::MAX);
    assert_eq!((result, count), (Ok(()), MAX_OBJECTS));
    assert_eq!(long(segments + 1), Err(Refusal::OverLimit(Limit::Segments)));

    let recording = fixture("good.mp4");
    let refused = counted(&recording, POST_MAX_DURATION_SECS);
    assert_eq!(refused, (Err(Refusal::NotACleanCopy), 0, 0));
}

#[test]
fn an_error_of_the_store_ends_the_call() {
    let file = slow("good.mp4", 3, |_| ());
    let mut calls = 0;
    let result = repackage(&file, &ORIGINAL, POST_MAX_DURATION_SECS, |_| {
        calls += 1;
        Err(std::io::Error::other("the storage is full"))
    });
    assert_eq!(
        (result, calls),
        (Err(Refusal::Io("the storage is full".into())), 1)
    );
}

/// Pictures of a third of a second, 160x120, ten seconds long and with key
/// pictures at 0 and 6 seconds, as the program that converts returns them.
fn converted(edit: Edit) -> Vec<u8> {
    clean(&fixture("rendition.mp4"), edit)
}

fn asked(pictures: &[u8]) -> Rendition<'_, [u8]> {
    Rendition {
        pictures,
        width: 160,
        height: 120,
        max_bitrate_bps: 750_000,
    }
}

/// A silent video whose pictures are shown when they are decoded, from 0 on.
const PLAIN: Edit = |f| {
    f.at("stbl").remove(b"ctts");
    edit(f, "trak", 0, 0);
};

#[test]
fn a_rendition_plays_its_pictures_with_the_sound_and_at_the_times_of_the_original() {
    #[rustfmt::skip]
    let cases = [
        ("in step", slow("good.mp4", 3, |_| ())),
        // Its first picture is the earliest there can be. That of the
        // rendition is decoded two thirds of a second before it is shown.
        ("nearly a second before the start, and no delay", slow("no_audio.mp4", 3, |f| {
            f.at("stbl").remove(b"ctts");
            edit(f, "trak", 0, 1535);
        })),
        ("pictures before the start, after a wait",
            slow("good.mp4", 3, |f| edit(f, "trak", 441, 1024 + 384))),
    ];
    let pictures = converted(|_| ());
    for (label, original) in cases {
        // Counted from the first picture in the file, shown or not.
        assert_eq!(cuts(&original, 60), Ok(vec![6_000_000]), "{label}");
        let package = Package::with(&original, &[asked(&pictures)]).unwrap();
        package.checked(ObjectKind::MultivariantPlaylist);
        let [small, large, _] = &package.versions()[..] else {
            panic!("{label}");
        };
        // The original's own objects are those it has without a rendition.
        assert!(*large == Package::new(&original).versions()[0], "{label}");
        // The same durations and the same start, so one time axis.
        let times = |version: &Package| -> Vec<String> {
            version.checked(ObjectKind::MediaPlaylist);
            let lines = version.text(ObjectKind::MediaPlaylist).lines();
            let lines = lines.filter(|line| line.starts_with('#') && !line.contains("MAP"));
            lines.map(String::from).collect()
        };
        assert_eq!(times(small), times(large), "{label}");

        let segments = |version: &Package, track| -> Vec<Vec<Played>> {
            let segments = version.all(ObjectKind::MediaSegment).into_iter();
            segments.map(|bytes| fragment(bytes, track)).collect()
        };
        assert!(segments(small, 2) == segments(large, 2), "{label}: sound");
        let played = segments(small, 1).concat();
        let source = listed(&pictures, "trak");
        assert!(
            played
                .iter()
                .map(|s| (&s.bytes, s.ticks, s.sync))
                .eq(source.iter().map(|s| (&s.bytes, s.ticks, s.sync))),
            "{label}"
        );
        // When a picture is shown, in microseconds. Every picture is moved by
        // the same time.
        let shown = |s: &Played, clock: i64| (s.decoded + i64::from(s.shift)) * 1_000_000 / clock;
        let moved = |(a, b): (&Played, &Played)| shown(a, 12_288) - shown(b, 12_288);
        let by: Vec<_> = played.iter().zip(&source).map(moved).collect();
        assert!(
            by.iter().all(|now| now.abs_diff(by[0]) <= 1),
            "{label}: {by:?}"
        );
        for (number, (ours, theirs)) in segments(small, 1)
            .iter()
            .zip(segments(large, 1))
            .enumerate()
        {
            let theirs = shown(&theirs[0], 1536);
            assert!(ours[0].sync, "{label}");
            // Two clocks round.
            assert!(
                shown(&ours[0], 12_288).abs_diff(theirs) < 1000,
                "{label}: {number}"
            );
        }
    }
}

#[test]
fn a_player_chooses_between_the_renditions_in_their_order_and_the_original() {
    let original = slow("good.mp4", 3, |_| ());
    let one = converted(|_| ());
    let other = converted(|f| f.at("elst").put(8, 9_666));
    let package = Package::with(&original, &[asked(&one), asked(&other)]).unwrap();
    let ids: Vec<_> = package
        .0
        .iter()
        .filter(|object| object.1 == ObjectKind::MediaPlaylist)
        .map(|object| object.0.as_str())
        .collect();
    let expected = format!(
        "\
#EXTM3U
#EXT-X-VERSION:6
#EXT-X-INDEPENDENT-SEGMENTS
#EXT-X-STREAM-INF:BANDWIDTH=25128,AVERAGE-BANDWIDTH=23616,CODECS=\"avc1.4d400a,mp4a.40.2\",RESOLUTION=160x120,CLOSED-CAPTIONS=NONE
{}
#EXT-X-STREAM-INF:BANDWIDTH=24212,AVERAGE-BANDWIDTH=23249,CODECS=\"avc1.4d400a,mp4a.40.2\",RESOLUTION=160x120,CLOSED-CAPTIONS=NONE
{}
#EXT-X-STREAM-INF:BANDWIDTH=14787,AVERAGE-BANDWIDTH=13031,CODECS=\"avc1.64001f,mp4a.40.2\",RESOLUTION=320x240,CLOSED-CAPTIONS=NONE
{}
",
        ids[0], ids[1], ids[2]
    );
    assert_eq!(package.text(ObjectKind::MultivariantPlaylist), expected);
}

fn within(seconds: u32, original: &[u8], rendition: Rendition<'_, [u8]>) -> Result<(), Refusal> {
    let mut count = 0;
    let result = repackage_with(original, &ORIGINAL, seconds, &[rendition], |_| {
        count += 1;
        Ok([1; 33])
    });
    assert_eq!(result.is_err(), count == 0);
    result.map(drop)
}

fn tried(original: &[u8], rendition: Rendition<'_, [u8]>) -> Result<(), Refusal> {
    within(60, original, rendition)
}

#[test]
fn a_rendition_that_is_not_as_asked_is_refused_before_the_first_object() {
    let original = slow("good.mp4", 3, |_| ());
    let no = |why| Err(Refusal::NotAsAsked(why));
    let size = no("it has another size, or is turned or stretched");
    let codec = no("it is not H.264 Main at level 3.1 or below");
    let length = no("it is not as long as the original");
    #[rustfmt::skip]
    let cases: [(&str, Edit, Result<(), Refusal>); 10] = [
        ("one picture shorter", |f| f.at("elst").put(8, 9_666), Ok(())),
        ("more than one shorter", |f| f.at("mdhd").put(12, 12_720), length.clone()),
        ("a last picture of three seconds", |f| {
            timed(f, &[29, 4096, 1, 3 * 12_288]);
            f.at("stbl").remove(b"ctts");
        }, length.clone()),
        // Thirteen seconds of decoding, of which it shows nothing in the first
        // three, and then a picture each third of a second.
        ("three seconds late", |f| {
            timed(f, &[30, 5325]);
            let shifts = (0..30).flat_map(|n| [1, 3 * 12_288 - n * (5325 - 4096)]);
            f.at("ctts").data = words(&[0, 30].into_iter().chain(shifts).collect::<Vec<_>>());
        }, no("its first picture is shown too late")),
        ("upside down", |f| {
            let one = 1u32 << 16;
            let turned = [one.wrapping_neg(), 0, 0, 0, one.wrapping_neg(), 0, 0, 0, 1 << 30];
            f.at("tkhd").data[40..76].copy_from_slice(&words(&turned));
        }, size.clone()),
        ("stretched", |f| f.at("pasp").data = words(&[3, 2]), size.clone()),
        ("level 3.1", |f| level(f, 31), Ok(())),
        ("level 3.2", |f| level(f, 32), codec.clone()),
        ("30 pictures a second", |f| faster(f, 10), length),
        ("33 pictures a second", |f| faster(f, 11), no("it has more than 30 pictures a second")),
    ];
    for (label, edit, expected) in cases {
        assert_eq!(
            tried(&original, asked(&converted(edit))),
            expected,
            "{label}"
        );
    }

    let pictures = converted(|_| ());
    let wide = Rendition {
        width: 162,
        ..asked(&pictures)
    };
    assert_eq!(tried(&original, wide), size);
    // Shown at the size asked for, by pixels that are not square.
    let stretched = converted(|f| f.at("pasp").data = words(&[3, 2]));
    let shown = Rendition {
        width: 240,
        ..asked(&stretched)
    };
    assert_eq!(tried(&original, shown), size);
    let same = |pictures| Rendition {
        width: 320,
        height: 240,
        ..asked(pictures)
    };
    assert_eq!(tried(&original, same(&original)), no("it holds sound"));
    assert_eq!(
        tried(&original, same(&slow("no_audio.mp4", 3, |_| ()))),
        codec
    );
    let raw = fixture("rendition.mp4");
    assert_eq!(
        tried(&original, asked(&raw)),
        Err(Refusal::NonAllowlistBoxes)
    );

    // The first segment lasts six seconds, and the buffer holds two more, so
    // the rate is its size in bytes.
    let first: usize = samples(&pictures, "trak")[..18].iter().map(Vec::len).sum();
    let at = |max_bitrate_bps| Rendition {
        max_bitrate_bps,
        ..asked(&pictures)
    };
    assert_eq!(tried(&original, at(first as u64)), Ok(()));
    let over = no("it is over the highest bit rate");
    assert_eq!(tried(&original, at(first as u64 - 1)), over);

    // Ten seconds are the limit, and the rendition is a picture longer.
    let longer = converted(|f| f.at("mdhd").put(12, 11_900));
    let original_of_ten = slow("no_audio.mp4", 3, PLAIN);
    assert_eq!(within(10, &original_of_ten, asked(&longer)), Ok(()));

    // The rendition can start again at six seconds, its nineteenth picture.
    let far = no("no key picture where a segment starts");
    for (cut, expected) in [(17, &far), (18, &Ok(())), (20, &Ok(())), (21, &far)] {
        let original = slow_from("no_audio.mp4", &[1, cut], PLAIN);
        assert_eq!(tried(&original, asked(&pictures)), *expected, "{cut}");
    }
    // That picture lasts until after the cut at eight seconds, two later.
    let long = converted(|f| {
        f.at("stbl").remove(b"ctts");
        timed(f, &[18, 4096, 1, 3 * 12_288, 11, 1117]);
    });
    let original = slow_from("no_audio.mp4", &[1, 25], PLAIN);
    assert_eq!(tried(&original, asked(&long)), far);
}

#[test]
fn a_segment_of_a_rendition_has_the_limit_of_every_segment() {
    // One segment of fifteen seconds, in which the rendition has two groups of
    // pictures that fit alone.
    let slower: Edit = |f| {
        for times in ["mvhd", "mdhd"] {
            let times = f.at(times);
            times.put(12, word(&times.data, 12) * 2 / 3);
        }
    };
    let original = clean(&slow_from("no_audio.mp4", &[1], PLAIN), slower);
    let pictures = converted(slower);
    let sized = |bytes: usize| {
        resampled(&pictures, |number, sample| match number {
            1 | 19 => unit(&vec![0x65; bytes]),
            _ => sample.to_vec(),
        })
    };
    let most = MAX_SEGMENT_BYTES as usize / 2;
    for (bytes, expected) in [
        (most - 20_000, Ok(())),
        (most, Err(Refusal::OverLimit(Limit::SyncGap))),
    ] {
        let pictures = sized(bytes);
        let rendition = Rendition {
            max_bitrate_bps: 25_000_000,
            ..asked(&pictures)
        };
        assert_eq!(tried(&original, rendition), expected);
    }
}

/// Gives the pictures of a converted file these numbers and durations, and
/// lets it play all of them from 0 on.
fn timed(file: &mut Node, runs: &[u32]) {
    let ticks = runs.chunks(2).map(|run| run[0] * run[1]).sum();
    let millis = ticks / 12_288 * 1000;
    let count = runs.len() as u32 / 2;
    file.at("stts").data = [words(&[0, count]), words(runs)].concat();
    file.at("elst").data = words(&[0, 1, millis, 0, 1 << 16]);
    file.at("mdhd").put(16, ticks);
    file.at("mvhd").put(16, millis);
    file.at("tkhd").put(20, millis);
}

fn level(file: &mut Node, level: u8) {
    // In `avcC`, and in the parameter set after its length and type.
    let avcc = &mut file.at("avcC").data;
    (avcc[3], avcc[11]) = (level, level);
}

fn faster(file: &mut Node, by: u32) {
    for times in ["mvhd", "mdhd"] {
        let times = file.at(times);
        times.put(12, word(&times.data, 12) * by);
    }
}

#[test]
fn all_versions_together_fit_into_one_derivation() {
    let original = slow("good.mp4", 3, |_| ());
    let pictures = converted(|_| ());
    // Two segments, their start and their list for each version, and the
    // multivariant playlist.
    let counted = |renditions: usize| {
        let version = || Rendition {
            pictures: &pictures as &dyn VideoInput,
            width: 160,
            height: 120,
            max_bitrate_bps: 750_000,
        };
        let versions: Vec<_> = (0..renditions).map(|_| version()).collect();
        let (mut count, input) = (0, &original as &dyn VideoInput);
        let result = repackage_with(input, &ORIGINAL, 60, &versions, |_| {
            count += 1;
            Ok([1; 33])
        });
        (result.map(drop), count)
    };
    assert_eq!(counted(510), (Ok(()), 2045));
    let too_many = Refusal::OverLimit(Limit::Segments);
    assert_eq!(counted(511), (Err(too_many), 0));
}
