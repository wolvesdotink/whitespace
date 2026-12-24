//! A backend on an S3-compatible bucket.

mod claim;

use std::collections::HashMap;
use std::io::ErrorKind;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinSet;
use ws_s3::{Bucket, Error, MIN_PART_LEN, Part, UploadId};

pub use claim::ClaimTimings;

use self::claim::BucketClaim;
use super::exclusive::{ClaimHold, Claims, Fence, Fences};
use super::{ClaimReleased, StagedWriter, StorageBackend};
use crate::state::{BackendBinding, Inventory};
use crate::{BackendId, GenerationId, StorageError};

/// What the key of every generation starts with. The rest is the text form
/// of its id.
const PREFIX: &str = "generations/";

/// The object that holds the bucket's [`BackendId`].
const INSTANCE: &str = "instance";

/// The object that holds the binding intent: the instance id a binding
/// picked, written before the provider state records it.
const INTENT: &str = "instance.binding";

/// How many sizes the backend asks the bucket for at once.
const SIZES_AT_ONCE: usize = 32;

/// How long a creation may ask the bucket whether the generation exists. The
/// caller holds the database lock of the grant.
const CREATE_WITHIN: Duration = Duration::from_secs(10);

/// How often a deletion looks for multipart uploads that outlived it.
const ABORT_ROUNDS: usize = 5;

/// Stores each generation as one object `generations/<generation>` of a
/// bucket. Clones share it.
///
/// # Staged generations
///
/// A writer keeps up to one part, 5 MiB, in memory. A generation that fits
/// in it reaches the bucket whole, in
/// [`make_durable`](StagedWriter::make_durable). A longer one goes there as
/// a multipart upload, which the bucket shows to no reader before it is
/// completed. So a crash leaves an unfinished upload or nothing, and never
/// an object with a part of the bytes. [`list`](StorageBackend::list)
/// reports unfinished uploads, and [`delete`](StorageBackend::delete) ends
/// them.
///
/// At most [`MAX_UPLOADS`](Self::MAX_UPLOADS) generations are staged at once, which bounds the memory
/// whatever the limits of the callers are. One more is refused with
/// [`StorageError::Unavailable`] before its first byte.
///
/// # Missing and unavailable
///
/// Only the bucket's own word that it has no such object makes a generation
/// missing. Every other failure, a missing bucket and a refused key too, is
/// [`StorageError::Unavailable`].
///
/// # Exclusive control
///
/// The bucket belongs to one provider alone: nothing else writes to it or
/// deletes from it, no lifecycle rule either. [`open`](Self::open) takes a
/// claim in the bucket itself, which keeps every other process off, also
/// one with a copy of the database, whose restart recovery would delete
/// what the copy does not name. Whoever cannot renew the claim stops writing
/// and deleting before another process can take it over. The fences of the
/// [`StorageBackend`] contract therefore live in this process, as those of
/// [`FsBackend`](crate::FsBackend).
#[derive(Clone)]
pub struct S3Backend {
    shared: Arc<Shared>,
}

struct Shared {
    bucket: Arc<Bucket>,
    /// The claim of this process. Every write to the bucket and every
    /// deletion runs in its [`while_held`](BucketClaim::while_held).
    claim: BucketClaim,
    fences: Fences,
    claims: Claims,
    writers: Arc<Semaphore>,
    /// The generations whose writers live.
    staged: Mutex<HashMap<GenerationId, Arc<tokio::sync::Mutex<Staged>>>>,
}

/// What the bucket has of a generation that is being written. Its writer
/// holds the lock around each request, and a deletion takes it before it
/// deletes, so that no request of the writer comes after the deletion.
#[derive(Default)]
struct Staged {
    deleted: bool,
    upload: Option<UploadId>,
    parts: Vec<Part>,
}

/// The claim of one provider on an [`S3Backend`] and its clones, see
/// [`StorageBackend::claim`].
pub struct S3Claim {
    _hold: Arc<ClaimHold>,
    _shared: Arc<Shared>,
}

impl S3Backend {
    /// How many generations may be staged at once. Each holds one part in
    /// memory, so together they take 320 MiB.
    pub const MAX_UPLOADS: usize = 64;

    /// Opens a backend on `bucket`, whose service must know conditional
    /// writes, and which must never have kept old versions of its objects.
    ///
    /// After an orderly [`release`](Self::release) this takes a few
    /// requests. If the last process stopped without one, it waits for
    /// [`ClaimTimings::take_over`] to see that the process has ended.
    ///
    /// # Errors
    ///
    /// [`StorageError::Unfit`] if the bucket cannot keep the promises of a
    /// backend, [`StorageError::BackendClaimed`] if another process uses it,
    /// and [`StorageError::Unavailable`].
    pub async fn open(bucket: Bucket, timings: ClaimTimings) -> Result<Self, StorageError> {
        match bucket.versioned().await {
            Ok(false) => {}
            Ok(true) => {
                return Err(StorageError::Unfit(
                    "the bucket keeps old versions of its objects, or once did, so a deletion \
                     can leave people's files behind. Use a new bucket without versioning"
                        .to_owned(),
                ));
            }
            Err(error @ (Error::Unreachable(..) | Error::Busy(..))) => {
                return Err(unavailable(error));
            }
            Err(error) => {
                return Err(StorageError::Unfit(format!(
                    "the service does not say whether the bucket keeps old versions of its \
                     objects, and a deletion would then leave people's files behind ({error})"
                )));
            }
        }
        let bucket = Arc::new(bucket);
        let claim = BucketClaim::take(Arc::clone(&bucket), timings).await?;
        Ok(Self {
            shared: Arc::new(Shared {
                bucket,
                claim,
                fences: Fences::new(),
                claims: Claims::default(),
                writers: Arc::new(Semaphore::new(Self::MAX_UPLOADS)),
                staged: Mutex::default(),
            }),
        })
    }

    /// Ends once another process took the bucket over, or
    /// [`release`](Self::release) was called. Every write fails from then
    /// on, so the process should stop.
    pub async fn lost(&self) {
        self.shared.claim.lost().await;
    }

    /// Gives the bucket up, so that the next process can open it without a
    /// wait. Every write through this backend and its clones fails from the
    /// call on.
    ///
    /// # Errors
    ///
    /// [`StorageError::Unavailable`]. The next process then waits.
    pub async fn release(&self) -> Result<(), StorageError> {
        self.shared.claim.release().await
    }

    /// The id in the object `key`, or `None` without the object.
    async fn read_id(&self, key: &str) -> Result<Option<BackendId>, StorageError> {
        match self.shared.bucket.get(key, 64).await {
            Ok(id) => BackendId::from_slice(&id).map(Some),
            Err(Error::NoSuchKey) => Ok(None),
            Err(error) => Err(unavailable(error)),
        }
    }

    async fn write_id(&self, key: &str, id: BackendId) -> Result<(), StorageError> {
        let id = Bytes::copy_from_slice(id.as_bytes());
        let write = async { self.shared.bucket.put(key, id).await.map_err(unavailable) };
        self.shared.claim.while_held(write).await
    }
}

/// An object is durable once the bucket confirmed it, so no step here needs
/// the syncs of [`FsBackend`](crate::FsBackend).
impl BackendBinding for S3Backend {
    async fn instance_id(&self) -> Result<Option<BackendId>, StorageError> {
        self.read_id(INSTANCE).await
    }

    async fn binding_intent(&self) -> Result<Option<BackendId>, StorageError> {
        self.read_id(INTENT).await
    }

    async fn write_binding_intent(&self, id: BackendId) -> Result<(), StorageError> {
        if self.read_id(INSTANCE).await?.is_some() {
            return Err(StorageError::StateMismatch("the bucket has an instance id"));
        }
        self.write_id(INTENT, id).await
    }

    async fn install_instance_id(&self, id: BackendId) -> Result<(), StorageError> {
        match self.read_id(INSTANCE).await? {
            Some(found) if found == id => {}
            Some(_) => {
                return Err(StorageError::StateMismatch(
                    "the bucket has another instance id",
                ));
            }
            None if self.read_id(INTENT).await? == Some(id) => self.write_id(INSTANCE, id).await?,
            None => {
                return Err(StorageError::StateMismatch(
                    "the bucket holds no binding intent for this id",
                ));
            }
        }
        let shared = &self.shared;
        let remove = async { shared.bucket.delete(INTENT).await.map_err(unavailable) };
        shared.claim.while_held(remove).await
    }

    async fn inventory(&self) -> Result<Inventory, StorageError> {
        let (published, mut staged) = self.shared.generations().await?;
        staged.retain(|generation| published.binary_search(generation).is_err());
        Ok(Inventory { published, staged })
    }

    async fn published_len(&self, generation: GenerationId) -> Result<Option<u64>, StorageError> {
        match self.shared.size(generation).await {
            Ok(len) => Ok(Some(len)),
            Err(StorageError::MissingGeneration(_)) => Ok(None),
            Err(error) => Err(error),
        }
    }
}

impl std::fmt::Debug for S3Backend {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("S3Backend").finish_non_exhaustive()
    }
}

impl Shared {
    fn staged(
        &self,
    ) -> std::sync::MutexGuard<'_, HashMap<GenerationId, Arc<tokio::sync::Mutex<Staged>>>> {
        self.staged.lock().unwrap_or_else(PoisonError::into_inner)
    }

    async fn size(&self, generation: GenerationId) -> Result<u64, StorageError> {
        let size = self.bucket.length(&key(generation)).await;
        size.map_err(|error| failed(generation, error))
    }

    /// The generations with an object and those with an unfinished upload,
    /// each sorted.
    async fn generations(&self) -> Result<(Vec<GenerationId>, Vec<GenerationId>), StorageError> {
        let objects = self.bucket.list(PREFIX).await.map_err(unavailable)?;
        let uploads = self.bucket.unfinished(PREFIX).await.map_err(unavailable)?;
        let objects = objects
            .iter()
            .filter_map(|object| generation_of(&object.key));
        let uploads = uploads
            .iter()
            .filter_map(|upload| generation_of(&upload.key));
        let (mut published, mut staged): (Vec<_>, Vec<_>) = (objects.collect(), uploads.collect());
        published.sort_unstable();
        staged.sort_unstable();
        staged.dedup();
        Ok((published, staged))
    }

    /// Ends every multipart upload of `generation` and deletes its object.
    async fn erase(&self, generation: GenerationId) -> Result<(), StorageError> {
        let key = key(generation);
        // A part on its way can outlive the end of its upload, and a request
        // to begin one can come through after its answer was lost.
        let mut rounds = 0..ABORT_ROUNDS;
        loop {
            let unfinished = self.bucket.unfinished(&key).await.map_err(unavailable)?;
            if unfinished.is_empty() {
                break;
            }
            if rounds.next().is_none() {
                let text = "a multipart upload does not end".to_owned();
                return Err(StorageError::Unavailable(text));
            }
            for upload in unfinished {
                let ended = self.bucket.abort(&upload.key, &upload.id).await;
                ended.map_err(unavailable)?;
            }
        }
        self.bucket.delete(&key).await.map_err(unavailable)
    }
}

fn key(generation: GenerationId) -> String {
    format!("{PREFIX}{generation}")
}

/// The generation of an object or an upload under [`PREFIX`], or `None` for
/// a key that this backend did not write.
fn generation_of(key: &str) -> Option<GenerationId> {
    GenerationId::from_text(key.strip_prefix(PREFIX)?)
}

/// The error of a call about one generation.
fn failed(generation: GenerationId, error: Error) -> StorageError {
    match error {
        Error::NoSuchKey | Error::NoSuchUpload => StorageError::MissingGeneration(generation),
        Error::OutOfRange => StorageError::Io {
            what: "read generation",
            source: ErrorKind::UnexpectedEof.into(),
        },
        error => unavailable(error),
    }
}

fn unavailable(error: Error) -> StorageError {
    StorageError::Unavailable(error.to_string())
}

impl StorageBackend for S3Backend {
    type Writer = S3Writer;
    type Fence = Fence;
    type Claim = S3Claim;

    /// A quarter of the requests of the default, each of which waits for a
    /// round trip.
    const READ_LEN: usize = 1024 * 1024;

    fn claim(&self) -> Result<(S3Claim, ClaimReleased), StorageError> {
        let (hold, released) = self.shared.claims.claim()?;
        let claim = S3Claim {
            _hold: hold,
            _shared: Arc::clone(&self.shared),
        };
        Ok((claim, released))
    }

    async fn fence(&self, generation: GenerationId) -> Result<Fence, StorageError> {
        Ok(self.shared.fences.take(generation).await)
    }

    fn try_fence(&self, generation: GenerationId) -> Result<Option<Fence>, StorageError> {
        Ok(self.shared.fences.try_take(generation))
    }

    async fn create(
        &self,
        generation: GenerationId,
        fence: Fence,
    ) -> Result<S3Writer, StorageError> {
        self.shared.fences.check(&fence, generation)?;
        let exists = || StorageError::Io {
            what: "generation exists",
            source: ErrorKind::AlreadyExists.into(),
        };
        let writers = Arc::clone(&self.shared.writers);
        let permit = writers.try_acquire_owned().map_err(|_| {
            StorageError::Unavailable("as many uploads run as the memory allows".to_owned())
        })?;
        if self.shared.staged().contains_key(&generation) {
            return Err(exists());
        }
        // It also finds an outage before the client sends the bytes.
        let size = tokio::time::timeout(CREATE_WITHIN, self.shared.size(generation));
        match size.await {
            Ok(Err(StorageError::MissingGeneration(_))) => {}
            Ok(Err(error)) => return Err(error),
            Ok(Ok(_)) => return Err(exists()),
            Err(_) => {
                let text = format!("the bucket did not answer in {CREATE_WITHIN:?}");
                return Err(StorageError::Unavailable(text));
            }
        }
        // The fence kept every other creation of this generation out.
        let staged = Arc::<tokio::sync::Mutex<Staged>>::default();
        self.shared.staged().insert(generation, Arc::clone(&staged));
        Ok(S3Writer {
            generation,
            shared: Arc::clone(&self.shared),
            staged,
            buffer: Vec::new(),
            written: 0,
            _permit: permit,
        })
    }

    async fn read_range(
        &self,
        generation: GenerationId,
        offset: u64,
        len: usize,
    ) -> Result<Vec<u8>, StorageError> {
        if len == 0 {
            self.shared.size(generation).await?;
            return Ok(Vec::new());
        }
        let read = self.shared.bucket.read(&key(generation), offset, len).await;
        let (bytes, _) = read.map_err(|error| failed(generation, error))?;
        Ok(Vec::from(bytes))
    }

    async fn size(&self, generation: GenerationId) -> Result<u64, StorageError> {
        self.shared.size(generation).await
    }

    async fn sizes(&self, generations: &[GenerationId]) -> Result<Vec<Option<u64>>, StorageError> {
        let mut sizes = vec![None; generations.len()];
        let mut left = generations.iter().copied().enumerate();
        // Dropping the set stops the requests that still run.
        let mut asked = JoinSet::new();
        loop {
            while asked.len() < SIZES_AT_ONCE
                && let Some((i, generation)) = left.next()
            {
                let shared = Arc::clone(&self.shared);
                asked.spawn(async move { (i, shared.size(generation).await) });
            }
            match asked.join_next().await {
                None => return Ok(sizes),
                Some(Ok((i, Ok(size)))) => sizes[i] = Some(size),
                Some(Ok((_, Err(StorageError::MissingGeneration(_))))) => {}
                Some(Ok((_, Err(error)))) => return Err(error),
                Some(Err(_)) => return Err(StorageError::Task),
            }
        }
    }

    async fn delete(&self, generation: GenerationId, fence: Fence) -> Result<(), StorageError> {
        self.shared.fences.check(&fence, generation)?;
        let staged = self.shared.staged().get(&generation).cloned();
        if let Some(staged) = staged {
            // Waits for the request that the writer has under way.
            staged.lock().await.deleted = true;
        }
        let erase = self.shared.erase(generation);
        self.shared.claim.while_held(erase).await
    }

    async fn list(&self) -> Result<Vec<GenerationId>, StorageError> {
        let (mut found, staged) = self.shared.generations().await?;
        found.extend(staged);
        found.sort_unstable();
        found.dedup();
        Ok(found)
    }
}

/// Writes one staged generation of an [`S3Backend`].
pub struct S3Writer {
    generation: GenerationId,
    shared: Arc<Shared>,
    staged: Arc<tokio::sync::Mutex<Staged>>,
    /// The bytes that the bucket does not have yet, at most one part.
    buffer: Vec<u8>,
    /// The length of the generation so far.
    written: u64,
    /// The writer's place among [`S3Backend::MAX_UPLOADS`].
    _permit: OwnedSemaphorePermit,
}

impl S3Writer {
    /// Sends the buffer as the next part, and begins the upload before the
    /// first.
    async fn send(&mut self, staged: &mut Staged) -> Result<(), StorageError> {
        let (bucket, key) = (&self.shared.bucket, key(self.generation));
        let body = Bytes::from(std::mem::take(&mut self.buffer));
        let send = async {
            let upload = match staged.upload.take() {
                Some(upload) => upload,
                None => bucket.begin(&key).await?,
            };
            let upload = staged.upload.insert(upload);
            let number = u32::try_from(staged.parts.len()).unwrap_or(u32::MAX);
            let number = number.saturating_add(1);
            let part = bucket.send_part(&key, upload, number, body).await?;
            staged.parts.push(part);
            Ok(())
        };
        let send = async { send.await.map_err(|error| failed(self.generation, error)) };
        self.shared.claim.while_held(send).await
    }

    /// Publishes the generation out of the parts and the buffer.
    async fn publish(&mut self, staged: &mut Staged) -> Result<(), StorageError> {
        let key = key(self.generation);
        if staged.upload.is_some() {
            self.send(staged).await?;
        }
        let bucket = &self.shared.bucket;
        let body = Bytes::from(std::mem::take(&mut self.buffer));
        let publish = async {
            let published = match &staged.upload {
                Some(upload) => {
                    let (parts, len) = (&staged.parts, self.written);
                    bucket.complete(&key, upload, parts, len).await
                }
                None => bucket.put(&key, body).await,
            };
            published.map_err(|error| failed(self.generation, error))
        };
        self.shared.claim.while_held(publish).await
    }
}

impl StagedWriter for S3Writer {
    async fn append(&mut self, mut bytes: &[u8]) -> Result<(), StorageError> {
        while !bytes.is_empty() {
            // A full buffer waits for the next byte: the last part goes with
            // the end of the upload.
            if self.buffer.len() >= MIN_PART_LEN {
                let staged = Arc::clone(&self.staged);
                let mut staged = staged.lock().await;
                if staged.deleted {
                    return Err(StorageError::MissingGeneration(self.generation));
                }
                self.send(&mut staged).await?;
            }
            let free = MIN_PART_LEN.saturating_sub(self.buffer.len());
            let (now, later) = bytes.split_at_checked(free).unwrap_or((bytes, &[]));
            self.buffer.extend_from_slice(now);
            self.written = self.written.saturating_add(now.len() as u64);
            bytes = later;
        }
        Ok(())
    }

    async fn make_durable(mut self) -> Result<(), StorageError> {
        let staged = Arc::clone(&self.staged);
        let mut staged = staged.lock().await;
        if staged.deleted {
            return Err(StorageError::MissingGeneration(self.generation));
        }
        self.publish(&mut staged).await
    }
}

impl Drop for S3Writer {
    /// What the bucket has of the generation stays, for
    /// [`S3Backend::list`](StorageBackend::list) and
    /// [`S3Backend::delete`](StorageBackend::delete) to find.
    fn drop(&mut self) {
        self.shared.staged().remove(&self.generation);
    }
}
