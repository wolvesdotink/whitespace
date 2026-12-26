//! Router-level tests: the full application, one request at a time, with a
//! real database from `sqlx::test`.

use crate::common;

use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::{app, get, send};
use sqlx::PgPool;
use uuid::Uuid;
use ws_api::config::Limits;

#[sqlx::test(migrations = false)]
async fn healthz_answers_ok(pool: PgPool) {
    let reply = send(&app(pool, Limits::default()), get("/healthz")).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json(), serde_json::json!({"status": "ok"}));
}

#[sqlx::test(migrations = false)]
async fn readyz_answers_ok_when_the_database_does(pool: PgPool) {
    let reply = send(&app(pool, Limits::default()), get("/readyz")).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json(), serde_json::json!({"status": "ok"}));
}

#[sqlx::test(migrations = false)]
async fn readyz_fails_with_problem_details_when_the_database_does_not(pool: PgPool) {
    let app = app(pool.clone(), Limits::default());
    pool.close().await;

    let reply = send(&app, get("/readyz")).await;
    let problem = reply.assert_problem(StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(problem["detail"], "The database is not reachable.");

    // Liveness does not depend on the database.
    assert_eq!(send(&app, get("/healthz")).await.status, StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn unknown_routes_get_problem_details(pool: PgPool) {
    let app = app(pool, Limits::default());
    for path in ["/nowhere", "/probe/nowhere", "/item", "/"] {
        let reply = send(&app, get(path)).await;
        let problem = reply.assert_problem(StatusCode::NOT_FOUND);
        assert_eq!(problem.get("detail"), None, "{path}");
    }
}

#[sqlx::test(migrations = false)]
async fn wrong_methods_get_problem_details(pool: PgPool) {
    let request = Request::delete("/healthz").body(Body::empty()).unwrap();
    let reply = send(&app(pool, Limits::default()), request).await;
    reply.assert_problem(StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(reply.header("allow"), "GET,HEAD");
}

#[sqlx::test(migrations = false)]
async fn rejected_input_gets_problem_details_without_the_old_body(pool: PgPool) {
    let request = Request::post("/probe/items")
        .header("content-type", "application/json")
        .body(Body::from(r#"{"name": 1}"#))
        .unwrap();
    let reply = send(&app(pool, Limits::default()), request).await;
    let problem = reply.assert_problem(StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(problem.get("detail"), None, "{problem}");
}

#[sqlx::test(migrations = false)]
async fn replaced_error_bodies_lose_their_representation_headers(pool: PgPool) {
    let reply = send(&app(pool, Limits::default()), get("/probe/gzip-error")).await;
    let problem = reply.assert_problem(StatusCode::BAD_REQUEST);
    assert_eq!(problem.get("detail"), None, "{problem}");
    for name in [
        "content-encoding",
        "digest",
        "content-digest",
        "repr-digest",
    ] {
        assert!(
            !reply.headers.contains_key(name),
            "{name} was kept: {:?}",
            reply.headers
        );
    }
    assert_eq!(reply.header("allow"), "GET");
    assert!(reply.headers.contains_key("x-request-id"));
}

#[sqlx::test(migrations = false)]
async fn error_bodies_that_never_end_are_not_read(pool: PgPool) {
    let app = app(pool, Limits::default());
    let reply = tokio::time::timeout(
        Duration::from_secs(10),
        send(&app, get("/probe/endless-error")),
    )
    .await
    .unwrap_or_else(|_| panic!("the response did not finish"));
    reply.assert_problem(StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn a_module_named_like_a_built_in_route_is_an_error() {
    struct Healthz;
    impl ws_core::Module for Healthz {
        fn name(&self) -> &'static str {
            "healthz"
        }
        fn routes(&self) -> utoipa_axum::router::OpenApiRouter<ws_core::AppState> {
            utoipa_axum::router::OpenApiRouter::new().route("/", axum::routing::get(|| async {}))
        }
    }
    let mut registry = ws_core::ModuleRegistry::new();
    registry
        .register(Healthz)
        .unwrap_or_else(|err| panic!("{err}"));
    let pool = sqlx::PgPool::connect_lazy("postgres://localhost/unused")
        .unwrap_or_else(|err| panic!("{err}"));
    let result = ws_api::app(&registry, ws_core::AppState::new(pool), Limits::default());
    let err = result.err().map(|err| err.to_string());
    assert_eq!(
        err.as_deref(),
        Some("module name \"healthz\" is reserved for a built-in route")
    );
}

#[sqlx::test(migrations = false)]
async fn module_routes_mount_under_the_module_name(pool: PgPool) {
    let app = app(pool, Limits::default());
    let reply = send(&app, get("/probe/item")).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.json(), serde_json::json!({"name": "probe"}));
}

#[sqlx::test(migrations = false)]
async fn generates_a_request_id_and_echoes_it(pool: PgPool) {
    let app = app(pool, Limits::default());
    let first = send(&app, get("/healthz")).await;
    let second = send(&app, get("/nowhere")).await;

    let first = Uuid::parse_str(first.header("x-request-id")).unwrap();
    let second = Uuid::parse_str(second.header("x-request-id")).unwrap();
    assert_eq!(first.get_version_num(), 7);
    assert_ne!(first, second);
}

#[sqlx::test(migrations = false)]
async fn keeps_a_valid_incoming_request_id(pool: PgPool) {
    let request = Request::get("/healthz")
        .header("x-request-id", "edge-7f3a.42_x")
        .body(Body::empty())
        .unwrap();
    let reply = send(&app(pool, Limits::default()), request).await;
    assert_eq!(reply.header("x-request-id"), "edge-7f3a.42_x");
}

#[sqlx::test(migrations = false)]
async fn replaces_a_hostile_or_oversized_request_id(pool: PgPool) {
    let app = app(pool, Limits::default());
    let long = "a".repeat(65);
    for hostile in ["evil\" injected=\"1", "a b", "<script>", "", long.as_str()] {
        let request = Request::get("/healthz")
            .header("x-request-id", hostile)
            .body(Body::empty())
            .unwrap();
        let reply = send(&app, request).await;
        let id = reply.header("x-request-id");
        assert!(Uuid::parse_str(id).is_ok(), "{hostile:?} became {id:?}");
    }
}

fn small_body_limit() -> Limits {
    Limits {
        body_limit: 16,
        ..Limits::default()
    }
}

#[sqlx::test(migrations = false)]
async fn accepts_a_body_at_the_limit(pool: PgPool) {
    let request = Request::post("/probe/echo")
        .body(Body::from(vec![b'x'; 16]))
        .unwrap();
    let reply = send(&app(pool, small_body_limit()), request).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.body, "16");
}

#[sqlx::test(migrations = false)]
async fn rejects_a_declared_body_over_the_limit(pool: PgPool) {
    let request = Request::post("/probe/echo")
        .header("content-length", "17")
        .body(Body::from(vec![b'x'; 17]))
        .unwrap();
    let reply = send(&app(pool, small_body_limit()), request).await;
    reply.assert_problem(StatusCode::PAYLOAD_TOO_LARGE);
    assert!(reply.headers.contains_key("x-request-id"));
}

#[sqlx::test(migrations = false)]
async fn rejects_a_streamed_body_over_the_limit(pool: PgPool) {
    // No content-length, so the limit applies while the body is read.
    let request = Request::post("/probe/echo")
        .body(Body::from(vec![b'x'; 17]))
        .unwrap();
    let reply = send(&app(pool, small_body_limit()), request).await;
    reply.assert_problem(StatusCode::PAYLOAD_TOO_LARGE);
}

#[sqlx::test(migrations = false)]
async fn cancels_a_request_at_the_timeout(pool: PgPool) {
    let limits = Limits {
        request_timeout: Duration::from_millis(50),
        ..Limits::default()
    };
    let app = app(pool, limits);

    let reply = send(&app, get("/probe/slow")).await;
    let problem = reply.assert_problem(StatusCode::SERVICE_UNAVAILABLE);
    assert_eq!(
        problem["detail"],
        "The request took too long and was cancelled."
    );
    assert!(reply.headers.contains_key("x-request-id"));

    // Fast requests are not affected.
    assert_eq!(send(&app, get("/healthz")).await.status, StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn responses_without_their_own_cache_policy_are_not_stored(pool: PgPool) {
    let quick = Limits {
        body_limit: 16,
        request_timeout: Duration::from_millis(50),
        ..Limits::default()
    };
    let app = app(pool, quick);
    let too_large = Request::post("/probe/echo")
        .header("content-length", "17")
        .body(Body::from(vec![b'x'; 17]))
        .unwrap();
    let wrong_method = Request::delete("/healthz").body(Body::empty()).unwrap();
    for (request, status) in [
        (get("/nowhere"), StatusCode::NOT_FOUND),
        (wrong_method, StatusCode::METHOD_NOT_ALLOWED),
        (too_large, StatusCode::PAYLOAD_TOO_LARGE),
        (get("/probe/slow"), StatusCode::SERVICE_UNAVAILABLE),
        (get("/probe/gzip-error"), StatusCode::BAD_REQUEST),
        (get("/healthz"), StatusCode::OK),
        (get("/openapi.json"), StatusCode::OK),
    ] {
        let path = request.uri().to_string();
        let reply = send(&app, request).await;
        assert_eq!(reply.status, status, "{path}");
        assert_eq!(reply.header("cache-control"), "no-store", "{path}");
        assert_eq!(
            reply.headers.get_all("cache-control").iter().count(),
            1,
            "{path}"
        );
    }
}

#[sqlx::test(migrations = false)]
async fn a_route_keeps_its_own_cache_policy(pool: PgPool) {
    let reply = send(&app(pool, Limits::default()), get("/probe/cached")).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.header("cache-control"), "public, max-age=5");
    assert_eq!(reply.headers.get_all("cache-control").iter().count(), 1);
}

#[sqlx::test(migrations = false)]
async fn every_answer_reserves_mining_and_robots_txt_names_only_training(pool: PgPool) {
    let app = app(pool, Limits::default());
    for path in ["/healthz", "/nowhere", "/robots.txt"] {
        let reply = send(&app, get(path)).await;
        assert_eq!(reply.header("tdm-reservation"), "1", "{path}");
    }
    let reply = send(&app, get("/robots.txt")).await;
    assert_eq!(reply.header("content-type"), "text/plain; charset=utf-8");
    let text = String::from_utf8_lossy(&reply.body);
    for name in ["__usage_ai-training", "GPTBot", "ClaudeBot"] {
        assert!(text.contains(&format!("User-agent: {name}\n")), "{text}");
    }
    assert!(!text.contains("User-agent: *"), "{text}");
}

#[sqlx::test(migrations = false)]
async fn serves_the_openapi_document(pool: PgPool) {
    let reply = send(&app(pool, Limits::default()), get("/openapi.json")).await;
    assert_eq!(reply.status, StatusCode::OK);
    assert_eq!(reply.header("content-type"), "application/json");
    let served = reply.json();
    let generated = serde_json::to_value(ws_api::openapi(&common::registry()).unwrap()).unwrap();
    assert_eq!(served, generated);
}
