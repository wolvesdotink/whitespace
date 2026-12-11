//! Delisting, sections 10.4 "Delisting comes first" and 16.

use ws_protocol::ContentId;

use super::Provider;
use crate::{KeySource, ProviderError, StateStore, StorageBackend, SystemClock};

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
    /// The transport calls this for each content id of a delist page it
    /// fetched from the hub, section 7.1 of
    /// `docs/protocol/storage-http.md`, and only after the page verified
    /// against the hub grant key, this provider's id and the cursor it
    /// asked with (section 16.2 of the specification). This method does not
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
        self.detached(move |p| async move {
            // The step lists the detached generation for deletion, so a
            // failed delete below leaves it to the next cleanup.
            if let Some(generation) = p.inner.state.delist(content_id).await? {
                p.delete_listed(generation).await?;
            }
            Ok(())
        })
        .await?
    }
}
