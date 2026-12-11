//! Restart recovery, sections 10.3 and 10.4 "Restart".

use std::io::ErrorKind;
use std::sync::atomic::Ordering;

use ws_protocol::ObjectVerifier;

use super::sweep::SweepReport;
use super::{CHUNK_LEN, Provider};
use crate::hooks::hook;
use crate::rules;
use crate::state::{ServableOutcome, StagedObject};
use crate::{KeySource, ProviderError, StateStore, StorageBackend, StorageError, SystemClock};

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
    ///    generation that nothing names (section 10.4 "Restart"). A
    ///    generation on the list that cannot be deleted does not stop the
    ///    others, but recovery then fails after the pass and can run again.
    /// 4. Runs the deletion decision for every object whose retain until
    ///    has passed.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Storage`] if storage fails. The next call runs a
    /// new pass.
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
        let state = &self.inner.state;
        let backend = &self.inner.backend;

        // The step lists the staged generations; the cleanup below deletes
        // them.
        report.reservations_dropped = state.take_reserved_records().await?.len();

        for staged in state.pending_records().await? {
            match self.handle_pending(&staged).await? {
                Handled::Attached => report.records_attached += 1,
                Handled::Discarded => report.records_discarded += 1,
            }
        }

        let (deleted, cleaned) = self.cleanup().await;
        report.generations_deleted += deleted;
        cleaned?;
        for generation in backend.list().await? {
            // The fence first, so that a staging step that still creates
            // this generation finishes before the check. The check is a
            // plain read that waits for no lock.
            let fence = backend.fence(generation).await?;
            if !state.generation_referenced(generation).await? {
                backend.delete(generation, fence).await?;
                report.generations_deleted += 1;
            }
        }

        let mut sweep = SweepReport::default();
        self.decide_all(&mut sweep).await?;
        report.objects_deleted = sweep.objects_deleted;
        report.generations_deleted += sweep.generations_deleted;

        self.inner.recovered.store(true, Ordering::Release);
        Ok(report)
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
    pub(super) async fn handle_pending(
        &self,
        staged: &StagedObject,
    ) -> Result<Handled, ProviderError> {
        let state = &self.inner.state;
        let clock = self.provider_clock().await?;
        let verified = rules::before_deadline(staged.grant_expires_at, clock)
            && self.verify_staged(staged).await?;
        hook!(self.inner.hooks, PendingVerified);
        let outcome = if verified {
            state.make_servable(staged, &self.inner.clock).await?
        } else {
            state.discard_generation(staged).await?
        };
        if matches!(
            outcome,
            ServableOutcome::Attached | ServableOutcome::AttachedBefore
        ) {
            Ok(Handled::Attached)
        } else {
            self.try_delete_listed(staged.generation).await;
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
