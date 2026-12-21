//! The operations service `ws-ops`: it holds the API token of the
//! provider's project, which the hub never holds, and answers operators.
//!
//! [`app`] builds the router: `GET /ops/servers`, `GET /ops/volumes`,
//! `POST /ops/servers/{id}/reboot` and
//! `GET /ops/servers/{id}/reboot/{action_id}`, each for a staff request whose signer
//! holds `operate_infrastructure`. [`state`] puts the staff module's
//! verifier and staff log into the state, so the service checks each request
//! against the hub's database itself: the members, roles, keys, replay
//! records and replay clock are the hub's, and a role taken or a member
//! revoked at the hub holds for the next request here. [`run`] is the
//! process. The README says why each of these is so.
//!
//! # The prefix `/ops/`
//!
//! A staff request signs the method, the path and the hub's audience, not
//! the service, so a request made for the hub and one made for this
//! service differ in their path alone. Every route of the service is under
//! [`PREFIX`], which the hub does not have; the two share the replay
//! records, so a request is accepted once, at one of them.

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

use std::collections::HashMap;
use std::future::Future;
use std::num::NonZeroU64;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::rejection::PathRejection;
use axum::extract::{Path, Request, State};
use axum::http::{HeaderName, HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use axum::{Json, Router};
use serde::Serialize;
use sqlx::PgPool;
use tokio::sync::Mutex;
use tokio::time::Instant;
use tower_http::cors::{AllowOrigin, CorsLayer};
use tracing::{error, info, warn};
use utoipa::openapi::OpenApi as OpenApiDocument;
use utoipa::openapi::security::{ApiKey, ApiKeyValue, SecurityScheme};
use utoipa::{Modify, OpenApi, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AppState, ModuleRegistry, PROBLEM_JSON, Problem, SIGNATURE_SECURITY_SCHEME,
    SIGNED_REQUEST_HEADERS, StaffAction, StaffCaller, StaffLogEntry, StaffRequest, StaffResource,
    require,
};
use ws_hetzner::{Error as ProviderError, Hetzner, Status};
use ws_protocol::identity::Audience;

use crate::config::Config;

/// The first path segment of every route of the service. The hub has no
/// route under it, and a test keeps it so.
pub const PREFIX: &str = "/ops/";

/// How long one read of one list serves every later caller who passed the
/// staff check, and so the oldest an answer can be. Each list (servers,
/// volumes) is kept on its own. The provider allows 3600 requests an hour
/// for the whole project. One read is at most two calls (a list that
/// changed is read once more) of at most [`ws_hetzner::MAX_PAGES`] pages
/// each, so a read a minute of one list costs at most 2400 requests an
/// hour, whoever asks and however often; a project on one page, as
/// `infra/` declares, costs at most 120.
pub const FRESH_FOR: Duration = Duration::from_secs(60);

/// How long the service answers an accepted reboot of a server again,
/// instead of asking the provider, so that a retry or a second operator
/// does not reboot the server twice. Longer than [`FRESH_FOR`], so the
/// list an operator reads after the reboot was read after it was asked
/// for; and long enough for a client to retry after a lost answer, which
/// takes seconds.
pub const REBOOT_HOLD: Duration = Duration::from_secs(300);

/// How long a browser may keep a preflight answer: two hours, as the hub.
const MAX_AGE: Duration = Duration::from_secs(7200);

/// The parts of the API document that do not come from the route.
#[derive(OpenApi)]
#[openapi(
    info(
        title = "Whitespace ops API",
        description = "The HTTP API of ws-ops, the service that holds the provider's API token. \
                       Every route is a staff request, as docs/protocol/staff.md describes, \
                       signed for the hub's audience, and every route is under /ops/, which the \
                       hub does not have. Every error response is an RFC 9457 problem details \
                       object with the media type application/problem+json. Only the admin \
                       app's origin may call it from a browser.",
        license(name = "AGPL-3.0-only", identifier = "AGPL-3.0-only"),
    ),
    components(schemas(Problem)),
    modifiers(&SignatureScheme),
    tags((name = "ops", description = "The provider's project, as operators see it.")),
)]
struct ApiDoc;

/// The security scheme the routes name.
struct SignatureScheme;

impl Modify for SignatureScheme {
    fn modify(&self, openapi: &mut OpenApiDocument) {
        openapi
            .components
            .get_or_insert_with(Default::default)
            .add_security_scheme(
                SIGNATURE_SECURITY_SCHEME,
                SecurityScheme::ApiKey(ApiKey::Header(ApiKeyValue::with_description(
                    "Whitespace-Signature",
                    "A staff request, as docs/protocol/staff.md defines: signed by a staff key \
                     under the staff context, for the hub's audience. A refused signature gets \
                     401 with a problem whose code says why.",
                ))),
            );
    }
}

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
pub struct ServerList {
    /// The servers, by rising id.
    pub servers: Vec<OpsServer>,
}

impl From<Vec<ws_hetzner::Server>> for ServerList {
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

/// The answer of `POST /ops/servers/{id}/reboot`: the provider accepted
/// the reboot. The action runs on after the answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
pub struct RebootAccepted {
    /// The provider's id of the action.
    pub action_id: u64,
    /// How far the action got when the provider answered.
    pub status: ActionStatus,
}

/// The status of an action at the provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum ActionStatus {
    /// Running.
    Running,
    /// Ended well.
    Success,
    /// Failed.
    Error,
    /// A status this version of the service does not know.
    Unrecognised,
}

impl From<ws_hetzner::ActionStatus> for ActionStatus {
    fn from(status: ws_hetzner::ActionStatus) -> Self {
        match status {
            ws_hetzner::ActionStatus::Running => ActionStatus::Running,
            ws_hetzner::ActionStatus::Success => ActionStatus::Success,
            ws_hetzner::ActionStatus::Error => ActionStatus::Error,
            ws_hetzner::ActionStatus::Unrecognised => ActionStatus::Unrecognised,
        }
    }
}

impl From<ws_hetzner::Action> for RebootAccepted {
    fn from(action: ws_hetzner::Action) -> Self {
        Self {
            action_id: action.id.get(),
            status: action.status.into(),
        }
    }
}

/// The answer of `GET /ops/servers/{id}/reboot/{action_id}`: how a reboot
/// stands at the provider now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, ToSchema)]
pub struct RebootRead {
    /// The provider's id of the action.
    pub action_id: u64,
    /// How far it got: `running` until it ends in `success` or `error`.
    pub status: ActionStatus,
    /// For `error`, the provider's fixed code for machines, such as
    /// `action_failed`, if it is 1 to 64 of `a` to `z`, `0` to `9` and
    /// `_`; null otherwise.
    pub error_code: Option<String>,
}

/// Why the service has no list, as the `code` of its 502 problem. An
/// action answers these too when the provider fails it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    /// The provider refused the token, or the token may not read the list.
    TokenRefused,
    /// The project's request budget at the provider is spent.
    ProviderRateLimited,
    /// The provider cannot be reached, did not answer in time, refused a
    /// trusted connection, or is down or in maintenance.
    ProviderUnavailable,
    /// The provider's answer is too large, has too many pages, has a
    /// status the service does not expect, or is malformed.
    ProviderAnswerUnusable,
    /// The list changed while it was read, twice in a row.
    ServersChanged,
}

impl Code {
    /// The code as the problem names it.
    pub const fn as_str(self) -> &'static str {
        match self {
            Code::TokenRefused => "token_refused",
            Code::ProviderRateLimited => "provider_rate_limited",
            Code::ProviderUnavailable => "provider_unavailable",
            Code::ProviderAnswerUnusable => "provider_answer_unusable",
            Code::ServersChanged => "servers_changed",
        }
    }

    const fn detail(self) -> &'static str {
        match self {
            Code::TokenRefused => {
                "The provider refused the service's API token, or the token may not read \
                 the list. An owner must put a new token into the service's token file and \
                 restart the service."
            }
            Code::ProviderRateLimited => {
                "The project's request budget at the provider is spent. Try again after \
                 Retry-After."
            }
            Code::ProviderUnavailable => {
                "The provider cannot be reached, did not answer in time, or is in \
                 maintenance. Try again after Retry-After."
            }
            Code::ProviderAnswerUnusable => {
                "The provider's answer cannot be used: it is too large, has too many pages, \
                 or is not what its API documents."
            }
            Code::ServersChanged => {
                "The list changed while it was read, twice in a row. Try again \
                 after Retry-After."
            }
        }
    }

    const fn of(error: ProviderError) -> Self {
        match error {
            ProviderError::TokenRefused | ProviderError::Forbidden => Code::TokenRefused,
            ProviderError::RateLimited { .. } => Code::ProviderRateLimited,
            ProviderError::Unavailable | ProviderError::TimedOut | ProviderError::Tls => {
                Code::ProviderUnavailable
            }
            ProviderError::TooLarge
            | ProviderError::TooManyPages
            | ProviderError::Malformed
            | ProviderError::UnexpectedStatus(_)
            | ProviderError::NotFound
            | ProviderError::Busy => Code::ProviderAnswerUnusable,
            ProviderError::Changed => Code::ServersChanged,
        }
    }
}

/// Why the service took no action on a server, as the `code` of its
/// problem, where a read has no such reason.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ActionCode {
    /// The list has no server with this id, or the provider has none.
    ServerNotFound,
    /// The server carries no label `service`: nobody declared it in
    /// `infra/`.
    ServerNotDeclared,
    /// The provider takes no action on the server now: one already runs,
    /// or the server is protected or unavailable.
    ServerBusy,
    /// The provider refused the action: the token may only read.
    TokenReadOnly,
}

impl ActionCode {
    /// The code as the problem names it.
    pub const fn as_str(self) -> &'static str {
        match self {
            ActionCode::ServerNotFound => "server_not_found",
            ActionCode::ServerNotDeclared => "server_not_declared",
            ActionCode::ServerBusy => "server_busy",
            ActionCode::TokenReadOnly => "token_read_only",
        }
    }

    const fn detail(self) -> &'static str {
        match self {
            ActionCode::ServerNotFound => "The project has no server with this id.",
            ActionCode::ServerNotDeclared => {
                "The server carries no label service: nobody declared it in infra/, and the \
                 service acts only on declared servers."
            }
            ActionCode::ServerBusy => {
                "The provider takes no action on the server now: one already runs, or the \
                 server is protected or unavailable. The list's status shows what it is doing."
            }
            ActionCode::TokenReadOnly => {
                "The service's API token may only read. An owner must put a token that may \
                 read and write into the service's token file and restart the service."
            }
        }
    }

    const fn status(self) -> StatusCode {
        match self {
            ActionCode::ServerNotFound => StatusCode::NOT_FOUND,
            ActionCode::ServerNotDeclared | ActionCode::ServerBusy => StatusCode::CONFLICT,
            ActionCode::TokenReadOnly => StatusCode::BAD_GATEWAY,
        }
    }

    /// The problem with this code.
    fn problem(self) -> Response {
        problem(self.status(), self.as_str(), self.detail())
    }
}

/// Why the service answers no reboot it was asked to read, as the `code` of
/// its problem, beside a read's codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadCode {
    /// The provider has no such action, or it is not a reboot of this
    /// server, or the server is not one the service reboots.
    ActionNotFound,
    /// The service read another action of this server within the last
    /// minute, and asks the provider again after `Retry-After`.
    ReadTooSoon,
}

impl ReadCode {
    /// The code as the problem names it.
    pub const fn as_str(self) -> &'static str {
        match self {
            ReadCode::ActionNotFound => "action_not_found",
            ReadCode::ReadTooSoon => "read_too_soon",
        }
    }

    const fn detail(self) -> &'static str {
        match self {
            ReadCode::ActionNotFound => {
                "The service knows no reboot with this id of a declared server with this id."
            }
            ReadCode::ReadTooSoon => {
                "The service asked the provider about another action of this server less than \
                 a minute ago. Try again after Retry-After."
            }
        }
    }

    const fn status(self) -> StatusCode {
        match self {
            ReadCode::ActionNotFound => StatusCode::NOT_FOUND,
            ReadCode::ReadTooSoon => StatusCode::TOO_MANY_REQUESTS,
        }
    }

    /// The problem with this code.
    fn problem(self) -> Response {
        problem(self.status(), self.as_str(), self.detail())
    }
}

fn problem(status: StatusCode, code: &'static str, detail: &'static str) -> Response {
    Problem::new(status)
        .with_code(code)
        .with_detail(detail)
        .into_response()
}

/// The problem for a failure of the provider: an action's own code where
/// it has one (`action` true), else a read's. `Retry-After` says when the
/// service asks the provider again, at `next_call`, or when the provider's
/// budget is full again if later.
fn failure(error: ProviderError, action: bool, next_call: Option<Instant>) -> Response {
    let own = match error {
        ProviderError::NotFound if action => Some(ActionCode::ServerNotFound),
        ProviderError::Busy if action => Some(ActionCode::ServerBusy),
        ProviderError::Forbidden if action => Some(ActionCode::TokenReadOnly),
        _ => None,
    };
    let response = match own {
        Some(code) => code.problem(),
        None => {
            let code = Code::of(error);
            problem(StatusCode::BAD_GATEWAY, code.as_str(), code.detail())
        }
    };
    let mut wait = seconds_until(next_call);
    if let ProviderError::RateLimited { reset: Some(reset) } = error {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        let until = u64::try_from(reset.unix_timestamp()).map_or(0, |at| at.saturating_sub(now));
        wait = wait.max(until);
    }
    retry_after(response, wait)
}

/// The whole seconds until `next_call`, rounded up, or 0 for none.
fn seconds_until(next_call: Option<Instant>) -> u64 {
    next_call.map_or(0, |at| {
        at.saturating_duration_since(Instant::now())
            .as_secs()
            .saturating_add(1)
    })
}

fn retry_after(mut response: Response, seconds: u64) -> Response {
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from(seconds));
    response
}

/// A list that [`ListReader`] reads from the provider.
trait ProviderList: Send + Sync + 'static {
    /// Fetches the list from the provider and converts it.
    fn fetch(hetzner: &Hetzner) -> impl Future<Output = Result<Self, ProviderError>> + Send + '_
    where
        Self: Sized;
    /// The name for the log line on failure.
    const LABEL: &'static str;
}

impl ProviderList for ServerList {
    #[expect(
        clippy::manual_async_fn,
        reason = "the trait requires Send on the future"
    )]
    fn fetch(hetzner: &Hetzner) -> impl Future<Output = Result<Self, ProviderError>> + Send + '_ {
        async { hetzner.servers().await.map(Self::from) }
    }
    const LABEL: &'static str = "servers";
}

impl ProviderList for VolumeList {
    #[expect(
        clippy::manual_async_fn,
        reason = "the trait requires Send on the future"
    )]
    fn fetch(hetzner: &Hetzner) -> impl Future<Output = Result<Self, ProviderError>> + Send + '_ {
        async { hetzner.volumes().await.map(Self::from) }
    }
    const LABEL: &'static str = "volumes";
}

/// What one read of the provider gave: the list, or the error.
type ListOutcome<T> = Result<Arc<T>, ProviderError>;

/// The kept state of one list: when it was read, and the outcome.
type KeptList<T> = Arc<Mutex<Option<(Instant, ListOutcome<T>)>>>;

/// Reads one list of the provider, one read at a time, and keeps the last
/// outcome for [`FRESH_FOR`]. Both the servers and the volumes use one; it
/// sits in the state as an extension, one per list.
struct ListReader<T: ProviderList> {
    hetzner: Arc<Hetzner>,
    last: KeptList<T>,
}

impl<T: ProviderList> ListReader<T> {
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
        (status = 200, description = "The project's servers, by rising id, as the provider answered at most 60 seconds ago.", body = ServerList),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md.", body = Problem, content_type = PROBLEM_JSON),
        (status = 403, description = "`missing_permission`: the signer does not hold `operate_infrastructure`.", body = Problem, content_type = PROBLEM_JSON),
        (status = 502, description = "The provider gave no list. `token_refused`: an owner must replace the token. `provider_rate_limited`, `provider_unavailable`, `servers_changed`: try again after `Retry-After`. `provider_answer_unusable`: the answer cannot be used. `Retry-After` says when the service asks the provider again, or when the provider's budget is full again if later.", body = Problem, content_type = PROBLEM_JSON),
    ),
)]
async fn servers(
    State(state): State<AppState>,
    _staff: StaffRequest<require::OperateInfrastructure>,
) -> Response {
    match list(&state).await {
        Ok(list) => Json(&*list).into_response(),
        Err(refused) => refused,
    }
}

/// The kept list, or the answer when there is none.
async fn list(state: &AppState) -> Result<Arc<ServerList>, Response> {
    let Some(reader) = state.extension::<ListReader<ServerList>>() else {
        error!("the state has no reader of servers");
        return Err(Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response());
    };
    match reader.read().await {
        Ok((Ok(list), _)) => Ok(list),
        Ok((Err(error), next_read)) => Err(failure(error, false, next_read)),
        Err(err) => {
            error!(error = %err, "the read of servers failed");
            Err(Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response())
        }
    }
}

/// Whether the list shows `server` with a label `service`: a server the
/// service acts on.
fn declared(server: &OpsServer) -> bool {
    server.service.as_deref().is_some_and(|s| !s.is_empty())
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
async fn volumes(
    State(state): State<AppState>,
    _staff: StaffRequest<require::OperateInfrastructure>,
) -> Response {
    let Some(reader) = state.extension::<ListReader<VolumeList>>() else {
        error!("the state has no reader of volumes");
        return Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response();
    };
    match reader.read().await {
        Ok((Ok(list), _)) => Json(&*list).into_response(),
        Ok((Err(error), next_read)) => failure(error, false, next_read),
        Err(err) => {
            error!(error = %err, "the read of volumes failed");
            Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response()
        }
    }
}

/// What the provider answered to a reboot of one server.
type Rebooted = Result<RebootAccepted, ProviderError>;

/// How long the service keeps `outcome` and answers it again: an accepted
/// reboot for [`REBOOT_HOLD`], and so a failure after which the provider
/// may still have accepted the reboot (no answer, or one the client cannot
/// use), so that asking again does not reboot the server a second time. A
/// refusal, or an action that failed at once, for [`FRESH_FOR`], as a
/// failed read.
fn kept_for(outcome: &Rebooted) -> Duration {
    match outcome {
        Ok(accepted) if accepted.status != ActionStatus::Error => REBOOT_HOLD,
        Err(
            ProviderError::Unavailable
            | ProviderError::TimedOut
            | ProviderError::TooLarge
            | ProviderError::Malformed
            | ProviderError::UnexpectedStatus(_),
        ) => REBOOT_HOLD,
        Ok(_) | Err(_) => FRESH_FOR,
    }
}

/// Asks the provider for reboots, one at a time, and keeps each server's
/// last outcome for [`kept_for`]. It sits in the state as an extension.
struct Rebooter {
    hetzner: Arc<Hetzner>,
    kept: Arc<Mutex<HashMap<NonZeroU64, (Instant, Rebooted)>>>,
}

impl Rebooter {
    /// The kept outcome for `server`, or: the staff log's entry, then the
    /// provider's answer, which is kept. Each with when the service asks
    /// the provider for this server again. `Err` is the log's refusal.
    ///
    /// As [`ListReader::read`], the work runs in a task of its own that holds
    /// the lock, so a caller who goes away cancels neither the entry nor
    /// the call, and the outcome is kept whoever waits for it.
    async fn reboot(
        &self,
        state: AppState,
        caller: StaffCaller,
        server: NonZeroU64,
    ) -> Result<Result<(Rebooted, Option<Instant>), Response>, tokio::task::JoinError> {
        let mut kept = Arc::clone(&self.kept).lock_owned().await;
        let hetzner = Arc::clone(&self.hetzner);
        tokio::spawn(async move {
            kept.retain(|_, (at, outcome)| at.elapsed() < kept_for(outcome));
            if let Some((at, outcome)) = kept.get(&server) {
                return Ok((*outcome, at.checked_add(kept_for(outcome))));
            }
            log_reboot(&state, caller, server).await?;
            let outcome = hetzner.reboot(server).await.map(RebootAccepted::from);
            if let Err(err) = &outcome {
                warn!(error = %err, "the provider accepted no reboot");
            }
            let at = Instant::now();
            let next = at.checked_add(kept_for(&outcome));
            kept.insert(server, (at, outcome));
            Ok((outcome, next))
        })
        .await
    }
}

/// Writes the staff log's entry for a reboot of `server` by `caller`, on a
/// transaction of its own that commits before the provider is asked.
async fn log_reboot(
    state: &AppState,
    caller: StaffCaller,
    server: NonZeroU64,
) -> Result<(), Response> {
    let internal = |what: &str| {
        error!(what, "no staff log entry for a reboot");
        Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response()
    };
    let Some(log) = state.staff_log() else {
        return Err(internal("the state has no staff log"));
    };
    let entry = StaffLogEntry {
        action: StaffAction::ServerReboot,
        resource: StaffResource::Server(server.get().to_be_bytes()),
    };
    let mut tx = state
        .pool()
        .begin()
        .await
        .map_err(|_| internal("the database"))?;
    log.append(&mut tx, caller, entry)
        .await
        .map_err(IntoResponse::into_response)?;
    tx.commit().await.map_err(|_| internal("the database"))
}

#[utoipa::path(
    post,
    path = "/ops/servers/{id}/reboot",
    tag = "ops",
    params(("id" = String, Path, description = "The provider's id of the server, as the list gives it.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 202, description = "The provider accepted a graceful reboot: an ACPI request that the server's operating system must act on. The action runs on; the list's status shows the server stopping and starting. Each accepted request writes an entry `server_reboot` to the staff log before the provider is asked. Asking again within five minutes of an accepted reboot answers the same action, asks the provider nothing and writes no entry. One operator's request is enough: no second operator confirms.", body = RebootAccepted),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `operate_infrastructure` or was revoked before the log entry.", body = Problem, content_type = PROBLEM_JSON),
        (status = 403, description = "`missing_permission`: the signer does not hold `operate_infrastructure`.", body = Problem, content_type = PROBLEM_JSON),
        (status = 404, description = "`server_not_found`: the list, or the provider, has no server with this id.", body = Problem, content_type = PROBLEM_JSON),
        (status = 409, description = "`server_not_declared`: the server carries no label `service`, so nobody declared it in `infra/`. `server_busy`: the provider takes no action on the server now, because one already runs or the server is protected or unavailable; `Retry-After` says when the service asks again.", body = Problem, content_type = PROBLEM_JSON),
        (status = 502, description = "The provider gave no list, or accepted no reboot, with the codes of `GET /ops/servers` and `token_read_only`: an owner must replace the token with one that may write. After a failure the provider answered late or unclearly to, it may still have accepted the reboot; the list's status shows it. `Retry-After` says when the service asks the provider again.", body = Problem, content_type = PROBLEM_JSON),
    ),
)]
async fn reboot(
    State(state): State<AppState>,
    id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::OperateInfrastructure>,
) -> Response {
    let Some(rebooter) = state.extension::<Rebooter>() else {
        error!("the state has no rebooter of servers");
        return Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response();
    };
    let Some(server) = id.ok().and_then(|Path(id)| id.parse::<NonZeroU64>().ok()) else {
        return ActionCode::ServerNotFound.problem();
    };
    let list = match list(&state).await {
        Ok(list) => list,
        Err(refused) => return refused,
    };
    let Some(found) = list.servers.iter().find(|s| s.id == server.get()) else {
        return ActionCode::ServerNotFound.problem();
    };
    if !declared(found) {
        return ActionCode::ServerNotDeclared.problem();
    }
    match rebooter.reboot(state.clone(), staff.caller(), server).await {
        Ok(Ok((Ok(accepted), _))) => (StatusCode::ACCEPTED, Json(accepted)).into_response(),
        Ok(Ok((Err(error), next_call))) => failure(error, true, next_call),
        Ok(Err(refused)) => refused,
        Err(err) => {
            error!(error = %err, "the reboot failed");
            Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response()
        }
    }
}

/// What a read of a reboot of one server gave: the reboot, or why not, with
/// [`ProviderError::NotFound`] also for an action that is not a reboot of
/// that server.
type ReadOutcome = Result<RebootRead, ProviderError>;

/// What [`RebootReader::read`] answers, each with when the service asks the
/// provider for this server again.
enum Kept {
    /// The outcome of a read of the action asked for.
    Outcome(ReadOutcome, Option<Instant>),
    /// The service read another action of this server too recently.
    TooSoon(Option<Instant>),
}

/// Reads reboots, one read at a time, and keeps each server's last read,
/// with its action id, for [`FRESH_FOR`]. It sits in the state as an
/// extension. Only a declared server of the list gets an entry, so the
/// entries are at most the list's servers, each some hundred bytes.
struct RebootReader {
    hetzner: Arc<Hetzner>,
    kept: Arc<Mutex<HashMap<NonZeroU64, KeptRead>>>,
}

/// When a read was made, of which action, and what it gave.
type KeptRead = (Instant, NonZeroU64, ReadOutcome);

impl RebootReader {
    /// How the reboot `action` of `server` stands: the kept read of the
    /// server if it is younger than [`FRESH_FOR`] and of this action,
    /// [`Kept::TooSoon`] if it is of another action, else the provider's answer, which is kept. So the provider
    /// sees at most one read per server a minute, whichever ids a caller
    /// names.
    ///
    /// As [`ListReader::read`], the read runs in a task of its own that holds
    /// the lock, so a caller who goes away cancels nothing.
    async fn read(
        &self,
        server: NonZeroU64,
        action: NonZeroU64,
    ) -> Result<Kept, tokio::task::JoinError> {
        let mut kept = Arc::clone(&self.kept).lock_owned().await;
        let hetzner = Arc::clone(&self.hetzner);
        tokio::spawn(async move {
            kept.retain(|_, (at, _, _)| at.elapsed() < FRESH_FOR);
            if let Some((at, id, outcome)) = kept.get(&server) {
                let next = at.checked_add(FRESH_FOR);
                return if *id == action {
                    Kept::Outcome(outcome.clone(), next)
                } else {
                    Kept::TooSoon(next)
                };
            }
            let outcome = match hetzner.read_reboot(action).await {
                Ok(reboot) if reboot.server == server => Ok(RebootRead {
                    action_id: action.get(),
                    status: reboot.status.into(),
                    error_code: reboot.error_code,
                }),
                Ok(_) => Err(ProviderError::NotFound),
                Err(error) => Err(error),
            };
            if let Err(err) = &outcome
                && *err != ProviderError::NotFound
            {
                warn!(error = %err, "no read of a reboot");
            }
            let at = Instant::now();
            kept.insert(server, (at, action, outcome.clone()));
            Kept::Outcome(outcome, at.checked_add(FRESH_FOR))
        })
        .await
    }
}

#[utoipa::path(
    get,
    path = "/ops/servers/{id}/reboot/{action_id}",
    tag = "ops",
    params(
        ("id" = String, Path, description = "The provider's id of the server, as the list gives it."),
        ("action_id" = String, Path, description = "The provider's id of the action, as `POST /ops/servers/{id}/reboot` answered it."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "How the reboot stands at the provider, as it answered at most 60 seconds ago: `running`, or how it ended, `success` or `error` with the provider's code if it has the form of one. Reads nothing but the action and changes nothing; writes no staff log entry.", body = RebootRead),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md.", body = Problem, content_type = PROBLEM_JSON),
        (status = 403, description = "`missing_permission`: the signer does not hold `operate_infrastructure`.", body = Problem, content_type = PROBLEM_JSON),
        (status = 404, description = "`action_not_found`: the list shows no server with this id and a label `service`, or the provider has no action with this id that is a reboot of that server alone.", body = Problem, content_type = PROBLEM_JSON),
        (status = 429, description = "`read_too_soon`: the service read another action of this server less than 60 seconds ago; `Retry-After` says when it asks the provider again.", body = Problem, content_type = PROBLEM_JSON),
        (status = 502, description = "The provider gave no list, or no answer to the read, with the codes of `GET /ops/servers` but `servers_changed` for the read. `Retry-After` says when the service asks the provider again, or when the provider's budget is full again if later.", body = Problem, content_type = PROBLEM_JSON),
    ),
)]
async fn reboot_read(
    State(state): State<AppState>,
    ids: Result<Path<(String, String)>, PathRejection>,
    _staff: StaffRequest<require::OperateInfrastructure>,
) -> Response {
    let Some(reader) = state.extension::<RebootReader>() else {
        error!("the state has no reader of reboots");
        return Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response();
    };
    let parse = |id: String| id.parse::<NonZeroU64>().ok();
    let Some((server, action)) = ids
        .ok()
        .and_then(|Path((server, action))| Some((parse(server)?, parse(action)?)))
    else {
        return ReadCode::ActionNotFound.problem();
    };
    let list = match list(&state).await {
        Ok(list) => list,
        Err(refused) => return refused,
    };
    if !list
        .servers
        .iter()
        .any(|s| s.id == server.get() && declared(s))
    {
        return ReadCode::ActionNotFound.problem();
    }
    match reader.read(server, action).await {
        Ok(Kept::Outcome(Ok(read), _)) => Json(read).into_response(),
        Ok(Kept::Outcome(Err(ProviderError::NotFound), _)) => ReadCode::ActionNotFound.problem(),
        Ok(Kept::Outcome(Err(error), next_call)) => failure(error, false, next_call),
        Ok(Kept::TooSoon(next_call)) => {
            retry_after(ReadCode::ReadTooSoon.problem(), seconds_until(next_call))
        }
        Err(err) => {
            error!(error = %err, "the read of a reboot failed");
            Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response()
        }
    }
}

/// The documented routes.
fn documented() -> OpenApiRouter<AppState> {
    OpenApiRouter::with_openapi(ApiDoc::openapi())
        .routes(routes!(servers))
        .routes(routes!(volumes))
        .routes(routes!(reboot))
        .routes(routes!(reboot_read))
}

/// The API document as pretty-printed JSON with a final newline, the exact
/// content of `api/ops.openapi.json`.
///
/// # Errors
///
/// The serialiser's error.
pub fn openapi_json() -> Result<String, serde_json::Error> {
    let mut json = documented().into_openapi().to_pretty_json()?;
    json.push('\n');
    Ok(json)
}

/// The state: `pool`, the staff module's verifier for `audience`, the
/// hub's, its staff log, the readers of servers and volumes, the rebooter
/// and the reader of reboots, through `hetzner`.
pub fn state(pool: PgPool, audience: Audience, hetzner: Hetzner) -> AppState {
    let hetzner = Arc::new(hetzner);
    AppState::new(pool)
        .with_staff_verifier(ws_staff::StaffVerifier::new(audience))
        .with_staff_log(ws_staff::Log)
        .with_extension(ListReader::<ServerList> {
            hetzner: Arc::clone(&hetzner),
            last: Arc::default(),
        })
        .with_extension(ListReader::<VolumeList> {
            hetzner: Arc::clone(&hetzner),
            last: Arc::default(),
        })
        .with_extension(Rebooter {
            hetzner: Arc::clone(&hetzner),
            kept: Arc::default(),
        })
        .with_extension(RebootReader {
            hetzner,
            kept: Arc::default(),
        })
}

/// The router over `state`. With `admin_origin`, a browser page of that
/// origin, and of no other, may call it: preflights get the method and
/// the headers a signed request carries, and answers expose the headers a
/// client reads.
pub fn app(state: AppState, admin_origin: Option<HeaderValue>) -> Router {
    let (router, _) = documented().split_for_parts();
    let router = router
        .with_state(state)
        .layer(axum::middleware::from_fn(no_store));
    let Some(origin) = admin_origin else {
        return router;
    };
    router.layer(
        CorsLayer::new()
            // A list, not `exact`, which answers its origin to every caller.
            .allow_origin(AllowOrigin::list([origin]))
            .allow_methods([Method::GET, Method::POST])
            .allow_headers(SIGNED_REQUEST_HEADERS.map(HeaderName::from_static))
            .expose_headers([header::DATE, header::RETRY_AFTER, header::WWW_AUTHENTICATE])
            .max_age(MAX_AGE),
    )
}

/// `Cache-Control: no-store` on every answer: a list of servers, an
/// action and a refusal are for the caller now.
async fn no_store(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

/// Why the service stopped.
#[derive(Debug, thiserror::Error)]
pub enum RunError {
    /// Binding the socket or installing the signal handlers failed.
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// The database cannot be reached.
    #[error("database: {0}")]
    Database(#[from] sqlx::Error),
    /// The staff schema is missing or at another version.
    #[error(
        "the database holds no staff schema at the version of this ws-ops ({0}). Start the hub \
         of the same version first, which migrates it; ws-ops migrates nothing"
    )]
    StaffSchema(ws_core::Error),
    /// The provider's client cannot be set up.
    #[error("{0}")]
    Provider(#[from] ws_hetzner::SetupError),
}

/// The process: connect, check that the staff schema is the one this
/// binary knows, and serve until SIGTERM or Ctrl-C.
///
/// # Errors
///
/// A [`RunError`] if any step fails.
pub async fn run(config: Config) -> Result<(), RunError> {
    let hetzner = Hetzner::new(config.token)?;
    let pool = ws_app::connect(&config.common, "ws-ops").await?;
    let mut staff = ModuleRegistry::new();
    staff
        .register(ws_staff::Staff::new())
        .map_err(RunError::StaffSchema)?;
    staff
        .check_migrated(&pool)
        .await
        .map_err(RunError::StaffSchema)?;
    let listener = tokio::net::TcpListener::bind(config.addr).await?;
    info!(addr = %listener.local_addr()?, "ws-ops listens");
    let shutdown = ws_app::listen_for_shutdown()?;
    let app = app(
        state(pool.clone(), config.audience, hetzner),
        config.admin_origin,
    );
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown.cancelled_owned())
        .await?;
    pool.close().await;
    Ok(())
}
