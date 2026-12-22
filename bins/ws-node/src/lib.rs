//! A self-hostable Whitespace storage provider: one process that serves
//! the storage protocol's HTTP binding for one hub.
//!
//! [`run`] is the entry point for both the binary and the tests. It
//! claims the provider state, runs restart recovery (a failure ends the
//! start with an error), starts the delist poller and the sweep, and
//! serves the router until `shutdown` is cancelled or the claim's
//! connection drops. [`adopt`] adopts existing unbound storage, as
//! `ws-node --adopt-storage` runs.
//!
//! The node holds no hub key that signs anything: it only verifies. It
//! does not depend on `ws-app`'s module list, on any module crate or on
//! `ws-api`.

pub mod config;
pub mod identity;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sqlx::PgPool;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;
use tracing::{error, info};
use ws_storage::{
    ClaimMode, FsBackend, OsClock, PgStateStore, Provider, ProviderOptions, UploadPolicy,
};
use ws_storage_http::StorageHttp;

use crate::config::Config;

/// The drain timeout: how long the node waits for connections in flight
/// after it stops accepting.
const DRAIN_TIMEOUT: Duration = Duration::from_secs(30);

/// Why the node did not start, or why it shut down with an error.
#[derive(Debug, thiserror::Error)]
pub enum NodeError {
    /// The database failed.
    #[error("database: {0}")]
    Database(#[from] sqlx::Error),
    /// The identity key could not be loaded or created.
    #[error("identity: {0}")]
    Identity(String),
    /// The provider could not open, migrate, claim or recover.
    #[error("{0}")]
    Storage(String),
    /// The HTTP adapter refused the configuration.
    #[error("configuration: {0}")]
    Config(String),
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
    /// The claim on the provider state was lost while the node served.
    #[error("lost the claim on the provider state")]
    ClaimLost,
}

/// Runs the storage node on `listener` with `config` and `pool` until
/// `shutdown` is cancelled or the claim's connection drops.
///
/// Recovery runs before the first request is served: a failure ends the
/// start with an error. After recovery, the background tasks (the delist
/// poller and the sweep) start and the node serves. On shutdown it stops
/// accepting, closes the connections that wait for a request and gives the
/// requests in flight at most 30 seconds.
///
/// # Errors
///
/// A [`NodeError`] if a step fails before the node serves, or
/// [`NodeError::ClaimLost`] if the claim's connection drops while it
/// serves.
pub async fn run(
    config: &Config,
    pool: PgPool,
    listener: TcpListener,
    shutdown: CancellationToken,
) -> Result<(), NodeError> {
    let storage = |e: &dyn std::fmt::Display| NodeError::Storage(e.to_string());
    identity::migrate(&pool)
        .await
        .map_err(|e| NodeError::Identity(e.to_string()))?;
    let provider_id = identity::identity_key(&pool)
        .await
        .map_err(|e| NodeError::Identity(e.to_string()))?
        .provider_id();
    let state = PgStateStore::new(pool.clone());
    state.migrate().await.map_err(|e| storage(&e))?;
    let backend = FsBackend::open(&config.dir)
        .await
        .map_err(|e| storage(&e))?;
    let (state, claim) = state
        .claim(provider_id, &backend, ClaimMode::Bind)
        .await
        .map_err(|e| storage(&e))?;
    let options = ProviderOptions {
        uploads: UploadPolicy::new()
            .max_stored_bytes(config.max_account_bytes)
            .max_concurrent_uploads(config.max_uploads),
        ..ProviderOptions::default()
    };
    let provider = Provider::with_options(
        provider_id,
        backend,
        state,
        config.hub_keys.clone(),
        OsClock,
        options,
    )
    .map_err(|e| storage(&e))?;
    provider.recover().await.map_err(|e| storage(&e))?;
    let http_config = ws_storage_http::Config {
        limits: config.limits,
        hub: Some(config.hub.clone()),
        sweep_interval: config.sweep_interval,
    };
    let http =
        StorageHttp::new(provider, http_config).map_err(|e| NodeError::Config(e.to_string()))?;
    let background = http.start();
    let local = listener.local_addr().map_err(|source| NodeError::Listen {
        addr: config.addr,
        source,
    })?;

    let lost = Arc::new(AtomicBool::new(false));
    let claim_lost = claim.lost();
    let watcher = {
        let shutdown = shutdown.clone();
        let lost = Arc::clone(&lost);
        tokio::spawn(async move {
            tokio::select! {
                () = claim_lost => {
                    error!("lost the claim on the provider state; shutting down");
                    lost.store(true, Ordering::SeqCst);
                    shutdown.cancel();
                }
                () = shutdown.cancelled() => {}
            }
        })
    };

    info!(%local, "ws-node listening");
    http.serve_draining(listener, shutdown.cancelled(), DRAIN_TIMEOUT)
        .await;
    info!("ws-node shutting down");
    watcher.abort();
    drop(background);
    if tokio::time::timeout(Duration::from_secs(5), claim.release())
        .await
        .is_err()
    {
        tracing::warn!("releasing the claim did not finish in time");
    }
    if tokio::time::timeout(Duration::from_secs(5), pool.close())
        .await
        .is_err()
    {
        tracing::warn!("database pool did not close in time");
    }
    if lost.load(Ordering::SeqCst) {
        return Err(NodeError::ClaimLost);
    }
    Ok(())
}

/// A running node for tests: its address and a way to stop it.
pub struct RunHandle {
    /// The address the node listens on.
    pub addr: std::net::SocketAddr,
    shutdown: CancellationToken,
    task: tokio::task::JoinHandle<Result<(), NodeError>>,
}

impl RunHandle {
    /// Stops the node and waits for it to finish.
    pub async fn stop(&mut self) {
        self.shutdown.cancel();
        let _ = tokio::time::timeout(Duration::from_secs(10), &mut self.task).await;
    }
}

impl Drop for RunHandle {
    fn drop(&mut self) {
        self.shutdown.cancel();
        self.task.abort();
    }
}

/// Starts the node in the background, returning a handle with the local
/// address once the listener is bound. For tests: it binds port 0.
/// The same [`run`] the binary calls runs in the task.
///
/// # Errors
///
/// A [`NodeError`] if binding the listener fails.
pub async fn start(config: Config, pool: PgPool) -> Result<RunHandle, NodeError> {
    let shutdown = CancellationToken::new();
    let listener = TcpListener::bind(config.addr)
        .await
        .map_err(|source| NodeError::Listen {
            addr: config.addr,
            source,
        })?;
    let addr = listener.local_addr().map_err(|source| NodeError::Listen {
        addr: config.addr,
        source,
    })?;
    let task_shutdown = shutdown.clone();
    let task = tokio::spawn(async move { run(&config, pool, listener, task_shutdown).await });
    Ok(RunHandle {
        addr,
        shutdown,
        task,
    })
}

/// Adopts existing unbound storage for a node: validates the files
/// against the state, binds them, and releases the claim. `ws-node
/// --adopt-storage` runs it.
///
/// # Errors
///
/// A [`NodeError`] if a step fails, the state is bound to another
/// provider or directory, or the validation finds a mismatch.
pub async fn adopt(config: &Config, pool: PgPool) -> Result<(), NodeError> {
    let storage = |e: &dyn std::fmt::Display| NodeError::Storage(e.to_string());
    identity::migrate(&pool)
        .await
        .map_err(|e| NodeError::Identity(e.to_string()))?;
    let provider_id = identity::identity_key(&pool)
        .await
        .map_err(|e| NodeError::Identity(e.to_string()))?
        .provider_id();
    let state = PgStateStore::new(pool.clone());
    state.migrate().await.map_err(|e| storage(&e))?;
    let backend = FsBackend::open(&config.dir)
        .await
        .map_err(|e| storage(&e))?;
    let (_, claim) = state
        .claim(provider_id, &backend, ClaimMode::Adopt)
        .await
        .map_err(|e| storage(&e))?;
    claim.release().await;
    info!("storage adopted");
    Ok(())
}
