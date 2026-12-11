//! Serving objects, section 11.

use ws_protocol::{ContentId, MediaType};

use super::{CHUNK_LEN, Provider};
use crate::hooks::hook;
use crate::state::Served;
use crate::{
    KeySource, ProviderError, Refusal, StateStore, StorageBackend, StorageError, SystemClock,
};

/// A range of bytes of an object: from `start` up to, not including,
/// `end`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ByteRange {
    /// The first byte.
    pub start: u64,
    /// One past the last byte.
    pub end: u64,
}

/// An object being served, read in chunks.
///
/// Before it returns each chunk, the download checks again that the
/// generation it reads is still the one attached to the content id and
/// that the object is live and not delisted. So once an object is no
/// longer live, the download stops at the next chunk, section 10.4
/// "Deleting".
pub struct Download<B, S, K, C> {
    provider: Provider<B, S, K, C>,
    content_id: ContentId,
    served: Served,
    next: u64,
    end: u64,
}

impl<B, S, K, C> Provider<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    /// Opens an object for download, the whole object or `range` of it.
    ///
    /// The provider serves only the generation attached to the content id,
    /// never a staged one, and only while the object is live by the
    /// provider clock and not delisted. A client verifies the bytes it
    /// gets by section 5.3; the provider does not vouch for them.
    ///
    /// # Errors
    ///
    /// - [`ProviderError::NotRecovered`] before [`recover`](Self::recover).
    /// - [`Refusal::NotFound`] if the provider does not serve the object.
    /// - [`Refusal::RangeNotSatisfiable`] for an empty range or one that
    ///   reaches past the end.
    pub async fn open(
        &self,
        content_id: ContentId,
        range: Option<ByteRange>,
    ) -> Result<Download<B, S, K, C>, ProviderError> {
        self.check_recovered()?;
        let served = self.serving(content_id).await?.ok_or(Refusal::NotFound)?;
        let range = range.unwrap_or(ByteRange {
            start: 0,
            end: served.size,
        });
        if range.start >= range.end || range.end > served.size {
            return Err(Refusal::RangeNotSatisfiable.into());
        }
        Ok(Download {
            provider: self.clone(),
            content_id,
            served,
            next: range.start,
            end: range.end,
        })
    }

    /// The serving step of section 11, in a task of its own: a refusal
    /// stores a clock reading, and that step is never dropped half way.
    async fn serving(&self, content_id: ContentId) -> Result<Option<Served>, StorageError> {
        self.detached(
            move |p| async move { p.inner.state.serving(content_id, &p.inner.clock).await },
        )
        .await?
    }
}

impl<B, S, K, C> Download<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    /// The content id.
    pub fn content_id(&self) -> ContentId {
        self.content_id
    }

    /// The size of the whole object.
    pub fn object_size(&self) -> u64 {
        self.served.size
    }

    /// The stored media type, a hint for other software only. A viewer
    /// decodes by its signed object entry, section 11 step 6.
    pub fn media_type(&self) -> MediaType {
        self.served.media_type
    }

    /// Bytes left to send.
    pub fn remaining(&self) -> u64 {
        self.end - self.next
    }

    /// The next chunk, or `None` at the end of the range.
    ///
    /// # Errors
    ///
    /// [`Refusal::NotFound`] once the object is no longer served: stop
    /// sending at once. A storage error if a read fails.
    pub async fn next_chunk(&mut self) -> Result<Option<Vec<u8>>, ProviderError> {
        if self.next >= self.end {
            return Ok(None);
        }
        let len = usize::try_from(self.end - self.next)
            .unwrap_or(CHUNK_LEN)
            .min(CHUNK_LEN);
        let inner = &self.provider.inner;
        let bytes = match inner
            .backend
            .read_range(self.served.generation, self.next, len)
            .await
        {
            Ok(bytes) => bytes,
            Err(StorageError::MissingGeneration(_)) => return Err(Refusal::NotFound.into()),
            Err(error) => return Err(error.into()),
        };
        hook!(inner.hooks, ChunkRead);
        let still = self.provider.serving(self.content_id).await?;
        if still.map(|s| s.generation) != Some(self.served.generation) {
            self.next = self.end;
            return Err(Refusal::NotFound.into());
        }
        self.next += len as u64;
        Ok(Some(bytes))
    }
}

impl<B, S, K, C> std::fmt::Debug for Download<B, S, K, C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Download")
            .field("content_id", &self.content_id)
            .field("served", &self.served)
            .field("next", &self.next)
            .field("end", &self.end)
            .finish_non_exhaustive()
    }
}
