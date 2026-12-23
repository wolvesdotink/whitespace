//! The segments of a file: which samples each holds, when they play, and the
//! boxes before them.
//!
//! [`plan`] is a function of the parsed file alone, so a file that does not fit
//! is refused before anything is written, on the device as on the hub.

use std::io::{self, Write};

use crate::copy::{copy_bytes, rescale};
use crate::error::{Limit, Refusal};
use crate::moov::{boxed, initialisation, leaf, owner, words};
use crate::parse::{Codec, Movie, Sample};
use crate::{MAX_OBJECTS, MAX_SEGMENT_BYTES, VideoInput, playlist};

/// How long a segment of a video is at most, rounded to a second as a target
/// duration counts it, unless the next sync sample comes later.
const VIDEO_AIM_SECS: u64 = 6;

/// The same for sound alone, of which 30 seconds are about half a megabyte.
const AUDIO_AIM_SECS: u64 = 30;

/// The objects of a version that are no media segment: the initialisation
/// segment and the media playlist.
const OTHER_OBJECTS: usize = 2;

/// The bytes of the box that names the original.
const OWNER_BYTES: u64 = 41;

/// The bytes of `moof` with `mfhd` and of the header of `mdat`.
const BOX_BYTES: u64 = 32;

/// The bytes of a `traf` before the rows of its `trun`.
const TRACK_BYTES: u64 = 64;

/// The bytes of a row: duration, size, flags and composition offset.
const ROW_BYTES: u64 = 16;

pub(crate) const UNPLANNED: Refusal = Refusal::Malformed("the segments do not fit the samples");

/// What one media segment holds.
#[derive(Clone, Copy)]
pub(crate) struct Segment {
    /// How many samples of the first track, and how many of the sound of a
    /// video.
    pub counts: [usize; 2],
    /// How many bytes these have together.
    pub payload: u64,
    /// How long the playlist says it plays.
    pub micros: u64,
}

impl Segment {
    /// How many bytes lie from the start of `moof` to the samples.
    fn fragment_head(&self) -> u64 {
        self.counts.iter().fold(BOX_BYTES, |bytes, count| {
            let rows = u64::try_from(*count).unwrap_or(u64::MAX);
            let track = if *count > 0 { TRACK_BYTES } else { 0 };
            let rows = rows.saturating_mul(ROW_BYTES);
            bytes.saturating_add(track).saturating_add(rows)
        })
    }

    pub fn bytes(&self) -> u64 {
        let head = OWNER_BYTES.saturating_add(self.fragment_head());
        head.saturating_add(self.payload)
    }

    /// This segment and the next one in one, unless that is too much or
    /// longer than `aim` seconds.
    fn with(&self, next: &Self, aim: u64) -> Option<Self> {
        let ([main, sound], [more_main, more_sound]) = (self.counts, next.counts);
        let both = Self {
            counts: [
                main.saturating_add(more_main),
                sound.saturating_add(more_sound),
            ],
            payload: self.payload.saturating_add(next.payload),
            micros: self.micros.saturating_add(next.micros),
        };
        (both.bytes() <= MAX_SEGMENT_BYTES && playlist::seconds(both.micros) <= aim).then_some(both)
    }
}

/// How a file becomes segments.
pub(crate) struct Cut {
    pub segments: Vec<Segment>,
    /// How far into the first segment the edit list starts the first track.
    pub skipped_micros: u64,
    /// The time in the segments at which the first sample of each track is
    /// decoded, in ticks of the track.
    pub zeros: [u64; 2],
}

/// Puts as many groups of pictures as fit into each segment, with the sound
/// that starts while they are shown. Where sound is all there is, each frame
/// of it is a group.
pub(crate) fn plan(movie: &Movie) -> Result<Cut, Refusal> {
    let main = &movie.main;
    let sound = movie.sound.as_ref();
    let aim = match main.codec {
        Codec::Picture(_) => VIDEO_AIM_SECS,
        Codec::Sound(_) => AUDIO_AIM_SECS,
    };
    let zeros @ [main_zero, sound_zero] = zeros(movie);
    let micros = |ticks, timescale| rescale(ticks, timescale, 1_000_000, false);

    // Samples from before the edit come first, or sound that plays while the
    // video still waits.
    let shown = main.samples.iter().map(Sample::shown).min().unwrap_or(0);
    let early = i64::from(main.edit.start).saturating_sub(shown).max(0);
    let early = micros(early.unsigned_abs(), main.played.timescale);
    let late = sound.map_or(0, |sound| main.edit.wait.saturating_sub(sound.edit.wait));
    let late = micros(late, movie.timescale);

    let mut segments = Vec::<Segment>::new();
    let mut unheard = sound.map_or(&[][..], |track| &track.samples);
    let mut played = 0;
    let mut groups = main.samples.chunk_by(|_, next| !next.sync).peekable();
    while let Some(group) = groups.next() {
        let next = groups.peek().and_then(|group| group.first());
        let heard = match (next, sound) {
            (Some(next), Some(track)) => unheard.partition_point(|sample| {
                // Two times of two timescales, each times the other timescale.
                let sound = i128::from(sound_zero).saturating_add(sample.time.into());
                let picture = i128::from(main_zero).saturating_add(next.shown().into());
                sound.saturating_mul(main.played.timescale.into())
                    < picture.saturating_mul(track.played.timescale.into())
            }),
            _ => unheard.len(),
        };
        let (sound, rest) = unheard.split_at_checked(heard).ok_or(UNPLANNED)?;
        unheard = rest;
        let end = group.last().map_or(0, Sample::end).unsigned_abs();
        let end = micros(end, main.played.timescale).saturating_add(late.saturating_sub(early));
        let group = Segment {
            counts: [group.len(), sound.len()],
            payload: payload(group).saturating_add(payload(sound)),
            micros: end.saturating_sub(played),
        };
        played = end;
        if group.bytes() > MAX_SEGMENT_BYTES {
            return Err(Refusal::OverLimit(Limit::SyncGap));
        }
        if let Some(last) = segments.last_mut()
            && let Some(both) = last.with(&group, aim)
        {
            *last = both;
            continue;
        }
        // With this one there must be room for the multivariant playlist.
        if objects(segments.len().saturating_add(1)) >= MAX_OBJECTS {
            return Err(Refusal::OverLimit(Limit::Segments));
        }
        segments.push(group);
    }
    Ok(Cut {
        segments,
        skipped_micros: early.saturating_sub(late),
        zeros,
    })
}

/// Puts the edit lists into the times of the samples: each track starts so
/// much later or earlier that sound and picture are in step without them.
/// Whole seconds, which every timescale holds exactly, keep both above 0. A
/// video gets at least two: one for what its edit skips, and one because the
/// first picture of a rendition may be decoded that much before it is shown.
fn zeros(movie: &Movie) -> [u64; 2] {
    let least = match movie.main.codec {
        Codec::Picture(_) => 2,
        Codec::Sound(_) => 0,
    };
    let tracks = [Some(&movie.main), movie.sound.as_deref()];
    let times = tracks.map(|track| {
        track.map_or((0, 0, 1), |track| {
            let timescale = track.played.timescale;
            let wait = rescale(track.edit.wait, movie.timescale, timescale, false);
            (wait, u64::from(track.edit.start), timescale)
        })
    });
    let seconds = times
        .map(|(wait, start, timescale)| rescale(start.saturating_sub(wait), timescale, 1, true));
    let seconds = seconds.into_iter().fold(least, u64::max);
    times.map(|(wait, start, timescale)| {
        let moved = seconds.saturating_mul(timescale.into());
        moved.saturating_add(wait).saturating_sub(start)
    })
}

/// How many objects a version of so many segments becomes, but for the
/// multivariant playlist, which all versions share.
fn objects(segments: usize) -> usize {
    segments.saturating_add(OTHER_OBJECTS)
}

pub(crate) fn payload(samples: &[Sample]) -> u64 {
    let sizes = samples.iter().map(|sample| u64::from(sample.size));
    sizes.fold(0, u64::saturating_add)
}

/// What an [`Object`] is. In a derivation the segments have the role HLS
/// segment and media type 16, or 20 if the original is an audio file, the
/// playlists the role HLS playlist and media type 19 (storage sections 7.1 and
/// 7.2).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ObjectKind {
    /// What a decoder needs before the first media segment.
    InitialisationSegment,
    /// A few seconds of picture and sound, or of sound.
    MediaSegment,
    /// The list of the segments.
    MediaPlaylist,
    /// Where a player starts: it names each media playlist.
    MultivariantPlaylist,
}

/// An object of a repackaged file. Its samples are not in memory: each call
/// of [`Object::write_to`] reads them from their input.
pub struct Object<'a, I: ?Sized> {
    kind: ObjectKind,
    /// The bytes before the samples, or all.
    head: Vec<u8>,
    /// The samples, and where to read them.
    samples: Vec<(&'a I, &'a [Sample])>,
    size: u64,
}

impl<I: VideoInput + ?Sized> Object<'_, I> {
    /// What it is.
    pub fn kind(&self) -> ObjectKind {
        self.kind
    }

    /// How many bytes it has, at most the limit of its role.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// Writes the bytes of the object, the same ones each time.
    pub fn write_to(&self, out: &mut (impl Write + ?Sized)) -> io::Result<()> {
        out.write_all(&self.head)?;
        let mut buffer = Vec::new();
        for (input, samples) in &self.samples {
            // Samples that touch are read as one.
            for run in samples.chunk_by(|a, b| a.source().end == b.at) {
                if let Some((first, last)) = run.first().zip(run.last()) {
                    copy_bytes(*input, first.at..last.source().end, &mut buffer, out)?;
                }
            }
        }
        Ok(())
    }
}

/// What a player can choose: pictures with sound, or one of the two.
pub(crate) struct Version<'a, I: ?Sized> {
    pub movie: &'a Movie,
    pub cut: &'a Cut,
    /// Where to read the first track, and where the sound of a video.
    pub inputs: [&'a I; 2],
}

/// Gives `store` every object of these versions of the file `original`: those
/// of each version in turn, then the playlist that names them in this order.
pub(crate) fn write<'a, I: VideoInput + ?Sized>(
    original: &[u8; 33],
    versions: &[Version<'a, I>],
    mut store: impl FnMut(&Object<'_, I>) -> io::Result<[u8; 33]>,
) -> Result<(), Refusal> {
    let count = versions.iter().map(|v| objects(v.cut.segments.len()));
    if count.fold(1, usize::saturating_add) > MAX_OBJECTS {
        return Err(Refusal::OverLimit(Limit::Segments));
    }
    let mut give =
        |object: Object<'a, I>| store(&object).map_err(|error| Refusal::Io(error.to_string()));
    let whole = |kind, head: Vec<u8>| Object {
        kind,
        size: u64::try_from(head.len()).unwrap_or(u64::MAX),
        head,
        samples: Vec::new(),
    };
    let mut playlists = Vec::new();
    for Version { movie, cut, inputs } in versions {
        let start = initialisation(movie, original)?;
        let start = give(whole(ObjectKind::InitialisationSegment, start))?;
        let sound = movie.sound.as_ref();
        let mut left = [
            &movie.main.samples[..],
            sound.map_or(&[], |track| &track.samples),
        ];
        let mut ids = Vec::new();
        for (number, segment) in (1..).zip(&cut.segments) {
            let mut samples = [&[][..]; 2];
            for ((now, left), count) in samples.iter_mut().zip(&mut left).zip(segment.counts) {
                (*now, *left) = left.split_at_checked(count).ok_or(UNPLANNED)?;
            }
            ids.push(give(Object {
                kind: ObjectKind::MediaSegment,
                head: head(original, number, segment, samples, cut.zeros)?,
                samples: inputs.iter().copied().zip(samples).collect(),
                size: segment.bytes(),
            })?);
        }
        let media = playlist::media(cut, &start, &ids).into_bytes();
        playlists.push(give(whole(ObjectKind::MediaPlaylist, media))?);
    }
    let multivariant = playlist::multivariant(versions, &playlists).into_bytes();
    give(whole(ObjectKind::MultivariantPlaylist, multivariant))?;
    Ok(())
}

/// The bytes of a media segment before its samples: the box that names the
/// original, `moof` and the header of `mdat`. The video lies before the sound.
fn head(
    original: &[u8; 33],
    number: u32,
    segment: &Segment,
    samples: [&[Sample]; 2],
    zeros: [u64; 2],
) -> Result<Vec<u8>, Refusal> {
    let word = |n: u64| u32::try_from(n).map_err(|_| Refusal::OverLimit(Limit::SyncGap));
    let mut trafs = Vec::new();
    let mut offset = segment.fragment_head();
    for ((track, samples), zero) in (1..).zip(samples).zip(zeros) {
        let Some(first) = samples.first() else {
            continue;
        };
        // Offsets count from the start of the fragment.
        let tfhd = leaf(b"tfhd", &[0x0002_0000, track])?;
        let time = zero.saturating_add(first.time.unsigned_abs());
        let tfdt = boxed(b"tfdt", &[&[1, 0, 0, 0], &time.to_be_bytes()])?;
        let rows = samples.iter().flat_map(|sample| {
            // Needs no other sample; or needs one, and is no sync sample.
            let flags = if sample.sync {
                0x0200_0000
            } else {
                0x0101_0000
            };
            [
                sample.ticks,
                sample.size,
                flags,
                sample.shift.unsigned_abs(),
            ]
        });
        let rows = words(&rows.collect::<Vec<_>>());
        let count = u32::try_from(samples.len()).map_err(|_| UNPLANNED)?;
        // The offset of the samples, then the four fields of each row.
        let fields = words(&[0x0F01, count, word(offset)?]);
        let trun = boxed(b"trun", &[&fields, &rows])?;
        trafs.extend(boxed(b"traf", &[&tfhd, &tfdt, &trun])?);
        offset = offset.saturating_add(payload(samples));
    }
    let moof = boxed(b"moof", &[&leaf(b"mfhd", &[0, number])?, &trafs])?;
    let mdat = word(segment.payload.saturating_add(8))?;
    Ok([&owner(original)?[..], &moof, &mdat.to_be_bytes(), b"mdat"].concat())
}
