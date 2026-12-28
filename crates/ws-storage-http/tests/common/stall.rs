//! A storage backend that holds one read or one write until the test lets
//! it go: for downloads whose storage is slow while their client keeps
//! reading, and for uploads that are in the middle of a write.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::sync::Semaphore;
use ws_storage::{
    ClaimReleased, FsBackend, GenerationId, HubKeys, ManualClock, PgStateStore, Provider,
    ProviderOptions, StagedWriter, StorageBackend, StorageError,
};

use super::{Fixture, WAIT_LIMIT, WATCH};

/// The test's view of the held read or write.
#[derive(Clone)]
pub struct Stall(Arc<State>);

struct State {
    /// The offset of the read or write to hold.
    offset: u64,
    writes: bool,
    armed: AtomicBool,
    reached: Semaphore,
    release: Semaphore,
}

impl Stall {
    /// Holds the first read that starts at `offset`.
    pub fn at(offset: u64) -> Self {
        Self::new(offset, false)
    }

    /// Holds the first write that starts at `offset`, after half of its
    /// bytes.
    pub fn write_at(offset: u64) -> Self {
        Self::new(offset, true)
    }

    fn new(offset: u64, writes: bool) -> Self {
        Self(Arc::new(State {
            offset,
            writes,
            armed: AtomicBool::new(true),
            reached: Semaphore::new(0),
            release: Semaphore::new(0),
        }))
    }

    async fn hold(&self, offset: u64, write: bool) {
        let state = &self.0;
        if (offset, write) == (state.offset, state.writes)
            && state.armed.swap(false, Ordering::SeqCst)
        {
            state.reached.add_permits(1);
            state.release.acquire().await.unwrap().forget();
        }
    }

    /// Waits until the read or write is held.
    pub async fn reached(&self) {
        tokio::time::timeout(WAIT_LIMIT, self.0.reached.acquire())
            .await
            .expect("nothing reached the stall")
            .unwrap()
            .forget();
    }

    /// Lets it go on.
    pub fn release(&self) {
        self.0.release.add_permits(1);
    }
}

/// [`FsBackend`] with one read or write held by a [`Stall`].
#[derive(Clone)]
pub struct StallingBackend {
    pub inner: FsBackend,
    pub stall: Stall,
}

/// The writer of a [`StallingBackend`].
pub struct StallingWriter {
    inner: <FsBackend as StorageBackend>::Writer,
    written: u64,
    stall: Stall,
}

impl StagedWriter for StallingWriter {
    async fn append(&mut self, bytes: &[u8]) -> Result<(), StorageError> {
        let (first, second) = bytes.split_at(bytes.len() / 2);
        self.inner.append(first).await?;
        self.stall.hold(self.written, true).await;
        self.inner.append(second).await?;
        self.written += bytes.len() as u64;
        Ok(())
    }

    async fn make_durable(self) -> Result<(), StorageError> {
        self.inner.make_durable().await
    }
}

impl StorageBackend for StallingBackend {
    type Writer = StallingWriter;
    type Fence = <FsBackend as StorageBackend>::Fence;
    type Claim = <FsBackend as StorageBackend>::Claim;

    fn claim(&self) -> Result<(Self::Claim, ClaimReleased), StorageError> {
        self.inner.claim()
    }

    async fn fence(&self, generation: GenerationId) -> Result<Self::Fence, StorageError> {
        self.inner.fence(generation).await
    }

    fn try_fence(&self, generation: GenerationId) -> Result<Option<Self::Fence>, StorageError> {
        self.inner.try_fence(generation)
    }

    async fn create(
        &self,
        generation: GenerationId,
        fence: Self::Fence,
    ) -> Result<Self::Writer, StorageError> {
        Ok(StallingWriter {
            inner: self.inner.create(generation, fence).await?,
            written: 0,
            stall: self.stall.clone(),
        })
    }

    async fn read_range(
        &self,
        generation: GenerationId,
        offset: u64,
        len: usize,
    ) -> Result<Vec<u8>, StorageError> {
        self.stall.hold(offset, false).await;
        self.inner.read_range(generation, offset, len).await
    }

    async fn size(&self, generation: GenerationId) -> Result<u64, StorageError> {
        self.inner.size(generation).await
    }

    async fn delete(
        &self,
        generation: GenerationId,
        fence: Self::Fence,
    ) -> Result<(), StorageError> {
        self.inner.delete(generation, fence).await
    }

    async fn list(&self) -> Result<Vec<GenerationId>, StorageError> {
        self.inner.list().await
    }
}

/// The provider of `f`, started again over a backend with `stall`.
pub async fn stalling_provider(
    f: &mut Fixture,
    stall: &Stall,
) -> Provider<StallingBackend, PgStateStore, HubKeys, ManualClock> {
    f.close_provider().await;
    let provider = Provider::with_options(
        f.provider_id,
        StallingBackend {
            inner: f.backend.clone(),
            stall: stall.clone(),
        },
        PgStateStore::new(f.pool.clone()),
        HubKeys::new(f.hub.verifying_key().clone()),
        f.clock.clone(),
        ProviderOptions {
            watch: WATCH,
            ..ProviderOptions::default()
        },
    )
    .unwrap();
    provider.recover().await.unwrap();
    provider
}
