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
use ws_protocol::{KeyId, ProviderId, StructureType, UnixTime};

pub use download::{ByteRange, Download};
pub use recovery::RecoveryReport;
pub use sweep::SweepReport;
pub use upload::{Upload, UploadReceipt};

#[cfg(test)]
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
    #[cfg(test)]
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

    /// Whether the key with id `signer` may sign `structure` at the
    /// provider clock reading `now`, by what the key source says at this
    /// moment (section 12). The atomic step that accepts a grant or a
    /// lease asks this at the reading it takes under its locks.
    fn signer_eligible(&self, signer: &KeyId, structure: StructureType, now: UnixTime) -> bool {
        let key = self.inner.keys.hub_grant_key(signer, structure, now);
        KeyId::of(&key.key) == *signer && key.until.is_none_or(|until| now < until)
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
