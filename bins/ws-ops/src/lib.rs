//! The operations service `ws-ops`: it holds the API token of the
//! provider's project, which the hub never holds, and answers operators.
//!
//! [`app`] builds the router: `GET /ops/servers`, for a staff request
//! whose signer holds `operate_infrastructure`. [`state`] puts the staff
//! module's verifier into the state, so the service checks each request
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

use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::{Request, State};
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
    SIGNED_REQUEST_HEADERS, StaffRequest, require,
};
use ws_hetzner::{Error as ProviderError, Hetzner, Status};
use ws_protocol::identity::Audience;

use crate::config::Config;

/// The first path segment of every route of the service. The hub has no
/// route under it, and a test keeps it so.
pub const PREFIX: &str = "/ops/";

/// How long one read of the provider serves every later caller who passed
/// the staff check, and so the oldest an answer can be. The provider allows
/// 3600 requests an hour for the whole project. One read is at most two
/// calls (a list that changed is read once more) of at most
/// [`ws_hetzner::MAX_PAGES`] pages each, so a read a minute costs at most
/// 2400 requests an hour, whoever asks and however often; a project on one
/// page, as `infra/` declares, costs at most 120.
pub const FRESH_FOR: Duration = Duration::from_secs(60);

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

/// Why the service has no list, as the `code` of its 502 problem.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Code {
    /// The provider refused the token, or the token may not read servers.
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
                 servers. An owner must put a new token into the service's token file and \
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
                "The list of servers changed while it was read, twice in a row. Try again \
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
            | ProviderError::UnexpectedStatus(_) => Code::ProviderAnswerUnusable,
            ProviderError::Changed => Code::ServersChanged,
        }
    }
}

/// What one read of the provider gave.
type Outcome = Result<Arc<ServerList>, ProviderError>;

/// Reads the servers, one read at a time, and keeps the last outcome for
/// [`FRESH_FOR`]. It sits in the state as an extension.
struct Reader {
    hetzner: Arc<Hetzner>,
    last: Arc<Mutex<Option<(Instant, Outcome)>>>,
}

impl Reader {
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
    async fn read(&self) -> Result<(Outcome, Option<Instant>), tokio::task::JoinError> {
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
            let outcome = match hetzner.servers().await {
                Err(ProviderError::Changed) => hetzner.servers().await,
                other => other,
            }
            .map(|servers| Arc::new(ServerList::from(servers)));
            if let Err(err) = &outcome {
                warn!(error = %err, "no list of servers");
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
    let Some(reader) = state.extension::<Reader>() else {
        error!("the state has no reader of servers");
        return Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response();
    };
    let (error, next_read) = match reader.read().await {
        Ok((Ok(list), _)) => return Json(&*list).into_response(),
        Ok((Err(error), next_read)) => (error, next_read),
        Err(err) => {
            error!(error = %err, "the read of servers failed");
            return Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response();
        }
    };
    let code = Code::of(error);
    let mut response = Problem::new(StatusCode::BAD_GATEWAY)
        .with_code(code.as_str())
        .with_detail(code.detail())
        .into_response();
    let mut wait = next_read.map_or(0, |at| {
        at.saturating_duration_since(Instant::now())
            .as_secs()
            .saturating_add(1)
    });
    if let ProviderError::RateLimited { reset: Some(reset) } = error {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        let until = u64::try_from(reset.unix_timestamp()).map_or(0, |at| at.saturating_sub(now));
        wait = wait.max(until);
    }
    response
        .headers_mut()
        .insert(header::RETRY_AFTER, HeaderValue::from(wait));
    response
}

/// The documented routes.
fn documented() -> OpenApiRouter<AppState> {
    OpenApiRouter::with_openapi(ApiDoc::openapi()).routes(routes!(servers))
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
/// hub's, and the reader of servers through `hetzner`. It holds no staff
/// log: reading the list writes no entry, and a route that tried would get
/// a 500.
pub fn state(pool: PgPool, audience: Audience, hetzner: Hetzner) -> AppState {
    AppState::new(pool)
        .with_staff_verifier(ws_staff::StaffVerifier::new(audience))
        .with_extension(Reader {
            hetzner: Arc::new(hetzner),
            last: Arc::default(),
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
            .allow_methods([Method::GET])
            .allow_headers(SIGNED_REQUEST_HEADERS.map(HeaderName::from_static))
            .expose_headers([header::DATE, header::RETRY_AFTER, header::WWW_AUTHENTICATE])
            .max_age(MAX_AGE),
    )
}

/// `Cache-Control: no-store` on every answer: a list of servers and a
/// refusal are for the caller now.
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
