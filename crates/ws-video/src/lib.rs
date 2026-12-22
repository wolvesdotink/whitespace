//! Reads untrusted MP4 and QuickTime files for the Whitespace hub, writes the
//! clean copy a device uploads, and repackages it for streaming.
//!
//! The crate answers either a description of the file or a refusal with a
//! code. It decodes no frame and nothing calls it yet.
//!
//! # Four entry points
//!
//! [`describe`] reads the box tree and returns a [`VideoDesc`] that includes
//! the box types outside the allowlist. The client core uses it to understand
//! a phone's recording.
//!
//! [`clean_copy`] writes a new MP4 from the boxes and fields the parser
//! knows. The client core uploads that file and no other.
//!
//! [`inspect`] is [`describe`] and then the rules for a file that is stored
//! and served as it is: it is a clean copy, byte by byte up to its samples
//! and unit by unit in those of the video, its durations agree, and it is
//! within the limits. The hub uses it.
//!
//! [`repackage`] is [`inspect`] and then the segments and playlists that a
//! player streams. The hub stores and signs them.
//!
//! # Bound on bytes read
//!
//! The parser reads through [`VideoInput`]: the header of each box of the
//! file, at most 256 of them, and one `moov` of at most [`MAX_MOOV_BYTES`].
//! `inspect` reads up to the samples a second time, and then in the video
//! samples what lies between the slices. Only `clean_copy` and `repackage`
//! read all of `mdat`, through a buffer of fixed size. The README gives the
//! bounds.

// Bytes from strangers reach this crate. In code outside tests, no index,
// slice, arithmetic, cast or call in the lists of clippy.toml may panic or
// wrap: use get, checked_*, try_from and iterators. See docs/engineering.md,
// "Types that refuse wrong states".
#![cfg_attr(
    not(test),
    warn(
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::string_slice,
        clippy::disallowed_methods,
        clippy::disallowed_macros
    )
)]
#![forbid(unsafe_code)]

mod copy;
mod error;
mod moov;
mod parse;
mod playlist;
mod segments;
mod units;

pub use error::{Limit, Refusal};
pub use segments::{Object, ObjectKind};

/// The moov box is read into memory whole; a larger one is refused.
pub const MAX_MOOV_BYTES: usize = 4 * 1024 * 1024;

/// The largest file the hub accepts (1 GiB).
pub const MAX_FILE_BYTES: u64 = 1_073_741_824;

/// The longest video for a post, in seconds.
pub const POST_MAX_DURATION_SECS: u32 = 600;

/// The longest video for a story, in seconds.
pub const STORY_MAX_DURATION_SECS: u32 = 60;

/// The highest average bitrate the hub accepts, in bits per second.
pub const MAX_BITRATE_BPS: u64 = 25_000_000;

/// The largest segment in bytes (storage section 7.2). A segment starts at a
/// sync sample, so the bytes up to the next one must fit.
pub const MAX_SEGMENT_BYTES: u64 = 32 * 1024 * 1024;

/// The most objects a video becomes (storage section 9.2): the initialisation
/// segment, two playlists and the media segments.
pub const MAX_OBJECTS: usize = 2048;

/// The largest longer side the hub accepts.
pub const MAX_DIMENSION: u32 = 1920;

/// The largest shorter side the hub accepts.
pub const MAX_SHORT_SIDE: u32 = 1080;

/// A source of bytes for the parser.
///
/// The hub implements this over a stream from storage. The client core
/// implements it over a file on the device. Tests implement it on a byte
/// slice. The bytes must not change while a call of this crate reads them:
/// `clean_copy` reads the samples twice, and `repackage` again with each
/// [`Object::write_to`].
pub trait VideoInput {
    /// Read exactly `buf.len()` bytes starting at `offset`.
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), std::io::Error>;

    /// The total length of the file in bytes.
    fn len(&self) -> u64;

    /// Whether the file is empty.
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl VideoInput for [u8] {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), std::io::Error> {
        let start = usize::try_from(offset).map_err(|_| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "offset overflow")
        })?;
        let end = start.checked_add(buf.len()).ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::InvalidInput, "length overflow")
        })?;
        let src = self.get(start..end).ok_or_else(|| {
            std::io::Error::new(std::io::ErrorKind::UnexpectedEof, "read past end")
        })?;
        for (d, s) in buf.iter_mut().zip(src.iter()) {
            *d = *s;
        }
        Ok(())
    }

    fn len(&self) -> u64 {
        <[u8]>::len(self) as u64
    }
}

impl VideoInput for Vec<u8> {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<(), std::io::Error> {
        self.as_slice().read_at(offset, buf)
    }

    fn len(&self) -> u64 {
        <[u8]>::len(self) as u64
    }
}

/// The rotation the `tkhd` matrix describes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Rotation {
    /// No rotation (identity matrix).
    None,
    /// 90 degrees clockwise.
    Cw90,
    /// 180 degrees.
    Cw180,
    /// 270 degrees clockwise (90 counter-clockwise).
    Cw270,
}

/// H.264 profile.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum H264Profile {
    /// Baseline (profile_idc 66).
    Baseline,
    /// Main (profile_idc 77).
    Main,
    /// High (profile_idc 100).
    High,
}

/// Colour description from a `colr` box of type `nclx` or `nclc`.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct ColourDesc {
    /// Colour primaries code (ISO 23091-2).
    pub primaries: u16,
    /// Transfer characteristics code.
    pub transfer: u16,
    /// Matrix coefficients code.
    pub matrix: u16,
    /// Full range flag; `None` for `nclc`, which has none.
    pub full_range: Option<bool>,
}

/// Audio parameters from the AAC-LC track.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct AudioInfo {
    /// Sample rate in Hz (from AudioSpecificConfig).
    pub sample_rate: u32,
    /// Channel count (from AudioSpecificConfig).
    pub channels: u8,
}

/// What the parser found in the file.
///
/// Plain data with no borrowed references into the input.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoDesc {
    /// Coded width in pixels (from the SPS, after cropping).
    pub coded_width: u32,
    /// Coded height in pixels (from the SPS, after cropping).
    pub coded_height: u32,
    /// Displayed width after rotation, in pixels.
    pub display_width: u32,
    /// Displayed height after rotation, in pixels.
    pub display_height: u32,
    /// Rotation from the `tkhd` matrix.
    pub rotation: Rotation,
    /// Duration of the video track (stts delta sum) in its own timescale.
    pub duration_ticks: u64,
    /// Timescale of the video track (ticks per second, from mdhd).
    pub timescale: u32,
    /// H.264 profile.
    pub profile: H264Profile,
    /// H.264 level (level_idc, from the SPS, matches avcC).
    pub level: u8,
    /// Audio track parameters, or `None` if no audio track.
    pub audio: Option<AudioInfo>,
    /// Number of video samples.
    pub sample_count: u32,
    /// Number of sync (key) samples in the video track.
    pub sync_sample_count: u32,
    /// Average bitrate in bits per second: the whole file over the shorter
    /// of the video track's `mdhd` duration and `stts` sum.
    pub average_bitrate_bps: u64,
    /// The most bytes from one sync sample up to the next, or to the end of
    /// the video track.
    pub largest_sync_gap_bytes: u64,
    /// Colour description from the `colr` box, if present.
    pub colour: Option<ColourDesc>,
    /// Four-character types of boxes or tracks outside the allowlist,
    /// at most 64, without duplicates.
    pub non_allowlist_boxes: Vec<[u8; 4]>,
    /// Number of extra video tracks beyond the first.
    pub extra_video_tracks: u32,
    /// Number of extra audio tracks beyond the first.
    pub extra_audio_tracks: u32,
    /// Number of tracks that are not video or audio.
    pub disallowed_tracks: u32,
}

/// Read the box tree and return a description that includes any box types
/// outside the allowlist. The client core uses this to understand a phone's
/// recording before it writes the clean copy.
///
/// It reads no samples: which are sync samples is what `stss` says, and the
/// sizes are those before the filter.
///
/// Returns `Err` for structurally invalid files, missing video tracks, or
/// codecs the parser cannot read (not H.264, not AAC-LC).
pub fn describe(input: &(impl VideoInput + ?Sized)) -> Result<VideoDesc, Refusal> {
    Ok(parse::parse_file(input)?.desc)
}

/// Write a new MP4 from the boxes, the fields and the samples of `input` that
/// the parser knows, and nothing else; the README lists what that is. What an
/// edit list cuts away is not in it.
///
/// [`inspect`] with the same limit accepts the copy and gives the description
/// this returns. A file whose copy it would refuse is refused before the first
/// byte is written. The same input gives the same bytes, and the copy of a
/// copy is that copy.
///
/// After an error of reading or writing, `out` may hold a part of the copy:
/// throw it away.
pub fn clean_copy(
    input: &(impl VideoInput + ?Sized),
    max_duration_secs: u32,
    out: &mut (impl std::io::Write + ?Sized),
) -> Result<VideoDesc, Refusal> {
    let mut parsed = parse::parse_file(input)?;
    one_of_each(&parsed.desc)?;
    // Before the cut, which starts at a sync sample.
    units::filter(input, &mut parsed.movie.video)?;
    let plan = copy::plan(&mut parsed.movie)?;
    let desc = check(&plan, max_duration_secs)?.desc;
    plan.write(input, out)?;
    Ok(desc)
}

/// Refuses a file with more tracks of a kind than a copy can hold.
fn one_of_each(desc: &VideoDesc) -> Result<(), Refusal> {
    if desc.extra_video_tracks > 0 {
        return Err(Refusal::MultipleVideoTracks);
    }
    if desc.extra_audio_tracks > 0 {
        return Err(Refusal::MultipleAudioTracks);
    }
    Ok(())
}

/// Read the box tree and refuse the file unless it can be stored and served
/// as it is: see the crate's documentation. The hub uses this.
///
/// `max_duration_secs` is the duration limit for this kind of upload
/// ([`POST_MAX_DURATION_SECS`] for a post, [`STORY_MAX_DURATION_SECS`]
/// for a story).
pub fn inspect(
    input: &(impl VideoInput + ?Sized),
    max_duration_secs: u32,
) -> Result<VideoDesc, Refusal> {
    Ok(judge(input, max_duration_secs)?.desc)
}

/// Write the objects a player streams the video from, without decoding or
/// encoding any of it: an initialisation segment, media segments of about six
/// seconds that start at a sync sample, a media playlist, and last the
/// multivariant playlist that names it.
///
/// It accepts what [`inspect`] accepts with the same limit and gives the same
/// description. A file it refuses is refused before the first object. The same
/// input gives the same objects.
///
/// `store` takes each object in turn and answers its content id in the binary
/// form of storage section 5.1; the playlists name the objects by its text
/// form. An error of `store` ends the call as [`Refusal::Io`], and the caller
/// gives up the objects it stored.
///
/// `original` is the content id of `input` itself, which the caller answers
/// for. Every segment holds it, so no two originals share an object, and the
/// hub can delist one with all that was made of it.
pub fn repackage<I: VideoInput + ?Sized>(
    input: &I,
    original: &[u8; 33],
    max_duration_secs: u32,
    store: impl FnMut(&Object<'_, I>) -> std::io::Result<[u8; 33]>,
) -> Result<VideoDesc, Refusal> {
    let judged = judge(input, max_duration_secs)?;
    segments::write(input, original, &judged.movie, &judged.cut, store)?;
    Ok(judged.desc)
}

/// A file within every rule.
struct Judged {
    desc: VideoDesc,
    movie: parse::Movie,
    cut: segments::Cut,
}

/// Every rule of [`inspect`].
fn judge(input: &(impl VideoInput + ?Sized), max_duration_secs: u32) -> Result<Judged, Refusal> {
    let mut judged = check(input, max_duration_secs)?;
    if units::filter(input, &mut judged.movie.video)? {
        return Err(Refusal::NotACleanCopy);
    }
    Ok(judged)
}

/// Every rule of [`inspect`] but the one for what the samples hold, of which
/// it reads nothing.
fn check(input: &(impl VideoInput + ?Sized), max_duration_secs: u32) -> Result<Judged, Refusal> {
    let file_len = input.len();
    if file_len > MAX_FILE_BYTES {
        return Err(Refusal::OverLimit(Limit::FileSize));
    }

    let parsed = parse::parse_file(input)?;
    let desc = parsed.desc;

    one_of_each(&desc)?;
    if desc.disallowed_tracks > 0 {
        return Err(Refusal::DisallowedTrack);
    }
    if !desc.non_allowlist_boxes.is_empty() {
        return Err(Refusal::NonAllowlistBoxes);
    }
    // The transfer codes of PQ and HLG.
    if desc.colour.is_some_and(|c| matches!(c.transfer, 16 | 18)) {
        return Err(Refusal::UnsupportedProfile("high dynamic range"));
    }

    let long = desc.display_width.max(desc.display_height);
    let short = desc.display_width.min(desc.display_height);
    if long > MAX_DIMENSION || short > MAX_SHORT_SIDE {
        return Err(Refusal::OverLimit(Limit::Dimensions));
    }
    let durations = &parsed.durations;
    if durations.iter().any(|d| d.exceeds(max_duration_secs)) {
        return Err(Refusal::OverLimit(Limit::Duration));
    }
    if !durations.iter().all(|d| d.agrees_with(parsed.played))
        || parsed.waits.iter().any(|wait| wait.exceeds(1))
    {
        return Err(Refusal::Malformed("the durations disagree"));
    }
    if desc.average_bitrate_bps > MAX_BITRATE_BPS {
        return Err(Refusal::OverLimit(Limit::Bitrate));
    }
    let mut movie = parsed.movie;
    let cut = segments::plan(&movie)?;
    if !copy::plan(&mut movie)?.is(input, parsed.payload_start)? {
        return Err(Refusal::NotACleanCopy);
    }
    Ok(Judged { desc, movie, cut })
}
