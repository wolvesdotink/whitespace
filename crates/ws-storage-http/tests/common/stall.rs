//! A storage backend that holds one read until the test lets it go, for
//! downloads whose storage is slow while their client keeps reading.

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tokio::sync::Semaphore;
use ws_storage::{ClaimReleased, FsBackend, GenerationId, StorageBackend, StorageError};

use super::WAIT_LIMIT;

/// The test's view of the held read.
#[derive(Clone)]
pub struct Stall(Arc<State>);

struct State {
    /// The offset of the read to hold.
    offset: u64,
    armed: AtomicBool,
    reached: Semaphore,
    release: Semaphore,
}

impl Stall {
    /// Holds the first read that starts at `offset`.
    pub fn at(offset: u64) -> Self {
        Self(Arc::new(State {
            offset,
            armed: AtomicBool::new(true),
            reached: Semaphore::new(0),
            release: Semaphore::new(0),
        }))
    }

    /// Waits until the read is held.
    pub async fn reached(&self) {
        tokio::time::timeout(WAIT_LIMIT, self.0.reached.acquire())
            .await
            .expect("no read reached the stall")
            .unwrap()
            .forget();
    }

    /// Lets the held read go on.
    pub fn release(&self) {
        self.0.release.add_permits(1);
    }
}

/// [`FsBackend`] with one read held by a [`Stall`].
#[derive(Clone)]
pub struct StallingBackend {
    pub inner: FsBackend,
    pub stall: Stall,
}

impl StorageBackend for StallingBackend {
    type Writer = <FsBackend as StorageBackend>::Writer;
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
        self.inner.create(generation, fence).await
    }

    async fn read_range(
        &self,
        generation: GenerationId,
        offset: u64,
        len: usize,
    ) -> Result<Vec<u8>, StorageError> {
        let state = &self.stall.0;
        if offset == state.offset && state.armed.swap(false, Ordering::SeqCst) {
            state.reached.add_permits(1);
            state.release.acquire().await.unwrap().forget();
        }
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
