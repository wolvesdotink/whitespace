//! Reads untrusted MP4 and QuickTime files for the Whitespace hub.
//!
//! The crate answers either a description of the file or a refusal with a
//! code. It writes no file, decodes no frame and nothing calls it yet.
//!
//! # Two entry points
//!
//! [`describe`] reads the box tree, parses the video and optional audio
//! track, and returns a [`VideoDesc`] that includes any box types outside
//! the allowlist. The client core uses it to understand a phone's recording
//! before it writes the clean copy.
//!
//! [`inspect`] does the same and then refuses the file if any limit is
//! exceeded or if boxes outside the allowlist are present. The hub uses it.
//!
//! Both share one reader: `inspect` is `describe` plus the limit checks.
//!
//! # Input
//!
//! The parser reads through [`VideoInput`], a trait with "read these bytes
//! at this offset" and the file's length. The media data (`mdat`) is never
//! read; only the `ftyp` box and the `moov` box (bounded by
//! [`MAX_MOOV_BYTES`]) are read into memory. Implementations for `[u8]`
//! and `Vec<u8>` are provided.
//!
//! # Bound on bytes read
//!
//! The parser reads at most [`MAX_MOOV_BYTES`] (4 MiB) plus a few
//! kilobytes of box headers. A `moov` of a ten-minute, 60-fps video with
//! one AAC-LC audio track holds sample tables of about 1.5 MiB (see the
//! README for the arithmetic), so 4 MiB covers it with margin.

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

pub mod error;
mod parse;

pub use error::{Limit, Refusal};

/// The moov box is read into memory whole; a larger one is refused.
/// A ten-minute, 60-fps video with one audio track has a moov of about
/// 1.5 MiB, so 4 MiB covers it with margin.
pub const MAX_MOOV_BYTES: usize = 4 * 1024 * 1024;

/// The largest file the hub accepts (1 GiB).
pub const MAX_FILE_BYTES: u64 = 1_073_741_824;

/// The longest video for a post, in seconds.
pub const POST_MAX_DURATION_SECS: u32 = 600;

/// The longest video for a story, in seconds.
pub const STORY_MAX_DURATION_SECS: u32 = 60;

/// The highest average bitrate the hub accepts, in bits per second.
pub const MAX_BITRATE_BPS: u64 = 25_000_000;

/// The largest gap between sync samples, in bytes (the 32 MiB segment
/// limit of storage section 7.2).
pub const MAX_SYNC_GAP_BYTES: u64 = 32 * 1024 * 1024;

/// The largest coded dimension the hub accepts after rotation.
pub const MAX_DIMENSION: u32 = 1920;

/// The smallest coded dimension the hub accepts after rotation.
pub const MAX_SHORT_SIDE: u32 = 1080;

/// A source of bytes for the parser.
///
/// The hub implements this over a stream from storage. The client core
/// implements it over a file on the device. Tests implement it on a byte
/// slice.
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
    /// Full range flag (from `nclx` only).
    pub full_range: bool,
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
    /// Timescale of the movie header (ticks per second).
    pub movie_timescale: u32,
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
    /// Average bitrate in bits per second, computed from the whole
    /// file's length and the shorter of the video track's mdhd duration
    /// and stts sum.
    pub average_bitrate_bps: u64,
    /// The largest gap between consecutive sync samples, in bytes.
    /// Zero when every sample is a sync sample.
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
/// Returns `Err` for structurally invalid files, missing video tracks, or
/// codecs the parser cannot read (not H.264, not AAC-LC).
pub fn describe(input: &(impl VideoInput + ?Sized)) -> Result<VideoDesc, Refusal> {
    Ok(parse::parse_file(input)?.desc)
}

/// Read the box tree and refuse the file if any limit is exceeded or if
/// boxes outside the allowlist are present. The hub uses this.
///
/// `max_duration_secs` is the duration limit for this kind of upload
/// ([`POST_MAX_DURATION_SECS`] for a post, [`STORY_MAX_DURATION_SECS`]
/// for a story).
pub fn inspect(
    input: &(impl VideoInput + ?Sized),
    max_duration_secs: u32,
) -> Result<VideoDesc, Refusal> {
    let file_len = input.len();
    if file_len > MAX_FILE_BYTES {
        return Err(Refusal::OverLimit(Limit::FileSize));
    }

    let result = parse::parse_file(input)?;
    let desc = &result.desc;

    if desc.extra_video_tracks > 0 {
        return Err(Refusal::MultipleVideoTracks);
    }
    if desc.extra_audio_tracks > 0 {
        return Err(Refusal::MultipleAudioTracks);
    }
    if desc.disallowed_tracks > 0 {
        return Err(Refusal::DisallowedTrack);
    }

    if !desc.non_allowlist_boxes.is_empty() {
        return Err(Refusal::NonAllowlistBoxes);
    }

    let long = desc.display_width.max(desc.display_height);
    let short = desc.display_width.min(desc.display_height);
    if long > MAX_DIMENSION || short > MAX_SHORT_SIDE {
        return Err(Refusal::OverLimit(Limit::Dimensions));
    }

    // Duration limit: compared in u128 without division, against every
    // duration the file declares (mvhd, each tkhd, each mdhd, each stts
    // sum, each elst segment_duration sum, each in its own timescale).
    for &(ticks, timescale) in &result.duration_entries {
        if timescale > 0 {
            let ticks_128 = u128::from(ticks);
            let limit_128 = u128::from(max_duration_secs)
                .checked_mul(u128::from(timescale))
                .ok_or(Refusal::Malformed("duration limit overflow"))?;
            if ticks_128 > limit_128 {
                return Err(Refusal::OverLimit(Limit::Duration));
            }
        }
    }

    if desc.average_bitrate_bps > MAX_BITRATE_BPS {
        return Err(Refusal::OverLimit(Limit::Bitrate));
    }

    if desc.largest_sync_gap_bytes > MAX_SYNC_GAP_BYTES {
        return Err(Refusal::OverLimit(Limit::SyncGap));
    }

    Ok(result.desc)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vec_input_works() {
        let data = vec![0u8; 16];
        let mut buf = [0u8; 4];
        data.read_at(4, &mut buf).unwrap();
        assert_eq!(buf, [0, 0, 0, 0]);
        assert_eq!(VideoInput::len(&data), 16);
    }

    #[test]
    fn vec_read_past_end_fails() {
        let data = vec![0u8; 4];
        let mut buf = [0u8; 8];
        assert!(data.read_at(0, &mut buf).is_err());
    }

    #[test]
    fn slice_input_works() {
        let data = [0u8; 16];
        let mut buf = [0u8; 4];
        data.read_at(4, &mut buf).unwrap();
        assert_eq!(buf, [0, 0, 0, 0]);
        assert_eq!(VideoInput::len(&data[..]), 16);
    }
}
