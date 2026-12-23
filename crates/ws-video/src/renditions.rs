//! Smaller versions of a video, which another program made of it: whether one
//! is what was asked for, and how its pictures go with the sound of the
//! original into segments that start at the same times.
//!
//! No picture is compared with the original: nothing here decodes one.

use crate::copy::rescale;
use crate::error::{Limit, Refusal};
use crate::moov::shown_size;
use crate::parse::{Codec, Medium, Movie, Sample, Track};
use crate::segments::{Cut, Segment, UNPLANNED, payload};
use crate::{H264Profile, MAX_SEGMENT_BYTES, Rotation, VideoInput, judge};

/// The highest level every phone plays: 3.1.
const MAX_LEVEL: u8 = 31;

/// The most pictures a second.
const MAX_PICTURES_PER_SECOND: u32 = 30;

/// How long the highest rate fills the buffer that the encoder may assume: so
/// much more than the rate allows may stand in a row of pictures.
const BUFFER_MICROS: u64 = 2_000_000;

/// The most that one long picture of a rendition may put it out of step.
const MAX_STEP_MICROS: u64 = 1_000_000;

/// A smaller version of a video, and what was asked for.
pub struct Rendition<'a, I: ?Sized> {
    /// The pictures alone, as [`crate::clean_copy`] writes them.
    pub pictures: &'a I,
    /// The width in pixels, as shown.
    pub width: u32,
    /// The height in pixels, as shown.
    pub height: u32,
    /// The highest bit rate, for an encoder whose buffer holds two seconds of
    /// it.
    pub max_bitrate_bps: u64,
}

impl<I: VideoInput + ?Sized> Rendition<'_, I> {
    /// Checks the file against what was asked for and against the original,
    /// of which `cut` says how it becomes segments. Returns the pictures with
    /// the sound of the original, and the cut that puts both into segments
    /// beside those of the original.
    pub(crate) fn fit(
        &self,
        original: &Movie,
        cut: &Cut,
        max_duration_secs: u32,
    ) -> Result<(Movie, Cut), Refusal> {
        // One picture may stand over the limit; the length is compared below.
        let longest = max_duration_secs.saturating_add(1);
        let (parsed, _) = judge(self.pictures, Medium::Video, longest)?;
        let mut movie = parsed.movie;
        self.is_as_asked(&movie)?;

        let counts = counts(&movie, original, cut)?;
        let mut pictures = &movie.main.samples[..];
        let mut sound = original.sound.as_ref().map_or(&[][..], |s| &s.samples);
        let mut segments = Vec::with_capacity(counts.len());
        for (count, beside) in counts.into_iter().zip(&cut.segments) {
            let heard = beside.counts[1];
            let (shown, rest) = pictures.split_at_checked(count).ok_or(UNPLANNED)?;
            let (played, silent) = sound.split_at_checked(heard).ok_or(UNPLANNED)?;
            (pictures, sound) = (rest, silent);
            let bytes = payload(shown);
            let bits = u128::from(bytes).saturating_mul(8 * 1_000_000);
            let time = beside.micros.saturating_add(BUFFER_MICROS);
            if bits > u128::from(self.max_bitrate_bps).saturating_mul(time.into()) {
                return Err(Refusal::NotAsAsked("it is over the highest bit rate"));
            }
            let segment = Segment {
                counts: [count, heard],
                payload: bytes.saturating_add(payload(played)),
                // Every playlist states the times of the original, so they
                // have one target duration and one time axis.
                micros: beside.micros,
            };
            if segment.bytes() > MAX_SEGMENT_BYTES {
                return Err(Refusal::OverLimit(Limit::SyncGap));
            }
            segments.push(segment);
        }
        let zero = start_with(&movie.main, &original.main, cut.zeros[0])?;
        movie.sound.clone_from(&original.sound);
        let cut = Cut {
            segments,
            skipped_micros: cut.skipped_micros,
            zeros: [zero, cut.zeros[1]],
        };
        Ok((movie, cut))
    }

    /// What of the file does not depend on the original.
    fn is_as_asked(&self, movie: &Movie) -> Result<(), Refusal> {
        let no = |why| Err(Refusal::NotAsAsked(why));
        let Codec::Picture(picture) = &movie.main.codec else {
            return Err(Refusal::NoVideoTrack);
        };
        if movie.sound.is_some() {
            return no("it holds sound");
        }
        let (format, size) = (&picture.format, (self.width, self.height));
        if picture.rotation != Rotation::None
            || (format.width, format.height) != size
            || shown_size(picture) != size
        {
            return no("it has another size, or is turned or stretched");
        }
        if format.profile != H264Profile::Main || format.level > MAX_LEVEL {
            return no("it is not H.264 Main at level 3.1 or below");
        }
        let clock = movie.main.played.timescale;
        let too_short = |s: &Sample| s.ticks.saturating_mul(MAX_PICTURES_PER_SECOND) < clock;
        if movie.main.samples.iter().any(too_short) {
            return no("it has more than 30 pictures a second");
        }
        Ok(())
    }
}

/// When each segment but the first starts, in microseconds from the first
/// picture the file holds, rounded down.
pub(crate) fn cuts(movie: &Movie, cut: &Cut) -> Vec<u64> {
    let shown = Shown::new(&movie.main);
    let mut next = 0usize;
    let starts = cut.segments.iter().filter_map(|segment| {
        next = next.saturating_add(segment.counts[0]);
        // None after the last segment.
        Some(shown.at(movie.main.samples.get(next)?))
    });
    starts.collect()
}

/// How many pictures of the rendition stand in each segment. Refuses it if it
/// is not as long as the original, or cannot start where a segment does.
fn counts(rendition: &Movie, original: &Movie, cut: &Cut) -> Result<Vec<usize>, Refusal> {
    let samples = &rendition.main.samples;
    let (ours, theirs) = (Shown::new(&rendition.main), Shown::new(&original.main));
    let length = |s: &Sample| ours.length(s).min(MAX_STEP_MICROS);
    let last = [ours.last, theirs.last];
    let picture = last[0].map_or(0, length);
    let picture = last[1].map_or(0, |s| theirs.length(s)).max(picture);
    if ours.lasts().abs_diff(theirs.lasts()) > picture {
        return Err(Refusal::NotAsAsked("it is not as long as the original"));
    }
    let mut counts = Vec::new();
    let (mut before, mut rest) = (0usize, samples.iter().enumerate().skip(1));
    for cut in cuts(original, cut) {
        let late = |s: &Sample| ours.at(s).saturating_add(length(s)) >= cut;
        let near = |s: &Sample| ours.at(s).abs_diff(cut) <= length(s);
        let (at, _) = rest
            .find(|(_, s)| s.sync && late(s))
            .filter(|(_, s)| near(s))
            .ok_or(Refusal::NotAsAsked("no key picture where a segment starts"))?;
        counts.push(at.saturating_sub(before));
        before = at;
    }
    counts.push(samples.len().saturating_sub(before));
    Ok(counts)
}

/// When the first sample of a rendition is decoded, so that its first picture
/// is shown when that of the original is, whose first sample is decoded at
/// `zero`. Refuses a rendition that would have to start before 0 for that.
fn start_with(rendition: &Track, original: &Track, zero: u64) -> Result<u64, Refusal> {
    let shown = zero.saturating_add(Shown::new(original).first);
    let [from, to] = [original, rendition].map(|track| track.played.timescale);
    rescale(shown, from, to, false)
        .checked_sub(Shown::new(rendition).first)
        .ok_or(Refusal::NotAsAsked("its first picture is shown too late"))
}

/// When the pictures of a track are shown, in microseconds from the first one
/// it holds, also where its edit starts later: a segment has no edit list.
struct Shown<'a> {
    track: &'a Track,
    /// When that one is shown, in ticks of the track from its first sample.
    first: u64,
    /// The one that is shown last.
    last: Option<&'a Sample>,
}

impl<'a> Shown<'a> {
    fn new(track: &'a Track) -> Self {
        let first = track.samples.iter().map(Sample::shown).min();
        let first = first.and_then(|first| u64::try_from(first).ok());
        Self {
            track,
            first: first.unwrap_or(0),
            last: track.samples.iter().max_by_key(|s| s.shown()),
        }
    }

    fn at(&self, sample: &Sample) -> u64 {
        let shown = u64::try_from(sample.shown()).unwrap_or(0);
        self.micros(shown.saturating_sub(self.first), false)
    }

    /// How long a picture lasts, rounded up.
    fn length(&self, sample: &Sample) -> u64 {
        self.micros(sample.ticks.into(), true)
    }

    /// How long all of them last.
    fn lasts(&self) -> u64 {
        let end = self
            .last
            .map_or(0, |s| s.shown().saturating_add(s.ticks.into()));
        let end = u64::try_from(end).unwrap_or(0);
        self.micros(end.saturating_sub(self.first), false)
    }

    fn micros(&self, ticks: u64, up: bool) -> u64 {
        rescale(ticks, self.track.played.timescale, 1_000_000, up)
    }
}
