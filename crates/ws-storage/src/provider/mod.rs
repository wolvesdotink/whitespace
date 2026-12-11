//! The provider: the operations a transport calls.
//!
//! The invariants that make every operation safe to cancel are in the
//! crate documentation, under "Cancellation and cleanup".

mod delist;
mod download;
mod lease;
mod recovery;
mod sweep;
mod upload;

use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tracing::warn;
use ws_protocol::{GrantId, KeyId, ProviderId, StructureType, UnixTime};

pub use download::{ByteRange, Download};
pub use recovery::RecoveryReport;
pub use sweep::SweepReport;
pub use upload::{Upload, UploadReceipt};

#[cfg(test)]
use crate::hooks::Hooks;
use crate::{
    GenerationId, KeySource, ProviderError, StateStore, StorageBackend, StorageError, SystemClock,
    UploadId,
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
///
/// # Cancellation
///
/// Every future of these operations may be dropped at any await point.
/// The work it started runs to its end in a task of its own; only the
/// result is lost. Dropping an [`Upload`] puts its reservation on a
/// cleanup queue that works without a runtime. The next `start_upload`,
/// `sweep` or `recover` drains the queue first, and a drop inside a Tokio
/// runtime starts a drain at once. The operations need a Tokio runtime.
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
    /// Held while a recovery pass runs. Holds the report of the pass that
    /// succeeded, once one has.
    recovery: tokio::sync::Mutex<Option<RecoveryReport>>,
    /// Reservations of dropped uploads, still to release.
    abandoned: Mutex<Vec<Held>>,
    /// Held while a drain runs, so that an operation that drains waits for
    /// a drain that already took the queue.
    draining: tokio::sync::Mutex<()>,
    #[cfg(test)]
    hooks: Hooks,
}

/// The reservation an upload holds until step 1 completes it or the
/// upload releases it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Held {
    grant_id: GrantId,
    upload_id: UploadId,
    generation: GenerationId,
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
                recovery: tokio::sync::Mutex::new(None),
                abandoned: Mutex::new(Vec::new()),
                draining: tokio::sync::Mutex::new(()),
                #[cfg(test)]
                hooks: Hooks::new(),
            }),
        }
    }

    /// Like [`new`](Self::new), with test hooks. Tests only.
    #[cfg(test)]
    pub(crate) fn with_hooks(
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
                recovery: tokio::sync::Mutex::new(None),
                abandoned: Mutex::new(Vec::new()),
                draining: tokio::sync::Mutex::new(()),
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

    /// Runs `work` on a clone of this provider in a Tokio task of its own
    /// and returns its result. The task runs to its end even if the
    /// future of this call is dropped, see the module documentation.
    async fn detached<T, F, Fut>(&self, work: F) -> Result<T, StorageError>
    where
        F: FnOnce(Self) -> Fut,
        Fut: Future<Output = T> + Send + 'static,
        T: Send + 'static,
    {
        let runtime = tokio::runtime::Handle::try_current().map_err(|_| StorageError::Task)?;
        runtime
            .spawn(work(self.clone()))
            .await
            .map_err(|_| StorageError::Task)
    }

    /// Whether the key with id `signer` may sign `structure` at the
    /// provider clock reading `now`, by what the key source says at this
    /// moment (section 12). The atomic step that accepts a grant or a
    /// lease asks this at the reading it takes under its locks.
    fn signer_eligible(&self, signer: &KeyId, structure: StructureType, now: UnixTime) -> bool {
        let key = self.inner.keys.hub_grant_key(signer, structure, now);
        KeyId::of(&key.key) == *signer && key.until.is_none_or(|until| now < until)
    }

    /// Puts a reservation on the cleanup queue. Needs no runtime.
    fn enqueue(&self, held: Held) {
        self.inner
            .abandoned
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(held);
    }

    /// Releases the reservations on the cleanup queue. Runs inside a task
    /// of [`detached`](Self::detached) or one of its own. A release that
    /// fails goes back on the queue for the next drain.
    async fn drain(&self) {
        let _turn = self.inner.draining.lock().await;
        let taken = std::mem::take(
            &mut *self
                .inner
                .abandoned
                .lock()
                .unwrap_or_else(PoisonError::into_inner),
        );
        for held in taken {
            if !self.release(held).await {
                self.enqueue(held);
            }
        }
    }

    /// Deletes the reserved record if it still holds this upload and lists
    /// its staged generation for deletion, in one step, then deletes the
    /// generation (section 10.3, after a failed upload). Errors are
    /// logged. A failed deletion leaves the generation on the list for the
    /// next cleanup. Returns false if the release step itself failed, so
    /// that the caller can try again; record removal and restart recovery
    /// also list the generation if nobody does.
    async fn release(&self, held: Held) -> bool {
        #[cfg(test)]
        self.inner
            .hooks
            .at(crate::hooks::HookPoint::Releasing)
            .await;
        match self
            .inner
            .state
            .release_reservation(held.grant_id, held.upload_id)
            .await
        {
            Ok(true) => {
                self.try_delete_listed(held.generation).await;
                true
            }
            // Whoever took the record listed the generation, or owns it
            // as a completed record.
            Ok(false) => true,
            Err(error) => {
                warn!(%error, "could not delete a reserved grant record; queued again");
                false
            }
        }
    }

    /// Releases a reservation now, or queues it if the release fails.
    async fn release_or_queue(&self, held: Held) {
        if !self.release(held).await {
            self.enqueue(held);
        }
    }

    /// Deletes the bytes of a generation on the list of generations to
    /// delete, then removes it from the list. Never deletes an attached
    /// generation, section 10.4. Returns whether it deleted.
    ///
    /// The deletion waits for the backend fence of the generation, so a
    /// staging step that still creates the generation, after the database
    /// released its locks, finishes first and its file is deleted here.
    /// The fence is held only around the deletion of the bytes, and no
    /// state store call runs while it is held.
    async fn delete_listed(&self, generation: GenerationId) -> Result<bool, StorageError> {
        if self.inner.state.generation_attached(generation).await? {
            warn!(%generation, "an attached generation is on the deletion list; kept");
            return Ok(false);
        }
        let backend = &self.inner.backend;
        let fence = backend.fence(generation).await?;
        backend.delete(generation, fence).await?;
        self.inner.state.forget_generation(generation).await?;
        Ok(true)
    }

    /// Deletes a listed generation as [`delete_listed`](Self::delete_listed)
    /// does, but only logs a failure: the generation stays on the list and
    /// the next cleanup tries again. Returns whether it deleted.
    async fn try_delete_listed(&self, generation: GenerationId) -> bool {
        match self.delete_listed(generation).await {
            Ok(deleted) => deleted,
            Err(error) => {
                warn!(%error, %generation, "could not delete a listed generation; the cleanup retries");
                false
            }
        }
    }

    /// The cleanup of section 10.4: tries to delete every generation on
    /// the list. A generation that fails stays on the list and does not
    /// stop the others: the pass goes on through every batch, paging by
    /// generation id past the entries that stay. Returns how many it
    /// deleted, and the first error, if any, after the whole pass.
    async fn cleanup(&self) -> (usize, Result<(), StorageError>) {
        let mut deleted = 0;
        let mut first_error = None;
        let mut after = None;
        loop {
            let batch = match self.inner.state.generations_to_delete(after, BATCH).await {
                Ok(batch) => batch,
                Err(error) => return (deleted, Err(error)),
            };
            for generation in &batch {
                match self.delete_listed(*generation).await {
                    Ok(true) => deleted += 1,
                    Ok(false) => {}
                    Err(error) => {
                        warn!(%error, %generation, "could not delete a listed generation; the cleanup retries");
                        first_error.get_or_insert(error);
                    }
                }
            }
            match batch.last() {
                Some(last) if batch.len() == BATCH as usize => after = Some(*last),
                _ => break,
            }
        }
        (deleted, first_error.map_or(Ok(()), Err))
    }
}

impl<B, S, K, C> std::fmt::Debug for Provider<B, S, K, C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Provider")
            .field("id", &self.inner.id)
            .finish_non_exhaustive()
    }
}
