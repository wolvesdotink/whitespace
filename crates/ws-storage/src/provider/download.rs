//! Serving objects, section 11.

use std::future::Future;

use ws_protocol::{ContentId, MediaType, UnixTime};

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

/// A byte range a client asks for before it knows the object's size, as
/// section 8.2 of the HTTP binding lets it: the provider resolves it
/// against the size when it opens the object, so it opens the object
/// once.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RangeRequest {
    /// From `first` up to and including `last`, as `bytes=first-last`. A
    /// range whose last byte is past the end is shortened to end at the
    /// last byte of the object.
    Bounded {
        /// The first byte.
        first: u64,
        /// The last byte, included.
        last: u64,
    },
    /// From `first` to the end, as `bytes=first-`.
    From(u64),
    /// The last `len` bytes, as `bytes=-len`, or the whole object if it is
    /// shorter.
    Suffix(u64),
}

impl RangeRequest {
    /// The bytes this request asks for of an object of `size` bytes, or
    /// `None` if it is not satisfiable: it starts at or after the end, is
    /// a suffix of 0 bytes, or is a bounded range whose last byte comes
    /// before its first, which a parser should not produce.
    pub fn resolve(self, size: u64) -> Option<ByteRange> {
        let range = match self {
            Self::Bounded { first, last } if first <= last => ByteRange {
                start: first,
                end: last.saturating_add(1).min(size),
            },
            Self::Bounded { .. } => return None,
            Self::From(first) => ByteRange {
                start: first,
                end: size,
            },
            Self::Suffix(len) => ByteRange {
                start: size.saturating_sub(len),
                end: size,
            },
        };
        (range.start < range.end).then_some(range)
    }
}

/// An object being served, read in chunks.
///
/// Before it returns each chunk, the download checks again that the
/// generation it reads is still the one attached to the content id and
/// that the object is live and not delisted. So once an object is no
/// longer live, the download stops at the next chunk, section 10.4
/// "Deleting". A chunk handed out before can still go out; a transport
/// that wants to stop such a write at once waits for
/// [`ended`](Self::ended) next to its writes.
pub struct Download<B, S, K, C> {
    provider: Provider<B, S, K, C>,
    content_id: ContentId,
    served: Served,
    start: u64,
    next: u64,
    end: u64,
    /// Subscribed before the serving check, so that [`ended`](Self::ended)
    /// sees every delisting or deletion decision after it.
    events: tokio::sync::watch::Receiver<u64>,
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
        self.open_with(content_id, |size| match range {
            None => Some(ByteRange {
                start: 0,
                end: size,
            }),
            Some(range) if range.start < range.end && range.end <= size => Some(range),
            Some(_) => None,
        })
        .await
    }

    /// Opens an object for download, the whole object or the range a
    /// client asked for without knowing the size, resolved by
    /// [`RangeRequest::resolve`] against the size the provider stored.
    /// The provider checks that it serves the object before it looks at
    /// the range, so an object it does not serve is not found whatever the
    /// range (section 8.2 of the HTTP binding).
    ///
    /// # Errors
    ///
    /// As for [`open`](Self::open), with
    /// [`Refusal::RangeNotSatisfiable`] for a request that
    /// [`RangeRequest::resolve`] cannot satisfy.
    pub async fn open_range(
        &self,
        content_id: ContentId,
        range: Option<RangeRequest>,
    ) -> Result<Download<B, S, K, C>, ProviderError> {
        self.open_with(content_id, |size| match range {
            None => Some(ByteRange {
                start: 0,
                end: size,
            }),
            Some(request) => request.resolve(size),
        })
        .await
    }

    async fn open_with(
        &self,
        content_id: ContentId,
        resolve: impl FnOnce(u64) -> Option<ByteRange>,
    ) -> Result<Download<B, S, K, C>, ProviderError> {
        self.check_recovered()?;
        let events = self.inner.ended.subscribe();
        let served = self.serving(content_id).await?.ok_or(Refusal::NotFound)?;
        let range = resolve(served.size).ok_or(Refusal::RangeNotSatisfiable)?;
        Ok(Download {
            events,
            provider: self.clone(),
            content_id,
            served,
            start: range.start,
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

    /// The bytes this download sends, resolved against the object's size.
    pub fn range(&self) -> ByteRange {
        ByteRange {
            start: self.start,
            end: self.end,
        }
    }

    /// Narrows a download that has sent nothing yet to the range a client
    /// asked for, resolved against the object's size. A transport that
    /// must evaluate request preconditions after the serving check and
    /// before the range, as section 8.2 of the HTTP binding says, opens the
    /// whole object, checks them, and then calls this.
    ///
    /// # Errors
    ///
    /// [`Refusal::RangeNotSatisfiable`] if [`RangeRequest::resolve`]
    /// cannot satisfy the request, or if the download has sent bytes
    /// already. The download keeps its range then.
    pub fn narrow(&mut self, request: RangeRequest) -> Result<(), ProviderError> {
        if self.next != self.start {
            return Err(Refusal::RangeNotSatisfiable.into());
        }
        let range = request
            .resolve(self.served.size)
            .ok_or(Refusal::RangeNotSatisfiable)?;
        self.start = range.start;
        self.next = range.start;
        self.end = range.end;
        Ok(())
    }

    /// Whether this download sends less than the whole object.
    pub fn is_partial(&self) -> bool {
        self.start != 0 || self.end != self.served.size
    }

    /// Bytes left to send.
    pub fn remaining(&self) -> u64 {
        self.end - self.next
    }

    /// A future that ends once the provider no longer serves this
    /// download's bytes: the object was delisted, its retain until passed
    /// by the provider clock, or another generation is attached. It does
    /// not end before that.
    ///
    /// A transport waits for it next to its writes, and when it ends stops
    /// scheduling writes and resets the stream, as section 8.3 of the HTTP
    /// binding asks. A delisting or a deletion decision of this provider
    /// wakes it at once. An object whose retain until passes is noticed
    /// within [`WatchTimings::tick`](crate::WatchTimings::tick), and a
    /// delisting by another process that shares the state store within
    /// [`WatchTimings::recheck`](crate::WatchTimings::recheck). If the
    /// state store fails, the future ends too: a provider that cannot tell
    /// whether an object is live stops serving it.
    ///
    /// The future owns what it needs, so it can run in a task of its own.
    pub fn ended(&self) -> impl Future<Output = ()> + Send + 'static {
        let provider = self.provider.clone();
        let content_id = self.content_id;
        let generation = self.served.generation;
        let mut live_until = self.served.live_until;
        let mut events = self.events.clone();
        async move {
            let timings = provider.inner.options.watch;
            let mut last_check = tokio::time::Instant::now();
            loop {
                let woken = tokio::select! {
                    changed = events.changed() => changed.is_ok(),
                    () = tokio::time::sleep(timings.tick) => false,
                };
                let by_time =
                    live_until != UnixTime::NEVER && provider.inner.clock.now() >= live_until;
                if !(woken || by_time || last_check.elapsed() >= timings.recheck) {
                    continue;
                }
                last_check = tokio::time::Instant::now();
                match provider.serving(content_id).await {
                    Ok(Some(served)) if served.generation == generation => {
                        live_until = served.live_until;
                    }
                    _ => return,
                }
            }
        }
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
            .field("start", &self.start)
            .field("next", &self.next)
            .field("end", &self.end)
            .finish_non_exhaustive()
    }
}
