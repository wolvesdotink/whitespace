//! The profiles module in the complete application, with the production
//! registry and the identity module's verifier: real signatures, the
//! middleware and the limits.

mod common;

use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::{Reply, send};
use serde_json::json;
use sqlx::PgPool;
use ws_api::config::Limits;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::identity::{Audience, DeviceCertificate, HttpRequest, RequestSignature};
use ws_protocol::{AccountId, UnixTime};

fn now() -> UnixTime {
    UnixTime::from_secs(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    )
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// An account created through the identity routes, with its device key.
struct Device {
    account: AccountId,
    key: SigningKey,
}

struct Setup {
    app: axum::Router,
    audience: Audience,
}

impl Setup {
    async fn start(pool: PgPool) -> Self {
        Self::start_with(pool, Limits::default()).await
    }

    async fn start_with(pool: PgPool, limits: Limits) -> Self {
        let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
        registry
            .migrate(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let hub =
            SigningKey::generate(SignatureAlgorithm::MlDsa87).unwrap_or_else(|e| panic!("{e}"));
        let audience = Audience::of(hub.verifying_key());
        let app = ws_api::app(&registry, ws_api::state(pool, audience), limits)
            .unwrap_or_else(|err| panic!("{err}"));
        Self { app, audience }
    }

    /// Creates an account with one device through the identity routes.
    async fn device(&self) -> Device {
        let root =
            SigningKey::generate(SignatureAlgorithm::MlDsa87).unwrap_or_else(|e| panic!("{e}"));
        let key =
            SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|e| panic!("{e}"));
        let reply = self
            .send(request(
                "POST",
                "/identity/reservations",
                json!({"root_key": URL_SAFE_NO_PAD.encode(root.verifying_key().as_bytes())})
                    .to_string(),
                None,
            ))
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
        let certificate = DeviceCertificate::new(account, key.verifying_key(), now())
            .and_then(|c| c.sign(&root))
            .unwrap_or_else(|err| panic!("{err}"));
        let body = json!({
            "account": text,
            "certificate": URL_SAFE_NO_PAD.encode(certificate.as_bytes()),
        })
        .to_string();
        let device = Device { account, key };
        let signature = self.sign(&device, account, "POST", "/identity/accounts", &body);
        let reply = self
            .send(request(
                "POST",
                "/identity/accounts",
                body,
                Some(&signature),
            ))
            .await;
        assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
        device
    }

    /// The signature header of `device`'s key, naming `account`.
    fn sign(
        &self,
        device: &Device,
        account: AccountId,
        method: &str,
        path: &str,
        body: &str,
    ) -> String {
        let request = HttpRequest::new(method, path, "", body.as_bytes());
        RequestSignature::sign(&device.key, account, &self.audience, &request, now())
            .unwrap_or_else(|err| panic!("{err}"))
            .to_header_value()
    }

    /// A request signed by `device` for its own account.
    fn signed(&self, device: &Device, method: &str, path: &str, body: &str) -> Request<Body> {
        let signature = self.sign(device, device.account, method, path, body);
        request(method, path, body.to_owned(), Some(&signature))
    }

    async fn send(&self, request: Request<Body>) -> Reply {
        send(&self.app, request).await
    }
}

fn request(method: &str, path: &str, body: String, signature: Option<&str>) -> Request<Body> {
    let mut builder = Request::builder()
        .method(method)
        .uri(path)
        .header("content-type", "application/json");
    if let Some(signature) = signature {
        builder = builder.header("whitespace-signature", signature);
    }
    builder
        .body(Body::from(body))
        .unwrap_or_else(|err| panic!("{err}"))
}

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
    assert_eq!(reply.header("cache-control"), "public, max-age=60");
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
    ] {
        let reply = setup.send(common::get(&path)).await;
        assert_eq!(
            reply.header("cache-control"),
            "public, max-age=60",
            "{path}"
        );
        assert_eq!(
            reply.headers.get_all("cache-control").iter().count(),
            1,
            "{path}"
        );
    }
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
