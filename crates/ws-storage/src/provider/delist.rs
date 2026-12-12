//! Delisting, sections 10.4 "Delisting comes first" and 16, and the delist
//! feed of section 7.1 of the HTTP binding.

use ws_protocol::{ContentId, SignedDelistPage, StructureType, UnixTime};

use super::Provider;
use crate::rules;
use crate::{KeySource, ProviderError, StateStore, StorageBackend, SystemClock};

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
    /// How many content ids the page delisted. Each is durable.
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
    /// The steps run in a task of their own, which finishes even if this
    /// future is dropped.
    pub async fn delist(&self, content_id: ContentId) -> Result<(), ProviderError> {
        self.detached(move |p| async move { p.delist_now(content_id).await })
            .await??;
        self.objects_ended();
        Ok(())
    }

    /// The atomic step of section 16 for one content id, then the deletion
    /// of the detached bytes.
    async fn delist_now(&self, content_id: ContentId) -> Result<(), ProviderError> {
        // The step lists the detached generation for deletion, so a
        // failed delete below leaves it to the next cleanup.
        if let Some(generation) = self.inner.state.delist(content_id).await? {
            self.delete_listed(generation).await?;
        }
        Ok(())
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
    /// 3. Records each delisting in one atomic step per content id.
    /// 4. Stores next durably, only after every delisting is durable, and
    ///    only if the stored cursor is still `after`. It also restarts the
    ///    count of the alert of section 16.3.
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
        let result = self
            .detached(move |p| async move { p.apply_delist_page_now(after, &envelope).await })
            .await?;
        if result.as_ref().is_ok_and(|applied| applied.delisted > 0) {
            self.objects_ended();
        }
        result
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
            .hub_grant_key(&signer, StructureType::DelistPage, clock);
        let page = signed.verify(&key.key, &self.inner.id, after, clock)?;
        let page = page.contents();
        for content_id in page.content_ids() {
            self.delist_now(*content_id).await?;
        }
        // A lost cursor is cursor 0: store the feed first if none exists.
        self.inner.state.delist_feed(&self.inner.clock).await?;
        let cursor_stored = self
            .inner
            .state
            .advance_delist_cursor(after, page.next(), clock)
            .await?;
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
