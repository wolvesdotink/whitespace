//! The provider: the operations a transport calls.

mod delist;
mod download;
mod lease;
mod recovery;
mod sweep;
mod upload;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use tracing::warn;
use ws_protocol::{ProviderId, UnixTime};

pub use download::{ByteRange, Download};
pub use recovery::RecoveryReport;
pub use sweep::SweepReport;
pub use upload::{Upload, UploadReceipt};

#[cfg(feature = "test-hooks")]
use crate::hooks::Hooks;
use crate::{
    GenerationId, KeySource, ProviderError, StateStore, StorageBackend, StorageError, SystemClock,
};

/// How many bytes a download reads per chunk, and restart recovery per
/// read when it verifies staged bytes again.
pub const CHUNK_LEN: usize = 256 * 1024;

/// How many rows a sweep or recovery fetches per query.
const BATCH: u32 = 256;

/// A storage provider of protocol version 1, built from a byte store, a
/// state store, the hub keys and the system clock.
///
/// A transport, such as the HTTP API of the hub's hosted storage or of
/// `ws-node`, calls these operations:
///
/// - [`recover`](Self::recover) once at start, before anything else
///   (section 10.3 and 10.4 "Restart");
/// - [`start_upload`](Self::start_upload), then [`Upload::write`] for each
///   piece and [`Upload::finish`] or [`Upload::abort`] (section 10.3);
/// - [`accept_lease`](Self::accept_lease) (sections 10.4 and 10.5);
/// - [`open`](Self::open), then [`Download::next_chunk`] (section 11);
/// - [`sweep`](Self::sweep) regularly, at least every few minutes, so that
///   bytes are deleted within the hour section 10.4 allows;
/// - [`delist`](Self::delist) when the hub delists a content id
///   (section 16).
///
/// Clones share everything.
pub struct Provider<B, S, K, C> {
    inner: Arc<Inner<B, S, K, C>>,
}

struct Inner<B, S, K, C> {
    id: ProviderId,
    backend: B,
    state: S,
    keys: K,
    clock: C,
    recovered: AtomicBool,
    #[cfg(feature = "test-hooks")]
    hooks: Hooks,
}

impl<B, S, K, C> Clone for Provider<B, S, K, C> {
    fn clone(&self) -> Self {
        Self {
            inner: Arc::clone(&self.inner),
        }
    }
}

impl<B, S, K, C> Provider<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    /// A provider whose identity key has the key id `id`. It takes no
    /// uploads, leases or downloads before [`recover`](Self::recover) ran.
    pub fn new(id: ProviderId, backend: B, state: S, keys: K, clock: C) -> Self {
        Self {
            inner: Arc::new(Inner {
                id,
                backend,
                state,
                keys,
                clock,
                recovered: AtomicBool::new(false),
                #[cfg(feature = "test-hooks")]
                hooks: Hooks::new(),
            }),
        }
    }

    /// Like [`new`](Self::new), with test hooks.
    #[cfg(feature = "test-hooks")]
    pub fn with_hooks(
        id: ProviderId,
        backend: B,
        state: S,
        keys: K,
        clock: C,
        hooks: Hooks,
    ) -> Self {
        Self {
            inner: Arc::new(Inner {
                id,
                backend,
                state,
                keys,
                clock,
                recovered: AtomicBool::new(false),
                hooks,
            }),
        }
    }

    /// The provider id this provider accepts grants and leases for.
    pub fn id(&self) -> ProviderId {
        self.inner.id
    }

    /// The byte store.
    pub fn backend(&self) -> &B {
        &self.inner.backend
    }

    /// The state store.
    pub fn state(&self) -> &S {
        &self.inner.state
    }

    /// The provider clock, read and stored durably, section 10.3.
    async fn provider_clock(&self) -> Result<UnixTime, StorageError> {
        self.inner.state.clock(&self.inner.clock).await
    }

    fn check_recovered(&self) -> Result<(), ProviderError> {
        if self.inner.recovered.load(Ordering::Acquire) {
            Ok(())
        } else {
            Err(ProviderError::NotRecovered)
        }
    }

    /// Deletes the bytes of a generation on the list of generations to
    /// delete, then removes it from the list. Never deletes an attached
    /// generation, section 10.4. Returns whether it deleted.
    async fn delete_listed(&self, generation: GenerationId) -> Result<bool, StorageError> {
        if self.inner.state.generation_attached(generation).await? {
            warn!(%generation, "an attached generation is on the deletion list; kept");
            return Ok(false);
        }
        self.inner.backend.delete(generation).await?;
        self.inner.state.forget_generation(generation).await?;
        Ok(true)
    }

    /// The cleanup of section 10.4: deletes every generation on the list.
    async fn cleanup(&self) -> Result<usize, StorageError> {
        let mut deleted = 0;
        loop {
            let batch = self.inner.state.generations_to_delete(BATCH).await?;
            let mut progress = 0;
            for generation in &batch {
                if self.delete_listed(*generation).await? {
                    progress += 1;
                }
            }
            deleted += progress;
            if batch.len() < BATCH as usize || progress == 0 {
                return Ok(deleted);
            }
        }
    }
}

impl<B, S, K, C> std::fmt::Debug for Provider<B, S, K, C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Provider")
            .field("id", &self.inner.id)
            .finish_non_exhaustive()
    }
}
