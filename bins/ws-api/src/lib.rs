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
//! with the audience, the key id of the hub root key. In the same way
//! [`state`] adds the identity module's [`IdentityDirectory`] as the key
//! directory and the key records, the social module's [`SocialGraph`], the
//! directory module's [`SignedDirectory`], and the hub media key. This is
//! the one place that connects the interfaces in ws-core with their
//! implementations, so no module depends on another.
//!
//! # Hub keys
//!
//! Before it serves, [`run`] starts the directory with [`load_hub_keys`],
//! which calls `SignedDirectory::start`: every certificate verifies under
//! the hub root key, and the media key, the directory key and, if
//! configured, the grant key each have a certificate for their role that
//! lets the hub sign at the hub clock. The start stores the clock reading
//! it decided at, also when it refuses. Otherwise the server does not
//! start, and the error names the key or the file and the reason. It logs
//! a warning for each key whose certificates end within 60 days.
//!
//! Startup loads the certificates already committed to the database when
//! it reads them, then adds the configured files. Omitting a file from a
//! sequential restart preserves its stored certificate. A successful
//! activation records the fingerprint of the process's hub key
//! configuration. Each fenced operation checks the active fingerprint,
//! and a mismatch at that check returns 503 `hub_key_unusable`.
//!
//! The certificates are read once. When one runs out while the server
//! runs, the hub stops signing with that key: a new publication outside
//! the media key's signing window returns 503 `hub_key_unusable` and
//! commits the hub clock reading, and so does a directory lookup that
//! needs a new answer, and each refusal logs an error that names the key.
//! A new certificate takes effect when the server starts again with it.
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
pub mod middleware;

use std::future::IntoFuture;
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::extract::DefaultBodyLimit;
use axum::response::IntoResponse;
use axum::routing::get;
use sqlx::PgPool;
use tokio::net::TcpListener;
use tower::ServiceBuilder;
use tower_http::limit::RequestBodyLimitLayer;
use tower_http::trace::{DefaultOnResponse, TraceLayer};
use tracing::{Level, info, warn};
use utoipa::openapi::OpenApi as OpenApiDocument;
use utoipa::openapi::security::{ApiKey, ApiKeyValue, SecurityScheme};
use utoipa::{Modify, OpenApi};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{AppState, KeyDirectory, ModuleRegistry, Problem, SIGNATURE_SECURITY_SCHEME};
use ws_crypto::VerifyingKey;
use ws_directory::{
    CertificateFile, DirectoryKey, KeyError, ProviderSetting, SignedDirectory, StartError,
    StartSettings,
};
use ws_identity::{IdentityDirectory, IdentityVerifier};
use ws_posts::HubMediaKey;
use ws_protocol::directory::HubKeyRole;
use ws_protocol::identity::Audience;
use ws_social::SocialGraph;

use crate::config::{Config, Limits};

/// How long the pool may take to close after the server stopped.
const POOL_CLOSE_TIMEOUT: Duration = Duration::from_secs(5);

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
            name = "directory",
            description = "The key directory: hub key certificates, key standings, root key \
                           statements and provider entries, each signed, so a verifier needs \
                           only the hub root key. See docs/protocol/directory.md.",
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
/// of signed requests for `audience`, the identity module's key directory
/// and key records, the social module's follow graph, the directory
/// module's signing directory, and the hub media key that signs
/// publication records.
pub fn state(
    pool: PgPool,
    audience: Audience,
    media_key: HubMediaKey,
    directory: SignedDirectory,
) -> AppState {
    AppState::new(pool)
        .with_request_verifier(IdentityVerifier::new(audience))
        .with_key_directory(IdentityDirectory::new())
        .with_key_records(IdentityDirectory::new())
        .with_follow_graph(SocialGraph::new())
        .with_hub_directory(directory)
        .with_extension(media_key)
}

/// The hub's keys as the settings give them, before they are checked.
#[derive(Debug)]
pub struct HubKeySettings {
    /// The hub root public key.
    pub root_key: VerifyingKey,
    /// The certificates the root key signed.
    pub certificates: Vec<CertificateFile>,
    /// The media key.
    pub media_key: HubMediaKey,
    /// The directory key.
    pub directory_key: DirectoryKey,
    /// The grant key, if configured.
    pub grant_key: Option<VerifyingKey>,
    /// The providers the directory answers for.
    pub providers: Vec<ProviderSetting>,
}

/// Checks the hub's keys and activates this process's hub key
/// configuration, see [`SignedDirectory::start`]: in one transaction it
/// reads the certificates already committed to the database, adds the
/// configured files, verifies the entire combined certificate set before
/// storing any new certificate, checks the keys at a reading of the hub
/// clock from `clock` and stores every reading it acts on, also when it
/// refuses.
/// Returns the media key with its signing window and the signing
/// directory.
///
/// Logs a warning for each working key whose window ends within
/// [`ws_directory::RENEWAL_MARGIN_SECS`].
///
/// # Errors
///
/// [`RunError::Database`] if the database fails, [`RunError::Clock`] if
/// the clock cannot be read, and [`RunError::Keys`] with the first problem
/// of the keys.
pub async fn load_hub_keys(
    pool: &PgPool,
    clock: &dyn KeyDirectory,
    settings: HubKeySettings,
) -> Result<(HubMediaKey, SignedDirectory), RunError> {
    let HubKeySettings {
        root_key,
        certificates,
        media_key,
        directory_key,
        grant_key,
        providers,
    } = settings;
    let mut working = vec![
        (HubKeyRole::Media, media_key.verifying_key().clone()),
        (HubKeyRole::Directory, directory_key.verifying_key().clone()),
    ];
    if let Some(grant) = grant_key {
        working.push((HubKeyRole::Grant, grant));
    }
    let start = StartSettings {
        root_key,
        certificates,
        working,
        directory_key,
        providers,
    };
    let (directory, now) =
        SignedDirectory::start(pool, clock, start)
            .await
            .map_err(|err| match err {
                StartError::Database(err) => RunError::Database(err),
                StartError::Clock(err) => RunError::Clock(err.to_string()),
                StartError::Keys(err) => RunError::Keys(err),
            })?;
    for warning in directory.keys().renewal_warnings(now) {
        warn!("{warning}");
    }
    let window = directory
        .keys()
        .window(&media_key.key_id())
        .ok_or(RunError::Keys(KeyError::Unusable {
            role: HubKeyRole::Media,
            key_id: media_key.key_id(),
            why: ws_directory::Unusable::NotConfigured,
        }))?;
    let media_key = media_key.with_signing_window(window.from, window.until);
    info!(media_key_until = window.until.as_secs(), "hub keys checked");
    Ok((media_key, directory))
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
    /// The hub's keys do not hold up.
    #[error("hub keys: {0}")]
    Keys(#[from] KeyError),
    /// The hub clock could not be read.
    #[error("hub clock: {0}")]
    Clock(String),
}

/// Runs the API server until SIGTERM or Ctrl-C.
///
/// Connects to the database, migrates it for the production registry,
/// checks the hub's keys with [`load_hub_keys`], then serves. Logs `listening` with the bound address once it accepts
/// connections.
///
/// A shutdown signal during startup stops the startup work at once, even
/// while migrating waits for another process's migration lock. The server
/// then closes the pool and returns `Ok`, as it does after serving.
///
/// On a shutdown signal while serving, the server stops accepting
/// connections and waits up to `config.shutdown_timeout` for in-flight
/// requests. Then it closes the pool, which takes at most 5 seconds. So
/// `run` returns at most `config.shutdown_timeout` plus 5 seconds after
/// the signal. The tasks of requests still running at the deadline keep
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

    let settings = HubKeySettings {
        root_key: config.root_key,
        certificates: config.certificates,
        media_key: config.media_key,
        directory_key: config.directory_key,
        grant_key: config.grant_key,
        providers: config.providers,
    };
    let (media_key, directory) =
        match load_hub_keys(&pool, &IdentityDirectory::new(), settings).await {
            Ok(checked) => checked,
            Err(err) => {
                close_pool(&pool).await;
                return Err(err);
            }
        };

    let listener = TcpListener::bind(config.addr).await?;
    info!(addr = %listener.local_addr()?, "listening");

    let app = app(
        &registry,
        state(pool.clone(), config.audience, media_key, directory),
        config.limits,
    )?;
    let server = axum::serve(listener, app)
        .with_graceful_shutdown(shutdown.clone().cancelled_owned())
        .into_future();
    let deadline = async {
        shutdown.cancelled().await;
        tokio::time::sleep(config.shutdown_timeout).await;
    };
    tokio::select! {
        result = server => result?,
        () = deadline => warn!(
            timeout_secs = config.shutdown_timeout.as_secs(),
            "in-flight requests did not finish in time and were dropped",
        ),
    }

    close_pool(&pool).await;
    info!("stopped");
    Ok(())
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
