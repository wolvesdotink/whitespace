//! Restart recovery, sections 10.3 and 10.4 "Restart".

use std::io::ErrorKind;
use std::sync::atomic::Ordering;

use ws_protocol::ObjectVerifier;

use super::sweep::SweepReport;
use super::{CHUNK_LEN, Failures, Provider};
use crate::hooks::hook;
use crate::rules;
use crate::state::{ServableOutcome, StagedObject};
use crate::{
    GenerationId, KeySource, ProviderError, StateStore, StorageBackend, StorageError, SystemClock,
};

/// What restart recovery did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RecoveryReport {
    /// Reserved records deleted, each with its staged generation.
    pub reservations_dropped: usize,
    /// Completed records whose staged bytes verified again and were made
    /// servable, or found attached already.
    pub records_attached: usize,
    /// Completed records whose staged bytes were discarded: they failed
    /// verification, their deadline passed, or another generation was
    /// attached.
    pub records_discarded: usize,
    /// Generations deleted from the list and generations nothing named.
    pub generations_deleted: usize,
    /// Objects detached by the deletion decision after the restart.
    pub objects_deleted: usize,
}

/// How a pending completed record ended.
pub(super) enum Handled {
    Attached,
    Discarded,
}

impl<B, S, K, C> Provider<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    /// Restart recovery. Run it once at start; uploads, leases and
    /// downloads are refused until it succeeded.
    ///
    /// Recovery runs one pass at a time for a provider and its clones, and
    /// succeeds at most once. A call that comes while a pass runs waits
    /// for it, also when the caller of that pass is gone. A call after a
    /// pass succeeded returns that pass's report and does nothing else,
    /// so no pass ever runs next to the uploads that a finished pass let
    /// in. A call after a failed pass runs a new pass. A restart is a new
    /// [`Provider`]: [`close`](Provider::close) this one, wait until it is
    /// gone, then build the new one with [`Provider::new`] and recover it.
    /// The new one cannot start before every clone of this one, and every
    /// task of its operations, is gone, so this pass never runs next to an
    /// upload of this provider.
    ///
    /// Run it only while no process of this provider runs an upload.
    /// Step 1 below deletes every reserved record in the state store, also
    /// the record of an upload another process is staging right now, and
    /// discards its staged generation; step 3 then deletes every file
    /// nothing names. Such an upload fails with
    /// [`Refusal::ReservationLost`](crate::Refusal::ReservationLost) and
    /// leaks no file, but it fails. Outside step 1, the sweep for files
    /// nothing names never deletes a generation that is being staged: an
    /// upload reserves its grant id, with the generation id in the record,
    /// before it creates the generation, and generation ids are never used
    /// again.
    ///
    /// In this order:
    ///
    /// 1. Deletes every reserved record and lists its staged generation for
    ///    deletion, in one step (section 10.3).
    /// 2. For every completed record whose staged generation is neither
    ///    attached nor discarded: verifies the staged bytes again by
    ///    section 5.3, and if they verify makes them servable with the
    ///    atomic step of step 2, deadline check included. Otherwise, or if
    ///    the provider clock has reached the deadline, discards them.
    /// 3. Deletes the bytes of every generation on the list, and of every
    ///    generation that nothing names (section 10.4 "Restart").
    /// 4. Runs the deletion decision for every object whose retain until
    ///    has passed, and deletes the bytes it detached. Objects that wait
    ///    for a hub in the same process to renew them stay, see
    ///    [`PgStateStore::renewed_by`](crate::PgStateStore::renewed_by).
    ///
    /// A failure stops no step. A generation on the list whose bytes
    /// cannot be deleted, whichever step listed it, stays on the list, and
    /// the step goes on with the others. In step 3, a generation on the
    /// list that is also attached, which the state store should never
    /// hold, keeps its bytes and counts as a failure,
    /// [`StorageError::Corrupt`]. Any other failure ends at most
    /// the step it happens in, and a failure to handle one pending record
    /// in step 2, or to check one file in step 3, ends only the work on
    /// that record or file. Every later step still runs. Then the pass
    /// fails with the first failure, the provider stays closed and the
    /// next call runs a whole new pass.
    ///
    /// No failure makes it unsafe to go on, so none ends the pass at once.
    /// Each step deletes only the bytes of a generation that is on the
    /// list or that nothing names at that moment, checked under its
    /// fence, and decides the rest with atomic steps of the state store.
    /// A step that failed before only leaves work undone, such as a
    /// reserved record that still names its generation and so keeps its
    /// bytes until the next pass.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Storage`] if storage fails, after the whole pass.
    /// The next call runs a new pass.
    ///
    /// First it releases the reservations of dropped uploads, see
    /// [`Upload`](crate::Upload). Recovery runs in a task of its own,
    /// which finishes even if this future is dropped.
    pub async fn recover(&self) -> Result<RecoveryReport, ProviderError> {
        self.detached(|p| async move {
            // Held inside the task for the whole pass, so a dropped caller
            // does not let another pass start next to this one.
            let recovery = &p.inner.recovery;
            let mut done = match recovery.try_lock() {
                Ok(done) => done,
                Err(_) => {
                    hook!(p.inner.hooks, RecoveryWaits);
                    recovery.lock().await
                }
            };
            if let Some(report) = *done {
                return Ok(report);
            }
            p.drain().await;
            let report = p.recover_now().await?;
            *done = Some(report);
            Ok(report)
        })
        .await?
    }

    async fn recover_now(&self) -> Result<RecoveryReport, ProviderError> {
        hook!(self.inner.hooks, RecoveryStarted);
        let mut report = RecoveryReport::default();
        let mut failures = Failures::default();
        let state = &self.inner.state;
        let backend = &self.inner.backend;

        // The step lists the staged generations; the cleanup below deletes
        // them.
        if let Some(taken) = failures.keep(state.take_reserved_records().await)? {
            report.reservations_dropped = taken.len();
        }

        let pending = failures.keep(state.pending_records().await)?;
        for staged in pending.unwrap_or_default() {
            let handled = self.handle_pending(&staged, &mut failures).await;
            match failures.keep(handled)? {
                Some(Handled::Attached) => report.records_attached += 1,
                Some(Handled::Discarded) => report.records_discarded += 1,
                None => {}
            }
        }

        let (deleted, cleaned) = self.cleanup().await;
        report.generations_deleted += deleted;
        failures.keep(cleaned)?;
        let listed = failures.keep(backend.list().await)?;
        for generation in listed.unwrap_or_default() {
            let deleted = self.delete_if_unnamed(generation).await;
            if failures.keep(deleted)? == Some(true) {
                report.generations_deleted += 1;
            }
        }

        let mut sweep = SweepReport::default();
        let decided = self.decide_all(&mut sweep, &mut failures).await;
        failures.keep(decided)?;
        report.objects_deleted = sweep.objects_deleted;
        report.generations_deleted += sweep.generations_deleted;

        failures.into_result()?;
        self.inner.recovered.store(true, Ordering::Release);
        Ok(report)
    }

    /// Deletes the bytes of `generation` if nothing names it (section
    /// 10.4 "Restart"). Returns whether it deleted.
    async fn delete_if_unnamed(&self, generation: GenerationId) -> Result<bool, StorageError> {
        let backend = &self.inner.backend;
        // The fence first, so that a staging step that still creates this
        // generation finishes before the check. The check is a plain read
        // that waits for no lock.
        let fence = backend.fence(generation).await?;
        if self.inner.state.generation_referenced(generation).await? {
            return Ok(false);
        }
        // No download is open before recovery succeeded, but a download
        // of an unnamed generation must hear of its end before the bytes go
        // in any case.
        self.objects_ended(generation);
        backend.delete(generation, fence).await?;
        Ok(true)
    }

    /// Handles a completed record whose staged generation is neither
    /// attached nor discarded, as on restart (section 10.3).
    ///
    /// The step that attaches or discards the generation notes in the
    /// record, in the same transaction, that it is no longer pending, and
    /// changes nothing if another sequence decided it first. So two
    /// sequences that handle the same record decide it once, and a
    /// sequence that verified the bytes before another one discarded and
    /// deleted them never attaches them. A discarded generation is on the
    /// list of generations to delete, durably, before the record is
    /// marked, so a failed delete of its bytes stops nothing: the cleanup
    /// tries it again.
    ///
    /// A failed deletion of a discarded generation is noted in `failures`.
    pub(super) async fn handle_pending(
        &self,
        staged: &StagedObject,
        failures: &mut Failures,
    ) -> Result<Handled, ProviderError> {
        let state = &self.inner.state;
        let clock = self.provider_clock().await?;
        let verified = rules::before_deadline(staged.grant_expires_at, clock)
            && self.verify_staged(staged).await?;
        hook!(self.inner.hooks, PendingVerified);
        let outcome = if verified {
            // Step 2 checks an attached generation's file under the
            // content id lock, as after an upload.
            hook!(self.inner.hooks, Attaching);
            let limits = self.inner.options.uploads.limits();
            let missing = self.missing_check();
            state
                .make_servable(staged, &limits, &*missing, &self.inner.clock)
                .await?
        } else {
            state.discard_generation(staged).await?
        };
        if let ServableOutcome::Attached {
            detached: Some(generation),
        }
        | ServableOutcome::Limited {
            detached: Some(generation),
        } = outcome
        {
            self.objects_ended(generation);
        }
        if matches!(
            outcome,
            ServableOutcome::Attached { .. } | ServableOutcome::AttachedBefore
        ) {
            Ok(Handled::Attached)
        } else {
            self.delete_listed_noting(staged.generation, failures).await;
            Ok(Handled::Discarded)
        }
    }

    /// Reads the staged bytes back and verifies them by section 5.3.
    /// Missing bytes and a generation of another length, shorter or
    /// longer, fail verification; other read errors are storage failures,
    /// so that a passing disk error does not discard a good upload.
    async fn verify_staged(&self, staged: &StagedObject) -> Result<bool, StorageError> {
        // Section 5.3 step 3 checks the whole length. Reading exactly the
        // expected size would miss trailing bytes.
        match self.inner.backend.size(staged.generation).await {
            Ok(size) if size == staged.size => {}
            Ok(_) | Err(StorageError::MissingGeneration(_)) => return Ok(false),
            Err(error) => return Err(error),
        }
        let mut verifier = ObjectVerifier::new(staged.content_id, staged.size);
        let mut offset = 0u64;
        while offset < staged.size {
            let len = usize::try_from(staged.size - offset)
                .unwrap_or(CHUNK_LEN)
                .min(CHUNK_LEN);
            let bytes = match self
                .inner
                .backend
                .read_range(staged.generation, offset, len)
                .await
            {
                Ok(bytes) => bytes,
                Err(StorageError::MissingGeneration(_)) => return Ok(false),
                Err(StorageError::Io { source, .. })
                    if source.kind() == ErrorKind::UnexpectedEof =>
                {
                    return Ok(false);
                }
                Err(error) => return Err(error),
            };
            if verifier.update(&bytes).is_err() {
                return Ok(false);
            }
            offset += len as u64;
        }
        Ok(verifier.finish().is_ok())
    }
}
