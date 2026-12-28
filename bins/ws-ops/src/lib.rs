//! The operations service `ws-ops`: it holds the API token of the
//! provider's project, which the hub never holds, and answers operators.
//!
//! [`app`] builds the router: `GET /ops/servers`, `GET /ops/volumes`,
//! `GET /ops/programs`, `GET /ops/servers/{id}/load`,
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

mod limit;
mod lists;
mod load;
mod problems;
mod programs;
mod reboots;

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::Request;
use axum::http::{HeaderName, HeaderValue, Method, header};
use axum::middleware::Next;
use axum::response::Response;
use sqlx::PgPool;
use tokio::sync::Semaphore;
use tower_http::cors::{AllowOrigin, CorsLayer};
use tracing::info;
use utoipa::openapi::OpenApi as OpenApiDocument;
use utoipa::openapi::security::{ApiKey, ApiKeyValue, SecurityScheme};
use utoipa::{Modify, OpenApi};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AppState, ModuleRegistry, Problem, SIGNATURE_SECURITY_SCHEME, SIGNED_REQUEST_HEADERS,
};
use ws_hetzner::Hetzner;
use ws_protocol::identity::Audience;

use crate::config::{Actions, Config};
use crate::limit::AT_ONCE;
use crate::lists::{KeptServers, ListReader};
pub use crate::lists::{
    OpsServer, OpsVolume, OpsVolumeStatus, ServerList, ServerStatus, VolumeList,
};
use crate::load::LoadReader;
pub use crate::load::{MeasuredLoad, ServerLoad};
pub use crate::problems::{ActionCode, Code, ReadCode};
pub use crate::programs::{OpsProgram, ProgramList};
pub use crate::reboots::{ActionStatus, RebootAccepted, RebootRead};
use crate::reboots::{RebootReader, Rebooter};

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
                       app's origin may call it from a browser. A request that comes while \
                       eight others are served gets 503 with Retry-After, and one with a body \
                       over 1 KiB, which no route takes, gets 413.",
        license(name = "AGPL-3.0-only", identifier = "AGPL-3.0-only"),
    ),
    components(schemas(Problem)),
    modifiers(&SignatureScheme),
    tags((name = "ops", description = "The provider's project and the hub's programs, as operators see them.")),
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

/// The documented routes.
fn documented() -> OpenApiRouter<AppState> {
    OpenApiRouter::with_openapi(ApiDoc::openapi())
        .routes(routes!(lists::servers))
        .routes(routes!(lists::volumes))
        .routes(routes!(programs::programs))
        .routes(routes!(load::load))
        .routes(routes!(reboots::reboot))
        .routes(routes!(reboots::reboot_read))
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
/// hub's, its staff log, the readers of servers, volumes and loads, the rebooter
/// and the reader of reboots, through `hetzner`, whether `actions` lets
/// the rebooter be asked, and this service as a program that starts now.
pub fn state(pool: PgPool, audience: Audience, hetzner: Hetzner, actions: Actions) -> AppState {
    let hetzner = Arc::new(hetzner);
    AppState::new(pool)
        .with_staff_verifier(ws_staff::StaffVerifier::new(audience))
        .with_staff_log(ws_staff::Log)
        .with_extension(ListReader::<KeptServers>::new(&hetzner))
        .with_extension(ListReader::<VolumeList>::new(&hetzner))
        .with_extension(LoadReader::new(&hetzner))
        .with_extension(Rebooter::new(&hetzner))
        .with_extension(RebootReader::new(&hetzner))
        .with_extension(actions)
        .with_extension(ws_app::this_program("ws-ops", Vec::new()))
}

/// The router over `state`, which serves eight requests at once and refuses
/// more. With `admin_origin`, a browser page of that
/// origin, and of no other, may call it: preflights get the method and
/// the headers a signed request carries, and answers expose the headers a
/// client reads.
pub fn app(state: AppState, admin_origin: Option<HeaderValue>) -> Router {
    let (router, _) = documented().split_for_parts();
    let router = router
        .with_state(state)
        .layer(axum::middleware::from_fn_with_state(
            Arc::new(Semaphore::new(AT_ONCE)),
            limit::at_once,
        ))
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
        state(pool.clone(), config.audience, hetzner, config.actions),
        config.admin_origin,
    );
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown.cancelled_owned())
        .await?;
    pool.close().await;
    Ok(())
}
