//! Why the crate refuses an input.

/// Which limit the file exceeds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Limit {
    /// The file exceeds the size limit.
    FileSize,
    /// The video exceeds the duration limit.
    Duration,
    /// The average bitrate exceeds the limit.
    Bitrate,
    /// The pictures from one sync sample to the next, with their sound, do
    /// not fit into one segment.
    SyncGap,
    /// The coded dimensions exceed the limit after rotation.
    Dimensions,
    /// The moov box exceeds the size the parser reads into memory.
    MoovSize,
    /// An SEI unit or a parameter set in a sample exceeds the size the parser
    /// reads into memory.
    UnitSize,
    /// The video needs more segments than a derivation holds.
    Segments,
}

impl core::fmt::Display for Limit {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.write_str(match self {
            Self::FileSize => "file_size",
            Self::Duration => "duration",
            Self::Bitrate => "bitrate",
            Self::SyncGap => "sync_gap",
            Self::Dimensions => "dimensions",
            Self::MoovSize => "moov_size",
            Self::UnitSize => "unit_size",
            Self::Segments => "segments",
        })
    }
}

/// Why an input is not a video the hub accepts.
///
/// [`Refusal::code`] gives a stable code for each variant. The text of
/// `Display` may change.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Refusal {
    /// Could not read the file, or not write its copy.
    #[error("could not read or write the file: {0}")]
    Io(String),
    /// The file ends before the box structure does.
    #[error("the file is cut off")]
    Truncated,
    /// The file is not a valid MP4 or QuickTime container.
    #[error("the file is malformed: {0}")]
    Malformed(&'static str),
    /// A limit is exceeded.
    #[error("the file exceeds the {0} limit")]
    OverLimit(Limit),
    /// The file uses a fragmented container (moof or mvex present).
    #[error("the file uses a fragmented container")]
    Fragmented,
    /// No video track found.
    #[error("no video track")]
    NoVideoTrack,
    /// More than one video track.
    #[error("more than one video track")]
    MultipleVideoTracks,
    /// More than one audio track.
    #[error("more than one audio track")]
    MultipleAudioTracks,
    /// A track that is not video or audio (timed metadata, subtitle, hint).
    #[error("a track that is not video or audio")]
    DisallowedTrack,
    /// The video sample entry is not `avc1`.
    #[error("the video codec is not H.264 (avc1)")]
    UnsupportedCodec,
    /// The H.264 profile, bit depth or chroma format is outside the accepted
    /// subset.
    #[error("the H.264 parameters are outside the accepted subset: {0}")]
    UnsupportedProfile(&'static str),
    /// The transformation matrix is not a right-angle rotation.
    #[error("the transformation matrix is not a right-angle rotation")]
    UnsupportedRotation,
    /// The edit list is outside the accepted pattern.
    #[error("the edit list is outside the accepted pattern")]
    UnsupportedEditList,
    /// The audio is not AAC-LC.
    #[error("the audio is not AAC-LC: {0}")]
    UnsupportedAudio(&'static str),
    /// Boxes outside the allowlist are present (hub entry point only).
    #[error("the file holds boxes outside the allowlist")]
    NonAllowlistBoxes,
    /// The file is not what `clean_copy` writes (hub entry point only).
    #[error("the file is not a clean copy")]
    NotACleanCopy,
}

impl Refusal {
    /// The stable code of the refusal.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Io(_) => "io_error",
            Self::Truncated => "truncated",
            Self::Malformed(_) => "malformed",
            Self::OverLimit(_) => "over_limit",
            Self::Fragmented => "fragmented",
            Self::NoVideoTrack => "no_video_track",
            Self::MultipleVideoTracks => "multiple_video_tracks",
            Self::MultipleAudioTracks => "multiple_audio_tracks",
            Self::DisallowedTrack => "disallowed_track",
            Self::UnsupportedCodec => "unsupported_codec",
            Self::UnsupportedProfile(_) => "unsupported_profile",
            Self::UnsupportedRotation => "unsupported_rotation",
            Self::UnsupportedEditList => "unsupported_edit_list",
            Self::UnsupportedAudio(_) => "unsupported_audio",
            Self::NonAllowlistBoxes => "non_allowlist_boxes",
            Self::NotACleanCopy => "not_a_clean_copy",
        }
    }
}
