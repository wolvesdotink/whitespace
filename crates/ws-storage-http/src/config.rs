//! What a host gives the adapter: its limits and how to reach the hub.

use std::time::Duration;

use ws_protocol::limits::{MAX_LEASE_BATCH, MAX_OBJECT_SIZE};

/// The longest pause between two delist polls that section 7.1 of the
/// binding allows, and the cap on a `Retry-After` the poller follows.
pub const MAX_POLL_PAUSE: Duration = Duration::from_secs(300);

/// The longest [`PollTimings::request_timeout`]. Together with the longest
/// pause, it keeps two polls at most ten minutes apart, well within the
/// 1800 seconds of the alert of storage section 16.3.
pub const MAX_POLL_REQUEST_TIMEOUT: Duration = Duration::from_secs(300);

/// Everything the adapter needs besides the provider.
#[derive(Debug, Clone)]
pub struct Config {
    /// The limits of the provider's HTTP API.
    pub limits: Limits,
    /// The hub to poll for delist pages, or `None` for the hub's own hosted
    /// provider, which learns delistings from inside the hub.
    pub hub: Option<HubConfig>,
    /// How often the background tasks sweep: delete the bytes of objects
    /// that ended and remove expired grant records. Section 10.4 asks for
    /// deletion within an hour, so this should be a few minutes.
    pub sweep_interval: Duration,
}

impl Config {
    /// The default limits, no hub, a sweep every five minutes.
    pub fn new() -> Self {
        Self {
            limits: Limits::default(),
            hub: None,
            sweep_interval: Duration::from_secs(300),
        }
    }

    /// The same configuration with a hub to poll.
    #[must_use]
    pub fn with_hub(mut self, hub: HubConfig) -> Self {
        self.hub = Some(hub);
        self
    }

    /// Checks every value against the binding.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] naming the first value out of range.
    pub fn check(&self) -> Result<(), ConfigError> {
        self.limits.check()?;
        if let Some(hub) = &self.hub {
            hub.check()?;
        }
        if self.sweep_interval.is_zero() {
            return Err(ConfigError("the sweep interval is zero"));
        }
        Ok(())
    }
}

impl Default for Config {
    fn default() -> Self {
        Self::new()
    }
}

/// The limits of sections 5.6, 6.1 and 10 of the binding that the adapter
/// applies.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The largest object the provider accepts an upload of, 1 byte to
    /// 4 GiB. The provider description advertises it.
    pub max_object_size: u64,
    /// The most leases the provider takes in one batch, 1 to 16. The
    /// provider description advertises it.
    pub max_lease_batch: u16,
    /// How long an upload may go without a received byte before the
    /// adapter gives up on it, section 5.6. The binding asks for at least
    /// 60 seconds; the check allows less only for tests.
    pub upload_idle_timeout: Duration,
    /// How long a connection may take to send its request headers, for
    /// [`serve`](crate::serve). The binding asks for at least 30 seconds.
    pub header_read_timeout: Duration,
    /// The most connections [`serve`](crate::serve) keeps open at once,
    /// whatever they do. One more gets `503 unavailable` with
    /// `Retry-After` and is closed before its request is read.
    ///
    /// Those refusals are bounded too: at most 64 run at once, and each
    /// waits up to 5 seconds after its answer for the client to close.
    /// While 64 refusals wait, for example because 64 peers keep their
    /// sending halves open, a further connection over the limit is
    /// closed at once, without an answer. Its client sees a closed
    /// connection, which it treats like `unavailable`.
    pub max_connections: usize,
    /// The most lease batches the adapter takes at once, from the first
    /// byte of the body until every lease of the batch was handled, also
    /// when the client went away meanwhile. One more is refused with
    /// `unavailable` before its body is read. Each batch holds up to
    /// 8659044 bytes of body.
    pub max_concurrent_lease_batches: usize,
    /// How long the body of a lease batch may take to arrive, in all. Past
    /// it the adapter answers `408 request_timeout`, also to a client that
    /// keeps sending a byte now and then.
    pub lease_body_timeout: Duration,
    /// How long a download's bytes may wait for the transport without it
    /// taking any. Past it the adapter closes the connection, which frees
    /// the download's slot. The time counts only while bytes wait for the
    /// transport: time the download spends reading storage, or a client
    /// that keeps taking bytes, never ends it. It needs a server that
    /// drops a connection on a [`ConnectionAbort`](crate::ConnectionAbort)
    /// and serves it over the [`TrackedIo`](crate::TrackedIo), such as
    /// [`serve`](crate::serve).
    ///
    /// The adapter sets no deadline on storage reads: a read that stalls
    /// holds its download slot until it ends, or until the object stops
    /// being live.
    pub download_write_timeout: Duration,
    /// The most uploads the adapter runs at once. One more is refused with
    /// `unavailable`, as an overload.
    pub max_concurrent_uploads: usize,
    /// How long an upload in parts waits after its last byte before the
    /// adapter lets go of it, section 5.8. It never waits past the completion
    /// deadline of its grant.
    pub upload_wait: Duration,
    /// How long an upload may be between two parts before it counts as a
    /// waiting one, below [`upload_wait`](Self::upload_wait). Without it, an
    /// account that sends three videos at once could lose one that is only
    /// about to go on.
    pub upload_gap: Duration,
    /// The most uploads in parts that wait at once. One more makes the
    /// longest waiting one go. Each keeps what the storage backend holds
    /// for an open upload: a file, or for a bucket up to 5 MiB of memory.
    pub max_waiting_uploads: usize,
    /// The same for the uploads of one account.
    pub max_waiting_uploads_per_account: usize,
    /// The most downloads the adapter serves at once. One more is refused
    /// with `unavailable`, never with a 404 (section 10).
    pub max_concurrent_downloads: usize,
    /// The `Retry-After` the adapter sends with `rate_limited` and
    /// `unavailable`, in whole seconds.
    pub retry_after: Duration,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_object_size: MAX_OBJECT_SIZE,
            max_lease_batch: u16::try_from(MAX_LEASE_BATCH).unwrap_or(u16::MAX),
            upload_idle_timeout: Duration::from_secs(60),
            header_read_timeout: Duration::from_secs(30),
            max_connections: 8192,
            max_concurrent_lease_batches: 8,
            lease_body_timeout: Duration::from_secs(60),
            download_write_timeout: Duration::from_secs(60),
            max_concurrent_uploads: 256,
            upload_wait: Duration::from_secs(600),
            upload_gap: Duration::from_secs(15),
            max_waiting_uploads: 32,
            max_waiting_uploads_per_account: 2,
            max_concurrent_downloads: 4096,
            retry_after: Duration::from_secs(5),
        }
    }
}

impl Limits {
    /// Checks every value against the binding.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] naming the first value out of range.
    pub fn check(&self) -> Result<(), ConfigError> {
        if self.max_object_size == 0 || self.max_object_size > MAX_OBJECT_SIZE {
            return Err(ConfigError("the max object size is not 1 byte to 4 GiB"));
        }
        if self.max_lease_batch == 0 || usize::from(self.max_lease_batch) > MAX_LEASE_BATCH {
            return Err(ConfigError("the max lease batch is not 1 to 16"));
        }
        if self.upload_idle_timeout.is_zero()
            || self.upload_wait.is_zero()
            || self.header_read_timeout.is_zero()
            || self.lease_body_timeout.is_zero()
            || self.download_write_timeout.is_zero()
        {
            return Err(ConfigError("a timeout is zero"));
        }
        if self.upload_gap >= self.upload_wait {
            return Err(ConfigError("the upload gap is not below the upload wait"));
        }
        if self.max_concurrent_uploads == 0
            || self.max_waiting_uploads == 0
            || self.max_waiting_uploads_per_account == 0
            || self.max_concurrent_downloads == 0
            || self.max_connections == 0
            || self.max_concurrent_lease_batches == 0
        {
            return Err(ConfigError("a concurrency limit is zero"));
        }
        Ok(())
    }
}

/// How to reach the hub's delist endpoint and how often to ask.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubConfig {
    /// The hub's API base URL, `{hub}` in section 7.1 of the binding, such
    /// as `https://hub.example`, or `http://127.0.0.1:8080` for one on this
    /// machine. See [`HttpDelistSource`](crate::HttpDelistSource).
    pub base: String,
    /// The poll timings.
    pub timings: PollTimings,
}

impl HubConfig {
    /// A hub at `base` with the default timings.
    pub fn new(base: impl Into<String>) -> Self {
        Self {
            base: base.into(),
            timings: PollTimings::default(),
        }
    }

    fn check(&self) -> Result<(), ConfigError> {
        self.timings.check()
    }
}

/// The timings of the delist poller, section 7.1 of the binding.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PollTimings {
    /// The pause after a page without more entries. At most
    /// [`MAX_POLL_PAUSE`]: a provider SHOULD ask at least every five
    /// minutes.
    pub interval: Duration,
    /// The first pause after a failed poll. It doubles on each failure in
    /// a row.
    pub backoff_base: Duration,
    /// The longest pause after failed polls, at most [`MAX_POLL_PAUSE`].
    pub backoff_max: Duration,
    /// How long one request to the hub may take, above 0 and at most
    /// [`MAX_POLL_REQUEST_TIMEOUT`]. The poller drops a fetch at this
    /// deadline, whatever the [`DelistSource`](crate::DelistSource).
    pub request_timeout: Duration,
}

impl Default for PollTimings {
    fn default() -> Self {
        Self {
            interval: Duration::from_secs(60),
            backoff_base: Duration::from_secs(1),
            backoff_max: MAX_POLL_PAUSE,
            request_timeout: Duration::from_secs(60),
        }
    }
}

impl PollTimings {
    pub(crate) fn check(&self) -> Result<(), ConfigError> {
        if self.interval.is_zero() || self.interval > MAX_POLL_PAUSE {
            return Err(ConfigError(
                "the poll interval is not above 0 and at most 300 seconds",
            ));
        }
        if self.backoff_base.is_zero()
            || self.backoff_max < self.backoff_base
            || self.backoff_max > MAX_POLL_PAUSE
        {
            return Err(ConfigError("the poll backoff is out of range"));
        }
        if self.request_timeout.is_zero() || self.request_timeout > MAX_POLL_REQUEST_TIMEOUT {
            return Err(ConfigError(
                "the poll request timeout is not above 0 and at most 300 seconds",
            ));
        }
        Ok(())
    }

    /// The pause after `failures` failed polls in a row, at least 1.
    pub fn backoff(&self, failures: u32) -> Duration {
        let factor = 1u32
            .checked_shl(failures.saturating_sub(1))
            .unwrap_or(u32::MAX);
        self.backoff_base
            .saturating_mul(factor)
            .min(self.backoff_max)
    }
}

/// A configuration value out of the range the binding allows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("invalid configuration: {0}")]
pub struct ConfigError(pub &'static str);
