//! A self-hostable Whitespace storage provider: one process that serves
//! the storage protocol's HTTP binding for one hub.
//!
//! [`run`] is the entry point for both the binary and the tests. It
//! claims the provider state, runs restart recovery (a failure ends the
//! start with an error), starts the reads of the hub's keys, the delist
//! poller and the sweep, and serves the router until `shutdown` is cancelled
//! or the claim is lost. [`adopt`] adopts existing unbound storage, as
//! `ws-node --adopt-storage` runs. [`connect`] says whom the node serves,
//! as `ws-node --connect` runs, also while the node serves.
//!
//! The node holds no hub key that signs anything: it only verifies. It
//! does not depend on `ws-app`'s module list, on any module crate or on
//! `ws-api`.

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

pub mod config;
pub mod connect;
pub mod hub_keys;
pub mod identity;

use std::sync::Arc;
use std::time::Duration;

use sqlx::PgPool;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use tokio_util::task::AbortOnDropHandle;
use tracing::{error, info, warn};
use ws_protocol::ProviderId;
use ws_storage::{
    BackendBinding, ClaimMode, FsBackend, OsClock, PgStateStore, Provider, ProviderError,
    ProviderOptions, S3Backend, StateClaim, StorageBackend, UploadPolicy,
};
use ws_storage_http::StorageHttp;

use crate::config::{BucketConfig, Config, Place};
use crate::hub_keys::NodeHubKeys;

/// The drain timeout: how long the node waits for connections in flight
/// after it stops accepting.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(30);

/// How long the node waits to release each claim, and for its pool to close.
/// A database or a bucket that does not answer must not keep the process
/// from ending.
const CLOSE_TIMEOUT: Duration = Duration::from_secs(5);

/// Why the node did not start, or why it shut down with an error.
#[derive(Debug, thiserror::Error)]
pub enum NodeError {
    /// The database failed.
    #[error("database: {0}")]
    Database(#[from] sqlx::Error),
    /// The identity key could not be loaded or created.
    #[error("identity: {0}")]
    Identity(#[from] identity::NodeIdentityError),
    /// `--connect` named another hub than the one the node is connected to,
    /// whose root key id this holds in hex.
    #[error(
        "this node is connected to the hub with the root key id {0}, and a node serves one \
         hub. Another hub needs a node with a database and a directory of its own"
    )]
    OtherHub(String),
    /// Signing the connection statement failed.
    #[error("connection statement: {0}")]
    Statement(#[from] ws_protocol::Error),
    /// The provider could not open, migrate, claim or recover.
    #[error("{0}")]
    Storage(#[from] ProviderError),
    /// The hub keys the node stored could not be loaded.
    #[error("hub keys: {0}")]
    HubKeys(#[from] hub_keys::HubKeysError),
    /// The HTTP adapter refused the configuration.
    #[error("configuration: {0}")]
    Config(#[from] ws_storage_http::ConfigError),
    /// The settings of the bucket make no client.
    #[error("bucket: {0}")]
    Bucket(#[from] ws_s3::SettingsError),
    /// Binding the listener failed.
    #[error("cannot listen on {addr}: {source}")]
    Listen {
        /// The address the node tried.
        addr: std::net::SocketAddr,
        /// The OS error.
        source: std::io::Error,
    },
    /// Installing the signal handlers failed.
    #[error("cannot install signal handlers: {0}")]
    Signal(#[source] std::io::Error),
    /// The claim on the provider state or on the bucket was lost while the
    /// node served.
    #[error("lost the claim on the provider state or on the bucket")]
    ClaimLost,
}

impl From<ws_storage::StorageError> for NodeError {
    fn from(error: ws_storage::StorageError) -> Self {
        Self::Storage(error.into())
    }
}

/// Lowercase hex, the text form of a key id.
pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The node's provider id: the key id of its identity key, which this
/// creates if the database holds none.
///
/// # Errors
///
/// [`NodeError::Identity`] if the key cannot be loaded or created.
pub async fn provider_id(pool: &PgPool) -> Result<ProviderId, NodeError> {
    identity::migrate(pool).await?;
    Ok(identity::identity_key(pool).await?.provider_id())
}

/// Claims the node's state for `backend`.
async fn claim(
    pool: &PgPool,
    backend: &impl BackendBinding,
    mode: ClaimMode,
) -> Result<(ProviderId, PgStateStore, StateClaim), NodeError> {
    let id = provider_id(pool).await?;
    let state = PgStateStore::new(pool.clone());
    state.migrate().await?;
    let (state, claim) = state.claim(id, backend, mode).await?;
    Ok((id, state, claim))
}

async fn open_bucket(config: &BucketConfig) -> Result<S3Backend, NodeError> {
    Ok(S3Backend::open(config.bucket()?, config.timings).await?)
}

/// Gives the bucket up, so that the next start need not wait.
async fn release_bucket(backend: &S3Backend) {
    match tokio::time::timeout(CLOSE_TIMEOUT, backend.release()).await {
        Ok(Ok(())) => {}
        Ok(Err(error)) => warn!(%error, "could not release the bucket"),
        Err(_) => warn!("releasing the bucket did not finish in time"),
    }
}

/// Runs the storage node on `listener` with `config` and `pool` until
/// `shutdown` is cancelled or a claim is lost: the one on the provider
/// state, when its connection drops, or the one on the bucket, when another
/// process took it.
///
/// Recovery runs before the first request is served: a failure ends the
/// start with an error. After recovery, the background tasks (the reads of
/// the hub's keys, the delist poller and the sweep) start and the node
/// serves. On shutdown it stops
/// accepting, closes the connections that wait for a request and gives the
/// requests in flight at most 30 seconds.
///
/// # Errors
///
/// A [`NodeError`] if a step fails before the node serves, or
/// [`NodeError::ClaimLost`] if it loses a claim while it serves.
pub async fn run(
    config: &Config,
    pool: PgPool,
    listener: TcpListener,
    shutdown: CancellationToken,
) -> Result<(), NodeError> {
    match &config.place {
        Place::Directory(dir) => {
            let backend = FsBackend::open(dir).await?;
            let never = std::future::pending();
            serve(config, pool, backend, never, listener, shutdown).await
        }
        Place::Bucket(bucket) => {
            // This can wait for the claim of a process that crashed.
            let backend = tokio::select! {
                opened = open_bucket(bucket) => opened?,
                () = shutdown.cancelled() => return Ok(()),
            };
            let (own, lost) = (backend.clone(), backend.lost());
            let ended = serve(config, pool, own, lost, listener, shutdown).await;
            release_bucket(&backend).await;
            ended
        }
    }
}

/// [`run`] on an open backend, which `backend_lost` says is lost.
async fn serve<B: StorageBackend + BackendBinding>(
    config: &Config,
    pool: PgPool,
    backend: B,
    backend_lost: impl Future<Output = ()> + Send,
    listener: TcpListener,
    shutdown: CancellationToken,
) -> Result<(), NodeError> {
    let (provider_id, state, claim) = claim(&pool, &backend, ClaimMode::Bind).await?;
    let hub_keys = NodeHubKeys::load(pool.clone(), state.clone(), &config.hub.base).await?;
    let hub_keys = Arc::new(hub_keys);
    let options = ProviderOptions {
        uploads: UploadPolicy::new()
            .serve_only(Arc::new(connect::Connected(pool.clone())))
            .max_stored_bytes(config.max_account_bytes)
            .max_concurrent_uploads(config.max_uploads),
        ..ProviderOptions::default()
    };
    let provider = Provider::with_options(
        provider_id,
        backend,
        state,
        Arc::clone(&hub_keys),
        OsClock,
        options,
    )?;
    provider.recover().await?;
    let http_config = ws_storage_http::Config {
        limits: config.limits,
        hub: Some(config.hub.clone()),
        sweep_interval: config.sweep_interval,
    };
    let http = StorageHttp::new(provider, http_config)?;
    let background = http.start();
    let reads = AbortOnDropHandle::new(tokio::spawn(async move { hub_keys.keep_reading().await }));
    let addr = listener.local_addr().map_err(|source| NodeError::Listen {
        addr: config.addr,
        source,
    })?;

    let mut lost = false;
    let stop = async {
        tokio::select! {
            () = claim.lost() => {
                error!("lost the claim on the provider state; shutting down");
                lost = true;
            }
            () = backend_lost => {
                error!("another process took the bucket; shutting down");
                lost = true;
            }
            () = shutdown.cancelled() => {}
        }
    };
    info!(local = %addr, "ws-node listening");
    http.serve_draining(listener, stop, DRAIN_TIMEOUT).await;
    info!("ws-node shutting down");
    drop((background, reads));
    let close = tokio::time::timeout(CLOSE_TIMEOUT, claim.release()).await;
    if close.is_err() {
        warn!("releasing the claim did not finish in time");
    }
    let close = tokio::time::timeout(CLOSE_TIMEOUT, pool.close()).await;
    if close.is_err() {
        warn!("database pool did not close in time");
    }
    if lost {
        return Err(NodeError::ClaimLost);
    }
    Ok(())
}

/// Adopts existing unbound storage for a node: validates the files
/// against the state, binds them, serves the accounts the state names, and
/// releases the claim. `ws-node --adopt-storage` runs it. On storage that is
/// already bound it changes nothing, so it brings back no account that
/// `--disconnect` ended.
///
/// # Errors
///
/// A [`NodeError`] if a step fails, the state is bound to another
/// provider, directory or bucket, or the validation finds a mismatch.
pub async fn adopt(config: &Config, pool: PgPool) -> Result<(), NodeError> {
    // Before the claim binds the storage, so that a repeat after a crash
    // between the two still records the accounts.
    identity::migrate(&pool).await?;
    PgStateStore::new(pool.clone()).migrate().await?;
    connect::serve_unbound_accounts(&pool).await?;
    match &config.place {
        Place::Directory(dir) => {
            let backend = FsBackend::open(dir).await?;
            claim(&pool, &backend, ClaimMode::Adopt)
                .await?
                .2
                .release()
                .await;
        }
        Place::Bucket(bucket) => {
            let backend = open_bucket(bucket).await?;
            let claimed = claim(&pool, &backend, ClaimMode::Adopt).await;
            release_bucket(&backend).await;
            claimed?.2.release().await;
        }
    }
    info!("storage adopted");
    Ok(())
}
