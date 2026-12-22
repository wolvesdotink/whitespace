//! Retention and record removal, sections 10.3 and 10.4.

use tracing::warn;
use ws_protocol::GrantId;

use super::{BATCH, Failures, Provider};
use crate::hooks::hook;
use crate::state::{Decision, RemovalOutcome, TryFencer};
use crate::{GenerationId, KeySource, ProviderError, StateStore, StorageBackend, SystemClock};

/// What one sweep did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct SweepReport {
    /// Objects whose retain until passed and that were detached.
    pub objects_deleted: usize,
    /// Retain untils without an object that were removed.
    pub retain_untils_removed: usize,
    /// Generations whose bytes were deleted.
    pub generations_deleted: usize,
    /// Grant records removed.
    pub records_removed: usize,
    /// Account holds removed because they passed.
    pub holds_reclaimed: u64,
    /// Revocations removed because their grants' completion deadlines
    /// passed.
    pub revocations_removed: u64,
    /// Accounts removed from the list of ended accounts, because every
    /// lease the hub signed for them before it ended them has passed its
    /// delivery window.
    pub endings_removed: u64,
}

impl<B, S, K, C> Provider<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    /// Runs the deletion decision for every object that is no longer live
    /// and does not wait for a hub in the same process to renew it (see
    /// [`PgStateStore::renewed_by`](crate::PgStateStore::renewed_by)),
    /// deletes the bytes of every generation on the list, removes the
    /// grant records whose grants have expired, removes the account holds
    /// that passed, removes the revocations whose grants have expired,
    /// notes its reading as the first-seen time of each account ending it
    /// read without one, and removes the endings whose leases can no
    /// longer arrive (rule 6 of the state store).
    ///
    /// Section 10.4 asks a provider to delete bytes within one hour of the
    /// object's end. Call this at least every few minutes.
    ///
    /// A generation whose bytes cannot be deleted stays on the list and
    /// does not hold up the others; each sweep tries it again. So does a
    /// generation on the list that is also attached, which the state store
    /// should never hold: its bytes stay, and the sweep reports
    /// [`StorageError::Corrupt`](crate::StorageError::Corrupt).
    ///
    /// # Errors
    ///
    /// [`ProviderError::Storage`] if storage fails. What finished before
    /// stays done. If only the deletion of some listed generations failed,
    /// or some were attached, the sweep still runs every step and returns
    /// the first such error at the end.
    ///
    /// First it releases the reservations of dropped uploads, see
    /// [`Upload`](crate::Upload). The sweep runs in a task of its own,
    /// which finishes even if this future is dropped.
    pub async fn sweep(&self) -> Result<SweepReport, ProviderError> {
        self.detached(|p| async move {
            p.drain().await;
            p.sweep_now().await
        })
        .await?
    }

    async fn sweep_now(&self) -> Result<SweepReport, ProviderError> {
        let mut report = SweepReport::default();
        // A failed deletion of a detached generation is logged. The
        // generation stays on the list, and the cleanup below tries it
        // again and reports it.
        self.decide_all(&mut report, &mut Failures::default())
            .await?;
        let (deleted, cleaned) = self.cleanup().await;
        report.generations_deleted += deleted;
        self.remove_records(&mut report).await?;
        self.reclaim_holds(&mut report).await?;
        report.revocations_removed = self
            .inner
            .state
            .remove_revocations(&self.inner.clock)
            .await?;
        report.endings_removed = self.inner.state.remove_endings(&self.inner.clock).await?;
        cleaned?;
        Ok(report)
    }

    /// Removes the account holds that passed, in batches of [`BATCH`]
    /// content ids. Each removal takes the content id lock and checks the
    /// provider clock and each retain until again, so it never removes a
    /// hold that a lease or an upload extended meanwhile. A shared object
    /// that a live hold of another account keeps is not touched; only the
    /// rows of the holds that passed go.
    async fn reclaim_holds(&self, report: &mut SweepReport) -> Result<(), ProviderError> {
        let state = &self.inner.state;
        loop {
            let clock = self.provider_clock().await?;
            let batch = state.expired_holds(clock, BATCH).await?;
            hook!(self.inner.hooks, HoldsListed);
            let mut progress = 0;
            for content_id in &batch {
                let removed = state.reclaim_holds(*content_id, &self.inner.clock).await?;
                report.holds_reclaimed += removed;
                progress += removed;
            }
            if batch.len() < BATCH as usize || progress == 0 {
                return Ok(());
            }
        }
    }

    /// The deletion decision of section 10.4 for every candidate. A failed
    /// deletion of a detached generation is noted in `failures`; the
    /// generation stays on the list.
    pub(super) async fn decide_all(
        &self,
        report: &mut SweepReport,
        failures: &mut Failures,
    ) -> Result<(), ProviderError> {
        let state = &self.inner.state;
        let mut after = None;
        let mut waiting = 0;
        loop {
            let clock = self.provider_clock().await?;
            let page = state.deletion_candidates(clock, after, BATCH).await?;
            waiting += page.waiting;
            for content_id in &page.ended {
                match state
                    .decide_deletion(*content_id, &self.inner.clock)
                    .await?
                {
                    Decision::Removed {
                        detached: Some(generation),
                    } => {
                        report.objects_deleted += 1;
                        // The open downloads of the generation learn at
                        // once that their object ended: before the bytes
                        // are deleted, which may block or fail.
                        self.objects_ended(generation);
                        hook!(self.inner.hooks, Decided);
                        if self.delete_listed_noting(generation, failures).await {
                            report.generations_deleted += 1;
                        }
                    }
                    Decision::Removed { detached: None } => {
                        report.retain_untils_removed += 1;
                    }
                    Decision::Live | Decision::NoObject => {}
                }
            }
            after = page.next;
            if after.is_none() {
                break;
            }
        }
        if waiting > 0 {
            warn!(
                objects = waiting,
                "hosted storage keeps objects whose leases ended until the hub renews them, \
                 and serves them to nobody"
            );
        }
        Ok(())
    }

    /// Section 10.3 "Removing a record".
    ///
    /// A removal of a reserved record whose fence is held changes nothing
    /// and reports the record busy, see [`StateStore::remove_record`]. The
    /// sweep goes on with the other records first. Then, for each busy
    /// record, it waits for the fence outside any step, releases it and
    /// tries once more; a record that is busy again stays for the next
    /// sweep.
    async fn remove_records(&self, report: &mut SweepReport) -> Result<(), ProviderError> {
        let state = &self.inner.state;
        let try_fence = self.try_fencer();
        let mut busy = Vec::new();
        loop {
            let clock = self.provider_clock().await?;
            let batch = state.removable_records(clock, BATCH).await?;
            let removed = report.records_removed;
            for grant_id in &batch {
                if busy.iter().any(|(busy_id, _)| busy_id == grant_id) {
                    continue;
                }
                if let Some(generation) = self.remove_record(*grant_id, &*try_fence, report).await?
                {
                    busy.push((*grant_id, generation));
                }
            }
            if batch.len() < BATCH as usize || report.records_removed == removed {
                break;
            }
        }
        for (grant_id, generation) in busy {
            drop(self.inner.backend.fence(generation).await?);
            hook!(self.inner.hooks, RemovalRetries);
            self.remove_record(grant_id, &*try_fence, report).await?;
        }
        Ok(())
    }

    /// Removes one record. Returns the staged generation if the record is
    /// busy and stays.
    async fn remove_record(
        &self,
        grant_id: GrantId,
        try_fence: &TryFencer,
        report: &mut SweepReport,
    ) -> Result<Option<GenerationId>, ProviderError> {
        let state = &self.inner.state;
        let mut outcome = state
            .remove_record(grant_id, &self.inner.clock, try_fence)
            .await?;
        if let RemovalOutcome::Pending(staged) = outcome {
            // First handled as on restart, then removed. A failed deletion
            // of a discarded generation is logged; the generation stays on
            // the list for the cleanup of the next sweep.
            self.handle_pending(&staged, &mut Failures::default())
                .await?;
            outcome = state
                .remove_record(grant_id, &self.inner.clock, try_fence)
                .await?;
        }
        match outcome {
            RemovalOutcome::Removed { listed } => {
                report.records_removed += 1;
                if let Some(generation) = listed {
                    hook!(self.inner.hooks, Removed);
                    if self.try_delete_listed(generation).await {
                        report.generations_deleted += 1;
                    }
                }
                Ok(None)
            }
            RemovalOutcome::Busy(generation) => Ok(Some(generation)),
            RemovalOutcome::Kept | RemovalOutcome::Gone | RemovalOutcome::Pending(_) => Ok(None),
        }
    }
}
