//! Delisting, sections 10.4 "Delisting comes first" and 16, and the delist
//! feed of section 7.1 of the HTTP binding.

use ws_protocol::{ContentId, SignedDelistPage, StructureType, UnixTime};

use super::Provider;
use crate::rules;
use crate::{
    GenerationId, KeySource, ProviderError, StateStore, StorageBackend, StorageError, SystemClock,
};

/// Where the delist feed stands, for the alert of section 16.3.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DelistStatus {
    /// The cursor the provider asks the hub with next.
    pub cursor: u64,
    /// The provider clock value from which the alert counts: when the
    /// provider last verified a fresh page, or when it first stored its
    /// feed.
    pub fresh_since: UnixTime,
    /// The provider clock when the status was read.
    pub clock: UnixTime,
    /// True once the provider has verified no fresh page for
    /// [`DELIST_ALERT_SECS`](crate::rules::DELIST_ALERT_SECS) seconds. The
    /// provider SHOULD then alert its operator, and keeps asking.
    pub stale: bool,
}

/// What [`Provider::apply_delist_page`] did with a page that verified.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DelistApplied {
    /// The cursor the page answers.
    pub after: u64,
    /// The cursor the page says to ask with next.
    pub next: u64,
    /// Whether more entries follow: ask again at once.
    pub more: bool,
    /// How many content ids the page delisted. Each is durable, and none
    /// is served any more. The bytes of the objects they detached are on
    /// the list of generations to delete; a task of their own deletes
    /// them after the page was applied, and the sweep retries a deletion
    /// that failed.
    pub delisted: usize,
    /// Whether the stored cursor is `next` now. False if another process
    /// moved it on, or an operator reset it, while this page was applied.
    pub cursor_stored: bool,
}

impl<B, S, K, C> Provider<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    /// Delists a content id: stops serving it at once, whatever its leases,
    /// and deletes its bytes. Later uploads of it are refused, and every
    /// lease acknowledgement reports it absent.
    ///
    /// Only the hub's own hosted provider calls this, for a delisting it
    /// learns from inside the hub (section 16). Every other provider
    /// learns delistings only from verified delist pages, through
    /// [`apply_delist_page`](Self::apply_delist_page). This method does not
    /// verify anything: a caller that passes an unverified content id lets
    /// whoever sent it delete the object.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Storage`] if storage fails.
    ///
    /// The object stops being served once the delisting is durable, also
    /// if the deletion of its bytes then fails: the generation stays on
    /// the list of generations to delete, and the sweep tries it again.
    ///
    /// The steps run in a task of their own, which finishes even if this
    /// future is dropped.
    pub async fn delist(&self, content_id: ContentId) -> Result<(), ProviderError> {
        self.detached(move |p| async move {
            if let Some(generation) = p.record_delisting(content_id).await? {
                p.delete_listed(generation).await?;
            }
            Ok::<_, ProviderError>(())
        })
        .await??;
        Ok(())
    }

    /// The atomic step of section 16 for one content id, which lists the
    /// detached generation for deletion, then the end signal of every open
    /// download of that generation. Returns the detached generation, whose
    /// bytes are still to delete.
    ///
    /// After the step is durable, its task sets the end signals in this
    /// provider instance's registry, even if the caller has dropped the
    /// future. Those callbacks have run when this method returns. A
    /// cleanup in another provider instance can delete the bytes before
    /// this task signals its downloads.
    async fn record_delisting(
        &self,
        content_id: ContentId,
    ) -> Result<Option<GenerationId>, StorageError> {
        let detached = self.inner.state.delist(content_id).await?;
        if let Some(generation) = detached {
            #[cfg(test)]
            self.inner.hooks.at(crate::hooks::HookPoint::Detached).await;
            self.objects_ended(generation);
        }
        Ok(detached)
    }

    /// The stored delist cursor and the time the alert counts from. A
    /// provider whose cursor is lost starts again at 0 (section 7.1 of the
    /// HTTP binding).
    ///
    /// # Errors
    ///
    /// [`ProviderError::Storage`] if storage fails.
    pub async fn delist_status(&self) -> Result<DelistStatus, ProviderError> {
        self.detached(|p| async move {
            let feed = p.inner.state.delist_feed(&p.inner.clock).await?;
            let clock = p.provider_clock().await?;
            Ok(DelistStatus {
                cursor: feed.cursor,
                fresh_since: feed.fresh_since,
                clock,
                stale: rules::delist_feed_stale(feed.fresh_since, clock),
            })
        })
        .await?
    }

    /// Verifies a delist page that the hub sent in answer to a request
    /// with the cursor `after`, records each of its delistings, and then
    /// stores its next as the cursor (section 16.3).
    ///
    /// 1. Parses the envelope and verifies it by section 6.2 with the hub
    ///    grant key for delist pages at the provider clock, so a retired
    ///    key counts only before its cut-off for delist pages (section 12).
    /// 2. Checks the page by section 16.2 against this provider's id,
    ///    `after` and the provider clock: `wrong_provider`,
    ///    `cursor_mismatch`, `not_yet_valid`, and `expired` for a page older
    ///    than the age bound.
    /// 3. Records each delisting in one atomic step per content id. Each
    ///    step lists the generation it detached for deletion, and sets
    ///    the end signal of the open downloads of that generation, which
    ///    stop serving the object.
    /// 4. Stores next durably, only after every delisting is durable, and
    ///    only if the stored cursor is still `after`. It also restarts the
    ///    count of the alert of section 16.3.
    /// 5. Deletes the bytes of the detached generations, in a task of its
    ///    own that this call does not wait for. That task starts only
    ///    after next is stored, so a deletion of its own that blocks or
    ///    fails holds up no entry and no cursor. A failed deletion leaves
    ///    its generation on the list for the sweep.
    ///
    /// Step 3 lists each generation durably as it goes, so a sweep that
    /// runs meanwhile may delete the bytes of a generation this page
    /// already listed while later entries are still being recorded and
    /// before next is stored. The generation is durably detached before
    /// the sweep can delete it. Before deleting the bytes, the sweeping
    /// instance signals the downloads of that generation in its own
    /// registry.
    ///
    /// A page that fails changes nothing.
    ///
    /// # Errors
    ///
    /// - [`ProviderError::NotRecovered`] before [`recover`](Self::recover).
    /// - [`Refusal::Protocol`](crate::Refusal::Protocol) with the code of
    ///   the failed check. For `expired`, ask again at once, once.
    /// - [`ProviderError::Storage`] if storage fails. The delistings that
    ///   became durable stay, and the cursor stays where it was, so the
    ///   next request fetches the page again.
    ///
    /// The steps run in a task of their own, which finishes even if this
    /// future is dropped.
    pub async fn apply_delist_page(
        &self,
        after: u64,
        envelope: &[u8],
    ) -> Result<DelistApplied, ProviderError> {
        self.check_recovered()?;
        let envelope = envelope.to_vec();
        self.detached(move |p| async move { p.apply_delist_page_now(after, &envelope).await })
            .await?
    }

    async fn apply_delist_page_now(
        &self,
        after: u64,
        envelope: &[u8],
    ) -> Result<DelistApplied, ProviderError> {
        let signed = SignedDelistPage::from_bytes(envelope)?;
        let clock = self.provider_clock().await?;
        let signer = signed.signer_key_id();
        let key = self
            .inner
            .keys
            .hub_grant_key(&signer, StructureType::DelistPage, clock)
            .ok_or_else(|| signed.refusal_without_key())?;
        let page = signed.verify(&key, &self.inner.id, after, clock)?;
        let page = page.contents();
        let mut detached = Vec::new();
        for content_id in page.content_ids() {
            if let Some(generation) = self.record_delisting(*content_id).await? {
                detached.push(generation);
            }
        }
        // A lost cursor is cursor 0: store the feed first if none exists.
        self.inner.state.delist_feed(&self.inner.clock).await?;
        let cursor_stored = self
            .inner
            .state
            .advance_delist_cursor(after, page.next(), clock)
            .await?;
        if !detached.is_empty() {
            let provider = self.clone();
            tokio::spawn(async move {
                for generation in detached {
                    provider.try_delete_listed(generation).await;
                }
            });
        }
        Ok(DelistApplied {
            after,
            next: page.next(),
            more: page.more(),
            delisted: page.content_ids().len(),
            cursor_stored,
        })
    }

    /// Sets the delist cursor back to 0, so that the next request fetches
    /// the whole list again. Only for an operator who explicitly orders
    /// recovery (section 7.1 of the HTTP binding). Recording a delisting
    /// twice changes nothing, so this is safe and costs a longer fetch.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Storage`] if storage fails.
    pub async fn reset_delist_cursor(&self) -> Result<(), ProviderError> {
        self.detached(|p| async move {
            // Store a feed first if none exists, so the reset leaves one.
            p.inner.state.delist_feed(&p.inner.clock).await?;
            p.inner.state.reset_delist_cursor().await
        })
        .await??;
        Ok(())
    }
}
