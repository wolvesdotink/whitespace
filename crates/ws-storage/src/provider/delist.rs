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
    /// How the hub tells a provider about a delisting is open (section 20,
    /// questions 1 and 3); the transport calls this when it learns of one.
    ///
    /// # Errors
    ///
    /// [`ProviderError::Storage`] if storage fails.
    pub async fn delist(&self, content_id: ContentId) -> Result<(), ProviderError> {
        if let Some(generation) = self.inner.state.delist(content_id).await? {
            self.delete_listed(generation).await?;
        }
        Ok(())
    }
}
