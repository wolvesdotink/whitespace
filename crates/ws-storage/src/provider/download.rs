//! Serving objects, section 11.

use std::future::Future;
use std::sync::Arc;

use ws_protocol::{ContentId, MediaType, UnixTime};

use super::Provider;
use super::end::EndSignal;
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
/// "Deleting". A chunk handed out before the download ends may still be
/// buffered by the transport adapter. An adapter that needs to stop
/// admitting transport calls for the download registers a callback with
/// [`on_end`](Self::on_end). A call already admitted may run to
/// completion.
///
/// # The end signal
///
/// Each open download carries an end signal. Once set, it stays set, and
/// it is set exactly when this provider learns that the download's bytes
/// are no longer served:
///
/// - by a step of this provider that detaches the download's generation:
///   a delisting by [`Provider::delist`], one of a page by
///   [`Provider::apply_delist_page`], a deletion decision of
///   [`Provider::sweep`], or the deletion of an object no longer live
///   that step 2 of an upload or the acceptance of a lease makes first.
///   The step sets it inside its own task, right after the step is
///   durable and before it deletes any bytes. Before deleting a
///   generation's bytes, a provider instance sets the end signals for
///   that generation in its own registry, since cleanup can find the
///   generation on the list before the detaching task sets those
///   signals.
/// - by a fresh check of the download itself that finds the object no
///   longer served, or that fails. An [`ended`](Self::ended) future
///   compares the system time with the last known retain until on each
///   [`WatchTimings::tick`](crate::WatchTimings::tick), and attempts a
///   read of the state store on the first tick at or after that time or
///   [`WatchTimings::recheck`](crate::WatchTimings::recheck) after its
///   last read attempt, whichever comes first; before the first attempt
///   the interval counts from the start of the watch. That read is how a
///   delisting by another process that shares the state store reaches
///   this one. [`next_chunk`](Self::next_chunk) checks before each chunk.
///   Such a check sets the signal in the task that runs it, when it
///   observes the change. Scheduling and state store latency can delay
///   that beyond these intervals.
///
/// Setting the signal runs the callbacks of [`on_end`](Self::on_end)
/// before the setter goes on, see there.
pub struct Download<B, S, K, C> {
    provider: Provider<B, S, K, C>,
    content_id: ContentId,
    served: Served,
    start: u64,
    next: u64,
    end: u64,
    signal: Arc<EndSignal>,
    count: Count,
}

/// What the bytes read count as.
enum Count {
    /// Served bytes of the object.
    Object,
    /// See [`Download::unattributed`].
    Platform,
    /// See [`Download::unmetered`].
    Nothing,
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
    /// provider clock and not delisted. It checks that the backend has a
    /// file of the recorded length for the generation before it returns:
    /// one whose file is missing or has another length is detached and not
    /// served. A client verifies the bytes it gets by section 5.3; the
    /// provider does not vouch for them.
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
    /// range (section 8.2 of the HTTP binding). Nor is one the hub withholds,
    /// which [`open`](Self::open) still opens for the hub itself.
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
        let download = self
            .open_with(content_id, |size| match range {
                None => Some(ByteRange {
                    start: 0,
                    end: size,
                }),
                Some(request) => request.resolve(size),
            })
            .await?;
        if self.inner.state.is_withheld(content_id).await? {
            return Err(Refusal::NotFound.into());
        }
        Ok(download)
    }

    /// The bytes of the object `content_id` of `size` bytes, also when the
    /// provider serves it to nobody, or `None` if it holds none of that size.
    /// Not verified and not metered: only for the hub's own moderators, and
    /// for a size the caller can hold in memory.
    ///
    /// # Errors
    ///
    /// [`ProviderError::NotRecovered`] before [`recover`](Self::recover), and
    /// the errors of the state and of the backend.
    pub async fn read_unserved(
        &self,
        content_id: ContentId,
        size: u64,
    ) -> Result<Option<Vec<u8>>, ProviderError> {
        self.check_recovered()?;
        let attached = self.inner.state.attached_generation(content_id).await?;
        let Some((generation, _)) = attached.filter(|(_, stored)| *stored == size) else {
            return Ok(None);
        };
        let len = usize::try_from(size).map_err(|_| StorageError::Corrupt("an object size"))?;
        match self.inner.backend.read_range(generation, 0, len).await {
            Ok(bytes) => Ok(Some(bytes)),
            // The sweep deleted it meanwhile.
            Err(StorageError::MissingGeneration(_)) => Ok(None),
            Err(error) => Err(error.into()),
        }
    }

    async fn open_with(
        &self,
        content_id: ContentId,
        resolve: impl FnOnce(u64) -> Option<ByteRange>,
    ) -> Result<Download<B, S, K, C>, ProviderError> {
        self.check_recovered()?;
        // Read before the serving check, so that the registration below
        // learns of every detach after that check began.
        let epoch = self.inner.downloads.epoch();
        let served = self
            .serving_with_bytes(content_id)
            .await?
            .ok_or(Refusal::NotFound)?;
        let range = resolve(served.size).ok_or(Refusal::RangeNotSatisfiable)?;
        hook!(self.inner.hooks, DownloadServed);
        let (signal, missed) = self.inner.downloads.register(served.generation, epoch);
        // A detach signalled between the serving check and the
        // registration did not reach this download's signal. Every detach
        // after the registration does, so one more check settles it.
        if missed {
            let still = self.serving(content_id).await?;
            if still.map(|s| s.generation) != Some(served.generation) {
                return Err(Refusal::NotFound.into());
            }
        }
        Ok(Download {
            signal,
            provider: self.clone(),
            content_id,
            served,
            start: range.start,
            next: range.start,
            end: range.end,
            count: Count::Object,
        })
    }

    /// The serving step, and then a check that the backend has a regular
    /// file of the recorded length for the generation it selected, before
    /// anything is sent: a transport answers `HEAD`, a conditional request
    /// and the start of a `GET` from what this returns. A generation whose
    /// file is missing or has another length is reconciled under its fence,
    /// as a lease's check after commit does, and the serving step runs
    /// once more, since a replacement upload may have attached new bytes
    /// in between. If the generation it selects then fails the check too,
    /// the object is not served.
    async fn serving_with_bytes(
        &self,
        content_id: ContentId,
    ) -> Result<Option<Served>, ProviderError> {
        for attempt in 0..2 {
            let Some(served) = self.serving(content_id).await? else {
                return Ok(None);
            };
            let selected = [(served.generation, served.size)];
            if self.bytes_missing(&selected).await? != [true] {
                return Ok(Some(served));
            }
            hook!(self.inner.hooks, DownloadMissing);
            let generation = served.generation;
            self.detached(
                move |p| async move { p.reconcile_missing(content_id, generation).await },
            )
            .await??;
            if attempt > 0 {
                break;
            }
        }
        Ok(None)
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

    /// The same download, with its bytes not counted as served bytes.
    ///
    /// For reads by the hub itself, such as the check of an upload before
    /// a manifest names it. Those bytes go to nobody, so they are no cost
    /// of serving and no holder should be charged for them.
    #[must_use]
    pub fn unmetered(mut self) -> Self {
        self.count = Count::Nothing;
        self
    }

    /// The same download, with its bytes counted for the platform and for no
    /// account. A reader asks for it whose load would tell the uploader
    /// something, since the uploader sees what was served of an object that it
    /// alone holds.
    #[must_use]
    pub fn unattributed(mut self) -> Self {
        self.count = Count::Platform;
        self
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

    /// Registers `callback`, which runs once, when the end signal of this
    /// download is set, or at once, before this returns, if it is set
    /// already. See "The end signal" above for when it is set.
    ///
    /// The callback runs synchronously inside the call that sets the
    /// signal: that call returns only after the callback returned. For a
    /// step of this provider that detaches the object, that is inside the
    /// step's task, right after the step is durable. A transport adapter
    /// can use the callback to stop admitting further transport calls in
    /// the same step, without waiting for a task of its own to be
    /// scheduled. A call already admitted may run to completion.
    ///
    /// The callback must be short, and must not block, panic, or call
    /// back into the provider or this download: no lock of the provider is
    /// held while it runs, but the signal's own lock is, and the step that
    /// runs it waits for it. Each registered callback runs at most once.
    /// The signal, and with it the callback, lives as long as this
    /// download or any future of [`ended`](Self::ended), whichever goes
    /// last.
    pub fn on_end(&self, callback: impl FnOnce() + Send + 'static) {
        self.signal.on_end(Box::new(callback));
    }

    /// Whether the end signal of this download is set.
    pub fn has_ended(&self) -> bool {
        self.signal.is_set()
    }

    /// A future that ends once the end signal of this download is set,
    /// after the callbacks of [`on_end`](Self::on_end) ran. It does not
    /// end before that.
    ///
    /// While it is polled, it also runs the download's own checks. On each
    /// [`WatchTimings::tick`](crate::WatchTimings::tick) it compares the
    /// system time with the last known time the object stops being live.
    /// It attempts a read of the state store on the first tick at or after
    /// that time, or [`WatchTimings::recheck`](crate::WatchTimings::recheck)
    /// after its last read attempt, whichever comes first; before the
    /// first attempt the interval counts from the first poll of this
    /// future. That read is how a delisting by another process that shares
    /// the state store is noticed. A read waits for the state store, which can wait for a
    /// database connection or a row lock, so these intervals do not bound
    /// when a change is observed. A check that finds the object no longer
    /// served, or a state store that fails, sets the signal: a provider
    /// that cannot tell whether an object is live stops serving it. A
    /// delisting or a deletion decision of this provider sets the signal
    /// without it.
    ///
    /// The future owns what it needs, so it can run in a task of its own.
    /// It keeps the download's signal registered with the provider while
    /// it exists, also after the download itself is dropped.
    pub fn ended(&self) -> impl Future<Output = ()> + Send + 'static {
        let provider = self.provider.clone();
        let content_id = self.content_id;
        let generation = self.served.generation;
        let mut live_until = self.served.live_until;
        let signal = Arc::clone(&self.signal);
        async move {
            let timings = provider.inner.options.watch;
            let mut last_check = tokio::time::Instant::now();
            loop {
                tokio::select! {
                    () = signal.wait() => return,
                    () = tokio::time::sleep(timings.tick) => {}
                }
                let by_time =
                    live_until != UnixTime::NEVER && provider.inner.clock.now() >= live_until;
                if !(by_time || last_check.elapsed() >= timings.recheck) {
                    continue;
                }
                last_check = tokio::time::Instant::now();
                match provider.serving(content_id).await {
                    Ok(Some(served)) if served.generation == generation => {
                        live_until = served.live_until;
                    }
                    _ => {
                        signal.set();
                        return;
                    }
                }
            }
        }
    }

    /// The next chunk, or `None` at the end of the range.
    ///
    /// It returns a chunk only if its end signal is not set when the
    /// check before the chunk has returned. It looks at the signal before
    /// it reads the chunk, and again after that check, which runs in a
    /// task of its own: a delisting of this process can set the signal
    /// after the check read the state and before this call resumes.
    ///
    /// # Errors
    ///
    /// [`Refusal::NotFound`] if the check finds the object is no longer
    /// served, the generation's bytes are missing, or the end signal is
    /// already set. The end signal is set before this error is returned.
    /// A transport call already admitted may run to completion.
    /// A storage error if a read fails, or if the check before the
    /// chunk fails; the end signal is set in that second case too, since
    /// a provider that cannot tell whether an object is live stops
    /// serving it.
    pub async fn next_chunk(&mut self) -> Result<Option<Vec<u8>>, ProviderError> {
        if self.next >= self.end {
            return Ok(None);
        }
        if self.signal.is_set() {
            return Err(Refusal::NotFound.into());
        }
        let len = usize::try_from(self.end - self.next)
            .unwrap_or(B::READ_LEN)
            .min(B::READ_LEN);
        let inner = &self.provider.inner;
        let bytes = match inner
            .backend
            .read_range(self.served.generation, self.next, len)
            .await
        {
            Ok(bytes) => bytes,
            Err(StorageError::MissingGeneration(_)) => {
                self.next = self.end;
                self.signal.set();
                // The attached generation has no bytes: detach it, so that
                // leases report the object absent and an upload replaces
                // it. A failure here leaves that to the next lease.
                let (content_id, generation) = (self.content_id, self.served.generation);
                let reconciled = self
                    .provider
                    .detached(
                        move |p| async move { p.reconcile_missing(content_id, generation).await },
                    )
                    .await;
                match reconciled {
                    Ok(Ok(_)) => {}
                    Ok(Err(error)) | Err(error) => {
                        tracing::warn!(%error, %content_id, "could not detach a generation without bytes");
                    }
                }
                return Err(Refusal::NotFound.into());
            }
            Err(error) => return Err(error.into()),
        };
        hook!(inner.hooks, ChunkRead);
        let still = match self.provider.serving(self.content_id).await {
            Ok(still) => still,
            Err(error) => {
                self.signal.set();
                return Err(error.into());
            }
        };
        hook!(self.provider.inner.hooks, ChunkChecked);
        if self.signal.is_set() || still.map(|s| s.generation) != Some(self.served.generation) {
            self.next = self.end;
            self.signal.set();
            return Err(Refusal::NotFound.into());
        }
        self.next += len as u64;
        // Counted by content id and day only: the download knows nothing
        // of who asked for it. See `crate::meter`.
        let served = &self.provider.inner.served;
        let day = ws_core::day_of(self.provider.inner.clock.now());
        match self.count {
            Count::Object => served.add(day, self.content_id, len as u64),
            Count::Platform => served.add_unattributed(day, len as u64),
            Count::Nothing => {}
        }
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
