//! Signed requests through the complete application: a route of another
//! module requires a signature through `ws_core::SignedRequest`, and the
//! identity module's verifier, wired in by `ws_api::state`, checks it.

use crate::common;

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
        // check-allow(test-clock): requests go to a hub that checks their time against the system clock.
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
    // Every module's schema, as `ws-api` migrates it, because the hub key
    // check stores into the directory module's tables.
    let every_module = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    common::template::migrate(&every_module, &pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let audience = Audience::of(common::hub::root().verifying_key());
    let mut apps = Vec::new();
    // One set of certificates for both apps, so they share one hub key
    // configuration and both serve.
    let certificates = common::hub::certificates(now().as_secs());
    for limits in [Limits::default(), limits] {
        let settings = common::hub::settings(certificates.clone());
        let clock = ws_identity::IdentityDirectory::new();
        let (media_key, directory) = ws_api::load_hub_keys(&pool, &clock, settings)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let state = ws_api::state(
            &registry,
            pool.clone(),
            audience,
            media_key,
            common::hub::franking_keys(),
            directory,
        );
        apps.push(ws_api::app(&registry, state, limits).unwrap_or_else(|err| panic!("{err}")));
    }
    let app = apps.pop().unwrap_or_else(|| panic!("no app"));
    let setup_app = apps.pop().unwrap_or_else(|| panic!("no app"));
    // The account is created with the default limits, because a
    // certificate is larger than the tightest limit a test sets.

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
    // The new device signs its own enrolment.
    let body = json!({
        "account": text,
        "certificate": URL_SAFE_NO_PAD.encode(certificate.as_bytes()),
    })
    .to_string();
    let signature = RequestSignature::sign(
        &device,
        account,
        &audience,
        &HttpRequest::new("POST", "/identity/accounts", "", body.as_bytes()),
        now(),
    )
    .unwrap_or_else(|err| panic!("{err}"))
    .to_header_value();
    let reply = send(
        &setup_app,
        post("/identity/accounts", body, Some(&signature)),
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
            "query": [["61", "31"], ["62", "32"]],
        })
    );
}

#[sqlx::test(migrations = false)]
async fn the_handler_gets_the_query_pairs_that_were_signed(pool: PgPool) {
    let setup = setup(pool, Limits::default()).await;
    // Two names that are not UTF-8. A lossy decoder would read both as
    // U+FFFD and merge them, so the order of the pairs would matter to the
    // handler, although the signature ignores it.
    let signature = setup.sign("/probe/signed", "b=2&%FF=x&a=1&%FE=y&a=0", b"");
    let reply = send(
        &setup.app,
        post(
            "/probe/signed?a=1&b=2&a=0&%fe=y&%ff=x",
            Body::empty(),
            Some(&signature),
        ),
    )
    .await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_eq!(
        reply.json()["query"],
        json!([
            ["61", "31"],
            ["61", "30"],
            ["62", "32"],
            ["fe", "79"],
            ["ff", "78"]
        ])
    );
}

/// Serves `app` on a local port and returns the port.
async fn serve(app: axum::Router) -> u16 {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let port = listener
        .local_addr()
        .unwrap_or_else(|err| panic!("{err}"))
        .port();
    tokio::spawn(async move { axum::serve(listener, app).await });
    port
}

/// Sends a POST with `target` as the raw request target and returns the
/// status code and the body of the response.
async fn raw_post(port: u16, target: &str, signature: &str, body: &[u8]) -> (u16, String) {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut stream = tokio::net::TcpStream::connect(("127.0.0.1", port))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let head = format!(
        "POST {target} HTTP/1.1\r\nhost: 127.0.0.1:{port}\r\nwhitespace-signature: {signature}\r\n\
         content-length: {}\r\nconnection: close\r\n\r\n",
        body.len()
    );
    stream
        .write_all(head.as_bytes())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    stream
        .write_all(body)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let mut response = Vec::new();
    stream
        .read_to_end(&mut response)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let response = String::from_utf8_lossy(&response).into_owned();
    let status = response
        .get(9..12)
        .and_then(|code| code.parse().ok())
        .unwrap_or_else(|| panic!("no status line: {response}"));
    let body = response
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_owned())
        .unwrap_or_default();
    (status, body)
}

#[sqlx::test(migrations = false)]
async fn an_absolute_form_request_target_is_refused(pool: PgPool) {
    let setup = setup(pool, Limits::default()).await;
    let port = serve(setup.app.clone()).await;
    let body = br#"{"form": "absolute"}"#;

    // Signed over the path alone, sent with a scheme and an authority in
    // front of it. The server routes it by its path, but section 10.3 says
    // the path is the request target as sent, and this one does not start
    // with a slash.
    let signature = setup.sign("/probe/signed", "", body);
    let target = format!("http://127.0.0.1:{port}/probe/signed");
    let (status, problem) = raw_post(port, &target, &signature, body).await;
    assert_eq!(status, 400, "{problem}");
    assert!(problem.contains(r#""code":"malformed""#), "{problem}");
    assert!(!signed_handler_saw(body));

    // The same request in origin form goes through.
    let signature = setup.sign("/probe/signed", "", body);
    let (status, reply) = raw_post(port, "/probe/signed", &signature, body).await;
    assert_eq!(status, 200, "{reply}");
    assert!(signed_handler_saw(body));
}

#[sqlx::test(migrations = false)]
async fn a_fragment_never_reaches_the_verifier_or_the_handler(pool: PgPool) {
    let setup = setup(pool, Limits::default()).await;
    let port = serve(setup.app.clone()).await;

    // The HTTP parser drops the fragment. What remains is what the server
    // verifies and what the handler reads, so a fragment cannot add a pair.
    let signature = setup.sign("/probe/signed", "a=1", b"");
    let (status, reply) = raw_post(port, "/probe/signed?a=1#&b=2", &signature, b"").await;
    assert_eq!(status, 200, "{reply}");
    assert!(reply.contains(r#""query":[["61","31"]]"#), "{reply}");

    // A signature over the query with the fragment's pair does not verify,
    // because the server never sees that pair.
    let signature = setup.sign("/probe/signed", "a=1&b=2", b"");
    let (status, problem) = raw_post(port, "/probe/signed?a=1#&b=2", &signature, b"").await;
    assert_eq!(status, 401, "{problem}");
    assert!(problem.contains(r#""code":"bad_signature""#), "{problem}");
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

#[tokio::test]
async fn without_a_verifier_signed_routes_fail_closed() {
    // No request here runs a query.
    let pool =
        PgPool::connect_lazy("postgres://localhost/unused").unwrap_or_else(|err| panic!("{err}"));
    let app = common::app(pool, Limits::default());
    let body = "{\"no verifier\": true}";
    let reply = send(&app, post("/probe/signed", body, Some("anything"))).await;
    reply.assert_problem(StatusCode::INTERNAL_SERVER_ERROR);
    assert!(!signed_handler_saw(body.as_bytes()));

    // Routes that need no signature keep working.
    let reply = send(&app, common::get("/probe/item")).await;
    assert_eq!(reply.status, StatusCode::OK);
}
