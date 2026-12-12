//! Hosted storage: the hub's own storage provider, run in the API
//! process, and the media module's view of it.
//!
//! [`start`] opens the provider's state store on a pool of its own, opens
//! the filesystem backend, claims the state for this process, runs restart
//! recovery, and starts the provider's sweep. The provider serves nothing before recovery succeeded: the API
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

use axum::Router;
use sqlx::PgPool;
use tracing::info;
use ws_app::config::CommonConfig;
use ws_media::{HostedMedia, ProviderStorage};
use ws_protocol::UnixTime;
use ws_storage::{
    ClaimMode, Cutoffs, FsBackend, HubKeys, OsClock, PgStateStore, Provider, ProviderOptions,
    StateClaim, SystemClock, UploadPolicy,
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
    /// The provider's connection limits: how many connections the API
    /// admits at once, how it refuses one more, and how long a connection
    /// may take to send a request's headers.
    pub connection_limits: ws_storage_http::Limits,
    /// The provider's pool, to close on shutdown.
    pub pool: PgPool,
    /// The sweep. Dropping it stops the sweep.
    background: Background,
    /// This process's claim on the provider state.
    claim: StateClaim,
}

impl Hosted {
    /// Whether the background tasks stopped, which happens only on a
    /// panic.
    pub fn stopped(&self) -> bool {
        self.background.is_finished()
    }

    /// Whether this process still holds its claim on the provider state.
    /// Once it lost it, every request to the provider fails.
    pub fn holds_claim(&self) -> bool {
        self.claim.holds()
    }

    /// Completes once this process lost its claim on the provider state.
    /// A lost claim stops new provider state steps, and the API shuts down
    /// so a replacement can acquire the backend root. The future does not
    /// borrow `self`.
    pub fn claim_lost(&self) -> impl std::future::Future<Output = ()> + Send + 'static {
        self.claim.lost()
    }

    /// Marks the claim lost now, as a failed claim connection does. Tests
    /// use it to stand in for a takeover without waiting for the claim's
    /// connection check.
    pub fn mark_claim_lost(&self) {
        self.claim.mark_lost();
    }

    /// Stops the sweep, releases the claim on the provider state and
    /// closes the provider's pool, waiting at most `limit` for each of the
    /// last two. Requests still running fail at their next storage step.
    pub async fn shut_down(self, limit: std::time::Duration) {
        let Self {
            claim,
            pool,
            background,
            ..
        } = self;
        drop(background);
        if tokio::time::timeout(limit, claim.release()).await.is_err() {
            tracing::warn!("releasing the hosted storage claim did not finish in time");
        }
        if tokio::time::timeout(limit, pool.close()).await.is_err() {
            tracing::warn!("hosted storage database pool did not close in time");
        }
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
/// the provider's schema, the backend, the claim on the state, restart
/// recovery, and the sweep.
///
/// The claim binds the state to the provider id and to the backend
/// directory's instance id. Startup fails if another process holds the
/// state, or if the state and the directory were not kept together.
/// Startup automatically binds an empty database to an empty backend, and
/// existing unbound storage requires validated adoption before recovery.
/// [`adopt`] is that adoption, which `ws-api --adopt-storage` runs. A
/// binding that an earlier start began and did not finish resumes here,
/// and only in the directory whose binding intent file names the id the
/// owner row records.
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
    start_with_clock(config, pool, OsClock).await
}

/// The hub grant keys the provider verifies with: the current key, and the
/// retired one of `config`, if any, through the cut-offs of section 12 of
/// `docs/protocol/storage.md` from its rotation time. The hub does not know
/// when the last grant of the retired key expires, so the grant cut-off is
/// the bound of section 12, 3900 seconds after the rotation.
///
/// # Errors
///
/// A [`HostedError`] if the retired key is the current key.
pub fn hub_keys(config: &HostedConfig) -> Result<HubKeys, HostedError> {
    let keys = HubKeys::new(config.grant_key.verifying_key().clone());
    match &config.retired_grant_key {
        None => Ok(keys),
        Some(retired) => keys
            .with_retired(
                retired.key.clone(),
                retired.rotated_at,
                Cutoffs::after_rotation(retired.rotated_at, UnixTime::NEVER),
            )
            .map_err(|err| HostedError::Storage(err.to_string())),
    }
}

/// [`start_on`] with the provider on `clock`. Tests use a manual clock.
///
/// # Errors
///
/// A [`HostedError`] if any step fails.
pub async fn start_with_clock<C: SystemClock>(
    config: &HostedConfig,
    pool: PgPool,
    clock: C,
) -> Result<Hosted, HostedError> {
    let storage = |err: &dyn std::fmt::Display| HostedError::Storage(err.to_string());
    let state = PgStateStore::new(pool.clone());
    state.migrate().await.map_err(|err| storage(&err))?;
    let backend = FsBackend::open(&config.dir)
        .await
        .map_err(|err| storage(&err))?;
    // One process per state and directory: the claim refuses a second
    // process and a directory that is not the state's, before recovery
    // could touch what another process holds. It binds only empty storage
    // on its own; anything else needs `adopt` first.
    let (state, claim) = state
        .claim(config.provider_id, &backend, ClaimMode::Bind)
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
        hub_keys(config)?,
        clock,
        options,
    )
    .map_err(|err| storage(&err))?;
    let report = provider.recover().await.map_err(|err| storage(&err))?;
    info!(?report, "hosted storage recovered");

    let http_config = ws_storage_http::Config {
        sweep_interval: config.sweep_interval,
        ..ws_storage_http::Config::new()
    };
    let connection_limits = http_config.limits;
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
        connection_limits,
        pool,
        background,
        claim,
    })
}

/// Adopts existing unbound storage: provider state and a backend directory
/// that an older version wrote before the state recorded its owner. It
/// migrates the provider's schema, opens the directory, checks the
/// directory's generation files against the state's attachments, and binds
/// them only if they match. Adoption requires a published file for each
/// attachment and a state reference for each published file: a regular
/// file, not a link or a directory, whose length is the recorded size, and
/// an attachment, an entry listed for deletion or an upload record.
/// Recovery handles staged files when the provider next starts. Then it
/// releases the claim, so the next start recovers the adopted storage as
/// usual. Adopting storage already bound to this provider and directory
/// advances the claim epoch and releases the claim. `ws-api
/// --adopt-storage` runs it.
///
/// # Errors
///
/// A [`HostedError`] if a step fails, if another process holds the state,
/// if the state is bound to another provider or directory, or if the
/// check finds a mismatch. A mismatch binds nothing and names the files.
pub async fn adopt(config: &HostedConfig, pool: PgPool) -> Result<(), HostedError> {
    let storage = |err: &dyn std::fmt::Display| HostedError::Storage(err.to_string());
    let state = PgStateStore::new(pool.clone());
    state.migrate().await.map_err(|err| storage(&err))?;
    let backend = FsBackend::open(&config.dir)
        .await
        .map_err(|err| storage(&err))?;
    let (_, claim) = state
        .claim(config.provider_id, &backend, ClaimMode::Adopt)
        .await
        .map_err(|err| storage(&err))?;
    claim.release().await;
    info!("hosted storage adopted");
    Ok(())
}
