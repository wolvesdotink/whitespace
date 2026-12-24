//! A backend on an S3-compatible bucket.

use std::collections::HashMap;
use std::io::ErrorKind;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use bytes::Bytes;
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinSet;
use ws_s3::{Bucket, Error, MIN_PART_LEN, Part, UploadId};

use super::exclusive::{ClaimHold, Claims, Fence, Fences};
use super::{ClaimReleased, StagedWriter, StorageBackend};
use crate::{GenerationId, StorageError};

/// What the key of every generation starts with. The rest is the text form
/// of its id.
const PREFIX: &str = "generations/";

/// How many uploads may run at once. Each holds one part in memory, so
/// together they take 320 MiB.
const MAX_WRITERS: usize = 64;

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
/// At most 64 generations are staged at once, which bounds the memory
/// whatever the limits of the callers are. One more is refused with
/// [`StorageError::Unavailable`] before its first byte.
///
/// # Missing and unavailable
///
/// Only the bucket's own word that it has no such object makes a generation
/// missing. Every other failure, a missing bucket and a refused key too, is
/// [`StorageError::Unavailable`].
///
/// # Fences
///
/// The fences live in this process, as those of
/// [`FsBackend`](crate::FsBackend).
#[derive(Clone)]
pub struct S3Backend {
    shared: Arc<Shared>,
}

struct Shared {
    bucket: Bucket,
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
    /// A backend on `bucket`, which nothing else writes to.
    pub fn new(bucket: Bucket) -> Self {
        Self {
            shared: Arc::new(Shared {
                bucket,
                fences: Fences::new(),
                claims: Claims::default(),
                writers: Arc::new(Semaphore::new(MAX_WRITERS)),
                staged: Mutex::default(),
            }),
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
        let bucket = &self.shared.bucket;
        let key = key(generation);
        // A part on its way can outlive the end of its upload, and a request
        // to begin one can come through after its answer was lost.
        let mut rounds = 0..ABORT_ROUNDS;
        loop {
            let unfinished = bucket.unfinished(&key).await.map_err(unavailable)?;
            if unfinished.is_empty() {
                break;
            }
            if rounds.next().is_none() {
                let text = "a multipart upload does not end".to_owned();
                return Err(StorageError::Unavailable(text));
            }
            for upload in unfinished {
                let ended = bucket.abort(&upload.key, &upload.id).await;
                ended.map_err(unavailable)?;
            }
        }
        bucket.delete(&key).await.map_err(unavailable)
    }

    async fn list(&self) -> Result<Vec<GenerationId>, StorageError> {
        let bucket = &self.shared.bucket;
        let objects = bucket.list(PREFIX).await.map_err(unavailable)?;
        let uploads = bucket.unfinished(PREFIX).await.map_err(unavailable)?;
        let keys = objects.iter().map(|object| &object.key);
        let keys = keys.chain(uploads.iter().map(|upload| &upload.key));
        let mut found: Vec<_> = keys.filter_map(|key| generation_of(key)).collect();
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
    /// The writer's place among [`MAX_WRITERS`].
    _permit: OwnedSemaphorePermit,
}

impl S3Writer {
    /// Sends the buffer as the next part, and begins the upload before the
    /// first.
    async fn send(&mut self, staged: &mut Staged) -> Result<(), StorageError> {
        let (bucket, key) = (&self.shared.bucket, key(self.generation));
        let failed = |error| failed(self.generation, error);
        let upload = match staged.upload.take() {
            Some(upload) => upload,
            None => bucket.begin(&key).await.map_err(failed)?,
        };
        let upload = staged.upload.insert(upload);
        let number = u32::try_from(staged.parts.len()).unwrap_or(u32::MAX);
        let number = number.saturating_add(1);
        let body = Bytes::from(std::mem::take(&mut self.buffer));
        let part = bucket.send_part(&key, upload, number, body).await;
        staged.parts.push(part.map_err(failed)?);
        Ok(())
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
        let key = key(self.generation);
        let ended = if staged.upload.is_some() {
            self.send(&mut staged).await?;
            let Some(upload) = &staged.upload else {
                return Err(StorageError::Corrupt("a sent part has no upload"));
            };
            let bucket = &self.shared.bucket;
            let (parts, len) = (&staged.parts, self.written);
            bucket.complete(&key, upload, parts, len).await
        } else {
            let body = Bytes::from(std::mem::take(&mut self.buffer));
            self.shared.bucket.put(&key, body).await
        };
        ended.map_err(|error| failed(self.generation, error))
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
