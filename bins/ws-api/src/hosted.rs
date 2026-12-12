//! Hosted storage: the hub's own storage provider, run in the API
//! process, and the media module's view of it.
//!
//! [`start`] opens the provider's state store on a pool of its own, opens
//! the filesystem backend, runs restart recovery, and starts the provider's
//! sweep. The provider serves nothing before recovery succeeded: the API
//! binds its socket only after [`start`] returned.
//!
//! # Why the sweep runs here and not in the worker
//!
//! The sweep deletes the bytes of objects that ended, through the backend
//! of the provider that decided their end, under that backend's fences.
//! A filesystem backend admits one provider per directory at a time
//! ([`FsBackend::open`]), so the process that serves uploads and downloads
//! from the directory is the only one that may sweep it. Running it in
//! the worker would need a second provider on the same directory, which
//! the backend refuses. So the API process runs one provider, its
//! recovery, its sweep and the media module's lease renewal.
//!
//! # Why a provider pool of its own
//!
//! A registration holds one connection of the hub's pool while it waits
//! for the provider to accept a lease. The provider takes its own
//! connections from a separate pool, so a full hub pool can never keep
//! the provider from answering a request that holds a hub connection.

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use sqlx::PgPool;
use tracing::info;
use ws_app::config::CommonConfig;
use ws_media::{HostedMedia, ProviderStorage};
use ws_storage::{
    FsBackend, HubKeys, OsClock, PgStateStore, Provider, ProviderOptions, UploadPolicy,
};
use ws_storage_http::{Background, StorageHttp};

use crate::config::HostedConfig;

/// The running hosted provider.
pub struct Hosted {
    /// The provider's HTTP router, to mount under
    /// [`STORAGE_PATH`](crate::config::STORAGE_PATH).
    pub router: Router,
    /// What the media module needs, for the app state.
    pub media: HostedMedia,
    /// How long a connection may take to send a request's headers.
    pub header_read_timeout: Duration,
    /// The provider's pool, to close on shutdown.
    pub pool: PgPool,
    /// The sweep. Dropping it stops the sweep.
    background: Background,
}

impl Hosted {
    /// Whether the background tasks stopped, which happens only on a
    /// panic.
    pub fn stopped(&self) -> bool {
        self.background.is_finished()
    }
}

impl std::fmt::Debug for Hosted {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hosted")
            .field("media", &self.media)
            .finish_non_exhaustive()
    }
}

/// Why hosted storage did not start.
#[derive(Debug, thiserror::Error)]
pub enum HostedError {
    /// The provider's database failed.
    #[error("hosted storage database: {0}")]
    Database(#[from] sqlx::Error),
    /// The provider failed to open, migrate or recover.
    #[error("hosted storage: {0}")]
    Storage(String),
}

/// Starts hosted storage by `config`: the provider pool, the migrations of
/// the provider's schema, the backend, restart recovery, and the sweep.
///
/// # Errors
///
/// A [`HostedError`] if any step fails. The caller does not serve then.
pub async fn start(config: &HostedConfig, common: &CommonConfig) -> Result<Hosted, HostedError> {
    let pool = ws_app::connect(common, "ws-api-storage").await?;
    start_on(config, pool).await
}

/// [`start`] with the provider's state on `pool`, which should be a pool
/// of its own (see the module docs). Tests use it with a pool on their
/// test database.
///
/// # Errors
///
/// A [`HostedError`] if any step fails.
pub async fn start_on(config: &HostedConfig, pool: PgPool) -> Result<Hosted, HostedError> {
    let storage = |err: &dyn std::fmt::Display| HostedError::Storage(err.to_string());
    let state = PgStateStore::new(pool.clone());
    state.migrate().await.map_err(|err| storage(&err))?;
    let backend = FsBackend::open(&config.dir)
        .await
        .map_err(|err| storage(&err))?;
    let options = ProviderOptions {
        uploads: UploadPolicy::new()
            .max_stored_bytes(config.limits.max_stored_bytes)
            .max_concurrent_uploads(config.limits.max_uploads),
        ..ProviderOptions::default()
    };
    let provider = Provider::with_options(
        config.provider_id,
        backend,
        state,
        HubKeys::new(config.grant_key.verifying_key().clone()),
        OsClock,
        options,
    )
    .map_err(|err| storage(&err))?;
    let report = provider.recover().await.map_err(|err| storage(&err))?;
    info!(?report, "hosted storage recovered");

    let http_config = ws_storage_http::Config {
        sweep_interval: config.sweep_interval,
        ..ws_storage_http::Config::new()
    };
    let header_read_timeout = http_config.limits.header_read_timeout;
    let http = StorageHttp::new(provider.clone(), http_config).map_err(|err| storage(&err))?;
    // Recovery succeeded above, so the background task's recovery returns
    // at once and the sweep starts.
    let background = http.start();
    let media = HostedMedia::new(
        Arc::new(ProviderStorage::new(provider)),
        config.grant_key.clone(),
        &config.base_url,
        config.limits,
    )
    .map_err(|err| storage(&err))?;
    Ok(Hosted {
        router: http.router(),
        media,
        header_read_timeout,
        pool,
        background,
    })
}
