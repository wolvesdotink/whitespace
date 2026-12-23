//! The scan of a video or a file of sound, step 3 of the publish gate for
//! these types, and the segments and playlists it leaves.
//!
//! [`scan_next_video`] takes a job of `store/video.rs` and runs it. It checks
//! the original against its content id, judges it with `ws-video` as a clean
//! copy, and stores each derived object with [`store_derived`], which first
//! asks for the standing of the account and for a delisting.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::io;
use std::rc::Rc;
use std::time::{Duration, Instant};

use tokio::runtime::Handle;
use tokio::task::JoinHandle;
use tokio::time::timeout;
use tracing::warn;
use utoipa::ToSchema;
use ws_core::{AppState, CancellationToken};
use ws_protocol::{ContentId, MediaType, ObjectEntry, ObjectRole, ObjectVerifier};
use ws_storage::ByteRange;
use ws_video::{Limit, Object, ObjectKind, POST_MAX_DURATION_SECS, Refusal, VideoInput};

use crate::derivation::{DerivationError, hub, store_derived};
use crate::error::{Code, Failure};
use crate::hosted::{HostedMedia, StorageFuture};
use crate::peaks::peaks_of;
use crate::store::{CLAIM_SECS, Job, MAX_ATTEMPTS, claim, keep_peaks, settle, storage};

/// How many tasks of a hub process should call [`scan_next_video`], which is
/// how many scans it runs at once. One holds at most 36 MiB of its original.
pub const VIDEO_SCAN_SLOTS: usize = 2;

/// How long a task waits after [`scan_next_video`] found no job.
pub const VIDEO_SCAN_POLL_SECS: u64 = 2;

/// The version of the parser a scan is kept under. Raise its number when a
/// change to `ws-video` changes a verdict or a derived object for any input.
pub(crate) const PARSER: &str = "ws-video r2";

/// The media types this scan reads. A clean copy is an MP4, so an original
/// that says it is QuickTime is refused.
pub(crate) const VIDEO_TYPES: [MediaType; 2] = [MediaType::Mp4, MediaType::AudioMp4];

/// How long one scan may take.
const MAX_SCAN: Duration = Duration::from_secs(600);

/// How often a process says that it still works on its job, well inside
/// [`CLAIM_SECS`].
const BEAT: Duration = Duration::from_secs(15);

/// How many seconds longer the hub waits after each failed try.
const PAUSE_SECS: i32 = 30;

/// How the original is read. A segment is written twice, first to learn its
/// content id, so as many blocks stay in memory as the largest one spans.
pub(crate) const BLOCK: u64 = 4 * 1024 * 1024;
const BLOCKS: usize = 9;

/// Where the scan of a video stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize, ToSchema)]
#[serde(rename_all = "lowercase")]
pub enum ScanState {
    /// The hub has not finished. Ask again later.
    Waiting,
    /// The hub accepts the file.
    Accepted,
    /// The hub refuses these bytes, always, for what `code` says.
    Refused,
    /// The scan ended without a verdict for what `code` says. A new report
    /// starts it again.
    Stopped,
}

impl ScanState {
    pub(crate) const ALL: [Self; 4] = [Self::Waiting, Self::Accepted, Self::Refused, Self::Stopped];

    /// The state as the database keeps it.
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::Waiting => "waiting",
            Self::Accepted => "accepted",
            Self::Refused => "refused",
            Self::Stopped => "stopped",
        }
    }
}

/// What an accepted scan found.
#[derive(Debug)]
pub(crate) struct Facts {
    /// Rounded up.
    pub(crate) duration_ms: i64,
    /// Width and height as shown, for a video.
    pub(crate) width: Option<i32>,
    pub(crate) height: Option<i32>,
    pub(crate) sound: bool,
    /// The objects the scan stored, in the order of the derivation.
    pub(crate) objects: Vec<ObjectEntry>,
}

/// Why a scan did not accept its file.
#[derive(Debug)]
pub(crate) enum End {
    /// Refused or stopped, and why.
    Not(ScanState, Code),
    /// Without a verdict, for a reason that may pass. The text is for the log
    /// and names no account.
    Again(String),
}

impl End {
    /// For the log.
    pub(crate) fn text(self) -> String {
        match self {
            Self::Not(_, code) => code.as_str().to_owned(),
            Self::Again(why) => why,
        }
    }
}

/// Takes the scan that waits longest and runs it to its end on a blocking
/// thread. Answers `None` if none waits. No two calls, in any process, work on
/// one scan or on two files of one account.
///
/// The answer is the task that then finds the peaks of an accepted file of
/// sound. It goes on when its handle is dropped, and nothing has to wait for
/// it: it holds up no other scan.
///
/// A dropped call stops its thread at the next read, and another call takes
/// the scan a minute later, as it does when the process ends.
///
/// # Errors
///
/// [`DerivationError::Failed`] if the database fails before or after the scan.
/// How a scan ends is no error.
pub async fn scan_next_video(state: &AppState) -> Result<Option<JoinHandle<()>>, DerivationError> {
    let Some(job) = claim(state.pool()).await? else {
        return Ok(None);
    };
    let stop = CancellationToken::new();
    // Also when this call is dropped.
    let _stop = stop.clone().drop_guard();
    let work = {
        let (state, job, stop) = (state.clone(), job.clone(), stop.clone());
        tokio::task::spawn_blocking(move || scan(&state, &job, &stop))
    };
    let working = || {
        let working = (ScanState::Waiting, None, None);
        settle(state.pool(), &job, CLAIM_SECS, working)
    };
    let ended = watch(work, &stop, MAX_SCAN, working).await;
    let outcome = match ended.unwrap_or_else(|why| Err(End::Again(why))) {
        Ok(facts) => (ScanState::Accepted, None, Some(facts)),
        Err(End::Not(state, code)) => (state, Some(code), None),
        Err(End::Again(why)) => {
            warn!(why, "media: a video scan failed and is tried again");
            if job.attempt < MAX_ATTEMPTS {
                (ScanState::Waiting, None, None)
            } else {
                (ScanState::Stopped, Some(Code::ScanFailed), None)
            }
        }
    };
    let pause = job.attempt.saturating_mul(PAUSE_SECS);
    let sound = outcome.2.is_some() && job.media_type == MediaType::AudioMp4;
    let settled = settle(state.pool(), &job, pause, outcome).await?;
    let state = state.clone();
    Ok(Some(tokio::spawn(async move {
        if settled
            && sound
            && let Some(peaks) = peaks_of(&state, &job).await
            && let Err(failure) = keep_peaks(state.pool(), &job, &peaks).await
        {
            warn!(
                ?failure,
                "media: the peaks of a file of sound were not kept"
            );
        }
    })))
}

/// Waits for the job that runs on the thread of `work`, and says every [`BEAT`]
/// with `working` that it goes on. Once that answers `false` or fails twice in a
/// row, or after `most`, it cancels `stop`. The error is for the log.
pub(crate) async fn watch<T, F>(
    mut work: JoinHandle<T>,
    stop: &CancellationToken,
    most: Duration,
    working: impl Fn() -> F,
) -> Result<T, String>
where
    F: Future<Output = Result<bool, Failure>>,
{
    let (started, mut failed) = (Instant::now(), false);
    loop {
        if let Ok(ended) = timeout(BEAT, &mut work).await {
            return ended.map_err(|err| err.to_string());
        }
        let goes_on = match working().await {
            Ok(goes_on) => {
                failed = false;
                goes_on
            }
            Err(_) => !std::mem::replace(&mut failed, true),
        };
        if started.elapsed() > most || !goes_on {
            stop.cancel();
            // A thread that hangs all the same keeps no slot of the process.
            return match timeout(BEAT, &mut work).await {
                Ok(ended) => ended.map_err(|err| err.to_string()),
                Err(_) => Err("the job does not stop".to_owned()),
            };
        }
    }
}

/// The scan of `job`, on a thread that may block.
fn scan(state: &AppState, job: &Job, stop: &CancellationToken) -> Result<Facts, End> {
    let source = Source::open(state, job.id, stop)?;
    source.check()?;
    source
        .repackage(state, job)
        .map_err(|refusal| match refusal {
            Refusal::Io(why) => source.failed.take().unwrap_or(End::Again(why)),
            refusal => End::Not(ScanState::Refused, code_of(&refusal)),
        })
}

/// The role and the media type of what `ws-video` makes of an original of the
/// type `original`.
pub(crate) fn entry_type(kind: ObjectKind, original: MediaType) -> (ObjectRole, MediaType) {
    match kind {
        ObjectKind::MediaPlaylist | ObjectKind::MultivariantPlaylist => {
            (ObjectRole::HlsPlaylist, MediaType::HlsPlaylist)
        }
        ObjectKind::InitialisationSegment | ObjectKind::MediaSegment => {
            (ObjectRole::HlsSegment, original)
        }
    }
}

/// The original at the hosted provider, as `ws-video` reads it.
pub(crate) struct Source<'a> {
    id: ContentId,
    hosted: &'a HostedMedia,
    size: u64,
    /// Cancelled once nobody waits for the job any more.
    stop: &'a CancellationToken,
    /// The blocks read last, with where each starts.
    blocks: RefCell<VecDeque<(u64, Rc<Vec<u8>>)>>,
    /// Why the first read or write that failed did, which `ws-video` passes
    /// on only as text.
    failed: RefCell<Option<End>>,
}

impl<'a> Source<'a> {
    /// Opens the original `id`, and reads nothing of it yet.
    pub(crate) fn open(
        state: &'a AppState,
        id: ContentId,
        stop: &'a CancellationToken,
    ) -> Result<Self, End> {
        let hosted = hub(state).map_err(ended_by)?.hosted;
        let size = ask(stop, hosted.storage.object_size(id))?;
        Ok(Self {
            id,
            hosted,
            size,
            stop,
            blocks: RefCell::default(),
            failed: RefCell::default(),
        })
    }

    /// Checks the bytes against the content id.
    pub(crate) fn check(&self) -> Result<(), End> {
        let mut verifier = ObjectVerifier::new(self.id, self.size);
        let mut at = 0;
        while at < self.size {
            // A piece that is too long fails the end too.
            let _ = verifier.update(&self.block(at)?);
            at += BLOCK;
        }
        match verifier.finish() {
            Ok(()) => Ok(()),
            Err(_) => Err(End::Not(ScanState::Stopped, Code::HashMismatch)),
        }
    }

    /// The block that starts at `start`, a multiple of [`BLOCK`] before the
    /// end.
    fn block(&self, start: u64) -> Result<Rc<Vec<u8>>, End> {
        let mut blocks = self.blocks.borrow_mut();
        if let Some((_, block)) = blocks.iter().find(|(at, _)| *at == start) {
            return Ok(Rc::clone(block));
        }
        let end = self.size.min(start + BLOCK);
        let range = ByteRange { start, end };
        // Before the read, so no more than these are ever in memory.
        if blocks.len() == BLOCKS {
            blocks.pop_front();
        }
        let read = self.hosted.storage.read_range(self.id, range);
        let block = Rc::new(ask(self.stop, read)?);
        blocks.push_back((start, Rc::clone(&block)));
        Ok(block)
    }

    /// Keeps the first reason, and gives the error that ends the scan.
    fn fail(&self, end: End) -> io::Error {
        self.failed.borrow_mut().get_or_insert(end);
        io::Error::other("the scan ended")
    }

    /// Judges the file and stores what a player streams.
    fn repackage(&self, state: &AppState, job: &Job) -> Result<Facts, Refusal> {
        let mut objects = Vec::new();
        let store = |object: &Object<'_, Self>| {
            let (role, media_type) = entry_type(object.kind(), job.media_type);
            let write = |out: &mut dyn io::Write| object.write_to(out);
            let entry = store_derived(state, job.account, &job.id, role, media_type, &write)
                .map_err(|error| self.fail(ended_by(error)))?;
            objects.push(entry.clone());
            Ok(entry.id().to_bytes())
        };
        let id = job.id.to_bytes();
        let (ticks, timescale, size, sound) = if job.media_type == MediaType::AudioMp4 {
            let file = ws_video::audio::repackage(self, &id, store)?;
            (file.duration_ticks, file.timescale, None, true)
        } else {
            let file = ws_video::repackage(self, &id, POST_MAX_DURATION_SECS, store)?;
            let size = Some((file.display_width, file.display_height));
            let sound = file.audio.is_some();
            (file.duration_ticks, file.timescale, size, sound)
        };
        let duration = ticks.saturating_mul(1000).div_ceil(timescale.max(1).into());
        let side = |side: u32| i32::try_from(side).unwrap_or(i32::MAX);
        Ok(Facts {
            duration_ms: i64::try_from(duration).unwrap_or(i64::MAX),
            width: size.map(|(width, _)| side(width)),
            height: size.map(|(_, height)| side(height)),
            sound,
            objects,
        })
    }
}

impl VideoInput for Source<'_> {
    fn read_at(&self, offset: u64, mut buf: &mut [u8]) -> io::Result<()> {
        if offset.saturating_add(buf.len() as u64) > self.size {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let mut at = offset;
        while !buf.is_empty() {
            let within = at % BLOCK;
            let block = self.block(at - within).map_err(|end| self.fail(end))?;
            let part = block.get(within as usize..).filter(|part| !part.is_empty());
            let part = part.ok_or(io::ErrorKind::UnexpectedEof)?;
            let (now, later) = buf.split_at_mut(part.len().min(buf.len()));
            now.copy_from_slice(&part[..now.len()]);
            at += now.len() as u64;
            buf = later;
        }
        Ok(())
    }

    fn len(&self) -> u64 {
        self.size
    }
}

/// Waits for the provider's answer about the original, until `stop`.
fn ask<T>(stop: &CancellationToken, answer: StorageFuture<'_, Option<T>>) -> Result<T, End> {
    let found = Handle::current().block_on(stop.run_until_cancelled(answer));
    found
        .ok_or_else(|| End::Again("the job lost its video or its time".to_owned()))?
        .map_err(|failure| ended_by(storage(failure)))?
        .ok_or(End::Not(ScanState::Stopped, Code::ObjectsMissing))
}

/// What a failure of the hub or the provider means for the scan.
fn ended_by(error: impl Into<DerivationError>) -> End {
    match error.into() {
        DerivationError::Refused(
            code @ (Code::StorageFull | Code::Delisted | Code::AccountDeleted),
        ) => End::Not(ScanState::Stopped, code),
        other => End::Again(other.to_string()),
    }
}

/// The problem code for a refusal of `ws-video`, by what a person can do.
fn code_of(refusal: &Refusal) -> Code {
    use Refusal as R;
    match refusal {
        R::OverLimit(Limit::Duration | Limit::MoovSize | Limit::Segments) => Code::VideoTooLong,
        R::OverLimit(Limit::FileSize) => Code::VideoTooLarge,
        R::OverLimit(Limit::Bitrate | Limit::Dimensions) => Code::VideoQualityTooHigh,
        R::OverLimit(Limit::SyncGap | Limit::UnitSize)
        | R::Fragmented
        | R::UnsupportedCodec
        | R::UnsupportedProfile(_)
        | R::UnsupportedRotation
        | R::UnsupportedEditList
        | R::UnsupportedAudio(_) => Code::VideoUnsupportedFormat,
        R::NoVideoTrack | R::NoAudioTrack => Code::VideoTypeMismatch,
        R::MultipleVideoTracks
        | R::MultipleAudioTracks
        | R::DisallowedTrack
        | R::NonAllowlistBoxes
        | R::NotACleanCopy => Code::VideoNotCleanCopy,
        _ => Code::VideoMalformed,
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// One failed word to the database is not the end of a job that runs for
    /// minutes. Two in a row are, and so is the loss of the claim.
    #[tokio::test(start_paused = true)]
    async fn a_job_survives_one_failed_beat() {
        const FAILS: Result<bool, Failure> = Err(Failure::Internal("away"));
        for beats in [
            vec![FAILS, Ok(true), FAILS, FAILS],
            vec![Ok(true), Ok(false)],
        ] {
            let (count, said) = (beats.len(), Cell::new(0));
            let beats = RefCell::new(beats.into_iter());
            let stop = CancellationToken::new();
            let work = tokio::spawn(stop.clone().cancelled_owned());
            let working = || {
                said.set(said.get() + 1);
                let beat = beats.borrow_mut().next();
                async move { beat.expect("the job goes on") }
            };
            let ended = watch(work, &stop, Duration::from_secs(600), working).await;
            assert_eq!((ended, said.get()), (Ok(()), count));
        }
    }
}
