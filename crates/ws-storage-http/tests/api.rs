//! The endpoints of the binding through tower: the description, uploads,
//! downloads with ranges and preconditions, leases, CORS, and the answers
//! before restart recovery.

#![cfg(unix)]

use crate::common;

use axum::body::Body;
use axum::http::{Method, Request, StatusCode, header};
use common::*;
use sqlx::PgPool;
use ws_protocol::ProviderId;
use ws_protocol::http::{LeaseBatch, LeaseBatchAnswer, LeaseResult, ProviderDescription};
use ws_protocol::{ContentId, ObjectState};

#[sqlx::test(migrations = false)]
async fn the_description_names_the_provider_and_its_limits(pool: PgPool) {
    let f = fixture(pool).await;
    let mut limits = limits();
    limits.max_object_size = 1 << 20;
    limits.max_lease_batch = 4;
    let router = api(&f, limits).router();
    let answer = call(&router, get("/provider")).await;
    assert_eq!(answer.status, StatusCode::OK);
    assert_eq!(
        answer.header(header::CONTENT_TYPE),
        Some("application/vnd.whitespace.provider-description")
    );
    assert_eq!(answer.header(header::CACHE_CONTROL), Some("max-age=300"));
    assert_eq!(
        answer.header(header::ACCESS_CONTROL_ALLOW_ORIGIN),
        Some("*")
    );
    let description = ProviderDescription::from_bytes(&answer.body).unwrap();
    assert_eq!(description.provider(), f.provider_id);
    assert_eq!(description.versions(), &[1]);
    assert_eq!(description.max_object_size(), 1 << 20);
    assert_eq!(description.max_lease_batch(), 4);

    let head = call(&router, request(Method::HEAD, "/provider")).await;
    assert_eq!(head.status, StatusCode::OK);
    assert!(head.body.is_empty());
    assert_eq!(
        head.header(header::CONTENT_LENGTH).unwrap(),
        answer.body.len().to_string()
    );
}

#[sqlx::test(migrations = false)]
async fn an_upload_then_a_download(pool: PgPool) {
    let f = fixture(pool).await;
    let router = api(&f, limits()).router();
    let bytes = object(1, 5000);
    let grant = f.grant(&bytes);
    let answer = call(&router, upload_request(&grant, bytes.clone())).await;
    assert_eq!(answer.status, StatusCode::NO_CONTENT, "{answer:?}");
    assert_eq!(
        answer.header(header::ACCESS_CONTROL_ALLOW_ORIGIN),
        Some("*")
    );
    assert_eq!(
        answer.header(header::ACCESS_CONTROL_EXPOSE_HEADERS),
        Some("Retry-After")
    );

    let id = ContentId::of(&bytes);
    let answer = call(&router, get(&object_path(id))).await;
    assert_eq!(answer.status, StatusCode::OK);
    assert_eq!(answer.body, bytes);
    assert!(!answer.cut);
    let etag = format!("\"{}\"", id.to_text());
    for (name, value) in [
        ("content-length", "5000"),
        ("content-type", "image/jpeg"),
        ("etag", etag.as_str()),
        ("accept-ranges", "bytes"),
        ("cache-control", "no-store"),
        ("x-content-type-options", "nosniff"),
        ("content-security-policy", "sandbox; default-src 'none'"),
        ("access-control-allow-origin", "*"),
        (
            "access-control-expose-headers",
            "Content-Range, Accept-Ranges, ETag, Retry-After",
        ),
        ("cross-origin-resource-policy", "cross-origin"),
        ("tdm-reservation", "1"),
    ] {
        assert_eq!(answer.header(name), Some(value), "{name}");
    }

    // HEAD answers as a GET without a range would, without a body.
    let head = call(
        &router,
        Request::head(object_path(id))
            .header(header::RANGE, "bytes=0-9")
            .body(Body::empty())
            .unwrap(),
    )
    .await;
    assert_eq!(head.status, StatusCode::OK);
    assert!(head.body.is_empty());
    assert_eq!(head.header("content-length"), Some("5000"));
    assert_eq!(head.header("etag"), Some(etag.as_str()));

    // The same grant again: its id has a record.
    call(&router, upload_request(&grant, bytes))
        .await
        .expect(409, "grant_in_use");
}

#[sqlx::test(migrations = false)]
async fn ranges(pool: PgPool) {
    let f = fixture(pool).await;
    let router = api(&f, limits()).router();
    let bytes = object(2, 1000);
    let id = f.put(&bytes).await;

    let cases: &[(&str, u16, Option<&str>, std::ops::Range<usize>)] = &[
        ("bytes=0-9", 206, Some("bytes 0-9/1000"), 0..10),
        ("bytes=990-", 206, Some("bytes 990-999/1000"), 990..1000),
        ("bytes=-5", 206, Some("bytes 995-999/1000"), 995..1000),
        // A range that covers the whole object is still a range that is
        // honoured. The binding names no answer for it, and section 8.3
        // answers "206 for a range", as RFC 9110 section 14.2 recommends.
        ("bytes=-5000", 206, Some("bytes 0-999/1000"), 0..1000),
        ("bytes=0-", 206, Some("bytes 0-999/1000"), 0..1000),
        (
            "bytes=500-99999",
            206,
            Some("bytes 500-999/1000"),
            500..1000,
        ),
        // More than one range, or a header that does not parse: the whole
        // object.
        ("bytes=0-1,5-6", 200, None, 0..1000),
        ("bytes=9-3", 200, None, 0..1000),
        ("items=0-1", 200, None, 0..1000),
    ];
    for (range, status, content_range, expected) in cases {
        let answer = call(&router, get_range(id, range)).await;
        assert_eq!(answer.status.as_u16(), *status, "{range}");
        assert_eq!(
            answer.header(header::CONTENT_RANGE),
            *content_range,
            "{range}"
        );
        assert_eq!(answer.body, bytes[expected.clone()], "{range}");
        assert_eq!(
            answer.header(header::CONTENT_LENGTH).unwrap(),
            expected.len().to_string()
        );
    }
    for range in ["bytes=1000-", "bytes=1000-2000", "bytes=-0"] {
        let answer = call(&router, get_range(id, range)).await;
        answer.expect(416, "range_not_satisfiable");
        assert_eq!(answer.header(header::CONTENT_RANGE), Some("bytes */1000"));
        assert_eq!(answer.header(header::CACHE_CONTROL), Some("no-store"));
    }
}

#[sqlx::test(migrations = false)]
async fn conditional_requests(pool: PgPool) {
    let f = fixture(pool).await;
    let router = api(&f, limits()).router();
    let bytes = object(3, 100);
    let id = f.put(&bytes).await;
    let etag = format!("\"{}\"", id.to_text());
    let with = |name: header::HeaderName, value: &str, range: Option<&str>| {
        let mut request = Request::get(object_path(id)).header(name, value);
        if let Some(range) = range {
            request = request.header(header::RANGE, range);
        }
        request.body(Body::empty()).unwrap()
    };

    let answer = call(&router, with(header::IF_NONE_MATCH, &etag, None)).await;
    assert_eq!(answer.status, StatusCode::NOT_MODIFIED);
    assert_eq!(answer.header(header::ETAG), Some(etag.as_str()));
    assert!(answer.body.is_empty());
    let weak = format!("W/{etag}");
    let answer = call(&router, with(header::IF_NONE_MATCH, &weak, None)).await;
    assert_eq!(answer.status, StatusCode::NOT_MODIFIED);
    let answer = call(&router, with(header::IF_NONE_MATCH, "\"other\"", None)).await;
    assert_eq!(answer.status, StatusCode::OK);

    let answer = call(&router, with(header::IF_MATCH, &etag, Some("bytes=0-1"))).await;
    assert_eq!(answer.status, StatusCode::PARTIAL_CONTENT);
    // A precondition is evaluated before the range.
    call(
        &router,
        with(header::IF_MATCH, "\"other\"", Some("bytes=5000-")),
    )
    .await
    .expect(412, "precondition_failed");
    call(&router, with(header::IF_MATCH, &weak, None))
        .await
        .expect(412, "precondition_failed");
    // And the serving check before both.
    let absent = ContentId::of(b"never stored");
    let request = Request::get(object_path(absent))
        .header(header::IF_MATCH, "\"other\"")
        .header(header::RANGE, "bytes=5000-")
        .body(Body::empty())
        .unwrap();
    let answer = call(&router, request).await;
    answer.expect(404, "not_found");
    assert_eq!(answer.header(header::CACHE_CONTROL), Some("no-store"));
}

#[sqlx::test(migrations = false)]
async fn every_not_found_reason_answers_the_same(pool: PgPool) {
    let f = fixture(pool).await;
    let router = api(&f, limits()).router();
    let delisted = f.put(&object(4, 100)).await;
    f.provider.delist(delisted).await.unwrap();
    let never = ContentId::of(b"never stored");
    let pending_bytes = object(5, 100);
    let pending = ContentId::of(&pending_bytes);
    let mut upload = f
        .provider
        .start_upload(&f.grant(&pending_bytes), Some(100))
        .await
        .unwrap();
    upload.write(&pending_bytes[..50]).await.unwrap();

    let mut answers = Vec::new();
    for id in [delisted, never, pending] {
        let answer = call(&router, get(&object_path(id))).await;
        answer.expect(404, "not_found");
        let mut headers = answer.headers.clone();
        headers.remove(header::DATE);
        answers.push((headers, answer.body));
    }
    assert_eq!(answers[0], answers[1]);
    assert_eq!(answers[1], answers[2]);
    for id in [delisted, never, pending] {
        let head = call(&router, request(Method::HEAD, &object_path(id))).await;
        assert_eq!(head.status, StatusCode::NOT_FOUND);
        assert!(head.body.is_empty());
        assert_eq!(head.header(header::CACHE_CONTROL), Some("no-store"));
    }
    upload.abort().await;
}

/// An object whose file is gone answers 404 to HEAD, to a conditional
/// request and to a range: the provider checks the file before the
/// preconditions and the range, and detaches the object.
#[sqlx::test(migrations = false)]
async fn an_object_whose_file_is_gone_is_not_found(pool: PgPool) {
    let f = fixture(pool).await;
    let router = api(&f, limits()).router();
    let id = f.put(&object(6, 100)).await;
    let etag = format!("\"{}\"", id.to_text());
    for name in f.files().objects {
        std::fs::remove_file(f.dir.path().join("objects").join(name)).unwrap();
    }
    let head = call(&router, request(Method::HEAD, &object_path(id))).await;
    assert_eq!(head.status, StatusCode::NOT_FOUND);
    for (name, value) in [
        (header::IF_NONE_MATCH, etag.as_str()),
        (header::IF_MATCH, "\"other\""),
        (header::RANGE, "bytes=5000-"),
    ] {
        let request = Request::get(object_path(id))
            .header(name, value)
            .body(Body::empty())
            .unwrap();
        call(&router, request).await.expect(404, "not_found");
    }
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.objects WHERE generation IS NOT NULL")
            .await,
        0
    );
}

/// An object whose file is shorter than its recorded length answers 404
/// to HEAD and to a conditional GET whose precondition would otherwise
/// answer 304, each on its own object, so each request is the one that
/// finds the short file. The provider detaches every such object.
#[sqlx::test(migrations = false)]
async fn an_object_whose_file_is_cut_short_is_not_found(pool: PgPool) {
    let f = fixture(pool).await;
    let router = api(&f, limits()).router();
    for (i, condition) in [None, Some(header::IF_NONE_MATCH)].into_iter().enumerate() {
        let before = f.files().objects;
        let id = f.put(&object(20 + u8::try_from(i).unwrap(), 100)).await;
        let name = f
            .files()
            .objects
            .into_iter()
            .find(|name| !before.contains(name))
            .unwrap();
        let file = std::fs::OpenOptions::new()
            .write(true)
            .open(f.dir.path().join("objects").join(name))
            .unwrap();
        file.set_len(99).unwrap();
        match condition {
            None => {
                let head = call(&router, request(Method::HEAD, &object_path(id))).await;
                assert_eq!(head.status, StatusCode::NOT_FOUND);
            }
            Some(name) => {
                let request = Request::get(object_path(id))
                    .header(name, format!("\"{}\"", id.to_text()))
                    .body(Body::empty())
                    .unwrap();
                call(&router, request).await.expect(404, "not_found");
            }
        }
    }
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.objects WHERE generation IS NOT NULL")
            .await,
        0
    );
}

#[sqlx::test(migrations = false)]
async fn a_lease_batch_answers_each_lease(pool: PgPool) {
    let f = fixture(pool).await;
    let router = api(&f, limits()).router();
    let kept = f.put(&object(6, 100)).await;
    let absent = ContentId::of(b"never stored");
    // Past the upload hold of six hours, so the lease moves the retention.
    let good = f.lease(&[kept, absent], f.now().saturating_add(25_200));
    let other = ws_crypto::SigningKey::generate(ws_crypto::SignatureAlgorithm::MlDsa65).unwrap();
    let forged = f.lease_with(
        f.now(),
        &[kept],
        f.now().saturating_add(3600),
        f.provider_id,
        &other,
    );
    let body = LeaseBatch::new(vec![good, forged])
        .unwrap()
        .to_bytes()
        .unwrap();
    let answer = call(&router, leases_request(body)).await;
    assert_eq!(answer.status, StatusCode::OK, "{answer:?}");
    assert_eq!(
        answer.header(header::CONTENT_TYPE),
        Some("application/vnd.whitespace.lease-batch-answer")
    );
    let parsed = LeaseBatchAnswer::from_bytes(&answer.body).unwrap();
    match parsed.results() {
        [LeaseResult::Acknowledged(ack), LeaseResult::Refused(code)] => {
            assert_eq!(ack.states(), &[ObjectState::Present, ObjectState::Absent]);
            assert_eq!(code.as_str(), "wrong_signer");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(f.retain_until(kept).await, Some(f.now().as_secs() + 25_200));
}

#[sqlx::test(migrations = false)]
async fn preflights_and_methods(pool: PgPool) {
    let f = fixture(pool).await;
    let router = api(&f, limits()).router();
    let id = ContentId::of(b"anything");
    let preflight = |path: String, method: &str| {
        Request::options(path)
            .header(header::ORIGIN, "https://app.example")
            .header(header::ACCESS_CONTROL_REQUEST_METHOD, method)
            .body(Body::empty())
            .unwrap()
    };
    let answer = call(&router, preflight("/v1/uploads".into(), "POST")).await;
    assert_eq!(answer.status, StatusCode::NO_CONTENT);
    assert_eq!(
        answer.header(header::ACCESS_CONTROL_ALLOW_METHODS),
        Some("POST")
    );
    assert_eq!(
        answer.header(header::ACCESS_CONTROL_ALLOW_HEADERS),
        Some("Whitespace-Grant, Content-Type")
    );
    assert_eq!(
        answer.header(header::ACCESS_CONTROL_ALLOW_ORIGIN),
        Some("*")
    );
    // Any valid content id, served or not.
    let answer = call(&router, preflight(object_path(id), "GET")).await;
    assert_eq!(answer.status, StatusCode::NO_CONTENT);
    assert_eq!(
        answer.header(header::ACCESS_CONTROL_ALLOW_HEADERS),
        Some("Range")
    );
    assert_eq!(answer.header(header::CACHE_CONTROL), Some("no-store"));
    call(&router, preflight("/v1/objects/xyz".into(), "GET"))
        .await
        .expect(400, "malformed");

    for (method, path, allow) in [
        (Method::GET, "/v1/uploads".to_owned(), "POST, OPTIONS"),
        (Method::GET, "/v1/leases".to_owned(), "POST"),
        (Method::OPTIONS, "/v1/leases".to_owned(), "POST"),
        (Method::POST, object_path(id), "GET, HEAD, OPTIONS"),
        (Method::DELETE, "/provider".to_owned(), "GET, HEAD"),
        // A plain OPTIONS without a preflight header.
        (Method::OPTIONS, "/v1/uploads".to_owned(), "POST, OPTIONS"),
    ] {
        let answer = call(&router, request(method.clone(), &path)).await;
        answer.expect(405, "method_not_allowed");
        assert_eq!(answer.header(header::ALLOW), Some(allow), "{method} {path}");
    }
    // The method goes before the content id.
    call(&router, request(Method::PUT, "/v1/objects/xyz"))
        .await
        .expect(405, "method_not_allowed");

    call(&router, get("/v2/uploads"))
        .await
        .expect(404, "unknown_protocol_version");
    call(&router, request(Method::DELETE, "/v7/objects/xyz"))
        .await
        .expect(404, "unknown_protocol_version");
    call(&router, get("/v1/nothing"))
        .await
        .expect(404, "not_found");
    call(&router, get("/")).await.expect(404, "not_found");
}

#[sqlx::test(migrations = false)]
async fn before_recovery_every_v1_endpoint_is_unavailable(pool: PgPool) {
    let mut f = fixture(pool).await;
    let id = f.put(&object(7, 100)).await;
    let provider = f.restart().await;
    let http = api(&f, limits());
    let router = http.router();

    let answer = call(&router, get(&object_path(id))).await;
    answer.expect(503, "unavailable");
    assert_eq!(answer.header(header::RETRY_AFTER), Some("5"));
    let bytes = object(8, 100);
    call(&router, upload_request(&f.grant(&bytes), bytes.clone()))
        .await
        .expect(503, "unavailable");
    let batch = LeaseBatch::new(vec![f.lease(&[id], f.now().saturating_add(60))])
        .unwrap()
        .to_bytes()
        .unwrap();
    call(&router, leases_request(batch))
        .await
        .expect(503, "unavailable");
    // The description does not depend on recovery.
    assert_eq!(call(&router, get("/provider")).await.status, StatusCode::OK);

    let _background = http.start();
    wait_until("recovery ran", || async { provider.recovered() }).await;
    let answer = call(&router, get(&object_path(id))).await;
    assert_eq!(answer.status, StatusCode::OK);
    assert_eq!(answer.body, object(7, 100));
}

#[sqlx::test(migrations = false)]
async fn an_expired_story_is_not_served(pool: PgPool) {
    let f = fixture(pool).await;
    let router = api(&f, limits()).router();
    let id = f.put(&object(9, 100)).await;
    let retain_until = f.now().saturating_add(600);
    let states = f.accept(&f.lease(&[id], retain_until)).await.unwrap();
    assert_eq!(states, vec![ObjectState::Present]);
    let held = f.retain_until(id).await.unwrap();
    let live_until = ws_storage::rules::live_until(t(held));

    f.clock.set(t(live_until.as_secs() - 1));
    assert_eq!(
        call(&router, get(&object_path(id))).await.status,
        StatusCode::OK
    );
    f.clock.set(live_until);
    call(&router, get(&object_path(id)))
        .await
        .expect(404, "not_found");
    let head = call(&router, request(Method::HEAD, &object_path(id))).await;
    assert_eq!(head.status, StatusCode::NOT_FOUND);
}

#[sqlx::test(migrations = false)]
async fn the_description_matches_the_vector(pool: PgPool) {
    // The vector "description-valid" is the description of the vector key
    // "provider" with the default limits.
    let vectors = vectors();
    let case = vectors["provider_descriptions"]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["name"] == "description-valid")
        .unwrap();
    let mut f = fixture(pool).await;
    f.close_provider().await;
    let provider = (f.setup)(Parts {
        id: vector_provider_id("provider"),
        backend: f.backend.clone(),
        store: ws_storage::PgStateStore::new(f.pool.clone()),
        keys: ws_storage::HubKeys::new(f.hub.verifying_key().clone()),
        clock: f.clock.clone(),
    });
    let http = ws_storage_http::StorageHttp::new(provider, config(limits())).unwrap();
    let answer = call(&http.router(), get("/provider")).await;
    assert_eq!(hex(&answer.body), case["bytes"].as_str().unwrap());
}

fn vectors() -> serde_json::Value {
    serde_json::from_str(include_str!(
        "../../ws-protocol/tests/vectors/storage-http-v1.json"
    ))
    .unwrap()
}

fn vector_provider_id(name: &str) -> ProviderId {
    let keys: serde_json::Value = serde_json::from_str(include_str!(
        "../../ws-protocol/tests/vectors/storage-v1.json"
    ))
    .unwrap();
    let key = unhex(keys["keys"][name]["verifying_key"].as_str().unwrap());
    ProviderId::of(&ws_crypto::VerifyingKey::from_bytes(&key).unwrap())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}
