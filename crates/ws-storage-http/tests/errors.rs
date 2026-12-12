//! Section 9: every problem code from at least one request, the order of
//! the checks when two things are wrong, and the vectors of the grant
//! header and the lease batch replayed through the router.

#![cfg(unix)]

mod common;

use std::collections::BTreeSet;
use std::time::Duration;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use common::*;
use sqlx::PgPool;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::http::{GRANT_HEADER, LeaseBatchAnswer};
use ws_protocol::{AccountId, ContentId, ProviderId};
use ws_storage::UploadPolicy;

/// Every code of section 9 that a provider sends.
const CODES: &[&str] = &[
    "malformed",
    "over_limit",
    "unknown_version",
    "unknown_critical_extension",
    "unsupported_algorithm",
    "unknown_media_type",
    "wrong_structure_type",
    "wrong_signer",
    "bad_signature",
    "not_yet_valid",
    "expired",
    "wrong_provider",
    "delisted",
    "not_found",
    "grant_in_use",
    "reservation_lost",
    "range_not_satisfiable",
    "size_mismatch",
    "hash_mismatch",
    "missing_grant",
    "account_not_served",
    "unknown_protocol_version",
    "method_not_allowed",
    "request_timeout",
    "length_required",
    "too_large",
    "unsupported_media_type",
    "rate_limited",
    "provider_failure",
    "unavailable",
];

fn vectors() -> serde_json::Value {
    serde_json::from_str(include_str!(
        "../../ws-protocol/tests/vectors/storage-http-v1.json"
    ))
    .unwrap()
}

fn case(group: &str, name: &str) -> serde_json::Value {
    vectors()[group]
        .as_array()
        .unwrap()
        .iter()
        .find(|case| case["name"] == name)
        .unwrap_or_else(|| panic!("no vector {name}"))
        .clone()
}

fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap())
        .collect()
}

fn raw_grant_request(value: &str, len: usize) -> Request<Body> {
    Request::post("/v1/uploads")
        .header(GRANT_HEADER, value)
        .header(header::CONTENT_LENGTH, len)
        .body(Body::from(vec![0u8; len]))
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn every_code_of_section_9(pool: PgPool) {
    let mut f = Fixture::with_setup(
        pool,
        with_policy(UploadPolicy::new().max_concurrent_uploads(1)),
    )
    .await;
    let mut lim = limits();
    lim.max_object_size = 1 << 20;
    lim.max_concurrent_uploads = 2;
    let http = api(&f, lim);
    let router = http.router();
    let mut seen = BTreeSet::new();
    let mut check = |answer: Answer, status: u16, code: &'static str| {
        answer.expect(status, code);
        if matches!(code, "rate_limited" | "unavailable") {
            assert!(answer.header(header::RETRY_AFTER).is_some(), "{code}");
        }
        seen.insert(code);
    };
    let other_key = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let bytes = object(1, 1000);

    check(
        call(&router, get("/v1/objects/xyz")).await,
        400,
        "malformed",
    );
    let long = case("grant_headers", "header-too-long");
    check(
        call(
            &router,
            raw_grant_request(long["value"].as_str().unwrap(), 10),
        )
        .await,
        400,
        "over_limit",
    );
    for (name, code) in [
        ("batch-unknown-version", "unknown_version"),
        ("batch-critical-extension", "unknown_critical_extension"),
    ] {
        let body = unhex(case("lease_batches", name)["bytes"].as_str().unwrap());
        check(call(&router, leases_request(body)).await, 400, code);
    }
    let mut id_bytes = ContentId::of(b"x").to_bytes();
    id_bytes[0] = 2;
    let text: String = id_bytes.iter().map(|b| format!("{b:02x}")).collect();
    check(
        call(&router, get(&format!("/v1/objects/{text}"))).await,
        400,
        "unsupported_algorithm",
    );
    let unknown_media = resign_grant(&f.grant(&bytes), &f.hub, |payload| {
        payload[GRANT_MEDIA_TYPE_AT..GRANT_MEDIA_TYPE_AT + 2]
            .copy_from_slice(&0x7fffu16.to_be_bytes());
    });
    check(
        call(&router, upload_request(&unknown_media, bytes.clone())).await,
        400,
        "unknown_media_type",
    );
    let lease = f.lease(&[ContentId::of(&bytes)], f.now().saturating_add(60));
    check(
        call(&router, upload_request(&lease, bytes.clone())).await,
        400,
        "wrong_structure_type",
    );
    let forged = GrantSpec::new(&f, &bytes);
    let forged = ws_protocol::UploadGrant::new(forged.fields)
        .unwrap()
        .sign(&other_key)
        .unwrap()
        .as_bytes()
        .to_vec();
    check(
        call(&router, upload_request(&forged, bytes.clone())).await,
        403,
        "wrong_signer",
    );
    let mut flipped = f.grant(&bytes);
    let last = flipped.len() - 1;
    flipped[last] ^= 1;
    check(
        call(&router, upload_request(&flipped, bytes.clone())).await,
        403,
        "bad_signature",
    );
    let mut early = GrantSpec::new(&f, &bytes);
    early.fields.issued_at = f.now().saturating_add(301);
    early.fields.expires_at = f.now().saturating_add(900);
    check(
        call(&router, upload_request(&f.grant_with(early), bytes.clone())).await,
        403,
        "not_yet_valid",
    );
    let mut late = GrantSpec::new(&f, &bytes);
    late.fields.issued_at = t(f.now().as_secs() - 1000);
    late.fields.expires_at = t(f.now().as_secs() - 301);
    check(
        call(&router, upload_request(&f.grant_with(late), bytes.clone())).await,
        403,
        "expired",
    );
    let mut elsewhere = GrantSpec::new(&f, &bytes);
    elsewhere.fields.provider = ProviderId::from_bytes([9; 32]);
    check(
        call(
            &router,
            upload_request(&f.grant_with(elsewhere), bytes.clone()),
        )
        .await,
        403,
        "wrong_provider",
    );
    let delisted_bytes = object(2, 100);
    f.provider
        .delist(ContentId::of(&delisted_bytes))
        .await
        .unwrap();
    check(
        call(
            &router,
            upload_request(&f.grant(&delisted_bytes), delisted_bytes),
        )
        .await,
        403,
        "delisted",
    );
    check(
        call(&router, get(&object_path(ContentId::of(b"none")))).await,
        404,
        "not_found",
    );
    let grant = f.grant(&bytes);
    assert_eq!(
        call(&router, upload_request(&grant, bytes.clone()))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
    check(
        call(&router, upload_request(&grant, bytes.clone())).await,
        409,
        "grant_in_use",
    );
    let id = ContentId::of(&bytes);
    check(
        call(&router, get_range(id, "bytes=1000-")).await,
        416,
        "range_not_satisfiable",
    );
    let fresh = object(3, 1000);
    check(
        call(
            &router,
            upload_request(&f.grant(&fresh), fresh[..999].to_vec()),
        )
        .await,
        422,
        "size_mismatch",
    );
    check(
        call(&router, upload_request(&f.grant(&fresh), object(4, 1000))).await,
        422,
        "hash_mismatch",
    );
    check(
        call(
            &router,
            Request::post("/v1/uploads")
                .header(header::CONTENT_LENGTH, 0)
                .body(Body::empty())
                .unwrap(),
        )
        .await,
        400,
        "missing_grant",
    );
    check(
        call(&router, get("/v2/uploads")).await,
        404,
        "unknown_protocol_version",
    );
    check(
        call(&router, get("/v1/uploads")).await,
        405,
        "method_not_allowed",
    );
    let impatient = api(
        &f,
        ws_storage_http::Limits {
            upload_idle_timeout: Duration::from_millis(100),
            ..lim
        },
    )
    .router();
    let (_sender, body) = channel_body();
    check(
        call(&impatient, upload_with_body(&f.grant(&fresh), 1000, body)).await,
        408,
        "request_timeout",
    );
    check(
        call(
            &router,
            Request::post("/v1/uploads")
                .header(GRANT_HEADER, grant_header(&f.grant(&fresh)))
                .body(Body::from(fresh.clone()))
                .unwrap(),
        )
        .await,
        411,
        "length_required",
    );
    let big = object(5, (1 << 20) + 1);
    check(
        call(&router, upload_request(&f.grant(&big), big)).await,
        413,
        "too_large",
    );
    check(
        call(
            &router,
            Request::post("/v1/uploads")
                .header(GRANT_HEADER, grant_header(&f.grant(&fresh)))
                .header(header::CONTENT_TYPE, "text/plain")
                .header(header::CONTENT_LENGTH, 1000)
                .body(Body::from(fresh.clone()))
                .unwrap(),
        )
        .await,
        415,
        "unsupported_media_type",
    );

    // An upload that runs holds the account's one upload and one of the
    // adapter's two.
    let held_bytes = object(6, 1000);
    let held_grant = f.grant(&held_bytes);
    let (sender, body) = channel_body();
    sender.send(Ok(held_bytes[..10].to_vec().into())).unwrap();
    let held = tokio::spawn({
        let router = router.clone();
        let request = upload_with_body(&held_grant, 1000, body);
        async move { call(&router, request).await }
    });
    wait_for_record(&f, &held_grant, Some("reserved")).await;
    check(
        call(&router, upload_request(&f.grant(&fresh), fresh.clone())).await,
        429,
        "rate_limited",
    );
    // Another account's upload takes the adapter's second slot, and the
    // next upload finds none.
    let other_bytes = object(7, 1000);
    let other_grant = f.grant_with(GrantSpec::new(&f, &other_bytes).account([5; 16]));
    let (other_sender, other_body) = channel_body();
    other_sender
        .send(Ok(other_bytes[..10].to_vec().into()))
        .unwrap();
    let other = tokio::spawn({
        let router = router.clone();
        let request = upload_with_body(&other_grant, 1000, other_body);
        async move { call(&router, request).await }
    });
    wait_for_record(&f, &other_grant, Some("reserved")).await;
    let third = object(8, 1000);
    let third_grant = f.grant_with(GrantSpec::new(&f, &third).account([6; 16]));
    check(
        call(&router, upload_request(&third_grant, third)).await,
        503,
        "unavailable",
    );
    // The reservation goes away while the upload runs, as when another
    // process recovers.
    sqlx::query("DELETE FROM storage.grant_records WHERE state = 'reserved' AND account = $1")
        .bind(AccountId::from_bytes([5; 16]).as_bytes().to_vec())
        .execute(&f.pool)
        .await
        .unwrap();
    other_sender
        .send(Ok(other_bytes[10..].to_vec().into()))
        .unwrap();
    drop(other_sender);
    check(join(other).await, 409, "reservation_lost");
    sender.send(Ok(held_bytes[10..].to_vec().into())).unwrap();
    drop(sender);
    assert_eq!(join(held).await.status, StatusCode::NO_CONTENT);

    // A provider that serves only another account.
    drop((router, impatient, http));
    f.setup = with_policy(UploadPolicy::new().serve_only([AccountId::from_bytes([9; 16])]));
    f.restart_and_recover().await;
    let router = api(&f, limits()).router();
    check(
        call(&router, upload_request(&f.grant(&fresh), fresh.clone())).await,
        403,
        "account_not_served",
    );

    // The provider's database goes away.
    f.pool.close().await;
    check(
        call(&router, get(&object_path(id))).await,
        500,
        "provider_failure",
    );

    let missing: Vec<_> = CODES.iter().filter(|code| !seen.contains(*code)).collect();
    assert!(missing.is_empty(), "codes never sent: {missing:?}");
}

#[sqlx::test(migrations = false)]
async fn the_upload_checks_go_in_the_order_of_section_5_3(pool: PgPool) {
    let f = Fixture::with_setup(
        pool,
        with_policy(UploadPolicy::new().serve_only([AccountId::from_bytes([1; 16])])),
    )
    .await;
    let mut lim = limits();
    lim.max_object_size = 1 << 20;
    let router = api(&f, lim).router();
    let bytes = object(1, 1000);
    let grant = f.grant(&bytes);
    let value = grant_header(&grant);
    let post = |headers: &[(&str, &str)], body: Vec<u8>| {
        let mut request = Request::post("/v1/uploads");
        for (name, value) in headers {
            request = request.header(*name, *value);
        }
        request.body(Body::from(body)).unwrap()
    };

    // No grant and no length: the grant goes first.
    call(&router, post(&[], vec![]))
        .await
        .expect(400, "missing_grant");
    // Two grant headers.
    call(
        &router,
        post(
            &[
                (GRANT_HEADER, &value),
                (GRANT_HEADER, &value),
                ("content-length", "1000"),
            ],
            bytes.clone(),
        ),
    )
    .await
    .expect(400, "malformed");
    // A grant that does not decode, and no length.
    call(&router, post(&[(GRANT_HEADER, "d3NzcA==")], vec![]))
        .await
        .expect(400, "malformed");
    // A valid grant without a length.
    call(&router, post(&[(GRANT_HEADER, &value)], vec![]))
        .await
        .expect(411, "length_required");
    // Too large and the wrong media type: the size goes first.
    let huge = format!("{}", (1u64 << 20) + 1);
    call(
        &router,
        post(
            &[
                (GRANT_HEADER, &value),
                ("content-length", &huge),
                ("content-type", "text/plain"),
            ],
            vec![],
        ),
    )
    .await
    .expect(413, "too_large");
    // A grant for another provider and the wrong length: the grant is
    // verified before its size is compared.
    let mut elsewhere = GrantSpec::new(&f, &bytes);
    elsewhere.fields.provider = ProviderId::from_bytes([9; 32]);
    call(
        &router,
        upload_request(&f.grant_with(elsewhere), bytes[..10].to_vec()),
    )
    .await
    .expect(403, "wrong_provider");
    // The wrong length for a delisted object of an account not served:
    // the size goes first, then the account, then the delisting.
    let delisted = object(2, 1000);
    f.provider.delist(ContentId::of(&delisted)).await.unwrap();
    let foreign = f.grant_with(GrantSpec::new(&f, &delisted).account([4; 16]));
    call(&router, upload_request(&foreign, delisted[..10].to_vec()))
        .await
        .expect(422, "size_mismatch");
    call(&router, upload_request(&foreign, delisted.clone()))
        .await
        .expect(403, "account_not_served");
    call(
        &router,
        upload_request(&f.grant(&delisted), delisted.clone()),
    )
    .await
    .expect(403, "delisted");
    // None of these refusals reserved the grant id.
    assert_eq!(f.record_state(&foreign).await, None);
    assert_eq!(
        call(&router, upload_request(&grant, bytes)).await.status,
        StatusCode::NO_CONTENT
    );
}

#[sqlx::test(migrations = false)]
async fn other_endpoints_check_in_order(pool: PgPool) {
    let mut f = fixture(pool).await;
    let router = api(&f, limits()).router();
    // A lease batch above the cap with the wrong media type: the size
    // goes first.
    let request = Request::post("/v1/leases")
        .header(header::CONTENT_TYPE, "text/plain")
        .header(header::CONTENT_LENGTH, 8_659_045)
        .body(Body::empty())
        .unwrap();
    call(&router, request).await.expect(413, "too_large");
    let request = Request::post("/v1/leases")
        .header(header::CONTENT_TYPE, "text/plain")
        .body(Body::from(vec![1u8, 0, 0]))
        .unwrap();
    call(&router, request)
        .await
        .expect(415, "unsupported_media_type");
    // An unknown version and a method no path takes.
    call(&router, request_with("DELETE", "/v9/leases"))
        .await
        .expect(404, "unknown_protocol_version");

    // Before recovery: a malformed content id is still malformed, a
    // well-formed one is unavailable, and an upload without a grant is
    // unavailable.
    drop(router);
    f.restart().await;
    let router = api(&f, limits()).router();
    call(&router, get("/v1/objects/xyz"))
        .await
        .expect(400, "malformed");
    call(&router, get(&object_path(ContentId::of(b"x"))))
        .await
        .expect(503, "unavailable");
    call(
        &router,
        Request::post("/v1/uploads").body(Body::empty()).unwrap(),
    )
    .await
    .expect(503, "unavailable");
}

fn request_with(method: &str, path: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .body(Body::empty())
        .unwrap()
}

#[sqlx::test(migrations = false)]
async fn grant_header_vectors(pool: PgPool) {
    // The vector grants name the vector key "provider" and the hub grant
    // key, which this provider does not use: a grant that decodes goes on
    // to verification and fails there.
    let f = fixture(pool).await;
    let router = api(&f, limits()).router();
    for case in vectors()["grant_headers"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let value = case["value"].as_str().unwrap();
        let answer = call(&router, raw_grant_request(value, 1000)).await;
        match case["expected"]["result"].as_str().unwrap() {
            "error" => {
                answer.expect(400, case["expected"]["code"].as_str().unwrap());
            }
            _ => answer.expect(403, "wrong_signer"),
        }
        assert_eq!(answer.header(header::CONNECTION), Some("close"), "{name}");
    }
}

#[sqlx::test(migrations = false)]
async fn lease_batch_vectors(pool: PgPool) {
    let f = fixture(pool).await;
    for case in vectors()["lease_batches"].as_array().unwrap() {
        let name = case["name"].as_str().unwrap();
        let mut lim = limits();
        lim.max_lease_batch = case["max_lease_batch"].as_u64().unwrap() as u16;
        let router = api(&f, lim).router();
        let mut body = unhex(case["bytes"].as_str().unwrap());
        if let Some(len) = case["pad_with_zeros_to_len"].as_u64() {
            body.resize(len as usize, 0);
        }
        let answer = call(&router, leases_request(body)).await;
        match case["expected"]["result"].as_str().unwrap() {
            "error" => {
                let code = case["expected"]["code"].as_str().unwrap();
                answer.expect(ws_storage_http::status_of(code).as_u16(), code);
            }
            _ => {
                // The vector leases are signed by the vector hub key, so
                // this provider refuses each of them inside a 200 answer.
                assert_eq!(answer.status, StatusCode::OK, "{name}");
                let parsed = LeaseBatchAnswer::from_bytes(&answer.body).unwrap();
                let leases = case["expected"]["contents"]["leases"]
                    .as_array()
                    .unwrap()
                    .len();
                assert_eq!(parsed.results().len(), leases, "{name}");
            }
        }
    }
}

#[sqlx::test(migrations = false)]
async fn the_account_check_comes_before_the_reservation(pool: PgPool) {
    // A grant whose id has a record, for an account the provider stopped
    // serving: the account check refuses it before the reservation step
    // could find the record.
    let mut f = fixture(pool).await;
    let bytes = object(1, 1000);
    let grant = f.grant(&bytes);
    f.upload(&grant, &bytes).await.unwrap();
    f.setup = with_policy(UploadPolicy::new().serve_only([AccountId::from_bytes([9; 16])]));
    f.restart_and_recover().await;
    let router = api(&f, limits()).router();
    call(&router, upload_request(&grant, bytes))
        .await
        .expect(403, "account_not_served");
    // And a refused grant leaves no record.
    let fresh = object(2, 1000);
    let fresh_grant = f.grant(&fresh);
    call(&router, upload_request(&fresh_grant, fresh))
        .await
        .expect(403, "account_not_served");
    assert_eq!(f.record_state(&fresh_grant).await, None);
}

/// Section 10: a quota refusal after the upload verifies answers
/// `429 rate_limited` with `Retry-After`, as one at the reservation does,
/// and completes the grant record without attaching the object. A retry
/// with the same grant then gets `grant_in_use`, and `HEAD` of the object
/// `404`: the rounds that section 5.5 bounds before the app asks for a
/// new grant.
#[sqlx::test(migrations = false)]
async fn a_quota_refusal_at_attachment_closes_the_grant(pool: PgPool) {
    let f = Fixture::with_setup(pool, with_policy(UploadPolicy::new().max_stored_bytes(100))).await;
    let router = api(&f, limits()).router();
    let other = [5; 16];
    // OTHER stores 100 bytes, its whole limit, and leases an absent object.
    let own = object(1, 100);
    let own_id = f
        .upload(&f.grant_with(GrantSpec::new(&f, &own).account(other)), &own)
        .await
        .unwrap()
        .content_id;
    let lease = f.lease_for(
        other,
        f.now(),
        &[own_id],
        t(T0 + 3600),
        f.provider_id,
        &f.hub,
    );
    f.provider.accept_lease(&lease).await.unwrap();
    let absent = object(2, 100);
    let absent_id = ContentId::of(&absent);
    let lease = f.lease_for(
        other,
        f.now(),
        &[absent_id],
        t(T0 + 2 * 86_400),
        f.provider_id,
        &f.hub,
    );
    f.provider.accept_lease(&lease).await.unwrap();

    // Another account uploads it: OTHER's charge does not fit.
    let grant = f.grant(&absent);
    let answer = call(&router, upload_request(&grant, absent.clone())).await;
    answer.expect(429, "rate_limited");
    assert!(answer.header(header::RETRY_AFTER).is_some());
    assert_eq!(f.record_state(&grant).await.as_deref(), Some("completed"));

    // The grant is closed.
    call(&router, upload_request(&grant, absent.clone()))
        .await
        .expect(409, "grant_in_use");
    let head = Request::head(object_path(absent_id))
        .body(Body::empty())
        .unwrap();
    assert_eq!(call(&router, head).await.status, StatusCode::NOT_FOUND);
}
