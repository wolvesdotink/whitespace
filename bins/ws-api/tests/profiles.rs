//! The profiles module in the complete application, with the production
//! registry and the identity module's verifier: real signatures, the
//! middleware and the limits.

use crate::common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::Reply;
use common::devices::{Setup, hex, request};
use serde_json::json;
use sqlx::PgPool;
use ws_api::config::Limits;

#[track_caller]
fn assert_refused(reply: &Reply, status: StatusCode, code: &str) {
    let problem = reply.assert_problem(status);
    assert_eq!(problem["code"], code, "{problem}");
    if status == StatusCode::UNAUTHORIZED {
        assert_eq!(reply.header("www-authenticate"), "Whitespace-Signature");
    }
}

fn profile(handle: &str) -> String {
    json!({"handle": handle, "display_name": "Quill Fern"}).to_string()
}

#[sqlx::test(migrations = false)]
async fn a_signed_put_creates_a_profile_that_anyone_can_read(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let quill = setup.device().await;
    let reply = setup
        .send(setup.signed(&quill, "PUT", "/profiles/me", &profile("Quill.Fern")))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    assert_eq!(reply.json()["account"], hex(quill.account.as_bytes()));
    assert_eq!(reply.header("cache-control"), "no-store");

    let reply = setup.send(common::get("/profiles/quill.fern")).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_eq!(reply.header("cache-control"), "public, no-cache");
    assert_eq!(reply.json()["handle"], "quill.fern");

    let reply = setup
        .send(setup.signed(&quill, "GET", "/profiles/me", ""))
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_eq!(reply.json()["handle"], "quill.fern");
}

#[sqlx::test(migrations = false)]
async fn signed_routes_refuse_unsigned_and_foreign_signatures(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let quill = setup.device().await;
    let moss = setup.device().await;
    let reply = setup
        .send(setup.signed(&quill, "PUT", "/profiles/me", &profile("quill.fern")))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);

    for method in ["PUT", "GET", "DELETE"] {
        let reply = setup
            .send(request(method, "/profiles/me", profile("moss.lark"), None))
            .await;
        assert_refused(&reply, StatusCode::UNAUTHORIZED, "missing_signature");
    }

    // Moss's key signs a request that names quill's account: the key does
    // not act for that account.
    for method in ["PUT", "DELETE"] {
        let body = if method == "PUT" {
            profile("moss.lark")
        } else {
            String::new()
        };
        let signature = setup.sign(&moss, quill.account, method, "/profiles/me", &body);
        let reply = setup
            .send(request(method, "/profiles/me", body, Some(&signature)))
            .await;
        assert_refused(&reply, StatusCode::UNAUTHORIZED, "wrong_signer");
    }
    // A signature over another body.
    let signature = setup.sign(
        &quill,
        quill.account,
        "PUT",
        "/profiles/me",
        &profile("other"),
    );
    let reply = setup
        .send(request(
            "PUT",
            "/profiles/me",
            profile("moss.lark"),
            Some(&signature),
        ))
        .await;
    assert_refused(&reply, StatusCode::UNAUTHORIZED, "bad_signature");

    // Quill's profile is as it was.
    let reply = setup.send(common::get("/profiles/quill.fern")).await;
    assert_eq!(reply.status, StatusCode::OK);
    setup
        .send(common::get("/profiles/moss.lark"))
        .await
        .assert_problem(StatusCode::NOT_FOUND);

    // Moss's own signature changes moss's profile only.
    let reply = setup
        .send(setup.signed(&moss, "PUT", "/profiles/me", &profile("moss.lark")))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    assert_eq!(reply.json()["account"], hex(moss.account.as_bytes()));
    let reply = setup.send(common::get("/profiles/quill.fern")).await;
    assert_eq!(reply.json()["account"], hex(quill.account.as_bytes()));
}

#[sqlx::test(migrations = false)]
async fn a_replayed_write_is_refused(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let quill = setup.device().await;
    let body = profile("quill.fern");
    let signature = setup.sign(&quill, quill.account, "PUT", "/profiles/me", &body);
    let first = setup
        .send(request(
            "PUT",
            "/profiles/me",
            body.clone(),
            Some(&signature),
        ))
        .await;
    assert_eq!(first.status, StatusCode::CREATED, "{:?}", first.body);
    let again = setup
        .send(request("PUT", "/profiles/me", body, Some(&signature)))
        .await;
    assert_refused(&again, StatusCode::UNAUTHORIZED, "replayed");
}

#[sqlx::test(migrations = false)]
async fn the_module_body_limit_is_below_the_server_limit(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let quill = setup.device().await;
    let core = profile("quill.fern");
    let padded = |len: usize| format!("{}{core}", " ".repeat(len - core.len()));
    assert!(ws_profiles::BODY_LIMIT_BYTES < Limits::default().body_limit);

    let body = padded(ws_profiles::BODY_LIMIT_BYTES + 1);
    let reply = setup
        .send(setup.signed(&quill, "PUT", "/profiles/me", &body))
        .await;
    reply.assert_problem(StatusCode::PAYLOAD_TOO_LARGE);

    let body = padded(ws_profiles::BODY_LIMIT_BYTES);
    let reply = setup
        .send(setup.signed(&quill, "PUT", "/profiles/me", &body))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
}

#[sqlx::test(migrations = false)]
async fn errors_from_outside_the_module_are_not_stored(pool: PgPool) {
    let limits = Limits {
        body_limit: 1024,
        ..Limits::default()
    };
    let setup = Setup::start_with(pool, limits).await;
    // Over the server's limit: refused before the module and its cache
    // layer see the request.
    let too_large = Request::put("/profiles/me")
        .header("content-type", "application/json")
        .header("content-length", "2048")
        .body(Body::from(vec![b' '; 2048]))
        .unwrap_or_else(|err| panic!("{err}"));
    let reply = setup.send(too_large).await;
    reply.assert_problem(StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(reply.header("cache-control"), "no-store");
    // A wrong method and an unknown path under the module.
    let reply = setup
        .send(request("POST", "/profiles/me", "{}".to_owned(), None))
        .await;
    reply.assert_problem(StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(reply.header("cache-control"), "no-store");
    let reply = setup.send(common::get("/profiles/by-account/a/b")).await;
    reply.assert_problem(StatusCode::NOT_FOUND);
    assert_eq!(reply.header("cache-control"), "no-store");
}

#[sqlx::test(migrations = false)]
async fn public_reads_keep_their_cache_policy(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let quill = setup.device().await;
    let reply = setup
        .send(setup.signed(&quill, "PUT", "/profiles/me", &profile("quill.fern")))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    for path in [
        "/profiles/quill.fern".to_owned(),
        "/profiles/nobody.here".to_owned(),
        format!("/profiles/by-account/{}", hex(quill.account.as_bytes())),
        "/profiles/by-account/not-hex".to_owned(),
        // Not UTF-8 once decoded: the module answers, not the extractor.
        "/profiles/%FF".to_owned(),
        "/profiles/by-account/%FF".to_owned(),
    ] {
        let reply = setup.send(common::get(&path)).await;
        let expected = if reply.status == StatusCode::OK {
            "public, no-cache"
        } else {
            "public, max-age=60"
        };
        assert_eq!(reply.header("cache-control"), expected, "{path}");
        assert_eq!(
            reply.headers.get_all("cache-control").iter().count(),
            1,
            "{path}"
        );
    }
}

#[sqlx::test(migrations = false)]
async fn the_search_route_works_through_the_hub(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let quill = setup.device().await;
    let reply = setup
        .send(setup.signed(&quill, "PUT", "/profiles/me", &profile("quill.fern")))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);

    let reply = setup.send(common::get("/profiles/search?q=quill")).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    let body = reply.json();
    let profiles = body["profiles"].as_array().expect("profiles array");
    assert_eq!(profiles.len(), 1);
    assert_eq!(profiles[0]["handle"], "quill.fern");
    assert_eq!(profiles[0]["display_name"], "Quill Fern");
    assert!(body["rule"].is_string());
    assert_eq!(reply.header("cache-control"), "public, no-cache");

    // A query too short is refused.
    let reply = setup.send(common::get("/profiles/search?q=q")).await;
    assert_refused(&reply, StatusCode::BAD_REQUEST, "query_too_short");
}

#[sqlx::test(migrations = false)]
async fn other_methods_get_a_problem_with_allow(pool: PgPool) {
    let setup = Setup::start(pool).await;
    for (method, path) in [("POST", "/profiles/me"), ("PUT", "/profiles/quill.fern")] {
        let reply = setup
            .send(request(method, path, "{}".to_owned(), None))
            .await;
        reply.assert_problem(StatusCode::METHOD_NOT_ALLOWED);
        assert!(reply.header("allow").contains("GET"), "{method} {path}");
    }
}
