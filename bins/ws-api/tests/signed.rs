//! Signed requests through the complete application: a route of another
//! module requires a signature through `ws_core::SignedRequest`, and the
//! identity module's verifier, wired in by `ws_api::state`, checks it.

mod common;

use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::{Reply, registry_with_identity, send, signed_handler_saw};
use serde_json::json;
use sqlx::PgPool;
use ws_api::config::Limits;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::identity::{Audience, DeviceCertificate, HttpRequest, RequestSignature};
use ws_protocol::{AccountId, KeyId, UnixTime};

fn now() -> UnixTime {
    UnixTime::from_secs(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    )
}

fn post(uri: &str, body: impl Into<Body>, signature: Option<&str>) -> Request<Body> {
    let mut builder = Request::post(uri).header("content-type", "application/json");
    if let Some(signature) = signature {
        builder = builder.header("whitespace-signature", signature);
    }
    builder
        .body(body.into())
        .unwrap_or_else(|err| panic!("{err}"))
}

/// The full app with the identity verifier, and a device that acts for a
/// fresh account.
struct Setup {
    app: axum::Router,
    audience: Audience,
    account: AccountId,
    device: SigningKey,
}

async fn setup(pool: PgPool, limits: Limits) -> Setup {
    let registry = registry_with_identity();
    registry
        .migrate(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let hub_key =
        SigningKey::generate(SignatureAlgorithm::MlDsa87).unwrap_or_else(|e| panic!("{e}"));
    let audience = Audience::of(hub_key.verifying_key());
    let app = |limits| {
        ws_api::app(&registry, ws_api::state(pool.clone(), audience), limits)
            .unwrap_or_else(|err| panic!("{err}"))
    };
    // The account is created with the default limits, because a
    // certificate is larger than the tightest limit a test sets.
    let (setup_app, app) = (app(Limits::default()), app(limits));

    let root = SigningKey::generate(SignatureAlgorithm::MlDsa87).unwrap_or_else(|e| panic!("{e}"));
    let device =
        SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|e| panic!("{e}"));
    let reply = send(
        &setup_app,
        post(
            "/identity/reservations",
            json!({"root_key": URL_SAFE_NO_PAD.encode(root.verifying_key().as_bytes())})
                .to_string(),
            None,
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    let text = reply.json()["account"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let bytes: Vec<u8> = (0..16)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap_or_default())
        .collect();
    let account = AccountId::from_bytes(bytes.try_into().unwrap_or_else(|_| panic!("{text}")));
    let certificate = DeviceCertificate::new(account, device.verifying_key(), now())
        .and_then(|c| c.sign(&root))
        .unwrap_or_else(|err| panic!("{err}"));
    let reply = send(
        &setup_app,
        post(
            "/identity/accounts",
            json!({
                "account": text,
                "certificate": URL_SAFE_NO_PAD.encode(certificate.as_bytes()),
            })
            .to_string(),
            None,
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    Setup {
        app,
        audience,
        account,
        device,
    }
}

impl Setup {
    fn sign(&self, path: &str, query: &str, body: &[u8]) -> String {
        let request = HttpRequest::new("POST", path, query, body);
        RequestSignature::sign(&self.device, self.account, &self.audience, &request, now())
            .unwrap_or_else(|err| panic!("{err}"))
            .to_header_value()
    }
}

#[track_caller]
fn assert_refused(reply: &Reply, status: StatusCode, code: &str) {
    let problem = reply.assert_problem(status);
    assert_eq!(problem["code"], code, "{problem}");
    if status == StatusCode::UNAUTHORIZED {
        assert_eq!(reply.header("www-authenticate"), "Whitespace-Signature");
    }
}

#[sqlx::test(migrations = false)]
async fn a_signed_request_reaches_the_handler_with_the_verified_body(pool: PgPool) {
    let setup = setup(pool, Limits::default()).await;
    let body = br#"{"text": "hello"}"#;
    let signature = setup.sign("/probe/signed", "b=2&a=1", body);
    let reply = send(
        &setup.app,
        post("/probe/signed?b=2&a=1", &body[..], Some(&signature)),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_eq!(
        reply.json(),
        json!({
            "account": format!("{:?}", setup.account),
            "key_id": format!("{:?}", KeyId::of(setup.device.verifying_key())),
            "body": r#"{"text": "hello"}"#,
        })
    );
}

#[sqlx::test(migrations = false)]
async fn unsigned_and_badly_signed_requests_never_reach_the_handler(pool: PgPool) {
    let setup = setup(pool, Limits::default()).await;
    // A body no other test sends, so the handler's record shows whether
    // any of these requests reached it.
    let body = format!("{{\"unsigned\": \"{:?}\"}}", setup.account);

    let reply = send(&setup.app, post("/probe/signed", body.clone(), None)).await;
    assert_refused(&reply, StatusCode::UNAUTHORIZED, "missing_signature");

    // Signed for another body.
    let signature = setup.sign("/probe/signed", "", b"{}");
    let reply = send(
        &setup.app,
        post("/probe/signed", body.clone(), Some(&signature)),
    )
    .await;
    assert_refused(&reply, StatusCode::UNAUTHORIZED, "bad_signature");

    // Signed for the path without the module prefix.
    let signature = setup.sign("/signed", "", body.as_bytes());
    let reply = send(
        &setup.app,
        post("/probe/signed", body.clone(), Some(&signature)),
    )
    .await;
    assert_refused(&reply, StatusCode::UNAUTHORIZED, "bad_signature");

    let reply = send(&setup.app, post("/probe/signed", body.clone(), Some("%%%"))).await;
    assert_refused(&reply, StatusCode::BAD_REQUEST, "malformed");

    assert!(!signed_handler_saw(body.as_bytes()));

    // The same body, signed, does reach it.
    let signature = setup.sign("/probe/signed", "", body.as_bytes());
    let reply = send(
        &setup.app,
        post("/probe/signed", body.clone(), Some(&signature)),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert!(signed_handler_saw(body.as_bytes()));
}

#[sqlx::test(migrations = false)]
async fn the_body_limit_applies_before_verification(pool: PgPool) {
    let limits = Limits {
        body_limit: 64,
        ..Limits::default()
    };
    let setup = setup(pool, limits).await;
    let body = vec![b'x'; 65];
    let signature = setup.sign("/probe/signed", "", &body);

    // With Content-Length the limit layer answers at once.
    let reply = send(
        &setup.app,
        post("/probe/signed", body.clone(), Some(&signature)),
    )
    .await;
    reply.assert_problem(StatusCode::PAYLOAD_TOO_LARGE);

    // Without it, reading the body fails at the limit.
    let stream =
        futures_util::stream::iter([Ok::<_, std::io::Error>(axum::body::Bytes::from(body))]);
    let request = Request::post("/probe/signed")
        .header("whitespace-signature", &signature)
        .body(Body::from_stream(stream))
        .unwrap_or_else(|err| panic!("{err}"));
    let reply = send(&setup.app, request).await;
    reply.assert_problem(StatusCode::PAYLOAD_TOO_LARGE);

    // At the limit, the request goes through.
    let body = vec![b'x'; 64];
    let signature = setup.sign("/probe/signed", "", &body);
    let reply = send(&setup.app, post("/probe/signed", body, Some(&signature))).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
}

#[sqlx::test(migrations = false)]
async fn without_a_verifier_signed_routes_fail_closed(pool: PgPool) {
    let app = common::app(pool, Limits::default());
    let body = "{\"no verifier\": true}";
    let reply = send(&app, post("/probe/signed", body, Some("anything"))).await;
    reply.assert_problem(StatusCode::INTERNAL_SERVER_ERROR);
    assert!(!signed_handler_saw(body.as_bytes()));

    // Routes that need no signature keep working.
    let reply = send(&app, common::get("/probe/item")).await;
    assert_eq!(reply.status, StatusCode::OK);
}
