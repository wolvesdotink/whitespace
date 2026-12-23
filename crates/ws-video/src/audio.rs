//! The entry points for a file of sound alone: AAC-LC in MP4, as in an `.m4a`.
//!
//! They do what the functions of the same names at the root of the crate do
//! for a video, by the same reader and the same writer, and share its limits
//! but the one on the duration: `moov` bounds how much sound a file holds. A
//! track of pictures is one of another kind here, which [`clean_copy`] leaves
//! out and [`inspect`] refuses.

use std::ops::Range;

use crate::parse::{Codec, Medium, Sample, parse_file};
use crate::segments::{self, Version};
use crate::{AudioInfo, Object, Refusal, VideoInput, judge, write_copy};

/// No limit on the duration: [`crate::MAX_MOOV_BYTES`] is reached long before.
const ANY_DURATION: u32 = u32::MAX;

/// What the parser found in an audio file.
///
/// Plain data with no borrowed references into the input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioDesc {
    /// Sample rate and channels.
    pub sound: AudioInfo,
    /// Duration of the track (stts delta sum) in its own timescale.
    pub duration_ticks: u64,
    /// Timescale of the track (ticks per second, from mdhd).
    pub timescale: u32,
    /// Four-character types of boxes or tracks outside the allowlist,
    /// at most 64, without duplicates.
    pub non_allowlist_boxes: Vec<[u8; 4]>,
    /// Number of audio tracks beyond the first.
    pub extra_audio_tracks: u32,
    /// Number of tracks that are not audio.
    pub disallowed_tracks: u32,
}

/// Read the box tree and return a description of the sound that includes any
/// box types outside the allowlist, as [`crate::describe`] does.
pub fn describe(input: &(impl VideoInput + ?Sized)) -> Result<AudioDesc, Refusal> {
    parse_file(input, Medium::Audio)?.audio()
}

/// Write a new MP4 that holds the sound of `input` and nothing else, with the
/// promises of [`crate::clean_copy`]: names, comments, covers and chapters are
/// not in it.
pub fn clean_copy(
    input: &(impl VideoInput + ?Sized),
    out: &mut (impl std::io::Write + ?Sized),
) -> Result<AudioDesc, Refusal> {
    write_copy(input, Medium::Audio, ANY_DURATION, out)?.audio()
}

/// Refuse a file that the hub must not store and serve as audio: one that
/// [`clean_copy`] did not write, or that exceeds a limit.
pub fn inspect(input: &(impl VideoInput + ?Sized)) -> Result<AudioDesc, Refusal> {
    judge(input, Medium::Audio, ANY_DURATION)?.0.audio()
}

/// What a decoder needs of a file that [`inspect`] accepts: the kind of its
/// sound, and where in `input` each frame lies, in order.
pub fn frames(input: &(impl VideoInput + ?Sized)) -> Result<(AudioInfo, Vec<Range<u64>>), Refusal> {
    let track = parse_file(input, Medium::Audio)?.movie.main;
    let Codec::Sound(sound) = track.codec else {
        return Err(Refusal::NoAudioTrack);
    };
    Ok((
        sound.info,
        track.samples.iter().map(Sample::source).collect(),
    ))
}

/// Write the objects a player streams the sound from, as [`crate::repackage`]
/// does for a video, with media segments of about 30 seconds.
pub fn repackage<I: VideoInput + ?Sized>(
    input: &I,
    original: &[u8; 33],
    store: impl FnMut(&Object<'_, I>) -> std::io::Result<[u8; 33]>,
) -> Result<AudioDesc, Refusal> {
    let (parsed, cut) = judge(input, Medium::Audio, ANY_DURATION)?;
    let version = Version {
        movie: &parsed.movie,
        cut: &cut,
        inputs: [input, input],
    };
    segments::write(original, &[version], store)?;
    parsed.audio()
}
