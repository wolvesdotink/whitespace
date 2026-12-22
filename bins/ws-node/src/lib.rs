//! A self-hostable Whitespace storage provider: one process that serves
//! the storage protocol's HTTP binding for one hub.
//!
//! [`run`] is the process. It reads its settings, claims the provider
//! state, runs restart recovery, starts the delist poller and the sweep,
//! and serves the router until a signal stops it. [`adopt`] adopts
//! existing unbound storage, as `ws-node --adopt-storage` runs.
//!
//! The node holds no hub key that signs anything: it only verifies. It
//! does not depend on `ws-app`'s module list, on any module crate or on
//! `ws-api`.

pub mod config;

use std::time::Duration;

use sqlx::PgPool;
use tokio::net::TcpListener;
use tracing::info;
use ws_storage::{
    ClaimMode, FsBackend, OsClock, PgStateStore, Provider, ProviderOptions, UploadPolicy,
};
use ws_storage_http::StorageHttp;

use crate::config::Config;

/// Why the node did not start.
#[derive(Debug, thiserror::Error)]
pub enum NodeError {
    /// The database failed.
    #[error("database: {0}")]
    Database(#[from] sqlx::Error),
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
}

/// Runs the storage node until a SIGINT or SIGTERM arrives.
///
/// # Errors
///
/// A [`NodeError`] if a step fails before the node serves.
pub async fn run(config: Config) -> Result<(), NodeError> {
    let pool = ws_app::connect(&config.common, "ws-node")
        .await
        .map_err(NodeError::Database)?;
    let storage = |e: &dyn std::fmt::Display| NodeError::Storage(e.to_string());
    let state = PgStateStore::new(pool.clone());
    state.migrate().await.map_err(|e| storage(&e))?;
    let backend = FsBackend::open(&config.dir)
        .await
        .map_err(|e| storage(&e))?;
    let (state, claim) = state
        .claim(config.provider_id, &backend, ClaimMode::Bind)
        .await
        .map_err(|e| storage(&e))?;
    let options = ProviderOptions {
        uploads: UploadPolicy::new()
            .max_stored_bytes(config.max_account_bytes)
            .max_concurrent_uploads(config.max_uploads),
        ..ProviderOptions::default()
    };
    let provider = Provider::with_options(
        config.provider_id,
        backend,
        state,
        config.hub_keys,
        OsClock,
        options,
    )
    .map_err(|e| storage(&e))?;
    let http_config = ws_storage_http::Config {
        limits: config.limits,
        hub: Some(config.hub),
        sweep_interval: config.sweep_interval,
    };
    let http =
        StorageHttp::new(provider, http_config).map_err(|e| NodeError::Config(e.to_string()))?;
    let background = http.start();
    let listener = TcpListener::bind(config.addr)
        .await
        .map_err(|source| NodeError::Listen {
            addr: config.addr,
            source,
        })?;
    let local = listener.local_addr().map_err(|source| NodeError::Listen {
        addr: config.addr,
        source,
    })?;
    info!(%local, "ws-node listening");
    http.serve(listener, shutdown_signal()).await;
    info!("ws-node shutting down");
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
    Ok(())
}

/// Runs the storage node with the given config and pool, returning the
/// local address it listens on. For tests: it binds port 0.
///
/// # Errors
///
/// A [`NodeError`] if a step fails.
pub async fn run_on(config: &Config, pool: PgPool) -> Result<RunHandle, NodeError> {
    let storage = |e: &dyn std::fmt::Display| NodeError::Storage(e.to_string());
    let state = PgStateStore::new(pool.clone());
    state.migrate().await.map_err(|e| storage(&e))?;
    let backend = FsBackend::open(&config.dir)
        .await
        .map_err(|e| storage(&e))?;
    let (state, claim) = state
        .claim(config.provider_id, &backend, ClaimMode::Bind)
        .await
        .map_err(|e| storage(&e))?;
    let options = ProviderOptions {
        uploads: UploadPolicy::new()
            .max_stored_bytes(config.max_account_bytes)
            .max_concurrent_uploads(config.max_uploads),
        ..ProviderOptions::default()
    };
    let provider = Provider::with_options(
        config.provider_id,
        backend,
        state,
        config.hub_keys.clone(),
        OsClock,
        options,
    )
    .map_err(|e| storage(&e))?;
    let http_config = ws_storage_http::Config {
        limits: config.limits,
        hub: Some(config.hub.clone()),
        sweep_interval: config.sweep_interval,
    };
    let http = StorageHttp::new(provider.clone(), http_config)
        .map_err(|e| NodeError::Config(e.to_string()))?;
    // Run recovery before serving, so the provider is ready.
    provider.recover().await.map_err(|e| storage(&e))?;
    let background = http.start();
    let listener = TcpListener::bind(("127.0.0.1", 0u16))
        .await
        .map_err(|source| NodeError::Listen {
            addr: config.addr,
            source,
        })?;
    let local = listener.local_addr().map_err(|source| NodeError::Listen {
        addr: config.addr,
        source,
    })?;
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let task = tokio::spawn(async move {
        http.serve(listener, async {
            let _ = stop_rx.await;
        })
        .await;
        drop(background);
        claim.release().await;
        pool.close().await;
    });
    Ok(RunHandle {
        addr: local,
        stop: Some(stop_tx),
        task,
    })
}

/// A running node for tests: its address and a way to stop it.
pub struct RunHandle {
    /// The address the node listens on.
    pub addr: std::net::SocketAddr,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    task: tokio::task::JoinHandle<()>,
}

impl RunHandle {
    /// Stops the node and waits for it to finish.
    pub async fn stop(&mut self) {
        if let Some(tx) = self.stop.take() {
            let _ = tx.send(());
        }
        let _ = tokio::time::timeout(Duration::from_secs(10), &mut self.task).await;
    }
}

impl Drop for RunHandle {
    fn drop(&mut self) {
        if let Some(tx) = self.stop.take() {
            let _ = tx.send(());
        }
        self.task.abort();
    }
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
    let state = PgStateStore::new(pool.clone());
    state.migrate().await.map_err(|e| storage(&e))?;
    let backend = FsBackend::open(&config.dir)
        .await
        .map_err(|e| storage(&e))?;
    let (_, claim) = state
        .claim(config.provider_id, &backend, ClaimMode::Adopt)
        .await
        .map_err(|e| storage(&e))?;
    claim.release().await;
    info!("storage adopted");
    Ok(())
}

async fn shutdown_signal() {
    let ctrl_c = tokio::signal::ctrl_c();
    #[cfg(unix)]
    {
        let mut term = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
            .expect("SIGTERM handler");
        tokio::select! {
            _ = ctrl_c => {}
            _ = term.recv() => {}
        }
    }
    #[cfg(not(unix))]
    {
        ctrl_c.await.ok();
    }
}
