//! The HTTP API of a Whitespace storage provider, by
//! `docs/protocol/storage-http.md`, over a [`ws_storage::Provider`].
//!
//! [`StorageHttp`] turns a provider into an axum [`Router`] with every
//! endpoint of the binding: the provider description, uploads under a
//! grant, leases, and object reads with ranges and conditional requests.
//! [`StorageHttp::start`] runs what the provider does in the background:
//! restart recovery, the delist poll loop against the hub, and the sweep.
//!
//! The adapter holds no protocol decisions. The bodies of the binding and
//! the `Whitespace-Grant` header are parsed by `ws_protocol::http`, and
//! every decision about a grant, a lease, an object or a delist page is
//! made by `ws_storage`. The adapter parses the HTTP fields of RFC 9110
//! itself: `Content-Length`, `Content-Type`, `Range`, `If-Match`,
//! `If-None-Match` and `If-Range`. It maps answers to HTTP: status codes,
//! problem bodies (section 9), headers, limits (section 10) and CORS
//! (section 3.4).
//!
//! # What the adapter decides where the binding leaves room
//!
//! - Until restart recovery has run (storage section 10.5), the `/v1`
//!   endpoints answer `503 unavailable`. The binding does not order this
//!   against the checks of the path, so the adapter routes first: an
//!   unknown path, protocol version or method, and a content id that is
//!   not well formed, get the answer they get after recovery, and every
//!   other request to a `/v1` endpoint gets `503`, before any header or
//!   body is read. The provider description and CORS preflights do not
//!   depend on recovery.
//! - A lease batch body above 8659044 bytes gives `413 too_large` whatever
//!   its framing and its `Content-Type`: a `Content-Length` above the cap
//!   before the body is read, a body without one as soon as it passes the
//!   cap. The media type is checked only after the body was read within
//!   the cap, and a wrong one then gives `415 unsupported_media_type`
//!   before the batch is parsed.
//! - A refused upload closes its connection (`Connection: close`), so an
//!   unread body is never read.
//! - An upload body that ends before its `Content-Length` gives
//!   `422 size_mismatch`, if the client still reads an answer. An upload
//!   that receives no byte for [`Limits::upload_idle_timeout`] gives
//!   `408 request_timeout`. An upload that runs past its grant's completion
//!   deadline gives `403 expired`.
//! - An upload in parts (section 5.8) lives in memory, in the process that
//!   began it. Rejected: one that survives a restart, which needs staged
//!   files that open again and a second read of them for the hash.
//! - More connections, uploads, downloads or lease batches than [`Limits`]
//!   allows at once give `503 unavailable` with `Retry-After`. Per-account
//!   limits come from the provider's [`ws_storage::UploadPolicy`] and give
//!   `429 rate_limited` for an upload. A lease that would add a hold over
//!   the account's byte limit is refused inside the batch answer with
//!   `storage_full`.
//! - A lease batch body that takes longer than
//!   [`Limits::lease_body_timeout`] in all gives `408 request_timeout`. A
//!   download whose bytes wait for the transport for
//!   [`Limits::download_write_timeout`] without it taking any loses its
//!   connection. Time spent reading storage does not count, and storage
//!   reads have no deadline of their own.
//! - Conformance to section 8.3 needs a server that drops a connection
//!   when a download asks it to. [`StorageHttp::serve`] is that server;
//!   see [`serve()`] for what another server must do.
//! - `If-Match` that matches no entity tag gives `412` with the code
//!   `precondition_failed` (section 9). Every field line of `If-Match` and
//!   of `If-None-Match` counts, as one list (RFC 9110 section 5.3).
//! - Only one range per request. A `Range` header the adapter cannot parse
//!   as one byte range, or more than one `Range` field line, is ignored,
//!   as section 8.2 says for more than one range, and the whole object is
//!   served. A range that is honoured gets `206`, also one that covers the
//!   whole object, such as `bytes=0-`.
//! - `If-Range` is evaluated after the other preconditions and before the
//!   range (RFC 9110 section 13.2.2). It holds only if it is one field
//!   line with the object's strong entity tag. Objects have no
//!   modification date, so an `If-Range` with a date never holds, and the
//!   whole object is served.
//! - Requests that [`serve`] rejects before dispatch, as section 9
//!   allows: HTTP it cannot parse gets hyper's `400`, `414` or `431`
//!   without a body or CORS headers, and the connection closes. A client
//!   that sends no complete header section within
//!   [`Limits::header_read_timeout`] loses its connection without an
//!   answer. A connection over [`Limits::max_connections`] gets
//!   `503 unavailable` with a problem body.
//! - [`serve`] speaks HTTP/1.1 only.
//! - Per-address and per-device-key rate limits (section 10, MAY) are left
//!   to a proxy in front.

// Bytes from strangers reach this crate. In code outside tests, no index,
// slice, arithmetic, cast or call in the lists of clippy.toml may panic or
// wrap: use get, checked_*, try_from and iterators. See docs/engineering.md,
// "Types that refuse wrong states".
#![cfg_attr(
    not(test),
    warn(
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::string_slice,
        clippy::disallowed_methods,
        clippy::disallowed_macros
    )
)]

mod client;
mod conditional;
mod config;
mod parts;
mod poller;
mod problem;
mod range;
mod router;
mod serve;

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use axum::Router;
use bytes::Bytes;
use tokio::net::TcpListener;
use tokio::sync::Semaphore;
use tokio::task::JoinHandle;
use ws_protocol::http::ProviderDescription;
use ws_storage::{KeySource, Provider, StateStore, StorageBackend, SystemClock, Upload};

pub use client::HttpDelistSource;
pub use config::{
    Config, ConfigError, HubConfig, Limits, MAX_POLL_PAUSE, MAX_POLL_REQUEST_TIMEOUT, PollTimings,
};
pub use poller::{DelistPoller, DelistSource, FetchError, PollOutcome, PollStep};
pub use problem::status_of;
pub use range::parse_range;
pub use serve::{
    ConnectionAbort, ConnectionAborted, ConnectionAdmission, ConnectionPermit,
    MAX_CONNECTION_BUFFER, TrackedIo, serve, serve_connection, serve_connection_from,
    serve_connection_until, serve_draining,
};

/// The protocol versions the adapter speaks.
pub const PROTOCOL_VERSIONS: [u8; 1] = [1];

/// What the router's handlers share.
pub(crate) struct Shared<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    pub(crate) provider: Provider<B, S, K, C>,
    pub(crate) limits: Limits,
    pub(crate) description: Bytes,
    pub(crate) uploads: Arc<Semaphore>,
    pub(crate) parts: Arc<parts::Parts<Upload<B, S, K, C>>>,
    pub(crate) downloads: Arc<Semaphore>,
    pub(crate) lease_batches: Arc<Semaphore>,
    pub(crate) counters: Arc<Counters>,
}

/// Counts of what the adapter did, for an operator's metrics.
#[derive(Debug, Default)]
pub(crate) struct Counters {
    pub(crate) streams_reset: AtomicU64,
    pub(crate) bytes_sent: AtomicU64,
}

/// A provider's HTTP API and its background tasks.
pub struct StorageHttp<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    shared: Arc<Shared<B, S, K, C>>,
    config: Config,
    source: Option<Arc<dyn DelistSource>>,
}

impl<B, S, K, C> StorageHttp<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    /// The API of `provider` with `config`. With a hub in `config`, the
    /// delist poller asks it through [`HttpDelistSource`].
    /// The hub keys the poller verifies pages with are the provider's own
    /// key source.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] for a value out of range or a hub base that
    /// [`HttpDelistSource::new`] refuses.
    pub fn new(provider: Provider<B, S, K, C>, config: Config) -> Result<Self, ConfigError> {
        let source = match &config.hub {
            Some(hub) => Some(Arc::new(HttpDelistSource::new(
                &hub.base,
                hub.timings.request_timeout,
            )?) as Arc<dyn DelistSource>),
            None => None,
        };
        Self::build(provider, config, source)
    }

    /// The API of `provider` with `config`, asking `source` for delist
    /// pages with the timings of `config.hub`, or the default timings if
    /// `config` has no hub.
    ///
    /// # Errors
    ///
    /// [`ConfigError`] for a value out of range.
    pub fn with_source(
        provider: Provider<B, S, K, C>,
        config: Config,
        source: Arc<dyn DelistSource>,
    ) -> Result<Self, ConfigError> {
        Self::build(provider, config, Some(source))
    }

    fn build(
        provider: Provider<B, S, K, C>,
        config: Config,
        source: Option<Arc<dyn DelistSource>>,
    ) -> Result<Self, ConfigError> {
        config.check()?;
        let limits = config.limits;
        let description = ProviderDescription::new(
            provider.id(),
            PROTOCOL_VERSIONS.to_vec(),
            limits.max_object_size,
            limits.max_lease_batch,
        )
        .and_then(|description| description.to_bytes())
        .map_err(|_| ConfigError("the provider description cannot be encoded"))?;
        let shared = Arc::new(Shared {
            provider,
            limits,
            description: Bytes::from(description),
            uploads: Arc::new(Semaphore::new(limits.max_concurrent_uploads)),
            parts: Arc::new(parts::Parts::new(limits)),
            downloads: Arc::new(Semaphore::new(limits.max_concurrent_downloads)),
            lease_batches: Arc::new(Semaphore::new(limits.max_concurrent_lease_batches)),
            counters: Arc::default(),
        });
        Ok(Self {
            shared,
            config,
            source,
        })
    }

    /// The router of every endpoint, to mount at the provider's base URL.
    ///
    /// To serve it conformantly, use [`serve`](Self::serve). A server of
    /// the host's own, such as `axum::serve`, must also drop a connection
    /// when a download asks it to, through a [`ConnectionAbort`] in each
    /// request's extensions, and serve the connection over the
    /// [`TrackedIo`] that comes with it: see the documentation of
    /// [`serve`](crate::serve()).
    /// Without that, a download whose client stopped reading is not
    /// stopped when its object stops being live (section 8.3), and the
    /// write-idle deadline does nothing.
    pub fn router(&self) -> Router {
        Router::new()
            .fallback(router::dispatch::<B, S, K, C>)
            .with_state(Arc::clone(&self.shared))
    }

    /// Serves the router on `listener` until `shutdown` ends, with the
    /// connection limits of the configuration: the conformant way to run
    /// the API. See [`serve`](crate::serve()).
    pub async fn serve(&self, listener: TcpListener, shutdown: impl Future<Output = ()> + Send) {
        serve::serve(listener, self.router(), self.config.limits, shutdown).await;
    }

    /// Like [`serve`](Self::serve), and once `shutdown` ends, waits at most
    /// `drain_timeout` for the connections in progress.
    pub async fn serve_draining(
        &self,
        listener: TcpListener,
        shutdown: impl Future<Output = ()> + Send,
        drain_timeout: Duration,
    ) {
        serve::serve_draining(
            listener,
            self.router(),
            self.config.limits,
            shutdown,
            drain_timeout,
        )
        .await;
    }

    /// The provider.
    pub fn provider(&self) -> &Provider<B, S, K, C> {
        &self.shared.provider
    }

    /// The configuration.
    pub fn config(&self) -> &Config {
        &self.config
    }

    /// How many downloads stopped because their object stopped being live.
    pub fn streams_reset(&self) -> u64 {
        self.shared.counters.streams_reset.load(Ordering::SeqCst)
    }

    /// How many object bytes downloads handed to the server so far.
    pub fn bytes_sent(&self) -> u64 {
        self.shared.counters.bytes_sent.load(Ordering::SeqCst)
    }

    /// A delist poller over the configured source, or `None` without one.
    pub fn poller(&self) -> Option<DelistPoller<B, S, K, C>> {
        let source = self.source.clone()?;
        let timings = self
            .config
            .hub
            .as_ref()
            .map(|hub| hub.timings)
            .unwrap_or_default();
        // The timings were checked when the API was built, so the poller
        // takes them.
        DelistPoller::new(self.shared.provider.clone(), source, timings).ok()
    }

    /// Starts the background tasks: restart recovery, retried with backoff
    /// until it succeeds, then the delist poller, if there is a source, and
    /// a sweep every [`Config::sweep_interval`]. The tasks stop when the
    /// returned handle is dropped.
    pub fn start(&self) -> Background {
        let provider = self.shared.provider.clone();
        let poller = self.poller();
        let sweep_interval = self.config.sweep_interval;
        let task = tokio::spawn(async move {
            let mut failures = 0u32;
            loop {
                match provider.recover().await {
                    Ok(report) => {
                        tracing::info!(?report, "restart recovery done");
                        break;
                    }
                    Err(error) => {
                        failures = failures.saturating_add(1);
                        tracing::error!(%error, "restart recovery failed");
                        let pause = Duration::from_secs(1)
                            .saturating_mul(1u32.checked_shl(failures.min(9)).unwrap_or(512))
                            .min(MAX_POLL_PAUSE);
                        tokio::time::sleep(pause).await;
                    }
                }
            }
            let sweep = async {
                loop {
                    tokio::time::sleep(sweep_interval).await;
                    match provider.sweep().await {
                        Ok(report) => tracing::debug!(?report, "sweep done"),
                        Err(error) => tracing::warn!(%error, "sweep failed"),
                    }
                }
            };
            match poller {
                Some(poller) => {
                    tokio::join!(poller.run(), sweep);
                }
                None => sweep.await,
            }
        });
        Background { task }
    }
}

impl<B, S, K, C> std::fmt::Debug for StorageHttp<B, S, K, C>
where
    B: StorageBackend,
    S: StateStore,
    K: KeySource,
    C: SystemClock,
{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("StorageHttp")
            .field("config", &self.config)
            .finish_non_exhaustive()
    }
}

/// The background tasks of [`StorageHttp::start`]. Dropping it stops them.
#[derive(Debug)]
pub struct Background {
    task: JoinHandle<()>,
}

impl Background {
    /// Whether the tasks stopped, which happens only on a panic.
    pub fn is_finished(&self) -> bool {
        self.task.is_finished()
    }
}

impl Drop for Background {
    fn drop(&mut self) {
        self.task.abort();
    }
}
