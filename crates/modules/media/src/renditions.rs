//! The smaller versions of a video, which a service makes after the post is
//! out (`docs/decisions/0008-transcoding-service.md`).
//!
//! [`convert_next_video`] takes a job of `store/renditions.rs`, sends the
//! original to a server and believes nothing that comes back: `ws-video` checks
//! each file against the original and against what was asked for. What passes
//! gets the sound of the original. Then the hub stores it and signs a
//! derivation for each manifest with the video, in place of the first one.
//!
//! Until then, and whenever something fails, the derivation of the scan stays,
//! with which the original plays.

use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{self, Write};
use std::os::unix::fs::{FileExt, OpenOptionsExt};
use std::time::{Duration, Instant};

use axum::body::Bytes;
use futures_util::{Stream, StreamExt, stream};
use tokio::runtime::Handle;
use tracing::warn;
use ws_core::{AppState, CancellationToken, ManifestUsers};
use ws_protocol::{ContentId, MediaType, ObjectEntry};
use ws_storage::ByteRange;
use ws_transcode_http::{Asked, Failure as Unmade, Job};
pub use ws_transcode_http::{InvalidAddress, Transcoders};
use ws_video::{
    MAX_DIMENSION, Object, ObjectKind, POST_MAX_DURATION_SECS, Refusal, Rendition, VideoInput,
};

use crate::derivation::{DerivationError, hub, measure, upload};
use crate::error::{Code, Failure};
use crate::hosted::HostedMedia;
use crate::store::renditions::{self as store, Conversion, Progress};
use crate::store::{Attach, Hub, check_room_for, end_all_made, storage};
use crate::text;
use crate::video::{BLOCK, End as Unread, Source, entry_type, watch};

/// How many tasks of a hub process should call [`convert_next_video`] for each
/// server: a server takes one job for each of its cores, and the smallest we
/// rent has two.
pub const CONVERSIONS_PER_SERVER: usize = 2;

/// How long a task waits after [`convert_next_video`] converted nothing. The
/// question for the next video reads all videos.
pub const CONVERSION_POLL_SECS: u64 = 10;

/// How long a job may take, longer than the longest a server gets.
const MAX_JOB: Duration = Duration::from_secs(3 * 3600);

/// What the hub asks for: the shorter side, the quality (`crf` of x264) and
/// the highest rate. `docs/decisions/0018-video-quality.md`, section 4, says
/// what other values gave. Whoever changes them changes `RECIPE` of the store.
const SIZES: [(u32, u8, u64); 3] = [
    (720, 24, 3_750_000),
    (480, 24, 1_650_000),
    (360, 26, 750_000),
];

/// The most blocks of 16 by 16 pixels in a picture of H.264 at level 3.1.
const MAX_BLOCKS: u32 = 3600;

/// Why a job ended without smaller versions. The texts are for the log and
/// name no account and no video.
enum End {
    /// The fault was not in the video or in what a server made of it: no server
    /// took the job, or the hub, its database or its storage failed.
    Postponed(String),
    /// A server worked on it, and what came back is of no use.
    Failed(String),
    /// Another try would end the same way.
    Stopped(String),
}

impl From<DerivationError> for End {
    fn from(error: DerivationError) -> Self {
        let why = error.to_string();
        match error {
            DerivationError::Refused(Code::StorageFull) => Self::Stopped(why),
            DerivationError::Refused(Code::OverLimit | Code::Delisted | Code::AccountDeleted) => {
                Self::Failed(why)
            }
            DerivationError::Refused(_) | DerivationError::Failed(_) => Self::Postponed(why),
        }
    }
}

impl From<Failure> for End {
    fn from(failure: Failure) -> Self {
        DerivationError::from(failure).into()
    }
}

/// Takes the next video and runs its job to the end on a blocking thread.
/// Answers `false` if the next call should wait: the app names no server, no
/// video waits, no server took the job, or the hub could not read or store. No
/// two calls, in any process, work on one video or on two of one account.
///
/// A dropped call closes the connection to the server and stores nothing more
/// but the object under way, and the video is free again a minute later.
///
/// # Errors
///
/// [`DerivationError`] if the database fails before or after the job. How a job
/// ends is no error.
pub async fn convert_next_video(state: &AppState) -> Result<bool, DerivationError> {
    let Some(servers) = state.extension::<Transcoders>() else {
        return Ok(false);
    };
    let (hub, users) = (hub(state)?, users(state)?);
    let Some(job) = store::claim(state.pool(), hub.directory, users).await? else {
        return Ok(false);
    };
    let stop = CancellationToken::new();
    // Also when this call is dropped.
    let _stop = stop.clone().drop_guard();
    let work = {
        let (state, servers, job) = (state.clone(), servers.clone(), job.clone());
        let stop = stop.clone();
        tokio::task::spawn_blocking(move || convert(&state, &servers, &job, &stop))
    };
    let settle = |progress| store::settle(state.pool(), hub.directory, users, &job, progress);
    let ended = watch(work, &stop, MAX_JOB, || settle(Progress::Working)).await;
    let (progress, why) = match ended.unwrap_or_else(|why| Err(End::Failed(why))) {
        Ok(()) => return Ok(true),
        Err(End::Postponed(why)) => (Progress::Postponed, why),
        Err(End::Failed(why)) => (Progress::Failed, why),
        Err(End::Stopped(why)) => (Progress::Stopped, why),
    };
    warn!(why, "media: a video got no smaller versions this time");
    let go_on = !matches!(progress, Progress::Postponed);
    // Changes nothing if the job was lost or is done.
    settle(progress).await?;
    Ok(go_on)
}

pub(crate) fn users(state: &AppState) -> Result<&dyn ManifestUsers, Failure> {
    state
        .manifest_users()
        .ok_or(Failure::Internal("the app does not say who uses manifests"))
}

/// The whole job, on a thread that may block.
fn convert(
    state: &AppState,
    servers: &Transcoders,
    job: &Conversion,
    stop: &CancellationToken,
) -> Result<(), End> {
    let source = Source::open(state, job.original, stop);
    let source = source.map_err(|end| End::Postponed(end.text()))?;
    // The scan accepted the file, so only reading it can fail.
    let unread = |refusal: Refusal| End::Postponed(refusal.to_string());
    let video = ws_video::describe(&source).map_err(unread)?;
    let shown = (video.display_width, video.display_height);
    let mut asked = sizes(shown, video.average_bitrate_bps);
    if asked.is_empty() {
        return attach(state, job, stop, &[]);
    }
    let line = Job {
        size: source.len(),
        renditions: asked.clone(),
        cuts: ws_video::cuts(&source, POST_MAX_DURATION_SECS).map_err(unread)?,
    };
    let micros = video.duration_ticks.saturating_mul(1_000_000);
    let lasts = Duration::from_micros(micros / u64::from(video.timescale.max(1)));
    let mut made = ask(state, servers, job, stop, &line, lasts)?;
    source.check().map_err(|end| match end {
        Unread::Not(_, Code::HashMismatch) => End::Failed(end.text()),
        end => End::Postponed(end.text()),
    })?;
    let objects = loop {
        if made.is_empty() {
            break Vec::new();
        }
        match store_all(state, job, stop, &source, &asked, &made)? {
            Ok(objects) => break objects,
            Err(repeats) => {
                asked.remove(repeats);
                made.remove(repeats);
            }
        }
    };
    attach(state, job, stop, &objects)
}

/// What to make of a video that is shown at this size and has this average
/// rate: the sizes of [`SIZES`] below its own, and one as large as the video if
/// that saves bytes. A picture too wide for level 3.1 at that size gets a
/// smaller one.
fn sizes((width, height): (u32, u32), average_bitrate_bps: u64) -> Vec<Asked> {
    let (short, long) = (width.min(height), width.max(height));
    // Pixels that are no squares can stretch a side to any length.
    if long > MAX_DIMENSION {
        return Vec::new();
    }
    let asked = |&(side, crf, max_bps): &(u32, u8, u64)| {
        if side > short || side == short && max_bps >= average_bitrate_bps {
            return None;
        }
        let other = |side: u32| (long * side + short) / (2 * short) * 2;
        let blocks = |side: u32| side.div_ceil(16) * other(side).div_ceil(16);
        let mut sides = (2..=side).rev().step_by(2);
        let side = sides.find(|side| blocks(*side) <= MAX_BLOCKS)?;
        let (width, height) = if width < height {
            (side, other(side))
        } else {
            (other(side), side)
        };
        Some(Asked {
            width,
            height,
            crf,
            max_bps,
        })
    };
    SIZES.iter().filter_map(asked).collect()
}

/// Has a server do the job of `line`, and reports the time it took.
fn ask(
    state: &AppState,
    servers: &Transcoders,
    job: &Conversion,
    stop: &CancellationToken,
    line: &Job,
    lasts: Duration,
) -> Result<Vec<Made>, End> {
    let hub = hub(state)?;
    let original = pieces(hub.hosted.clone(), job.original, line.size);
    let started = Instant::now();
    let made = servers.convert(line, lasts, original, unnamed_file);
    let made = Handle::current().block_on(stop.run_until_cancelled(made));
    if let Some(Ok(_) | Err(Unmade::Failed(_))) = made {
        let metered = hub.meter_conversion(job.account, started.elapsed());
        if let Err(error) = Handle::current().block_on(metered) {
            let why = DerivationError::from(error).to_string();
            warn!(why, "media: the time of a conversion was not reported");
        }
    }
    match made {
        Some(Ok(files)) => Ok(files.into_iter().map(Made).collect()),
        Some(Err(why @ Unmade::Failed(_))) => Err(End::Failed(why.to_string())),
        Some(Err(why)) => Err(End::Postponed(why.to_string())),
        None => Err(End::Postponed(LOST.to_owned())),
    }
}

/// Why a job ends that may not go on.
const LOST: &str = "the job lost its video or its time";

/// The bytes of the original, for a server.
fn pieces(
    hosted: HostedMedia,
    id: ContentId,
    size: u64,
) -> impl Stream<Item = io::Result<Bytes>> + Send + 'static {
    stream::iter(0..size.div_ceil(BLOCK)).then(move |number| {
        let hosted = hosted.clone();
        async move {
            let start = number * BLOCK;
            let end = size.min(start + BLOCK);
            match hosted
                .storage
                .read_range(id, ByteRange { start, end })
                .await
            {
                Ok(Some(bytes)) => Ok(Bytes::from(bytes)),
                Ok(None) => Err(io::Error::other("the original is gone")),
                Err(_) => Err(io::Error::other("the provider failed")),
            }
        }
    })
}

/// A file without a name, which goes with the last handle of it.
fn unnamed_file() -> io::Result<File> {
    let tag: [u8; 16] = ws_crypto::random_bytes().map_err(|_| io::ErrorKind::Other)?;
    let path = std::env::temp_dir().join(format!("ws-media-{}", text::hex(&tag)));
    let mut options = File::options();
    let file = options.read(true).write(true).create_new(true).mode(0o600);
    let file = file.open(&path)?;
    fs::remove_file(&path)?;
    Ok(file)
}

/// What a server returned for one size. Only this process can reach the file,
/// so what is checked is what is stored.
struct Made(File);

impl VideoInput for Made {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<()> {
        self.0.read_exact_at(buf, offset)
    }

    fn len(&self) -> u64 {
        self.0.metadata().map_or(0, |about| about.len())
    }
}

/// Checks what came back, and stores what a player streams the video and its
/// smaller versions from, if the account has room for all of it. Two versions
/// can hold the same samples in one segment, and a derivation names an object
/// once: then this answers which one of `made` to leave out, and stores nothing.
fn store_all(
    state: &AppState,
    job: &Conversion,
    stop: &CancellationToken,
    source: &Source<'_>,
    asked: &[Asked],
    made: &[Made],
) -> Result<Result<Vec<ObjectEntry>, usize>, End> {
    let renditions: Vec<_> = asked
        .iter()
        .zip(made)
        .map(|(asked, made)| Rendition {
            pictures: made as &dyn VideoInput,
            width: asked.width,
            height: asked.height,
            max_bitrate_bps: asked.max_bps,
        })
        .collect();
    let (mut objects, mut versions, mut version) = (Vec::new(), HashMap::new(), 0);
    let mut repeats = None;
    let measured = pack(job, source, &renditions, |object| {
        version += usize::from(object.kind() == ObjectKind::InitialisationSegment);
        let (role, media_type) = entry_type(object.kind(), MediaType::Mp4);
        let entry = measure(role, media_type, &|out| object.write_to(out))?;
        let id = entry.id().to_bytes();
        if let Some(first) = versions.insert(id, version) {
            // The last version is the original itself, which stays.
            let later = if version > made.len() { first } else { version };
            repeats = Some(later - 1);
            return Err(End::Failed("two versions share a segment".to_owned()));
        }
        objects.push(entry);
        Ok(id)
    });
    if let Some(version) = repeats {
        return Ok(Err(version));
    }
    measured?;

    let hub = hub(state)?;
    let mut more = 0_u64;
    for entry in &objects {
        if !holds(&hub, job, entry)? {
            more = more.saturating_add(entry.size());
        }
    }
    Handle::current().block_on(check_room_for(hub.hosted, job.account, more))?;

    // The same input gives the same objects.
    let mut next = objects.iter();
    pack(job, source, &renditions, |object| {
        let entry = next.next();
        let entry = entry.ok_or(Failure::Internal("a video was cut in two ways"))?;
        store_one(state, job, stop, entry, &|out| object.write_to(out))?;
        Ok(entry.id().to_bytes())
    })?;
    Ok(Ok(objects))
}

/// Has `each` take the objects of the video with its smaller versions, and
/// answer the content id of each.
fn pack<'a>(
    job: &Conversion,
    source: &'a dyn VideoInput,
    renditions: &[Rendition<'a, dyn VideoInput + 'a>],
    mut each: impl FnMut(&Object<'_, dyn VideoInput + 'a>) -> Result<[u8; 33], End>,
) -> Result<(), End> {
    let (id, mut ended) = (job.original.to_bytes(), None);
    let store = |object: &Object<'_, dyn VideoInput + 'a>| {
        each(object).map_err(|end| {
            ended = Some(end);
            io::Error::other("the job ended")
        })
    };
    let packed = ws_video::repackage_with(source, &id, POST_MAX_DURATION_SECS, renditions, store);
    match (packed, ended) {
        (_, Some(end)) => Err(end),
        // Reading failed, here or at the provider.
        (Err(Refusal::Io(why)), None) => Err(End::Postponed(why)),
        (Err(refusal), None) => Err(End::Failed(refusal.to_string())),
        (Ok(_), None) => Ok(()),
    }
}

/// Whether the account of `job` already pays for the object.
fn holds(hub: &Hub<'_>, job: &Conversion, entry: &ObjectEntry) -> Result<bool, Failure> {
    let held = hub.hosted.storage.held_size(job.account, entry.id());
    let held = Handle::current().block_on(held).map_err(storage)?;
    Ok(held == Some(entry.size()))
}

/// Stores one object, unless the account has it already, nobody waits for the
/// job any more, or it lost its video.
fn store_one(
    state: &AppState,
    job: &Conversion,
    stop: &CancellationToken,
    entry: &ObjectEntry,
    write: &dyn Fn(&mut dyn Write) -> io::Result<()>,
) -> Result<(), End> {
    if stop.is_cancelled() {
        return Err(End::Postponed(LOST.to_owned()));
    }
    let (hub, users) = (hub(state)?, users(state)?);
    let working = store::settle(state.pool(), hub.directory, users, job, Progress::Working);
    if !Handle::current().block_on(working)? {
        return Err(End::Failed(LOST.to_owned()));
    }
    if !holds(&hub, job, entry)? {
        upload(state, job.account, &job.original, entry, write)?;
    }
    Ok(())
}

/// Signs a derivation of `objects` for every live manifest with the video, and
/// ends the job. Without any, the video keeps what the scan stored. What is at
/// a node then, or did not get there, leaves the hosted provider.
fn attach(
    state: &AppState,
    job: &Conversion,
    stop: &CancellationToken,
    objects: &[ObjectEntry],
) -> Result<(), End> {
    let (hub, users) = (hub(state)?, users(state)?);
    let runtime = Handle::current();
    let (pool, directory, video) = (state.pool(), hub.directory, &job.original);
    let sign_all = |may_stop: bool| {
        let Some(last) = objects.last() else {
            return Ok(());
        };
        let signer = state.derivation_signer();
        let signer = signer.ok_or(Failure::Internal("the app has no signer of derivations"))?;
        for manifest in runtime.block_on(store::lacking(pool, directory, video, &last.id()))? {
            if may_stop && stop.is_cancelled() {
                return Err(Failure::Internal(LOST));
            }
            let shown = Attach::Shown(users);
            let attached = hub.attach(signer, &manifest, video, objects.to_vec(), shown);
            match runtime.block_on(attached) {
                // Taken away meanwhile, its account has no room, or its node
                // does not take it now: it keeps what it has.
                Ok(())
                | Err(Failure::Refused {
                    code:
                        Code::ManifestNotFound
                        | Code::Delisted
                        | Code::AccountDeleted
                        | Code::StorageFull
                        | Code::NodeUnreachable
                        | Code::NodeRefused
                        | Code::NodeFull,
                    ..
                }) => {}
                Err(failure) => return Err(failure),
            }
        }
        Ok(())
    };
    sign_all(true)?;
    let done = store::settle(pool, directory, users, job, Progress::Done(objects));
    if runtime.block_on(done)? {
        // A manifest that was registered since the first pass, and before the
        // job was done, got what the scan stored.
        sign_all(false)?;
    }
    let accounts = runtime.block_on(store::accounts_with(pool, video))?;
    for account in accounts.into_iter().chain([job.account]) {
        runtime.block_on(end_all_made(pool, account, *video))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn asked(width: u32, height: u32, average_bps: u64) -> Vec<(u32, u32)> {
        let asked = sizes((width, height), average_bps);
        asked.iter().map(|a| (a.width, a.height)).collect()
    }

    /// Smaller sizes of the same shape, each side even and none above level
    /// 3.1, and the video's own size only where it saves bytes.
    #[test]
    fn a_video_gets_the_sizes_that_help() {
        let usual = [(1280, 720), (854, 480), (640, 360)];
        assert_eq!(asked(1920, 1080, 1_000_000), usual);
        assert_eq!(
            asked(1080, 1920, 1_000_000),
            usual.map(|(long, short)| (short, long))
        );
        assert_eq!(asked(1280, 720, 3_750_001), usual);
        assert_eq!(asked(1280, 720, 3_750_000), usual[1..]);
        // 2.4 to 1: 1728 by 720 would be 108 by 45 blocks, and 614 lines still
        // 93 by 39, which is 3627. 612 lines are 92 by 39, which is 3588.
        assert_eq!(asked(1920, 800, 0), [(1468, 612), (1152, 480), (864, 360)]);
        assert_eq!(asked(320, 240, 25_000_000), []);
        assert_eq!(asked(65_535, 1080, 25_000_000), []);
    }
}
