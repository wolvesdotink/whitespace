//! The clean copy of a video or of a file of sound, which is what a device
//! uploads: `ws-video` writes it, and the host holds both files.
//!
//! Neither file is ever whole in memory. The core asks a [`CopyHost`] for the
//! parts of the source it needs and hands out the copy piece by piece, and
//! each call of the host blocks. So a copy runs where blocking is allowed: a
//! worker in the browser, a background thread on a phone.

use core::cell::Cell;
use core::mem::swap;
use std::collections::BTreeMap;
use std::io::{self, Read, Write};

use ws_crypto::{ContentHash, ContentHasher};
use ws_protocol::ContentId;
use ws_video::{Limit, Refusal, VideoDesc, VideoInput, audio, convert};

/// How many bytes of the source come from the host at once, and about how many
/// of the copy go to it: only what stands before its samples can be more, up
/// to 4 MiB. The parser asks for a few hundred bytes of each sample, and in the
/// browser each read of a file costs a round trip to another process.
const BLOCK_BYTES: usize = 1 << 20;

/// The two files of a copy, which the host holds.
///
/// The host cancels a copy by failing its next call.
pub trait CopyHost {
    /// The length of the source in bytes.
    fn source_len(&self) -> u64;

    /// The `length` bytes of the source from `offset`, or `None` if they
    /// cannot be read. Any other number of bytes counts as `None`.
    fn read_source(&self, offset: u64, length: u32) -> Option<Vec<u8>>;

    /// Puts `piece` behind the pieces of the copy before it. Returns whether
    /// all of it was written.
    fn write_copy(&self, piece: &[u8]) -> bool;
}

macro_rules! refusals {
    ($( $(#[$doc:meta])* $variant:ident => $code:literal, )*) => {
        /// Why there is no clean copy of a file, as one code out of a closed
        /// set. The README of `ws-video` says of each fault of a file when it
        /// is found; an `over_limit` names its limit here.
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub enum CopyRefusal {
            $( $(#[$doc])* $variant, )*
        }

        impl CopyRefusal {
            /// The code as text, such as `"unsupported_codec"`.
            pub const fn as_str(self) -> &'static str {
                match self {
                    $(CopyRefusal::$variant => $code,)*
                }
            }
        }
    };
}

refusals! {
    /// The host could not read the source, or cancelled.
    Unreadable => "unreadable",
    /// The host could not write the copy, or cancelled.
    NotWritten => "not_written",
    /// The source changed while it was read.
    Changed => "changed",
    /// The file ends too early.
    Truncated => "truncated",
    /// The file is not a valid MP4 or QuickTime file.
    Malformed => "malformed",
    /// The copy is larger than the hub takes.
    OverFileSize => "over_file_size",
    /// The video is longer than the caller allows.
    OverDuration => "over_duration",
    /// The average bitrate is too high.
    OverBitrate => "over_bitrate",
    /// Too much lies between two places a player can start from.
    OverSyncGap => "over_sync_gap",
    /// The picture is too large.
    OverDimensions => "over_dimensions",
    /// The tables of the file are too large.
    OverMoovSize => "over_moov_size",
    /// A unit of the video or a frame of the sound is too large.
    OverUnitSize => "over_unit_size",
    /// The video becomes too many segments.
    OverSegments => "over_segments",
    /// The file is a fragmented MP4.
    Fragmented => "fragmented",
    /// The file has no video track.
    NoVideoTrack => "no_video_track",
    /// The file has no audio track.
    NoAudioTrack => "no_audio_track",
    /// The file has more than one video track.
    MultipleVideoTracks => "multiple_video_tracks",
    /// The file has more than one audio track.
    MultipleAudioTracks => "multiple_audio_tracks",
    /// The video is not H.264.
    UnsupportedCodec => "unsupported_codec",
    /// The H.264 profile, or high dynamic range.
    UnsupportedProfile => "unsupported_profile",
    /// The picture is turned by another angle than a right one.
    UnsupportedRotation => "unsupported_rotation",
    /// The edit list has another form than the accepted ones.
    UnsupportedEditList => "unsupported_edit_list",
    /// The sound is not AAC-LC in mono or stereo.
    UnsupportedAudio => "unsupported_audio",
    /// A refusal this crate does not know, or that no source can cause. It is
    /// a bug if a caller ever sees it.
    Unexpected => "unexpected",
}

impl From<Refusal> for CopyRefusal {
    fn from(refusal: Refusal) -> Self {
        match refusal {
            Refusal::Truncated => Self::Truncated,
            Refusal::Malformed(_) => Self::Malformed,
            Refusal::OverLimit(limit) => match limit {
                Limit::FileSize => Self::OverFileSize,
                Limit::Duration => Self::OverDuration,
                Limit::Bitrate => Self::OverBitrate,
                Limit::SyncGap => Self::OverSyncGap,
                Limit::Dimensions => Self::OverDimensions,
                Limit::MoovSize => Self::OverMoovSize,
                Limit::UnitSize => Self::OverUnitSize,
                Limit::Segments => Self::OverSegments,
            },
            Refusal::Fragmented => Self::Fragmented,
            Refusal::NoVideoTrack => Self::NoVideoTrack,
            Refusal::NoAudioTrack => Self::NoAudioTrack,
            Refusal::MultipleVideoTracks => Self::MultipleVideoTracks,
            Refusal::MultipleAudioTracks => Self::MultipleAudioTracks,
            Refusal::UnsupportedCodec => Self::UnsupportedCodec,
            Refusal::UnsupportedProfile(_) => Self::UnsupportedProfile,
            Refusal::UnsupportedRotation => Self::UnsupportedRotation,
            Refusal::UnsupportedEditList => Self::UnsupportedEditList,
            Refusal::UnsupportedAudio(_) => Self::UnsupportedAudio,
            _ => Self::Unexpected,
        }
    }
}

/// A finished clean copy: what an upload states of it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CleanFile {
    /// The content id of the copy, 66 lowercase hex digits.
    pub content_id_text: String,
    /// The size of the copy in bytes.
    pub size: u64,
    /// How long it plays, in milliseconds, rounded down.
    pub duration_millis: u64,
}

/// The clean copy of a video.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct CleanVideo {
    /// The file.
    pub file: CleanFile,
    /// The width of the picture in pixels, after its rotation.
    pub width: u32,
    /// The height of the picture in pixels, after its rotation.
    pub height: u32,
    /// Whether it has sound.
    pub has_sound: bool,
    /// Whether it holds pictures from before the start a trim gave it.
    pub hidden_start: bool,
}

/// Writes the clean copy of the video the host holds. The video may last
/// `max_duration_secs` seconds at most, 600 for a post and 60 for a story.
///
/// Until this returns `Ok`, what the host was given is a part of a copy and
/// the host throws it away.
///
/// # Errors
///
/// Every [`CopyRefusal`] but [`NoAudioTrack`](CopyRefusal::NoAudioTrack).
pub fn clean_video(host: &dyn CopyHost, max_duration_secs: u32) -> Result<CleanVideo, CopyRefusal> {
    let made = write(host, BLOCK_BYTES, |source, out| {
        ws_video::clean_copy(source, max_duration_secs, out)
    })?;
    Ok(clean(made))
}

/// Reads what a decoder needs of the video the host holds, which no clean copy
/// can hold as it is. The host gets nothing to write.
///
/// # Errors
///
/// Those of [`CopyRefusal`] that the tables of a file can cause.
pub fn video_source(
    host: &dyn CopyHost,
    max_duration_secs: u32,
) -> Result<convert::Source, CopyRefusal> {
    let source = Source::new(host, BLOCK_BYTES);
    convert::source(&source, max_duration_secs).map_err(|refusal| source.refusal(refusal))
}

/// Writes the clean copy of a video whose pictures the device encoded anew, with
/// the sound it had. The host holds the source, of `source_len` bytes, and the
/// pictures of `encoded` behind it. Otherwise as [`clean_video`].
///
/// # Errors
///
/// As [`clean_video`].
pub fn converted_video(
    host: &dyn CopyHost,
    source_len: u64,
    encoded: &convert::Encoded,
    max_duration_secs: u32,
) -> Result<CleanVideo, CopyRefusal> {
    let made = write(host, BLOCK_BYTES, |source, out| {
        convert::clean_copy(source, source_len, encoded, max_duration_secs, out)
    })?;
    Ok(clean(made))
}

fn clean((desc, content_id_text, size): (VideoDesc, String, u64)) -> CleanVideo {
    let VideoDesc {
        display_width: width,
        display_height: height,
        ..
    } = desc;
    CleanVideo {
        file: CleanFile {
            content_id_text,
            size,
            duration_millis: millis(desc.duration_ticks, desc.timescale),
        },
        width,
        height,
        has_sound: desc.audio.is_some(),
        hidden_start: desc.hidden_start,
    }
}

/// Writes the clean copy of the sound in the file the host holds, and leaves
/// out the pictures of a video. Otherwise as [`clean_video`].
///
/// # Errors
///
/// Those of [`CopyRefusal`] that are not about pictures.
pub fn clean_sound(host: &dyn CopyHost) -> Result<CleanFile, CopyRefusal> {
    let (desc, content_id_text, size) = write(host, BLOCK_BYTES, |source, out| {
        audio::clean_copy(source, out)
    })?;
    Ok(CleanFile {
        content_id_text,
        size,
        duration_millis: millis(desc.duration_ticks, desc.timescale),
    })
}

fn millis(ticks: u64, timescale: u32) -> u64 {
    ticks
        .saturating_mul(1000)
        .checked_div(timescale.into())
        .unwrap_or(0)
}

/// Runs `copy` between the two files of the host. Returns the description,
/// the content id and the size.
pub(crate) fn write<D>(
    host: &dyn CopyHost,
    block_bytes: usize,
    copy: impl FnOnce(&Source<'_>, &mut Out<'_>) -> Result<D, Refusal>,
) -> Result<(D, String, u64), CopyRefusal> {
    let source = Source::new(host, block_bytes);
    let mut out = Out {
        host,
        piece: Vec::new(),
        piece_bytes: block_bytes,
        size: 0,
        hasher: ContentHasher::new(),
        failed: false,
    };
    let desc = copy(&source, &mut out).map_err(|refusal| match refusal {
        Refusal::Io(_) if !source.changed.get() && out.failed => CopyRefusal::NotWritten,
        refusal => source.refusal(refusal),
    })?;
    let id = ContentId::from_hash(out.hasher.finalize());
    Ok((desc, id.to_text(), out.size))
}

/// The source as the parser reads it, in blocks of one size.
///
/// The parser reads the samples twice and trusts the second time what it
/// learned the first. So a block must have the same hash each time it comes.
/// Only a block within one slice comes for the first time in the second pass.
pub(crate) struct Source<'a> {
    host: &'a dyn CopyHost,
    len: u64,
    block_bytes: usize,
    read: Cell<Blocks>,
    changed: Cell<bool>,
}

#[derive(Default)]
struct Blocks {
    /// The two blocks used last, the latest first. The writer looks a sample
    /// ahead of what it copies, so with one it would fetch both blocks again
    /// and again where a sample goes over from one to the next.
    held: [Option<(u64, Vec<u8>)>; 2],
    /// The hash of every block that was read, by its number.
    seen: BTreeMap<u64, ContentHash>,
}

impl<'a> Source<'a> {
    fn new(host: &'a dyn CopyHost, block_bytes: usize) -> Self {
        Self {
            host,
            len: host.source_len(),
            block_bytes,
            read: Cell::default(),
            changed: Cell::new(false),
        }
    }

    /// The code of a refusal while nothing but this was at work.
    fn refusal(&self, refusal: Refusal) -> CopyRefusal {
        match refusal {
            Refusal::Io(_) if self.changed.get() => CopyRefusal::Changed,
            Refusal::Io(_) => CopyRefusal::Unreadable,
            refusal => refusal.into(),
        }
    }

    /// Fills `buf` from `offset` on, block by block.
    fn fill(&self, blocks: &mut Blocks, mut offset: u64, mut buf: &mut [u8]) -> Option<()> {
        let size = u64::try_from(self.block_bytes).ok()?;
        while !buf.is_empty() {
            let number = offset.checked_div(size)?;
            let start = number.checked_mul(size)?;
            let from = usize::try_from(offset.checked_sub(start)?).ok()?;
            let part = self.block(blocks, number, start)?.get(from..)?;
            let len = part.len().min(buf.len());
            if len == 0 {
                return None;
            }
            let (now, rest) = buf.split_at_mut_checked(len)?;
            part.get(..len)?.read_exact(now).ok()?;
            offset = offset.checked_add(u64::try_from(len).ok()?)?;
            buf = rest;
        }
        Some(())
    }

    fn block<'b>(&self, blocks: &'b mut Blocks, number: u64, start: u64) -> Option<&'b [u8]> {
        let Blocks { held, seen } = blocks;
        let [latest, other] = held;
        let is_it = |block: &Option<(u64, Vec<u8>)>| block.as_ref().is_some_and(|b| b.0 == number);
        if !is_it(latest) {
            swap(latest, other);
        }
        if !is_it(latest) {
            let left = usize::try_from(self.len.checked_sub(start)?).unwrap_or(usize::MAX);
            let length = left.min(self.block_bytes);
            // The old block goes first, so that no third one is held.
            *latest = None;
            let bytes = self.host.read_source(start, u32::try_from(length).ok()?)?;
            if bytes.len() != length {
                return None;
            }
            let hash = ContentHash::of(&bytes);
            if *seen.entry(number).or_insert(hash) != hash {
                self.changed.set(true);
                return None;
            }
            *latest = Some((number, bytes));
        }
        latest.as_ref().map(|(_, bytes)| bytes.as_slice())
    }
}

impl VideoInput for Source<'_> {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        let mut blocks = self.read.take();
        let filled = self.fill(&mut blocks, offset, buf);
        self.read.set(blocks);
        filled.ok_or_else(|| io::ErrorKind::Other.into())
    }

    fn len(&self) -> u64 {
        self.len
    }
}

/// The copy on its way to the host, hashed and counted.
pub(crate) struct Out<'a> {
    host: &'a dyn CopyHost,
    /// What the host has not got yet.
    piece: Vec<u8>,
    piece_bytes: usize,
    size: u64,
    hasher: ContentHasher,
    failed: bool,
}

impl Write for Out<'_> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.piece.extend_from_slice(bytes);
        if self.piece.len() >= self.piece_bytes {
            self.flush()?;
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        if self.piece.is_empty() {
            return Ok(());
        }
        if !self.host.write_copy(&self.piece) {
            self.failed = true;
            return Err(io::ErrorKind::Other.into());
        }
        self.hasher.update(&self.piece);
        self.size = self.size.saturating_add(self.piece.len() as u64);
        self.piece.clear();
        Ok(())
    }
}
