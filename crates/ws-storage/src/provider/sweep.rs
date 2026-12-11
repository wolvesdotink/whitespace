//! Retention and record removal, sections 10.3 and 10.4.

use tracing::warn;

use super::{BATCH, Provider};
use crate::hooks::hook;
use crate::state::{Decision, RemovalOutcome};
use crate::{KeySource, ProviderError, StateStore, StorageBackend, StorageError, SystemClock};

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
}

impl<B, S, K, C> Provider<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    /// Runs the deletion decision for every object that is no longer live,
    /// deletes the bytes of every generation on the list, and removes the
    /// grant records whose grants have expired.
    ///
    /// Section 10.4 asks a provider to delete bytes within one hour of the
    /// object's end. Call this at least every few minutes.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Storage`] if storage fails. What finished before
    /// stays done.
    pub async fn sweep(&self) -> Result<SweepReport, ProviderError> {
        let mut report = SweepReport::default();
        self.decide_all(&mut report).await?;
        report.generations_deleted += self.cleanup().await?;
        self.remove_records(&mut report).await?;
        Ok(report)
    }

    /// The deletion decision of section 10.4 for every candidate.
    pub(super) async fn decide_all(&self, report: &mut SweepReport) -> Result<(), ProviderError> {
        let state = &self.inner.state;
        loop {
            let clock = self.provider_clock().await?;
            let batch = state.deletion_candidates(clock, BATCH).await?;
            let mut progress = 0;
            for content_id in &batch {
                match state
                    .decide_deletion(*content_id, &self.inner.clock)
                    .await?
                {
                    Decision::Removed {
                        detached: Some(generation),
                    } => {
                        progress += 1;
                        report.objects_deleted += 1;
                        hook!(self.inner.hooks, Decided);
                        if self.delete_listed(generation).await? {
                            report.generations_deleted += 1;
                        }
                    }
                    Decision::Removed { detached: None } => {
                        progress += 1;
                        report.retain_untils_removed += 1;
                    }
                    Decision::Live | Decision::NoObject => {}
                }
            }
            if batch.len() < BATCH as usize || progress == 0 {
                return Ok(());
            }
        }
    }

    /// Section 10.3 "Removing a record".
    async fn remove_records(&self, report: &mut SweepReport) -> Result<(), ProviderError> {
        let state = &self.inner.state;
        loop {
            let clock = self.provider_clock().await?;
            let batch = state.removable_records(clock, BATCH).await?;
            let mut progress = 0;
            for grant_id in &batch {
                let mut outcome = state.remove_record(*grant_id, &self.inner.clock).await?;
                if let RemovalOutcome::Pending(staged) = outcome {
                    // First handled as on restart, then removed.
                    self.handle_pending(&staged).await?;
                    outcome = state.remove_record(*grant_id, &self.inner.clock).await?;
                }
                if let RemovalOutcome::Removed { discard } = outcome {
                    progress += 1;
                    report.records_removed += 1;
                    if let Some(generation) = discard {
                        self.discard_unlisted(generation).await;
                    }
                }
            }
            if batch.len() < BATCH as usize || progress == 0 {
                return Ok(());
            }
        }
    }

    /// Deletes the staged generation of a reserved record that was
    /// removed. Nothing attaches it any more: its record is gone, so its
    /// upload fails step 1.
    async fn discard_unlisted(&self, generation: crate::GenerationId) {
        let result: Result<(), StorageError> = self.inner.backend.delete(generation).await;
        if let Err(error) = result {
            warn!(%error, %generation, "could not discard a staged generation; restart recovery retries");
        }
    }
}
