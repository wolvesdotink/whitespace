//! The provider: the operations a transport calls.
//!
//! The invariants that make every operation safe to cancel are in the
//! crate documentation, under "Cancellation and cleanup".

mod delist;
mod download;
mod end;
mod lease;
mod meter;
mod recovery;
mod sweep;
mod upload;

use std::collections::VecDeque;
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use tracing::warn;
use ws_protocol::{ContentId, GrantId, KeyId, ProviderId, StructureType, UnixTime};

pub use delist::{DelistApplied, DelistStatus};
pub use download::{ByteRange, Download, RangeRequest};
pub use lease::Conditional;
pub use recovery::RecoveryReport;
pub use sweep::SweepReport;
pub use upload::{Upload, UploadReceipt};

#[cfg(test)]
use crate::hooks::Hooks;
use crate::state::{Fencer, HeldFence, MissingCheck, MissingOutcome, TryFencer};
use crate::{
    ClaimReleased, GenerationId, KeySource, ProviderError, ProviderOptions, StateStore,
    StorageBackend, StorageError, SystemClock, UploadId,
};

/// How many rows a sweep or recovery fetches per query.
pub(crate) const BATCH: u32 = 256;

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
/// - [`meter`](Self::meter) regularly, with a state store on Postgres,
///   to hand the usage of stored and served bytes to a sink;
/// - [`sweep`](Self::sweep) regularly, at least every few minutes, so that
///   bytes are deleted within the hour section 10.4 allows;
/// - [`delist_status`](Self::delist_status) for the cursor to ask the
///   hub with, then [`apply_delist_page`](Self::apply_delist_page) with the
///   page the hub sent (section 16.3 and section 7.1 of the HTTP binding);
/// - [`delist`](Self::delist), only in the hub's own hosted provider, when
///   the hub delists a content id (section 16).
///
/// Clones share everything.
///
/// # One provider per backend
///
/// A provider claims its backend in [`new`](Self::new) and keeps the claim
/// until its last clone is gone, including the clones that tasks of its
/// operations hold after their callers went away, and the backend keeps
/// it through every backend job that still runs, see
/// [`StorageBackend::claim`]. Meanwhile a second provider on the same
/// backend, or on a clone of it, fails to start: its restart recovery
/// would delete the reservations and staged files of uploads the first
/// one runs.
///
/// # Cancellation
///
/// Every future of these operations may be dropped at any await point.
/// The work it started runs to its end in a task of its own; only the
/// result is lost. Dropping an [`Upload`] puts its reservation on a
/// cleanup queue that works without a runtime, and so does a task that
/// owns a reservation and ends early, by a panic or because its runtime
/// shuts down. The next `start_upload`, `sweep` or `recover` drains the
/// queue first, also on a clone in another runtime, and a drop of an
/// `Upload` inside a Tokio runtime starts a drain at once. The operations
/// need a Tokio runtime.
pub struct Provider<B, S, K, C> {
    inner: Arc<Inner<B, S, K, C>>,
}

struct Inner<B, S, K, C> {
    id: ProviderId,
    backend: B,
    state: S,
    keys: K,
    clock: C,
    options: ProviderOptions,
    recovered: AtomicBool,
    /// Held while a recovery pass runs. Holds the report of the pass that
    /// succeeded, once one has.
    recovery: tokio::sync::Mutex<Option<RecoveryReport>>,
    /// Reservations of dropped uploads, still to release.
    abandoned: Mutex<VecDeque<Held>>,
    /// Held while a drain runs, so that an operation that drains waits for
    /// a drain that already took the queue.
    draining: tokio::sync::Mutex<()>,
    /// The open downloads, whose end signal a step of this provider sets
    /// when it detaches their generation: a delisting or a deletion
    /// decision.
    downloads: end::Downloads,
    /// Bytes handed out by downloads since the last metering step, by UTC
    /// day and content id. See [`crate::meter`].
    served: crate::meter::ServedCounts,
    #[cfg(test)]
    hooks: Hooks,
    /// The claim on the backend. The last field, so that it is released
    /// after everything else of the provider is gone.
    claim: Claim,
}

/// The claim of a provider on its backend. The guard is dropped with the
/// last clone of the provider. The backend releases the claim once the
/// guard is gone and every backend job that started under it ended.
struct Claim {
    /// The backend's guard of the claim.
    _guard: Box<dyn std::any::Any + Send + Sync>,
    /// Ends once the backend released the claim. Every
    /// [`Provider::close`] waits on a clone.
    released: ClaimReleased,
}

impl Claim {
    fn new<G: Send + Sync + 'static>((guard, released): (G, ClaimReleased)) -> Self {
        Self {
            _guard: Box::new(guard),
            released,
        }
    }
}

/// The reservation an upload holds until step 1 completes it or the
/// upload releases it.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Held {
    grant_id: GrantId,
    upload_id: UploadId,
    generation: GenerationId,
}

/// The owner of a reservation while no durable step owns it: from the
/// reservation until step 1 took it over or a release settled it.
///
/// Dropping a guard that is still armed puts the reservation on the
/// provider's cleanup queue, whatever ended its owner: an error, a panic,
/// a dropped future or a runtime that shuts down. The drop needs no
/// runtime. The guard moves with the work, into every task that may end
/// the reservation, so no future that can be dropped holds the
/// reservation alone.
pub(crate) struct HeldGuard<B, S, K, C> {
    provider: Provider<B, S, K, C>,
    held: Option<Held>,
}

impl<B, S, K, C> HeldGuard<B, S, K, C> {
    pub(crate) fn new(provider: Provider<B, S, K, C>, held: Held) -> Self {
        Self {
            provider,
            held: Some(held),
        }
    }

    /// The reservation this guard owns.
    pub(crate) fn held(&self) -> Held {
        self.held.expect("an armed guard holds its reservation")
    }

    /// Ends the guard without queuing: a durable step took the
    /// reservation over, or a release settled it.
    pub(crate) fn disarm(mut self) -> Held {
        self.held
            .take()
            .expect("an armed guard holds its reservation")
    }
}

impl<B, S, K, C> Drop for HeldGuard<B, S, K, C> {
    fn drop(&mut self) {
        if let Some(held) = self.held.take() {
            self.provider.enqueue(held);
        }
    }
}

impl<B, S, K, C> std::fmt::Debug for HeldGuard<B, S, K, C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("HeldGuard").field(&self.held).finish()
    }
}

impl<B, S, K, C> Provider<B, S, K, C> {
    /// Puts a reservation on the cleanup queue. Needs no runtime.
    fn enqueue(&self, held: Held) {
        self.queue().push_back(held);
    }

    fn queue(&self) -> std::sync::MutexGuard<'_, VecDeque<Held>> {
        self.inner
            .abandoned
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    /// Drops this handle and waits until the provider is gone: until every
    /// clone of it is dropped, also the clones that tasks of its operations
    /// hold, and its claim on the backend is released, which waits also
    /// for backend jobs that outlived their task, such as a blocking file
    /// operation of a runtime that shut down. Then
    /// [`Provider::new`] on the same backend succeeds, unless another
    /// provider claimed it first.
    ///
    /// This is how a process restarts a provider: close it, then build a
    /// new one and run [`recover`](Self::recover). The wait ends only once
    /// the caller dropped every other clone, such as an [`Upload`] it still
    /// holds. The returned future needs no runtime of its own and may be
    /// dropped; the provider is then still gone once the clones are.
    pub fn close(self) -> impl Future<Output = ()> + Send + 'static {
        let released = self.inner.claim.released.clone();
        drop(self);
        released.wait()
    }

    /// How many reservations wait on the cleanup queue. Tests only.
    #[cfg(test)]
    pub(crate) fn queued(&self) -> usize {
        self.queue().len()
    }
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
    /// A provider whose identity key has the key id `id`, with the default
    /// [`ProviderOptions`]: it stores for every account without limits. It
    /// takes no uploads, leases or downloads before
    /// [`recover`](Self::recover) ran.
    ///
    /// It claims `backend` until its last clone is gone, see "One provider
    /// per backend" above. To restart a provider inside one process,
    /// [`close`](Self::close) the old one, wait for it, and then call this.
    ///
    /// # Errors
    ///
    /// [`StorageError::BackendClaimed`] while another provider, a task of
    /// its operations or a backend job it started still holds the backend
    /// or a clone of it.
    pub fn new(
        id: ProviderId,
        backend: B,
        state: S,
        keys: K,
        clock: C,
    ) -> Result<Self, StorageError> {
        Self::with_options(id, backend, state, keys, clock, ProviderOptions::default())
    }

    /// Like [`new`](Self::new), with `options`: which accounts the provider
    /// stores for and their limits, and how downloads watch their object.
    ///
    /// # Errors
    ///
    /// As for [`new`](Self::new).
    pub fn with_options(
        id: ProviderId,
        backend: B,
        state: S,
        keys: K,
        clock: C,
        options: ProviderOptions,
    ) -> Result<Self, StorageError> {
        Self::build(
            id,
            backend,
            state,
            keys,
            clock,
            options,
            #[cfg(test)]
            Hooks::new(),
        )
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
    ) -> Result<Self, StorageError> {
        Self::build(
            id,
            backend,
            state,
            keys,
            clock,
            ProviderOptions::default(),
            hooks,
        )
    }

    /// Like [`with_options`](Self::with_options), with test hooks. Tests
    /// only.
    #[cfg(test)]
    pub(crate) fn with_options_and_hooks(
        parts: (ProviderId, B, S, K, C),
        options: ProviderOptions,
        hooks: Hooks,
    ) -> Result<Self, StorageError> {
        let (id, backend, state, keys, clock) = parts;
        Self::build(id, backend, state, keys, clock, options, hooks)
    }

    fn build(
        id: ProviderId,
        backend: B,
        state: S,
        keys: K,
        clock: C,
        options: ProviderOptions,
        #[cfg(test)] hooks: Hooks,
    ) -> Result<Self, StorageError> {
        let claim = Claim::new(backend.claim()?);
        Ok(Self {
            inner: Arc::new(Inner {
                id,
                backend,
                state,
                keys,
                clock,
                options,
                recovered: AtomicBool::new(false),
                recovery: tokio::sync::Mutex::new(None),
                abandoned: Mutex::new(VecDeque::new()),
                draining: tokio::sync::Mutex::new(()),
                downloads: end::Downloads::default(),
                served: crate::meter::ServedCounts::default(),
                #[cfg(test)]
                hooks,
                claim,
            }),
        })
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

    /// Sets the end signal of every open download of `generation`, which
    /// a step of this provider has just detached durably, and runs their
    /// callbacks before it returns. See [`Download::on_end`].
    fn objects_ended(&self, generation: GenerationId) {
        self.inner.downloads.ended(generation);
    }

    /// The provider clock, read and stored durably, section 10.3.
    async fn provider_clock(&self) -> Result<UnixTime, StorageError> {
        self.inner.state.clock(&self.inner.clock).await
    }

    /// The system clock this provider reads, for a transport that must
    /// stop work at a time the protocol sets, such as an upload's
    /// completion deadline. The provider clock is never earlier than it.
    pub fn system_clock(&self) -> &C {
        &self.inner.clock
    }

    /// The options this provider was built with.
    pub fn options(&self) -> &ProviderOptions {
        &self.inner.options
    }

    /// Whether restart recovery has succeeded, so that the provider takes
    /// uploads, leases and downloads. Until then a transport answers every
    /// request with `unavailable`.
    pub fn recovered(&self) -> bool {
        self.inner.recovered.load(Ordering::Acquire)
    }

    /// How much `account` uses, as the limits of its
    /// [`UploadPolicy`](crate::UploadPolicy) count it. An attached object
    /// counts while the account's upload hold or one of its leases keeps
    /// it, so an uploader stops paying once only another account's lease
    /// keeps the bytes.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Storage`] if storage fails.
    pub async fn account_usage(
        &self,
        account: ws_protocol::AccountId,
    ) -> Result<crate::AccountUsage, ProviderError> {
        Ok(self
            .inner
            .state
            .account_usage(account, &self.inner.clock)
            .await?)
    }

    /// How much `account` would use with a new upload of `content_id` of
    /// `size` bytes, counted from one snapshot at one provider clock
    /// reading, as the reservation counts it. An upload of an object that
    /// a live hold of the account with that size already charges adds no
    /// bytes. `uploads` does not count the new upload. A check before a
    /// grant uses it; the reservation decides.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Storage`] if storage fails.
    pub async fn upload_usage(
        &self,
        account: ws_protocol::AccountId,
        content_id: ContentId,
        size: u64,
    ) -> Result<crate::AccountUsage, ProviderError> {
        Ok(self
            .inner
            .state
            .upload_usage(account, content_id, size, &self.inner.clock)
            .await?)
    }

    /// Whether a live hold of `account`, of a completed upload or a lease,
    /// is on `content_id`, whether or not the provider serves the object.
    ///
    /// # Errors
    ///
    /// [`ProviderError::NotRecovered`] before recovery finished, and
    /// [`ProviderError::Storage`] if storage fails.
    pub async fn holds(
        &self,
        account: ws_protocol::AccountId,
        content_id: ContentId,
    ) -> Result<bool, ProviderError> {
        self.check_recovered()?;
        let state = &self.inner.state;
        Ok(state.holds(account, content_id, &self.inner.clock).await?)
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
        key.is_some()
    }

    /// Releases the reservations on the cleanup queue. Runs inside a task
    /// of [`detached`](Self::detached) or one of its own.
    ///
    /// It takes one entry at a time off the queue, and owns it with a
    /// [`HeldGuard`] until the release settled it. So a drain that is
    /// dropped or panics loses nothing: the entry in hand goes back on the
    /// queue, and the others never left it. It handles at most the entries
    /// that were on the queue when it started, so an entry whose release
    /// keeps failing goes back for the next drain and never spins here.
    pub(crate) async fn drain(&self) {
        let _turn = self.inner.draining.lock().await;
        let count = self.queue().len();
        for _ in 0..count {
            let Some(held) = self.queue().pop_front() else {
                return;
            };
            self.release(HeldGuard::new(self.clone(), held)).await;
        }
    }

    /// Deletes the reserved record if it still holds this upload and lists
    /// its staged generation for deletion, in one step, then deletes the
    /// generation (section 10.3, after a failed upload). Errors are
    /// logged. A failed deletion leaves the generation on the list for the
    /// next cleanup.
    ///
    /// The guard is disarmed once the release step settled the
    /// reservation: it deleted the record, or found it no longer reserved
    /// for this upload, completed or gone. A completed record belongs to
    /// restart recovery and record removal, and whoever removed a record
    /// listed its generation. If the step fails, or this future is dropped
    /// first, the guard puts the reservation back on the queue.
    async fn release(&self, guard: HeldGuard<B, S, K, C>) {
        #[cfg(test)]
        self.inner
            .hooks
            .at(crate::hooks::HookPoint::Releasing)
            .await;
        let held = guard.held();
        match self
            .inner
            .state
            .release_reservation(held.grant_id, held.upload_id, &*self.fencer())
            .await
        {
            Ok(true) => {
                guard.disarm();
                self.try_delete_listed(held.generation).await;
            }
            Ok(false) => {
                guard.disarm();
            }
            Err(error) => {
                warn!(%error, "could not delete a reserved grant record; queued again");
                drop(guard);
            }
        }
    }

    /// Takes the backend fence of a generation if it is free, for record
    /// removal, which may not wait for it.
    fn try_fencer(&self) -> Box<TryFencer> {
        let provider = self.clone();
        Box::new(move |generation| {
            let fence = provider.inner.backend.try_fence(generation)?;
            Ok(fence.map(|fence| Box::new(fence) as HeldFence))
        })
    }

    /// Waits for the backend fence of a generation, for the release of a
    /// reservation, which takes it before it commits a listing.
    fn fencer(&self) -> Box<Fencer> {
        let provider = self.clone();
        Box::new(move |generation| {
            let provider = provider.clone();
            Box::pin(async move {
                let fence = provider.inner.backend.fence(generation).await?;
                Ok(Box::new(fence) as HeldFence)
            })
        })
    }

    /// Asks the backend which generations lack their published bytes: no
    /// regular file under the final name, or one whose length is not the
    /// recorded size.
    pub(crate) fn missing_check(&self) -> Box<MissingCheck> {
        let provider = self.clone();
        Box::new(move |generations| {
            let provider = provider.clone();
            Box::pin(async move { provider.bytes_missing(&generations).await })
        })
    }

    /// For each generation and its recorded size, whether the backend lacks
    /// a regular file of that size under its final name. A file of another
    /// length, such as one truncated outside the provider, counts as
    /// missing.
    ///
    /// Callers hold database locks. So a backend that does not answer
    /// within [`ProviderOptions::check_timeout`] fails the check, and
    /// nothing counts as missing.
    pub(crate) async fn bytes_missing(
        &self,
        generations: &[(GenerationId, u64)],
    ) -> Result<Vec<bool>, StorageError> {
        if generations.is_empty() {
            return Ok(Vec::new());
        }
        let ids: Vec<_> = generations.iter().map(|(id, _)| *id).collect();
        let limit = self.inner.options.check_timeout;
        let sizes = tokio::time::timeout(limit, self.inner.backend.sizes(&ids))
            .await
            .map_err(|_| {
                let checked = ids.len();
                StorageError::Unavailable(format!("no answer about {checked} files in {limit:?}"))
            })??;
        if sizes.len() != ids.len() {
            return Err(StorageError::Corrupt("sizes for other generations"));
        }
        let missing = |((_, size), found): (&(_, u64), Option<u64>)| found != Some(*size);
        Ok(generations.iter().zip(sizes).map(missing).collect())
    }

    /// Detaches `generation` from `content_id` if the backend does not have
    /// a file of its recorded length, with [`StateStore::detach_missing`],
    /// which checks again under the content id lock and the generation's
    /// fence. Returns whether it detached. The open downloads of the
    /// generation hear of the end at once.
    pub(crate) async fn reconcile_missing(
        &self,
        content_id: ContentId,
        generation: GenerationId,
    ) -> Result<bool, StorageError> {
        let missing = self.missing_check();
        let outcome = self
            .inner
            .state
            .detach_missing(content_id, generation, &*self.fencer(), &*missing)
            .await?;
        if outcome == MissingOutcome::Detached {
            warn!(%content_id, %generation, "an attached generation has no bytes; detached");
            self.objects_ended(generation);
            return Ok(true);
        }
        Ok(false)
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
    ///
    /// Once it found the generation detached, and before it takes the
    /// fence, it sets the end signal of the generation's open downloads
    /// itself. The step that detached the generation sets them too, but
    /// its entry on the list is visible to every cleanup from its commit
    /// on, while that step's task may still wait for its commit result.
    /// So no cleanup of this provider instance deletes bytes before it
    /// signalled the downloads in its own registry. A cleanup in another
    /// process signals only the downloads of that process.
    async fn delete_listed(&self, generation: GenerationId) -> Result<bool, StorageError> {
        if self.inner.state.generation_attached(generation).await? {
            warn!(%generation, "an attached generation is on the deletion list; kept");
            return Ok(false);
        }
        self.objects_ended(generation);
        let backend = &self.inner.backend;
        let fence = backend.fence(generation).await?;
        crate::hooks::hook!(self.inner.hooks, Deleting);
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

    /// Deletes a listed generation as [`delete_listed`](Self::delete_listed)
    /// does. A failure is noted in `failures`, and the generation stays on
    /// the list. Returns whether it deleted.
    async fn delete_listed_noting(
        &self,
        generation: GenerationId,
        failures: &mut Failures,
    ) -> bool {
        match self.delete_listed(generation).await {
            Ok(deleted) => deleted,
            Err(error) => {
                failures.note(error);
                false
            }
        }
    }

    /// The cleanup of section 10.4: tries to delete every generation on
    /// the list. A generation that fails stays on the list and does not
    /// stop the others: the pass goes on through every batch, paging by
    /// generation id past the entries that stay. A listed generation that
    /// is also attached keeps its bytes and counts as a failure,
    /// [`StorageError::Corrupt`]: the state store breaks an invariant.
    /// Returns how many it deleted, and the first error, if any, after the
    /// whole pass.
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
                    // The entry came from the durable list, so the state
                    // store holds a generation that is listed and attached
                    // at once. Its bytes stay, and the pass fails.
                    Ok(false) => {
                        first_error.get_or_insert(StorageError::Corrupt(
                            "a generation on the deletion list is attached",
                        ));
                    }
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

/// The failures of a pass that goes on after a failure and reports the
/// first one at its end.
#[derive(Debug, Default)]
pub(crate) struct Failures(Option<ProviderError>);

impl Failures {
    /// Logs `error` and keeps it if it is the first.
    fn note(&mut self, error: impl Into<ProviderError>) {
        let error = error.into();
        warn!(%error, "a step failed; the pass goes on");
        self.0.get_or_insert(error);
    }

    /// The value of `result`, or `None` after noting its error. The error
    /// of a simulated crash ends the pass at once, as a crash would.
    fn keep<T, E: Into<ProviderError>>(
        &mut self,
        result: Result<T, E>,
    ) -> Result<Option<T>, ProviderError> {
        match result {
            Ok(value) => Ok(Some(value)),
            Err(error) => {
                let error = error.into();
                #[cfg(test)]
                if matches!(error, ProviderError::Storage(StorageError::Crashed)) {
                    return Err(error);
                }
                self.note(error);
                Ok(None)
            }
        }
    }

    /// The first failure, if any.
    fn into_result(self) -> Result<(), ProviderError> {
        self.0.map_or(Ok(()), Err)
    }
}

impl<B, S, K, C> std::fmt::Debug for Provider<B, S, K, C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Provider")
            .field("id", &self.inner.id)
            .finish_non_exhaustive()
    }
}
