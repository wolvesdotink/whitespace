//! Helpers shared by the ws-api integration tests.

#![allow(dead_code, reason = "each test target uses part of these helpers")]

pub mod comments;
pub mod devices;
pub mod hub;
pub mod images;
pub mod notifications;
pub mod organisations;
pub mod payments;
pub mod recordings;
pub mod relay;
pub mod reports;
pub mod scan;
pub mod staff;
pub mod storage;
pub mod stories;
pub mod template;

use std::sync::Mutex;

use axum::Json;
use axum::body::{Body, Bytes, to_bytes};
use axum::http::{HeaderMap, Request, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::get as get_route;
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use tower::ServiceExt;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_api::config::Limits;
use ws_core::{
    AppState, Dispatcher, DispatcherConfig, LimitClass, Module, ModuleRegistry, SignedRequest,
    limited,
};

/// The legal texts of the browser suite's hub.
pub const LEGAL_TEXTS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../apps/mobile/e2e/support/legal-texts"
);

/// A module that exists only in tests. Its routes exercise the limits and
/// the module mounting.
pub struct Probe;

impl Module for Probe {
    fn name(&self) -> &'static str {
        "probe"
    }

    fn routes(&self) -> OpenApiRouter<AppState> {
        OpenApiRouter::default()
            .routes(limited(LimitClass::PostRead, routes!(item)))
            .routes(limited(LimitClass::PostRead, routes!(echo)))
            .routes(limited(LimitClass::PostRead, routes!(create)))
            .routes(limited(LimitClass::PostRead, routes!(slow)))
            .routes(limited(LimitClass::ProfileWrite, routes!(signed)))
            // Not documented, so they stay out of the OpenAPI tests.
            .route("/gzip-error", get_route(gzip_error))
            .route("/endless-error", get_route(endless_error))
            .route("/cached", get_route(cached))
    }
}

/// A probe item.
#[derive(Debug, Serialize, Deserialize, ToSchema)]
pub struct Item {
    pub name: String,
}

/// Returns a fixed item.
#[utoipa::path(get, path = "/item", responses((status = 200, body = Item)))]
async fn item() -> Json<Item> {
    Json(Item {
        name: "probe".to_owned(),
    })
}

/// Returns the number of body bytes it read.
#[utoipa::path(post, path = "/echo", responses((status = 200, body = usize)))]
async fn echo(body: Bytes) -> String {
    body.len().to_string()
}

/// Accepts an item as JSON.
#[utoipa::path(post, path = "/items", request_body = Item, responses((status = 200, body = Item)))]
async fn create(Json(item): Json<Item>) -> Json<Item> {
    Json(item)
}

/// Never answers.
#[utoipa::path(get, path = "/slow", responses((status = 200)))]
async fn slow() {
    std::future::pending::<()>().await;
}

/// Every body the signed probe handler received. Tests run in parallel,
/// so each test looks only for its own bodies.
pub static SIGNED_BODIES: Mutex<Vec<Vec<u8>>> = Mutex::new(Vec::new());

/// Whether the signed probe handler ever received `body`.
pub fn signed_handler_saw(body: &[u8]) -> bool {
    SIGNED_BODIES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .iter()
        .any(|seen| seen == body)
}

/// Echoes the verified caller, the body the signature covers and the query
/// pairs it covers, each name and value in hex.
#[utoipa::path(
    post,
    path = "/signed",
    security(("whitespace_signature" = [])),
    responses((status = 200, body = Object)),
)]
async fn signed(signed: SignedRequest) -> Json<serde_json::Value> {
    SIGNED_BODIES
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(signed.body().to_vec());
    let caller = signed.caller();
    let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
    let query: Vec<[String; 2]> = signed
        .query_pairs()
        .iter()
        .map(|(name, value)| [hex(name), hex(value)])
        .collect();
    Json(serde_json::json!({
        "account": format!("{:?}", caller.account()),
        "key_id": format!("{:?}", caller.key_id()),
        "body": String::from_utf8_lossy(signed.body()),
        "query": query,
    }))
}

/// A 400 whose plain-text body claims to be gzip and carries digests, with
/// an `Allow` header.
async fn gzip_error() -> Response {
    (
        StatusCode::BAD_REQUEST,
        [
            (header::CONTENT_ENCODING, "gzip"),
            (header::ALLOW, "GET"),
            (header::CONTENT_TYPE, "text/plain"),
            (header::HeaderName::from_static("digest"), "sha-256=old"),
            (
                header::HeaderName::from_static("content-digest"),
                "sha-256=:old:",
            ),
            (
                header::HeaderName::from_static("repr-digest"),
                "sha-256=:old:",
            ),
        ],
        "internal: connection to replica-3 refused",
    )
        .into_response()
}

/// A 200 that chooses its own caching.
async fn cached() -> Response {
    ([(header::CACHE_CONTROL, "public, max-age=5")], "cached").into_response()
}

/// A 400 with a plain-text body that never ends.
async fn endless_error() -> Response {
    let body = futures_util::stream::pending::<Result<Bytes, std::io::Error>>();
    (
        StatusCode::BAD_REQUEST,
        [(header::CONTENT_TYPE, "text/plain")],
        Body::from_stream(body),
    )
        .into_response()
}

pub fn registry() -> ModuleRegistry {
    let mut registry = ModuleRegistry::new();
    registry
        .register(Probe)
        .unwrap_or_else(|err| panic!("{err}"));
    registry
}

/// The probe module together with the identity module.
pub fn registry_with_identity() -> ModuleRegistry {
    let mut registry = ModuleRegistry::new();
    registry
        .register(ws_identity::Identity::new())
        .and_then(|r| r.register(Probe))
        .unwrap_or_else(|err| panic!("{err}"));
    registry
}

pub fn app(pool: PgPool, limits: Limits) -> axum::Router {
    ws_api::app(&registry(), AppState::new(pool), limits).unwrap_or_else(|err| panic!("{err}"))
}

/// A response with its body read.
pub struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Bytes,
}

impl Reply {
    pub fn json(&self) -> serde_json::Value {
        serde_json::from_slice(&self.body)
            .unwrap_or_else(|err| panic!("body is not JSON ({err}): {:?}", self.body))
    }

    pub fn header(&self, name: &str) -> &str {
        self.headers
            .get(name)
            .unwrap_or_else(|| panic!("no {name} header"))
            .to_str()
            .unwrap_or_else(|err| panic!("{name}: {err}"))
    }

    /// Asserts a problem details response with this status and returns it.
    pub fn assert_problem(&self, status: StatusCode) -> serde_json::Value {
        assert_eq!(self.status, status, "body: {:?}", self.body);
        assert_eq!(self.header("content-type"), "application/problem+json");
        let problem = self.json();
        assert_eq!(problem["type"], "about:blank");
        assert_eq!(problem["status"], status.as_u16());
        assert_eq!(
            problem["title"],
            status.canonical_reason().unwrap_or_default()
        );
        problem
    }
}

pub async fn send(app: &axum::Router, request: Request<Body>) -> Reply {
    let response: Response = app
        .clone()
        .oneshot(request)
        .await
        .unwrap_or_else(|err| match err {});
    let (parts, body) = response.into_parts();
    let body = to_bytes(body, usize::MAX)
        .await
        .unwrap_or_else(|err| panic!("reading the body: {err}"));
    Reply {
        status: parts.status,
        headers: parts.headers,
        body,
    }
}

pub fn get(uri: &str) -> Request<Body> {
    Request::get(uri)
        .body(Body::empty())
        .unwrap_or_else(|err| panic!("{err}"))
}

/// Delivers every pending event to the handlers of the complete application.
pub async fn run_outbox(pool: &PgPool) {
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    let dispatcher = Dispatcher::new(
        ws_app::handler_state(pool.clone()),
        &registry,
        DispatcherConfig::default(),
    )
    .unwrap_or_else(|err| panic!("{err}"));
    dispatcher
        .run_until_idle()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
}

/// The URL of the database `sqlx::test` created for this test.
pub fn database_url(pool: &sqlx::PgPool) -> String {
    let base = std::env::var("DATABASE_URL").unwrap_or_else(|err| panic!("DATABASE_URL: {err}"));
    let database = pool
        .connect_options()
        .get_database()
        .unwrap_or_else(|| panic!("the test pool has no database name"))
        .to_owned();
    // Keeps query options such as `sslmode`. The database name is the last
    // path segment before the query.
    let (location, query) = match base.split_once('?') {
        Some((location, query)) => (location, format!("?{query}")),
        None => (base.as_str(), String::new()),
    };
    let (server, _) = location
        .rsplit_once('/')
        .unwrap_or_else(|| panic!("DATABASE_URL has no database name"));
    format!("{server}/{database}{query}")
}

/// Runs `first` up to its write to `table`, which the test holds, then
/// `second` until it waits too, and lets both finish.
pub async fn while_under_way<A, B>(
    pool: &PgPool,
    table: &str,
    first: impl Future<Output = A>,
    second: impl Future<Output = B>,
) -> (A, B) {
    let mut held = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    let lock = sqlx::AssertSqlSafe(format!("LOCK TABLE {table} IN EXCLUSIVE MODE"));
    let locked = sqlx::query(lock).execute(&mut *held).await;
    locked.unwrap_or_else(|err| panic!("{err}"));
    let mut first = std::pin::pin!(first);
    tokio::select! {
        _ = &mut first => panic!("the first ended before its write to {table}"),
        () = lock_waiters(pool, 1) => {}
    }
    let release = async {
        lock_waiters(pool, 2).await;
        held.commit().await.unwrap_or_else(|err| panic!("{err}"));
    };
    let (first, second, ()) = tokio::join!(first, second, release);
    (first, second)
}

/// Waits until `count` backends in this test's database wait for a lock.
pub async fn lock_waiters(pool: &PgPool, count: i64) {
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
    loop {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(DISTINCT l.pid) FROM pg_locks l
             JOIN pg_stat_activity a ON a.pid = l.pid
             WHERE a.datname = current_database() AND NOT l.granted",
        )
        .fetch_one(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        if waiting >= count {
            return;
        }
        assert!(std::time::Instant::now() < deadline, "{waiting} waited");
        tokio::time::sleep(std::time::Duration::from_millis(5)).await;
    }
}
