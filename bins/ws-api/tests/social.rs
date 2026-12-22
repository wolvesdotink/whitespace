//! The social module in the complete application, with the production
//! registry and the identity module's verifier: real signatures, the
//! middleware and the limits.

mod common;

use axum::http::StatusCode;
use common::Reply;
use common::devices::{Setup, hex, request};
use serde_json::json;
use sqlx::PgPool;

#[track_caller]
fn assert_refused(reply: &Reply, status: StatusCode, code: &str) {
    let problem = reply.assert_problem(status);
    assert_eq!(problem["code"], code, "{problem}");
    if status == StatusCode::UNAUTHORIZED {
        assert_eq!(reply.header("www-authenticate"), "Whitespace-Signature");
    }
}

fn accounts(reply: &Reply) -> Vec<String> {
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    reply.json()["accounts"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|entry| entry["account"].as_str().unwrap_or_default().to_owned())
        .collect()
}

#[sqlx::test(migrations = false)]
async fn signed_follows_build_the_callers_own_graph(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let quill = setup.device().await;
    let moss = setup.device().await;
    let (quill_id, moss_id) = (hex(quill.account.as_bytes()), hex(moss.account.as_bytes()));

    let reply = setup
        .call(&quill, "PUT", &format!("/social/following/{moss_id}"))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    assert_eq!(reply.json(), json!({"account": moss_id, "following": true}));
    assert_eq!(reply.header("cache-control"), "no-store");
    assert_eq!(reply.headers.get_all("cache-control").iter().count(), 1);

    let reply = setup.call(&quill, "GET", "/social/following").await;
    assert_eq!(accounts(&reply), std::slice::from_ref(&moss_id));
    assert_eq!(reply.header("cache-control"), "no-store");
    let reply = setup.call(&moss, "GET", "/social/followers").await;
    assert_eq!(accounts(&reply), std::slice::from_ref(&quill_id));
    let reply = setup.call(&moss, "GET", "/social/me").await;
    assert_eq!(
        reply.json(),
        json!({"following_count": 0, "follower_count": 1, "following_limit": 5000})
    );
    assert_eq!(reply.header("cache-control"), "no-store");

    // An id that no account has can be followed, and the answer is the
    // same as for an account that exists.
    let nobody = "77".repeat(16);
    let reply = setup
        .call(&quill, "PUT", &format!("/social/following/{nobody}"))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    assert_eq!(reply.json(), json!({"account": nobody, "following": true}));

    let reply = setup
        .call(&moss, "DELETE", &format!("/social/followers/{quill_id}"))
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{:?}", reply.body);
    assert_eq!(reply.header("cache-control"), "no-store");
    let reply = setup.call(&quill, "GET", "/social/following?limit=1").await;
    assert_eq!(accounts(&reply), [nobody]);
}

#[sqlx::test(migrations = false)]
async fn the_query_of_a_page_is_signed(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let quill = setup.device().await;
    for n in 0..3u8 {
        let other = format!("{n:02x}").repeat(16);
        let reply = setup
            .call(&quill, "PUT", &format!("/social/following/{other}"))
            .await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    }
    let reply = setup.call(&quill, "GET", "/social/following?limit=2").await;
    assert_eq!(accounts(&reply), ["02".repeat(16), "01".repeat(16)]);
    let cursor = reply.json()["next_cursor"]
        .as_str()
        .unwrap_or_else(|| panic!("no cursor"))
        .to_owned();
    let target = format!("/social/following?cursor={cursor}&limit=2");
    let reply = setup.call(&quill, "GET", &target).await;
    assert_eq!(accounts(&reply), ["00".repeat(16)]);

    // A signature over one query does not cover another.
    let signature = setup.sign(
        &quill,
        quill.account,
        "GET",
        "/social/following?limit=2",
        "",
    );
    let reply = setup
        .send(request(
            "GET",
            "/social/following?limit=1",
            String::new(),
            Some(&signature),
        ))
        .await;
    assert_refused(&reply, StatusCode::UNAUTHORIZED, "bad_signature");
    let reply = setup
        .call(&quill, "GET", "/social/following?limit=101")
        .await;
    assert_refused(&reply, StatusCode::BAD_REQUEST, "invalid_limit");
    assert_eq!(reply.header("cache-control"), "no-store");
}

#[sqlx::test(migrations = false)]
async fn signed_routes_refuse_unsigned_and_foreign_signatures(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let quill = setup.device().await;
    let moss = setup.device().await;
    let moss_id = hex(moss.account.as_bytes());
    let targets = [
        ("PUT", format!("/social/following/{moss_id}")),
        ("DELETE", format!("/social/following/{moss_id}")),
        ("GET", format!("/social/following/{moss_id}")),
        ("GET", "/social/following".to_owned()),
        ("GET", "/social/followers".to_owned()),
        ("DELETE", format!("/social/followers/{moss_id}")),
        ("GET", "/social/me".to_owned()),
        ("PUT", format!("/social/blocks/{moss_id}")),
        ("DELETE", format!("/social/blocks/{moss_id}")),
        ("GET", format!("/social/blocks/{moss_id}")),
        ("GET", "/social/blocks".to_owned()),
    ];
    for (method, target) in &targets {
        let reply = setup
            .send(request(method, target, String::new(), None))
            .await;
        assert_refused(&reply, StatusCode::UNAUTHORIZED, "missing_signature");
        assert_eq!(reply.header("cache-control"), "no-store");
        // Moss's key signs a request that names quill's account.
        let signature = setup.sign(&moss, quill.account, method, target, "");
        let reply = setup
            .send(request(method, target, String::new(), Some(&signature)))
            .await;
        assert_refused(&reply, StatusCode::UNAUTHORIZED, "wrong_signer");
    }
    let reply = setup.call(&quill, "GET", "/social/me").await;
    assert_eq!(reply.json()["following_count"], 0);
}

#[sqlx::test(migrations = false)]
async fn errors_from_outside_the_module_are_not_stored(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let quill = setup.device().await;
    let reply = setup
        .send(request("POST", "/social/me", String::new(), None))
        .await;
    reply.assert_problem(StatusCode::METHOD_NOT_ALLOWED);
    assert_eq!(reply.header("cache-control"), "no-store");
    let reply = setup.send(common::get("/social/following/a/b")).await;
    reply.assert_problem(StatusCode::NOT_FOUND);
    assert_eq!(reply.header("cache-control"), "no-store");
    // A body is refused by the module's own limit, before the signature.
    let reply = setup
        .send(setup.signed(&quill, "GET", "/social/me", "{}"))
        .await;
    reply.assert_problem(StatusCode::PAYLOAD_TOO_LARGE);
    assert_eq!(reply.header("cache-control"), "no-store");
}

/// Blocking with real signatures ends both follows and prevents the
/// blocked account from following the blocker.
#[sqlx::test(migrations = false)]
async fn signed_blocks_end_follows_and_prevent_new_ones(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let quill = setup.device().await;
    let moss = setup.device().await;
    let (quill_id, moss_id) = (hex(quill.account.as_bytes()), hex(moss.account.as_bytes()));

    // Both follow each other.
    let reply = setup
        .call(&quill, "PUT", &format!("/social/following/{moss_id}"))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    let reply = setup
        .call(&moss, "PUT", &format!("/social/following/{quill_id}"))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);

    // Quill blocks moss.
    let reply = setup
        .call(&quill, "PUT", &format!("/social/blocks/{moss_id}"))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    assert_eq!(reply.json(), json!({"account": moss_id, "blocked": true}));
    assert_eq!(reply.header("cache-control"), "no-store");

    // The block read shows the block.
    let reply = setup
        .call(&quill, "GET", &format!("/social/blocks/{moss_id}"))
        .await;
    assert_eq!(reply.json(), json!({"account": moss_id, "blocked": true}));
    assert_eq!(reply.header("cache-control"), "no-store");

    // Both follows are gone.
    let reply = setup.call(&quill, "GET", "/social/me").await;
    assert_eq!(reply.json()["following_count"], 0);
    assert_eq!(reply.json()["follower_count"], 0);

    // Moss cannot follow quill.
    let reply = setup
        .call(&moss, "PUT", &format!("/social/following/{quill_id}"))
        .await;
    assert_refused(&reply, StatusCode::CONFLICT, "follow_not_allowed");

    // The blocks list shows moss.
    let reply = setup.call(&quill, "GET", "/social/blocks").await;
    assert_eq!(accounts(&reply), std::slice::from_ref(&moss_id));

    // Quill lifts the block, and moss can follow again.
    let reply = setup
        .call(&quill, "DELETE", &format!("/social/blocks/{moss_id}"))
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{:?}", reply.body);
    let reply = setup
        .call(&moss, "PUT", &format!("/social/following/{quill_id}"))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
}

/// A path parameter that axum cannot extract, here one that is not UTF-8
/// once its percent escapes are decoded, gets the module's `malformed`,
/// and only after the signature check: an unsigned request or a refused
/// signature gets the same 401 as on any other path.
#[sqlx::test(migrations = false)]
async fn a_path_that_is_not_utf8_is_malformed_after_the_signature_check(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let quill = setup.device().await;
    let moss = setup.device().await;
    for (method, prefix) in [
        ("PUT", "/social/following"),
        ("DELETE", "/social/following"),
        ("GET", "/social/following"),
        ("DELETE", "/social/followers"),
        ("PUT", "/social/blocks"),
        ("DELETE", "/social/blocks"),
        ("GET", "/social/blocks"),
    ] {
        for bad in ["%FF", "%C3%28", &format!("{}%FF", "a".repeat(30))] {
            let target = format!("{prefix}/{bad}");
            let reply = setup.call(&quill, method, &target).await;
            assert_refused(&reply, StatusCode::BAD_REQUEST, "malformed");
            assert_eq!(reply.header("cache-control"), "no-store");
            let reply = setup
                .send(request(method, &target, String::new(), None))
                .await;
            assert_refused(&reply, StatusCode::UNAUTHORIZED, "missing_signature");
            let signature = setup.sign(&moss, quill.account, method, &target, "");
            let reply = setup
                .send(request(method, &target, String::new(), Some(&signature)))
                .await;
            assert_refused(&reply, StatusCode::UNAUTHORIZED, "wrong_signer");
        }
    }
    let reply = setup.call(&quill, "GET", "/social/me").await;
    assert_eq!(reply.json()["following_count"], 0);
}
