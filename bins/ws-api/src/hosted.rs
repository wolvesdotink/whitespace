//! Hosted storage: the hub's own storage provider, run in the API
//! process, and the media module's view of it.
//!
//! The start has three steps, which [`crate::start_hub`] runs in this
//! order:
//!
//! 1. [`claim`] opens the provider's state store on a pool of its own,
//!    migrates it, opens the filesystem backend and claims the state for
//!    this process. It fails at once if another process holds the claim,
//!    before the directory start could change the active hub key
//!    configuration under a process that still serves.
//! 2. The directory starts, and [`grant_key_check`] runs inside its
//!    activation transaction: the grant key that signs grants and leases
//!    is the one the directory certifies and publishes under the grant
//!    role, and a retired grant key in the settings is one a certificate
//!    retires at the time the settings name. A refusal leaves the last
//!    working keys and the superseded keys as they were, and the active
//!    configuration too unless the start stored a new certificate, which
//!    marks it unusable as every working-key refusal that stores one does.
//! 3. [`Claimed::start`] runs one metering step (see
//!    [`crate::metering`]), then restart recovery, then starts the
//!    provider's sweep and its usage metering. The step comes first, so
//!    that nothing changes a hold before it charges the downtime. The
//!    provider serves nothing before that step was tried and recovery
//!    succeeded: the API binds its socket, and the background task renews
//!    leases, only after it returned. A step that fails every try does not
//!    stop the start: the hub logs the error and starts, and the downtime
//!    is charged by the next step that succeeds, after recovery.
//!
//! Recovery and the sweep delete no object whose lease the media module
//! still renews, and none that a moderation case needs as the photo of a
//! reported message: [`claim`] gives the state store
//! [`ws_media::renewed_objects`] and [`ws_moderation::photos_needed`] to ask. So the start needs no renewal
//! first, however long the hub was away. "Hosted storage" in the root
//! README has the decision.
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
use sqlx::{PgConnection, PgPool};
use tracing::{error, info};
use ws_directory::{KeyCheck, KeyError};
use ws_media::{HostedMedia, ProviderStorage};
use ws_protocol::directory::{HubKeyRole, HubKeyState};
use ws_protocol::limits::MAX_CLOCK_SKEW_SECS;
use ws_protocol::{ContentId, KeyId, ProviderId, UnixTime};
use ws_storage::{
    ClaimMode, Cutoffs, FsBackend, HubKeys, OsClock, PgStateStore, Provider, ProviderOptions,
    RenewedFuture, StateClaim, SystemClock, UploadPolicy,
};
use ws_storage_http::{Background, StorageHttp};

use crate::config::{HostedConfig, RetiredGrantKey};
use crate::metering::{
    self, FIRST_STEP_ATTEMPTS, FIRST_STEP_PAUSE, Meter, MeterFuture, MeterStep, OutboxSink,
    first_step,
};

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
    /// The usage metering. Dropping it stops the metering task.
    meter: Option<Meter>,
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

    /// Runs a metering step now: hands the bytes stored and served since
    /// the last step to the costs module through the outbox.
    ///
    /// # Errors
    ///
    /// The step's error. Its served bytes wait for the next step.
    pub async fn meter_now(&self) -> Result<ws_storage::Metered, ws_storage::StorageError> {
        match &self.meter {
            Some(meter) => meter.now().await,
            None => Err(ws_storage::StorageError::Metering(
                "metering stopped".to_owned(),
            )),
        }
    }

    /// Waits for a metering step in flight and runs a last one, stops the
    /// sweep, releases the claim on the provider state and closes the
    /// provider's pool, waiting at most `limit` for each; the step in
    /// flight and the last step share one `limit`. So a clean shutdown
    /// loses no served bytes unless those steps take longer, or requests
    /// are still running when the shutdown deadline passes: the chunks
    /// they hand out after the last step are not metered. A step that
    /// outlasts the wait goes on in its own task, and its served bytes are
    /// lost unless it commits before the process exits. Requests still
    /// running fail at their next storage step.
    pub async fn shut_down(self, limit: std::time::Duration) {
        let Self {
            claim,
            pool,
            background,
            meter,
            ..
        } = self;
        if let Some(meter) = meter {
            meter.stop(limit).await;
        }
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
    /// The hub key certificates do not agree with the grant keys of the
    /// hosted storage settings.
    #[error("hosted storage: {0}")]
    Keys(String),
}

/// Checks the grant keys of `config` against `keys`, the hub keys the
/// directory loaded and checked at start. [`grant_key_check`] runs it
/// inside the directory's activation transaction:
///
/// 1. The current grant key, `WS_HUB_GRANT_KEY_SEED`, is a working key of
///    the grant role, and no certificate retires or revokes it. The
///    directory already refused a start in which the hub may not sign with
///    it now. A retirement, also one in the future, ends the time the hub
///    may sign with the key, and a provider takes its cut-offs from it
///    (section 12 of `docs/protocol/storage.md`). The hosted provider
///    verifies with the current key without cut-offs, and the hub would
///    keep signing with it after the retirement, so the server refuses to
///    start: rotate to a new key first.
/// 2. A retired grant key, `WS_HUB_RETIRED_GRANT_KEY`, has certificates of
///    the grant role, none of them revokes it, and they retire it at
///    `WS_HUB_GRANT_KEY_ROTATED_AT`. So the cut-offs of the hosted provider
///    are the ones every provider takes from the certificates (section 6.4
///    of `docs/protocol/directory.md`), and a revoked key is never
///    accepted.
///
/// # Errors
///
/// [`HostedError::Keys`] naming the key, the setting and the reason.
pub fn check_hub_keys(
    config: &HostedConfig,
    keys: &ws_directory::HubKeys,
) -> Result<(), HostedError> {
    check_grant_keys(
        config.grant_key.key_id(),
        config.retired_grant_key.as_ref(),
        keys,
    )
    .map_err(HostedError::Keys)
}

/// [`check_hub_keys`] as a check of the directory's start: a refusal is a
/// working-key refusal of the directory, [`KeyError::Refused`], so it
/// leaves the last working keys and the superseded keys as they were, and
/// the active configuration too unless the start stored a new certificate,
/// which marks it unusable as every working-key refusal that stores one
/// does. The check holds no secret: only the key id of the grant key and
/// the retired verification key.
pub fn grant_key_check(config: &HostedConfig) -> KeyCheck {
    let current = config.grant_key.key_id();
    let retired = config.retired_grant_key.clone();
    KeyCheck::new(move |keys| {
        check_grant_keys(current, retired.as_ref(), keys)
            .map_err(|why| KeyError::Refused(format!("hosted storage: {why}")))
    })
}

/// [`check_hub_keys`] for the grant key with key id `current` and the
/// retired grant key `retired`. Returns the reason of a refusal.
fn check_grant_keys(
    current: KeyId,
    retired: Option<&RetiredGrantKey>,
    keys: &ws_directory::HubKeys,
) -> Result<(), String> {
    let refuse = |reason: String| Err(reason);
    if !keys.holds(HubKeyRole::Grant, &current) {
        return refuse(format!(
            "the grant key of WS_HUB_GRANT_KEY_SEED (key id {}) is not a working key of the \
             grant role",
            hex(&current)
        ));
    }
    match keys.keyring().standing(&current).map(|s| s.state()) {
        Some(HubKeyState::Active) => {}
        Some(HubKeyState::Retired(since)) => {
            return refuse(format!(
                "a certificate retires the grant key of WS_HUB_GRANT_KEY_SEED (key id {}) at {}. \
                 Hosted storage needs an active grant key: start with its successor, and set \
                 WS_HUB_RETIRED_GRANT_KEY and WS_HUB_GRANT_KEY_ROTATED_AT for this key",
                hex(&current),
                since.as_secs()
            ));
        }
        Some(HubKeyState::Revoked(_)) | None => {
            return refuse(format!(
                "the grant key of WS_HUB_GRANT_KEY_SEED (key id {}) is not certified as active",
                hex(&current)
            ));
        }
    }
    let Some(retired) = retired else {
        return Ok(());
    };
    let id = KeyId::of(&retired.key);
    let Some(standing) = keys.keyring().standing(&id) else {
        return refuse(format!(
            "no hub key certificate names the key of WS_HUB_RETIRED_GRANT_KEY (key id {}). \
             Certify it as retired at WS_HUB_GRANT_KEY_ROTATED_AT with `ws-rootkey certify \
             --retired`",
            hex(&id)
        ));
    };
    if standing.role() != HubKeyRole::Grant {
        return refuse(format!(
            "the key of WS_HUB_RETIRED_GRANT_KEY (key id {}) is certified for another role than \
             the grant role",
            hex(&id)
        ));
    }
    match standing.state() {
        HubKeyState::Retired(since) if since == retired.rotated_at => Ok(()),
        HubKeyState::Retired(since) => refuse(format!(
            "a certificate retires the key of WS_HUB_RETIRED_GRANT_KEY (key id {}) at {}, but \
             WS_HUB_GRANT_KEY_ROTATED_AT is {}. Set the time the certificate states",
            hex(&id),
            since.as_secs(),
            retired.rotated_at.as_secs()
        )),
        HubKeyState::Revoked(_) => refuse(format!(
            "a certificate revokes the key of WS_HUB_RETIRED_GRANT_KEY (key id {}), so nothing it \
             signed counts. Remove WS_HUB_RETIRED_GRANT_KEY and WS_HUB_GRANT_KEY_ROTATED_AT",
            hex(&id)
        )),
        HubKeyState::Active => refuse(format!(
            "no certificate retires the key of WS_HUB_RETIRED_GRANT_KEY (key id {}). Certify it \
             as retired at WS_HUB_GRANT_KEY_ROTATED_AT with `ws-rootkey certify --retired`",
            hex(&id)
        )),
    }
}

/// The key id as 64 lowercase hex digits.
fn hex(id: &KeyId) -> String {
    id.as_bytes().iter().map(|b| format!("{b:02x}")).collect()
}

/// Hosted storage after [`claim`]: the provider pool, the migrated state
/// store, the backend and this process's claim on the state. Nothing of
/// it serves yet.
pub struct Claimed {
    pool: PgPool,
    state: PgStateStore,
    backend: FsBackend,
    claim: StateClaim,
    first_step_pause: Duration,
}

impl std::fmt::Debug for Claimed {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Claimed").finish_non_exhaustive()
    }
}

/// Claims hosted storage by `config` for this process, with the provider's
/// state on `pool`, which should be a pool of its own (see the module
/// docs): the migrations of the provider's schema, the backend, and the
/// claim on the state.
///
/// The claim binds the state to the provider id and to the backend
/// directory's instance id. It fails at once if another process holds the
/// state, or if the state and the directory were not kept together. It
/// binds an empty database to an empty backend on its own, and existing
/// unbound storage requires validated adoption first. [`adopt`] is that
/// adoption, which `ws-api --adopt-storage` runs. A binding that an
/// earlier start began and did not finish resumes here, and only in the
/// directory whose binding intent file names the id the owner row
/// records.
///
/// # Errors
///
/// A [`HostedError`] if any step fails. The caller does not serve then.
pub async fn claim(config: &HostedConfig, pool: PgPool) -> Result<Claimed, HostedError> {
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
    Ok(Claimed {
        pool,
        state: state
            .renewed_by(config.provider_id, needed_objects)
            .withheld_by(ws_media::withheld)
            .attached_by(ws_media::attached_objects),
        backend,
        claim,
        first_step_pause: FIRST_STEP_PAUSE,
    })
}

/// Those of `ids` that the hub needs, whatever became of their leases.
fn needed_objects<'c>(
    conn: &'c mut PgConnection,
    provider: ProviderId,
    clock: UnixTime,
    ids: &'c [ContentId],
) -> RenewedFuture<'c> {
    Box::pin(async move {
        let mut needed = ws_media::renewed_objects(&mut *conn, provider, clock, ids).await?;
        needed.extend(ws_moderation::photos_needed(conn, ids).await?);
        Ok(needed)
    })
}

impl Claimed {
    /// The pause after the first failed try of the first metering step,
    /// which doubles after each further failure: [`FIRST_STEP_PAUSE`]
    /// unless this changes it. Tests shorten it.
    #[must_use]
    pub fn first_step_pause(mut self, pause: Duration) -> Self {
        self.first_step_pause = pause;
        self
    }

    /// Starts the provider on the claimed state: a metering step, then
    /// restart recovery, then the sweep and the metering task. `keys` are
    /// the hub keys the directory checked at start, with
    /// [`grant_key_check`]; the provider verifies with the grant keys
    /// [`hub_keys`] takes from them.
    ///
    /// The metering step is tried [`FIRST_STEP_ATTEMPTS`] times. If every
    /// try fails, the start logs the error and goes on without the step,
    /// unless this process lost its claim on the provider state
    /// ([`metering::stops_start`]): the meter must not keep the hub down.
    /// Recovery then runs before a step charges the downtime, and the
    /// metering task keeps trying every interval.
    ///
    /// # Errors
    ///
    /// A [`HostedError`] if any other step fails. The caller does not
    /// serve then.
    pub async fn start(
        self,
        config: &HostedConfig,
        keys: &ws_directory::HubKeys,
    ) -> Result<Hosted, HostedError> {
        self.start_with_clock(config, keys, OsClock).await
    }

    /// [`start`](Self::start) with the provider on `clock`. Tests use a
    /// manual clock.
    ///
    /// # Errors
    ///
    /// A [`HostedError`] if any step fails.
    pub async fn start_with_clock<C: SystemClock>(
        self,
        config: &HostedConfig,
        keys: &ws_directory::HubKeys,
        clock: C,
    ) -> Result<Hosted, HostedError> {
        let storage = |err: &dyn std::fmt::Display| HostedError::Storage(err.to_string());
        let Self {
            pool,
            state,
            backend,
            claim,
            first_step_pause,
        } = self;
        let options = ProviderOptions {
            uploads: UploadPolicy::new()
                .max_stored_bytes(config.limits.max_stored_bytes)
                .max_concurrent_uploads(config.limits.max_uploads),
            meter_read_timeout: config.meter_read_timeout,
            ..ProviderOptions::default()
        };
        let provider = Provider::with_options(
            config.provider_id,
            backend,
            state,
            hub_keys(config, keys)?,
            clock,
            options,
        )
        .map_err(|err| storage(&err))?;
        // One metering step before recovery and before anything else: it
        // stores the first reading or charges the time since the last
        // process, while the holds still stand as that process left them.
        // Recovery attaches pending uploads and raises their holds, and a
        // lease renewed, an upload or a sweep changes holds too; each of
        // them before the step would change the rows it charges the
        // downtime by. The step needs only the claim, which `claim` took.
        // It also turns on the counting of served bytes before the first
        // download.
        let sink: Arc<dyn ws_storage::UsageSink> = Arc::new(OutboxSink::new(
            ws_identity::IdentityDirectory::new(),
            config.meter_lock_timeout,
        ));
        let metered = provider.clone();
        let step: MeterStep = Arc::new(move || -> MeterFuture {
            let provider = metered.clone();
            let sink = Arc::clone(&sink);
            Box::pin(async move { provider.meter(sink).await })
        });
        // A step that cannot succeed, such as one that charges more
        // accounts than its time limit allows, must not keep the hub down:
        // after the last try the hub logs the error and starts. Recovery
        // then changes holds before the next step charges the downtime.
        match first_step(&step, FIRST_STEP_ATTEMPTS, first_step_pause).await {
            Ok(first) => info!(?first.interval, "hosted storage usage metered at start"),
            Err(err) if metering::stops_start(&err) => {
                return Err(HostedError::Storage(metering::loggable(&err)));
            }
            Err(err) => error!("{}", metering::start_without_first_step(&err)),
        }
        let report = provider.recover().await.map_err(|err| storage(&err))?;
        info!(?report, "hosted storage recovered");
        let meter = Meter::start(step, config.meter_interval);

        let http_config = ws_storage_http::Config {
            sweep_interval: config.sweep_interval,
            ..ws_storage_http::Config::new()
        };
        let connection_limits = http_config.limits;
        let http = StorageHttp::new(provider.clone(), http_config).map_err(|err| storage(&err))?;
        // Recovery succeeded above, so the background task's recovery
        // returns at once and the sweep starts.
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
            meter: Some(meter),
            claim,
        })
    }

    /// Releases the claim and closes the provider's pool, waiting at most
    /// `limit` for each, after a start that does not go on.
    pub async fn release(self, limit: std::time::Duration) {
        let Self { pool, claim, .. } = self;
        if tokio::time::timeout(limit, claim.release()).await.is_err() {
            tracing::warn!("releasing the hosted storage claim did not finish in time");
        }
        if tokio::time::timeout(limit, pool.close()).await.is_err() {
            tracing::warn!("hosted storage database pool did not close in time");
        }
    }
}

/// [`claim`] and [`Claimed::start`] in one, with the provider's state on
/// `pool`. Tests use it with a pool on their test database.
///
/// # Errors
///
/// A [`HostedError`] if any step fails.
pub async fn start_on(
    config: &HostedConfig,
    keys: &ws_directory::HubKeys,
    pool: PgPool,
) -> Result<Hosted, HostedError> {
    start_with_clock(config, keys, pool, OsClock).await
}

/// [`start_on`] with the provider on `clock`. Tests use a manual clock.
///
/// # Errors
///
/// A [`HostedError`] if any step fails.
pub async fn start_with_clock<C: SystemClock>(
    config: &HostedConfig,
    keys: &ws_directory::HubKeys,
    pool: PgPool,
    clock: C,
) -> Result<Hosted, HostedError> {
    claim(config, pool)
        .await?
        .start_with_clock(config, keys, clock)
        .await
}

/// The hub grant keys the provider verifies with: the current key, and the
/// retired one of `config`, if any, through the cut-offs of section 12 of
/// `docs/protocol/storage.md` from its rotation time. The hub does not know
/// when the last grant of the retired key expires, so the grant cut-off is
/// the bound of section 12, 3900 seconds after the rotation.
///
/// A provider that reads the certificates stops using the retired key
/// also once its certificates ended: at the latest valid until of its
/// certificates in `keys` plus the clock skew of 300 seconds (section 6.5
/// of `docs/protocol/directory.md`). So no cut-off is later than that
/// time. `keys` are the keys of the start, so a certificate that renews
/// the retired key counts when the hub starts again with it.
///
/// # Errors
///
/// A [`HostedError`] if no certificate in `keys` names the retired key, or
/// if the retired key is the current key.
pub fn hub_keys(
    config: &HostedConfig,
    keys: &ws_directory::HubKeys,
) -> Result<HubKeys, HostedError> {
    let current = HubKeys::new(config.grant_key.verifying_key().clone());
    let Some(retired) = &config.retired_grant_key else {
        return Ok(current);
    };
    let id = KeyId::of(&retired.key);
    let standing = keys.keyring().standing(&id).ok_or_else(|| {
        HostedError::Keys(format!(
            "no hub key certificate names the key of WS_HUB_RETIRED_GRANT_KEY (key id {})",
            hex(&id)
        ))
    })?;
    let ended = standing.valid_until().saturating_add(MAX_CLOCK_SKEW_SECS);
    let bound = Cutoffs::after_rotation(retired.rotated_at, UnixTime::NEVER);
    let cutoffs = Cutoffs {
        grants: bound.grants.min(ended),
        leases: bound.leases.min(ended),
        delist_pages: bound.delist_pages.min(ended),
    };
    current
        .with_retired(retired.key.clone(), retired.rotated_at, cutoffs)
        .map_err(|err| HostedError::Storage(err.to_string()))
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
