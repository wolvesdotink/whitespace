//! The Whitespace HTTP API server.
//!
//! [`app`] builds the complete router: health endpoints, the OpenAPI
//! document at `/openapi.json`, every module's routes under `/{module}`, and
//! the middleware that gives the API one behaviour for request ids, logging,
//! limits and errors. [`state`] builds the state the routes share, with the
//! verifier of signed requests. [`run`] is the process: configuration,
//! database, migrations, serving and graceful shutdown.
//!
//! # Signed requests
//!
//! A module route requires a request signed by a device key by taking a
//! [`ws_core::SignedRequest`]. The verifier behind it is the identity
//! module's [`IdentityVerifier`], which [`state`] puts into the app state
//! with the audience from `WS_API_AUDIENCE`. In the same way [`state`]
//! adds the identity module's [`IdentityDirectory`] and the social
//! module's [`SocialGraph`], which the posts module reads key standing and
//! the follow graph through, the hub media key from
//! `WS_HUB_MEDIA_KEY_SEED`, and the media module's [`MediaRecords`]. This
//! is the one place that connects the interfaces in ws-core with their
//! implementations, so no module depends on another.
//!
//! # Hosted storage
//!
//! With the hosted storage settings (see [`config`]), [`run`] starts the
//! hub's own storage provider in this process before it serves: see
//! [`hosted`] for the order and why the sweep runs here. It mounts the
//! provider's router under `/hosted-storage` with [`mount_storage`],
//! outside the API's middleware and puts the media module's
//! [`HostedMedia`] into the state. Without the settings the hub runs with
//! hosted storage off.
//!
//! The background task runs every ten minutes in both configurations: it
//! renews the media module's leases when hosted storage is on, and it
//! periodically removes grants that have expired by the hub clock plus the
//! allowed skew, including while hosted storage is disabled.
//!
//! A lost claim stops new provider state steps, and the API shuts down so
//! a replacement can acquire the backend root. [`serve_until`] watches the
//! claim: once it is lost, the server stops accepting connections, drains
//! the ones it has, and [`run`] returns [`RunError::ClaimLost`], so the
//! process exits with a failure.
//!
//! Every connection is admitted by the provider's
//! [`ws_storage_http::ConnectionAdmission`], so the connection limit and
//! the bounded overload refusals of the standalone provider hold here too,
//! and served with [`ws_storage_http::serve_connection_until`], which puts
//! the abort that section 8.3 of `docs/protocol/storage-http.md` needs into
//! each request and shuts the connection down gracefully on a shutdown
//! signal.
//!
//! # OpenAPI
//!
//! The API description is generated from the code. Each route is added with
//! the `#[utoipa::path]` description of its handler, so the document lists
//! exactly the documented routes. `api/openapi.json` in the repository is a
//! copy of [`openapi_json`] for the production registry, and a test fails
//! when the two differ. Regenerate it with:
//!
//! ```sh
//! cargo run -p ws-api -- --print-openapi > api/openapi.json
//! ```

pub mod config;
mod health;
pub mod hosted;
pub mod middleware;

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::response::IntoResponse;
use axum::routing::get;
use sqlx::PgPool;
use tokio::net::TcpListener;
use tokio_util::task::TaskTracker;
use tower::ServiceBuilder;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::trace::{DefaultOnResponse, TraceLayer};
use tracing::{Level, error, info, warn};
use utoipa::openapi::OpenApi as OpenApiDocument;
use utoipa::openapi::security::{ApiKey, ApiKeyValue, SecurityScheme};
use utoipa::{Modify, OpenApi};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{AppState, CancellationToken, ModuleRegistry, Problem, SIGNATURE_SECURITY_SCHEME};
use ws_identity::{IdentityDirectory, IdentityVerifier};
use ws_media::{HostedMedia, MediaRecords};
use ws_posts::HubMediaKey;
use ws_protocol::identity::Audience;
use ws_social::SocialGraph;

use crate::config::{Config, Limits, STORAGE_PATH};

/// How long the pool may take to close after the server stopped.
const POOL_CLOSE_TIMEOUT: Duration = Duration::from_secs(5);

/// How long the server waits after a failed accept.
const ACCEPT_ERROR_PAUSE: Duration = Duration::from_millis(100);

/// The parts of the API description that do not come from routes.
#[derive(OpenApi)]
#[openapi(
    info(
        title = "Whitespace API",
        description = "The HTTP API of the Whitespace hub. Every error response is an RFC 9457 \
                       problem details object with the media type application/problem+json.",
        license(name = "AGPL-3.0-only", identifier = "AGPL-3.0-only"),
    ),
    components(schemas(Problem)),
    modifiers(&SignatureScheme),
    tags(
        (name = "health", description = "Liveness and readiness probes."),
        (
            name = "identity",
            description = "Accounts, device keys and revocations. See docs/protocol/identity.md.",
        ),
        (
            name = "profiles",
            description = "The public face of an account: handle, display name and bio.",
        ),
        (
            name = "social",
            description = "The follow graph. Every route answers about the caller's own follows \
                           only, and lists are newest follow first.",
        ),
        (
            name = "posts",
            description = "Text posts: publishing, reading, deleting, a creator's posts and the \
                           following feed. See docs/protocol/posts.md. How this is sorted: every \
                           list is newest first by the hub's publication time, and among posts of \
                           the same second the one the hub published later first. Nothing else \
                           counts and nothing is inserted. Each page names this rule in `rule` as \
                           `newest_first`. Posts with images are refused with \
                           `media_not_supported` for now.",
        ),
        (
            name = "media",
            description = "Upload grants and media manifests for the hub's hosted storage \
                           provider, which serves uploads and downloads under /hosted-storage by \
                           docs/protocol/storage-http.md. See docs/protocol/storage.md. A hub \
                           without hosted storage answers grants and registrations with \
                           `hosted_storage_off`.",
        ),
    ),
)]
struct ApiDoc;

/// Adds the security scheme that routes taking a signed request name.
struct SignatureScheme;

impl Modify for SignatureScheme {
    fn modify(&self, openapi: &mut OpenApiDocument) {
        let components = openapi.components.get_or_insert_with(Default::default);
        components.add_security_scheme(
            SIGNATURE_SECURITY_SCHEME,
            SecurityScheme::ApiKey(ApiKey::Header(ApiKeyValue::with_description(
                "Whitespace-Signature",
                "A request signed by a device key, as section 10 of docs/protocol/identity.md \
                 defines: base64url without padding of the signature block. The signature \
                 covers the method, the path, the canonical query, the BLAKE3 hash of the body, \
                 the account, the key id, the time, a nonce and the hub's audience. A refused \
                 signature gets 401 with a problem whose code says why.",
            ))),
        );
    }
}

/// The path of the OpenAPI document.
const OPENAPI_PATH: &str = "/openapi.json";

/// The first path segments of the built-in routes. Modules mount under
/// `/{name}`, so a module with one of these names would collide with a
/// built-in route. Keep this list in step with [`documented_routes`] and
/// [`OPENAPI_PATH`]. A unit test checks that it is.
const RESERVED_NAMES: [&str; 3] = ["healthz", "readyz", "openapi.json"];

/// A module whose name is the first path segment of a built-in route.
#[derive(Debug, thiserror::Error)]
#[error("module name {0:?} is reserved for a built-in route")]
pub struct ReservedModuleName(pub &'static str);

/// All documented routes: the health endpoints and every module's routes.
///
/// Fails if a module name collides with a built-in route. axum would panic
/// on such a router.
fn documented_routes(
    registry: &ModuleRegistry,
) -> Result<OpenApiRouter<AppState>, ReservedModuleName> {
    if let Some(name) = registry
        .module_names()
        .find(|name| RESERVED_NAMES.contains(name))
    {
        return Err(ReservedModuleName(name));
    }
    Ok(OpenApiRouter::with_openapi(ApiDoc::openapi())
        .routes(routes!(health::healthz))
        .routes(routes!(health::readyz))
        .merge(registry.router()))
}

/// The OpenAPI document for the API with the modules in `registry`.
///
/// Fails if a module name collides with a built-in route.
pub fn openapi(registry: &ModuleRegistry) -> Result<OpenApiDocument, ReservedModuleName> {
    Ok(documented_routes(registry)?.into_openapi())
}

/// The OpenAPI document as pretty-printed JSON with a final newline, the
/// exact content of `api/openapi.json`.
pub fn openapi_json(
    registry: &ModuleRegistry,
) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
    let mut json = openapi(registry)?.to_pretty_json()?;
    json.push('\n');
    Ok(json)
}

/// The state the routes share: the pool, the identity module's verifier
/// of signed requests for `audience`, the identity module's key directory,
/// the social module's follow graph, the media module's manifest records,
/// and the hub media key that signs publication records. Add the
/// [`HostedMedia`] of hosted storage with [`with_hosted_media`].
pub fn state(pool: PgPool, audience: Audience, media_key: HubMediaKey) -> AppState {
    AppState::new(pool)
        .with_request_verifier(IdentityVerifier::new(audience))
        .with_key_directory(IdentityDirectory::new())
        .with_follow_graph(SocialGraph::new())
        .with_manifest_records(MediaRecords)
        .with_extension(media_key)
}

/// `state` with hosted storage on.
pub fn with_hosted_media(state: AppState, media: HostedMedia) -> AppState {
    state.with_extension(media)
}

/// Mounts the hosted provider's router under `/hosted-storage` of `app`.
///
/// The router comes after the API's middleware, so none of it applies:
/// not the 1 MiB body limit, which an upload passes, not the request
/// timeout, which a long download passes, and not the problem layer. The
/// provider's router has its own limits and answers by
/// `docs/protocol/storage-http.md`. Module names are identifiers without
/// a hyphen, so no module route can collide with the path, and the hub's
/// delist endpoint of section 7.1 of the binding, under `/storage`, stays
/// free.
pub fn mount_storage(app: Router, storage: Router) -> Router {
    app.nest_service(STORAGE_PATH, storage)
}

/// Serves `app` on `listener` until `shutdown` is cancelled, each
/// connection with [`ws_storage_http::serve_connection_until`].
///
/// Every accepted connection passes `admission` first: at most its
/// connection limit run at once, and one more gets `503 unavailable` with
/// `Retry-After` and is closed before its request is read, with the
/// refusals bounded as in the standalone provider. A connection holds its
/// place until it ends. Each connection gets `header_read_timeout` to send
/// a request's headers.
///
/// On shutdown it stops accepting, lets every connection finish the
/// request in progress, and returns once every connection ended.
pub async fn serve(
    listener: TcpListener,
    app: Router,
    admission: ws_storage_http::ConnectionAdmission,
    header_read_timeout: Duration,
    shutdown: CancellationToken,
) {
    let connections = TaskTracker::new();
    loop {
        let stream = tokio::select! {
            () = shutdown.cancelled() => break,
            accepted = listener.accept() => match accepted {
                Ok((stream, _)) => stream,
                Err(error) => {
                    // Running out of file descriptors is the usual cause.
                    // Wait a moment instead of spinning.
                    warn!(%error, "accept failed");
                    tokio::time::sleep(ACCEPT_ERROR_PAUSE).await;
                    continue;
                }
            },
        };
        let Some((stream, permit)) = admission.admit(stream) else {
            continue;
        };
        let app = app.clone();
        let stop = shutdown.clone().cancelled_owned();
        connections.spawn(async move {
            ws_storage_http::serve_connection_until(stream, app, header_read_timeout, stop).await;
            drop(permit);
        });
    }
    connections.close();
    connections.wait().await;
}

/// Builds the complete HTTP application.
///
/// Every response carries an `x-request-id` header, and every error
/// response is problem details. A response that sets no `Cache-Control`
/// gets `Cache-Control: no-store`, so only a route that chooses caching,
/// such as a public profile read, can be cached. A request whose `Content-Length` is over
/// `limits.body_limit` gets 413 at once. A body without `Content-Length`
/// fails when a handler reads past the limit, see [`Limits::body_limit`].
/// A request whose handler takes longer than `limits.request_timeout` to
/// produce a response gets 503. That timeout is not a deadline for the
/// connection.
///
/// Fails if a module name collides with a built-in route, such as a module
/// named `healthz`.
pub fn app(
    registry: &ModuleRegistry,
    state: AppState,
    limits: Limits,
) -> Result<Router, ReservedModuleName> {
    let (router, openapi) = documented_routes(registry)?.split_for_parts();
    let openapi = Arc::new(openapi);

    // Outermost first. The cache default comes first, so it sees every
    // response, the ones the other layers build included. The request id
    // comes before tracing so the span can record it. The problem layer
    // sits outside the limits so their error responses get the problem
    // shape too.
    let middleware = ServiceBuilder::new()
        .layer(axum::middleware::from_fn(middleware::default_cache_control))
        .layer(axum::middleware::from_fn(middleware::request_id))
        .layer(
            TraceLayer::new_for_http()
                .make_span_with(middleware::request_span)
                .on_response(DefaultOnResponse::new().level(Level::INFO)),
        )
        .layer(axum::middleware::from_fn(middleware::problem_details))
        .layer(axum::middleware::from_fn_with_state(
            limits.request_timeout,
            middleware::timeout,
        ))
        // axum's own limit would only apply to some extractors, with a
        // different default. One limit for every body is easier to reason
        // about.
        //
        // A request with a larger Content-Length gets 413 before the
        // handler runs. Without Content-Length, the limit applies while the
        // handler reads the body: reading past it fails with a body error.
        // axum's buffering extractors turn that error into 413, and a
        // handler that streams the body itself chooses the response. A
        // handler that never reads its body is not stopped. That is fine,
        // because the limit bounds what the server buffers, and an unread
        // body is never buffered.
        .layer(DefaultBodyLimit::disable())
        .layer(RequestBodyLimitLayer::new(limits.body_limit));

    Ok(router
        .route(
            OPENAPI_PATH,
            get(move || {
                let openapi = Arc::clone(&openapi);
                async move { axum::Json(&*openapi).into_response() }
            }),
        )
        .with_state(state)
        .layer(middleware))
}

/// An error that stops the server.
#[derive(Debug, thiserror::Error)]
pub enum RunError {
    /// Installing the signal handlers or binding the socket failed.
    #[error("{0}")]
    Io(#[from] std::io::Error),
    /// Connecting to the database failed.
    #[error("database: {0}")]
    Database(#[from] sqlx::Error),
    /// Building the registry or migrating failed.
    #[error("{0}")]
    Core(#[from] ws_core::Error),
    /// A module name collides with a built-in route.
    #[error("{0}")]
    Routes(#[from] ReservedModuleName),
    /// Hosted storage did not start.
    #[error("{0}")]
    Hosted(#[from] hosted::HostedError),
    /// The process lost its claim on the hosted provider state while it
    /// served, and shut down so a replacement can take the state.
    #[error("lost the claim on the hosted storage state")]
    ClaimLost,
}

/// How [`serve_until`] ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ServeEnd {
    /// The shutdown token was cancelled, such as by a signal.
    Shutdown,
    /// The claim on the hosted provider state was lost.
    ClaimLost,
}

/// A future that completes once the claim on the hosted provider state is
/// lost, see [`hosted::Hosted::claim_lost`].
pub type ClaimLost = Pin<Box<dyn Future<Output = ()> + Send>>;

/// Serves `app` on `listener`, as [`serve`] does, until `shutdown` is
/// cancelled or `claim_lost` completes, then waits at most
/// `shutdown_timeout` for the connections in progress.
///
/// A lost claim cancels `shutdown`: the server stops accepting at once and
/// drains, and the provider's state store already refuses every new step.
pub async fn serve_until(
    listener: TcpListener,
    app: Router,
    limits: &ws_storage_http::Limits,
    shutdown: CancellationToken,
    shutdown_timeout: Duration,
    claim_lost: Option<ClaimLost>,
) -> ServeEnd {
    let lost = Arc::new(AtomicBool::new(false));
    let watcher = claim_lost.map(|claim_lost| {
        let (shutdown, lost) = (shutdown.clone(), Arc::clone(&lost));
        tokio::spawn(async move {
            tokio::select! {
                () = claim_lost => {
                    error!("lost the claim on the hosted storage state; shutting down");
                    lost.store(true, Ordering::SeqCst);
                    shutdown.cancel();
                }
                () = shutdown.cancelled() => {}
            }
        })
    });
    let server = serve(
        listener,
        app,
        ws_storage_http::ConnectionAdmission::new(limits),
        limits.header_read_timeout,
        shutdown.clone(),
    );
    let deadline = async {
        shutdown.cancelled().await;
        tokio::time::sleep(shutdown_timeout).await;
    };
    tokio::select! {
        () = server => {}
        () = deadline => warn!(
            timeout_secs = shutdown_timeout.as_secs(),
            "The graceful shutdown deadline elapsed with requests still in flight.",
        ),
    }
    if let Some(watcher) = watcher {
        watcher.abort();
    }
    if lost.load(Ordering::SeqCst) {
        ServeEnd::ClaimLost
    } else {
        ServeEnd::Shutdown
    }
}

/// Runs the API server until SIGTERM or Ctrl-C.
///
/// Connects to the database, migrates it for the production registry,
/// starts hosted storage when it is configured, then serves. Logs
/// `listening` with the bound address once it accepts connections.
///
/// A shutdown signal during startup stops the startup work at once, even
/// while migrating waits for another process's migration lock. The server
/// then closes the pool and returns `Ok`, as it does after serving.
///
/// A lost claim on the hosted provider state while serving shuts the
/// server down the same way, and `run` returns [`RunError::ClaimLost`].
///
/// On a shutdown signal while serving, the server stops accepting
/// connections and waits up to `config.shutdown_timeout` for in-flight
/// requests. Then it closes the pool, which takes at most 5 seconds. So
/// `run` returns at most `config.shutdown_timeout` plus 5 seconds after
/// the signal, plus 10 seconds more with hosted storage on: 5 for the
/// release of its claim on the provider state and 5 for its pool. The tasks of requests still running at the deadline keep
/// running while the pool closes, so some of them may still finish and
/// answer in that window. When `run` returns, the process exits and the
/// runtime drops the rest, which closes their connections without a
/// response.
pub async fn run(config: Config) -> Result<(), RunError> {
    let shutdown = ws_app::listen_for_shutdown()?;
    let registry = ws_app::registry()?;
    let connected = tokio::select! {
        () = shutdown.cancelled() => None,
        pool = ws_app::connect(&config.common, "ws-api") => Some(pool?),
    };
    let Some(pool) = connected else {
        info!("stopped");
        return Ok(());
    };
    // Dropping the migration future closes its connection, which releases
    // the migration lock if it held it.
    let migrated = tokio::select! {
        () = shutdown.cancelled() => false,
        result = registry.migrate(&pool) => {
            result?;
            true
        }
    };
    if !migrated {
        close_pool(&pool).await;
        info!("stopped");
        return Ok(());
    }

    // Hosted storage recovers before the socket is bound, so the provider
    // serves nothing before its restart recovery.
    let hosted = match &config.hosted {
        None => {
            info!("hosted storage is off");
            None
        }
        Some(hosted_config) => {
            let started = tokio::select! {
                () = shutdown.cancelled() => None,
                started = hosted::start(hosted_config, &config.common) => Some(started),
            };
            match started {
                Some(Ok(hosted)) => Some(hosted),
                Some(Err(err)) => {
                    close_pool(&pool).await;
                    return Err(err.into());
                }
                None => {
                    close_pool(&pool).await;
                    info!("stopped");
                    return Ok(());
                }
            }
        }
    };

    let listener = TcpListener::bind(config.addr).await?;
    info!(addr = %listener.local_addr()?, "listening");

    let mut state = state(pool.clone(), config.audience, config.media_key);
    if let Some(hosted) = &hosted {
        state = with_hosted_media(state, hosted.media.clone());
    }
    let mut router = app(&registry, state.clone(), config.limits)?;
    let connection_limits = match &hosted {
        Some(hosted) => {
            router = mount_storage(router, hosted.router.clone());
            hosted.connection_limits
        }
        None => ws_storage_http::Limits::default(),
    };
    // In both configurations: with hosted storage off it still removes
    // expired grants.
    let renewal = tokio::spawn(renew_leases(state));

    let claim_lost = hosted
        .as_ref()
        .map(|hosted| Box::pin(hosted.claim_lost()) as ClaimLost);
    let end = serve_until(
        listener,
        router,
        &connection_limits,
        shutdown.clone(),
        config.shutdown_timeout,
        claim_lost,
    )
    .await;

    renewal.abort();
    if let Some(hosted) = hosted {
        hosted.shut_down(POOL_CLOSE_TIMEOUT).await;
    }
    close_pool(&pool).await;
    info!("stopped");
    match end {
        ServeEnd::Shutdown => Ok(()),
        ServeEnd::ClaimLost => Err(RunError::ClaimLost),
    }
}

/// Renews the media module's leases every
/// [`ws_media::RENEW_INTERVAL_SECS`], the first time at once, and removes
/// expired grants, also while hosted storage is off. Runs until aborted. A renewal that the abort cuts off rolls back; at worst the
/// provider accepted its lease, which keeps the objects no longer than
/// the lease the hub would have recorded.
async fn renew_leases(state: AppState) {
    let mut interval = tokio::time::interval(Duration::from_secs(ws_media::RENEW_INTERVAL_SECS));
    interval.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
    loop {
        interval.tick().await;
        match ws_media::renew_leases(&state).await {
            Ok(report) if report == ws_media::RenewReport::default() => {}
            Ok(report) => info!(?report, "media leases renewed"),
            Err(error) => warn!(%error, "renewing media leases failed"),
        }
    }
}

/// Closes the pool, waiting at most [`POOL_CLOSE_TIMEOUT`].
async fn close_pool(pool: &sqlx::PgPool) {
    if tokio::time::timeout(POOL_CLOSE_TIMEOUT, pool.close())
        .await
        .is_err()
    {
        warn!("database pool did not close in time");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every built-in top-level path segment is in [`RESERVED_NAMES`], so
    /// the list cannot fall behind the routes.
    #[test]
    fn reserved_names_cover_every_built_in_route() {
        let doc = openapi(&ModuleRegistry::new()).unwrap_or_else(|err| panic!("{err}"));
        let mut segments: Vec<String> = doc
            .paths
            .paths
            .keys()
            .map(|path| path.trim_start_matches('/').to_owned())
            .chain([OPENAPI_PATH.trim_start_matches('/').to_owned()])
            .collect();
        segments.sort_unstable();
        let mut reserved = RESERVED_NAMES.map(str::to_owned).to_vec();
        reserved.sort_unstable();
        assert_eq!(segments, reserved);
    }
}
