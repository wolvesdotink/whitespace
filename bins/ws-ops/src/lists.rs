//! The lists of the project's servers and volumes: what an operator sees of
//! each, and the one read a minute that serves every caller.

use std::future::Future;
use std::sync::Arc;

use axum::Json;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use tokio::sync::Mutex;
use tokio::time::Instant;
use tracing::warn;
use utoipa::ToSchema;
use ws_core::{AppState, PROBLEM_JSON, Problem, StaffRequest, require};
use ws_hetzner::{Error as ProviderError, Hetzner, Status};

use crate::FRESH_FOR;
use crate::config::Actions;
use crate::problems::{extension, failure, internal};

/// One server of the project, as an operator sees it.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct OpsServer {
    /// The provider's id of the server.
    pub id: u64,
    /// Its name.
    pub name: String,
    /// What it is doing.
    pub status: ServerStatus,
    /// The name of its server type, such as `cpx22`.
    pub server_type: String,
    /// CPU cores.
    pub cores: u16,
    /// Memory in GB; need not be whole.
    pub memory_gb: f64,
    /// Disk in GB.
    pub disk_gb: u32,
    /// The name of its location, such as `fsn1`.
    pub location: String,
    /// The location's country, ISO 3166-1 alpha-2.
    pub country: String,
    /// When it was created, in seconds since the Unix epoch.
    pub created: i64,
    /// The label `service` that `infra/servers.tf` sets, or null.
    pub service: Option<String>,
    /// The label `role` that `infra/servers.tf` sets, or null.
    pub role: Option<String>,
}

/// The status of a server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ServerStatus {
    /// Running.
    Running,
    /// Being set up.
    Initializing,
    /// Starting.
    Starting,
    /// Stopping.
    Stopping,
    /// Off.
    Off,
    /// Being deleted.
    Deleting,
    /// Moving to another host.
    Migrating,
    /// Being rebuilt.
    Rebuilding,
    /// The provider does not know.
    Unknown,
    /// A status this version of the service does not know.
    Unrecognised,
}

/// The answer of `GET /ops/servers`.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct ServerList<'a> {
    /// The servers, by rising id.
    pub servers: &'a [OpsServer],
    /// Whether the service acts on servers. If not, it refuses each action
    /// with `actions_off`.
    pub actions: bool,
}

/// The servers of one read, by rising id.
pub(crate) struct KeptServers {
    pub(crate) servers: Vec<OpsServer>,
}

impl From<Vec<ws_hetzner::Server>> for KeptServers {
    fn from(servers: Vec<ws_hetzner::Server>) -> Self {
        let servers = servers
            .into_iter()
            .map(|mut server| OpsServer {
                id: server.id.get(),
                status: match server.status {
                    Status::Running => ServerStatus::Running,
                    Status::Initializing => ServerStatus::Initializing,
                    Status::Starting => ServerStatus::Starting,
                    Status::Stopping => ServerStatus::Stopping,
                    Status::Off => ServerStatus::Off,
                    Status::Deleting => ServerStatus::Deleting,
                    Status::Migrating => ServerStatus::Migrating,
                    Status::Rebuilding => ServerStatus::Rebuilding,
                    Status::Unknown => ServerStatus::Unknown,
                    Status::Unrecognised => ServerStatus::Unrecognised,
                },
                server_type: server.server_type.name,
                cores: server.server_type.cores,
                memory_gb: server.server_type.memory_gb,
                disk_gb: server.server_type.disk_gb,
                location: server.location.name,
                country: server.location.country,
                created: server.created.unix_timestamp(),
                // Only these two: every label is text from strangers, and
                // the view needs no other.
                service: server.labels.remove("service"),
                role: server.labels.remove("role"),
                name: server.name,
            })
            .collect();
        Self { servers }
    }
}

/// One volume of the project, as an operator sees it.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct OpsVolume {
    /// The provider's id of the volume.
    pub id: u64,
    /// Its name.
    pub name: String,
    /// What it is doing.
    pub status: OpsVolumeStatus,
    /// Size in GB.
    pub size_gb: u32,
    /// The name of its location, such as `fsn1`.
    pub location: String,
    /// The location's country, ISO 3166-1 alpha-2.
    pub country: String,
    /// When it was created, in seconds since the Unix epoch.
    pub created: i64,
    /// The server the volume is attached to, or null.
    pub server: Option<u64>,
    /// Whether the provider refuses to delete it.
    pub protected: bool,
    /// The label `service` that `infra/servers.tf` sets, or null.
    pub service: Option<String>,
    /// The label `role` that `infra/servers.tf` sets, or null.
    pub role: Option<String>,
}

/// The status of a volume.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum OpsVolumeStatus {
    /// Ready to use.
    Available,
    /// Being created.
    Creating,
    /// A status this version of the service does not know.
    Unrecognised,
}

/// The answer of `GET /ops/volumes`.
#[derive(Debug, Clone, PartialEq, Serialize, ToSchema)]
pub struct VolumeList {
    /// The volumes, by rising id.
    pub volumes: Vec<OpsVolume>,
}

impl From<Vec<ws_hetzner::Volume>> for VolumeList {
    fn from(volumes: Vec<ws_hetzner::Volume>) -> Self {
        let volumes = volumes
            .into_iter()
            .map(|mut vol| OpsVolume {
                id: vol.id.get(),
                status: match vol.status {
                    ws_hetzner::VolumeStatus::Available => OpsVolumeStatus::Available,
                    ws_hetzner::VolumeStatus::Creating => OpsVolumeStatus::Creating,
                    ws_hetzner::VolumeStatus::Unrecognised => OpsVolumeStatus::Unrecognised,
                },
                size_gb: vol.size_gb,
                location: vol.location.name,
                country: vol.location.country,
                created: vol.created.unix_timestamp(),
                server: vol.server.map(|s| s.get()),
                protected: vol.protection_delete,
                service: vol.labels.remove("service"),
                role: vol.labels.remove("role"),
                name: vol.name,
            })
            .collect();
        Self { volumes }
    }
}

/// A list that [`ListReader`] reads from the provider.
pub(crate) trait ProviderList: Send + Sync + Sized + 'static {
    /// The name for the log line on failure.
    const LABEL: &'static str;
    /// Fetches the list from the provider and converts it.
    fn fetch(hetzner: &Hetzner) -> impl Future<Output = Result<Self, ProviderError>> + Send;
}

impl ProviderList for KeptServers {
    const LABEL: &'static str = "servers";
    async fn fetch(hetzner: &Hetzner) -> Result<Self, ProviderError> {
        hetzner.servers().await.map(Self::from)
    }
}

impl ProviderList for VolumeList {
    const LABEL: &'static str = "volumes";
    async fn fetch(hetzner: &Hetzner) -> Result<Self, ProviderError> {
        hetzner.volumes().await.map(Self::from)
    }
}

/// What one read of the provider gave: the list, or the error.
type ListOutcome<T> = Result<Arc<T>, ProviderError>;

/// The kept state of one list: when it was read, and the outcome.
type KeptList<T> = Arc<Mutex<Option<(Instant, ListOutcome<T>)>>>;

/// Reads one list of the provider, one read at a time, and keeps the last
/// outcome for [`FRESH_FOR`]. Both the servers and the volumes use one; it
/// sits in the state as an extension, one per list.
pub(crate) struct ListReader<T> {
    hetzner: Arc<Hetzner>,
    last: KeptList<T>,
}

impl<T: ProviderList> ListReader<T> {
    pub(crate) fn new(hetzner: &Arc<Hetzner>) -> Self {
        Self {
            hetzner: Arc::clone(hetzner),
            last: Arc::default(),
        }
    }

    /// The outcome of a read at most [`FRESH_FOR`] old, and when the next
    /// read may ask the provider. Callers wait for a read in progress, so
    /// the provider sees one read at a time.
    ///
    /// The read runs in a task of its own that holds the lock and stores
    /// the outcome, so a caller who goes away cancels nothing and the next
    /// caller gets that read's outcome. The crate bounds each call, so the
    /// task ends; a panic in it releases the lock with nothing stored, and
    /// the next caller reads again. The runtime drops the task when the
    /// process ends.
    async fn read(&self) -> Result<(ListOutcome<T>, Option<Instant>), tokio::task::JoinError> {
        let mut last = Arc::clone(&self.last).lock_owned().await;
        if let Some((at, outcome)) = &*last
            && at.elapsed() < FRESH_FOR
        {
            return Ok((outcome.clone(), at.checked_add(FRESH_FOR)));
        }
        let hetzner = Arc::clone(&self.hetzner);
        tokio::spawn(async move {
            // The crate does not read again behind its caller's back. A
            // list that changed between two pages is read once more at
            // once: that is the answer the crate names, and the screen
            // could do no better.
            let outcome = match T::fetch(&hetzner).await {
                Err(ProviderError::Changed) => T::fetch(&hetzner).await,
                other => other,
            }
            .map(Arc::new);
            if let Err(err) = &outcome {
                warn!(error = %err, "no list of {}", T::LABEL);
            }
            let at = Instant::now();
            *last = Some((at, outcome.clone()));
            (outcome, at.checked_add(FRESH_FOR))
        })
        .await
    }
}

#[utoipa::path(
    get,
    path = "/ops/servers",
    tag = "ops",
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The project's servers, by rising id, as the provider answered at most 60 seconds ago, and whether the service acts on them.", body = ServerList),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md.", body = Problem, content_type = PROBLEM_JSON),
        (status = 403, description = "`missing_permission`: the signer does not hold `operate_infrastructure`.", body = Problem, content_type = PROBLEM_JSON),
        (status = 502, description = "The provider gave no list. `token_refused`: an owner must replace the token. `provider_rate_limited`, `provider_unavailable`, `servers_changed`: try again after `Retry-After`. `provider_answer_unusable`: the answer cannot be used. `Retry-After` says when the service asks the provider again, or when the provider's budget is full again if later.", body = Problem, content_type = PROBLEM_JSON),
    ),
)]
pub(crate) async fn servers(
    State(state): State<AppState>,
    _staff: StaffRequest<require::OperateInfrastructure>,
) -> Result<Response, Response> {
    let actions = *extension::<Actions>(&state)? == Actions::On;
    let kept = list::<KeptServers>(&state).await?;
    Ok(Json(ServerList {
        servers: &kept.servers,
        actions,
    })
    .into_response())
}

/// The kept list, or the answer when there is none.
pub(crate) async fn list<T: ProviderList>(state: &AppState) -> Result<Arc<T>, Response> {
    match extension::<ListReader<T>>(state)?.read().await {
        Ok((outcome, next_read)) => outcome.map_err(|error| failure(error, false, next_read)),
        Err(err) => Err(internal(&format!("the read of {} failed: {err}", T::LABEL))),
    }
}

#[utoipa::path(
    get,
    path = "/ops/volumes",
    tag = "ops",
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The project's volumes, by rising id, as the provider answered at most 60 seconds ago.", body = VolumeList),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md.", body = Problem, content_type = PROBLEM_JSON),
        (status = 403, description = "`missing_permission`: the signer does not hold `operate_infrastructure`.", body = Problem, content_type = PROBLEM_JSON),
        (status = 502, description = "The provider gave no list. `token_refused`: an owner must replace the token. `provider_rate_limited`, `provider_unavailable`, `servers_changed`: try again after `Retry-After`. `provider_answer_unusable`: the answer cannot be used. `Retry-After` says when the service asks the provider again, or when the provider's budget is full again if later.", body = Problem, content_type = PROBLEM_JSON),
    ),
)]
pub(crate) async fn volumes(
    State(state): State<AppState>,
    _staff: StaffRequest<require::OperateInfrastructure>,
) -> Result<Response, Response> {
    Ok(Json(&*list::<VolumeList>(&state).await?).into_response())
}
