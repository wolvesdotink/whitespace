//! Accounts with real device keys in the complete application: the
//! production registry, the identity module's verifier, the middleware
//! and the limits. The module tests that need real signatures share these.

use std::time::{SystemTime, UNIX_EPOCH};

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::json;
use sqlx::PgPool;
use ws_api::config::Limits;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::identity::{Audience, DeviceCertificate, HttpRequest, RequestSignature};
use ws_protocol::{AccountId, UnixTime};

use super::{Reply, send};

pub fn now() -> UnixTime {
    UnixTime::from_secs(
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs()),
    )
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// An account created through the identity routes, with its device key.
pub struct Device {
    pub account: AccountId,
    pub key: SigningKey,
}

pub struct Setup {
    pub app: axum::Router,
    pub audience: Audience,
}

impl Setup {
    pub async fn start(pool: PgPool) -> Self {
        Self::start_with(pool, Limits::default()).await
    }

    pub async fn start_with(pool: PgPool, limits: Limits) -> Self {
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
    pub async fn device(&self) -> Device {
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

    /// The signature header of `device`'s key, naming `account`, over
    /// `target`, a path with an optional query.
    pub fn sign(
        &self,
        device: &Device,
        account: AccountId,
        method: &str,
        target: &str,
        body: &str,
    ) -> String {
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let request = HttpRequest::new(method, path, query, body.as_bytes());
        RequestSignature::sign(&device.key, account, &self.audience, &request, now())
            .unwrap_or_else(|err| panic!("{err}"))
            .to_header_value()
    }

    /// A request signed by `device` for its own account.
    pub fn signed(&self, device: &Device, method: &str, target: &str, body: &str) -> Request<Body> {
        let signature = self.sign(device, device.account, method, target, body);
        request(method, target, body.to_owned(), Some(&signature))
    }

    /// Sends a request without a body, signed by `device`.
    pub async fn call(&self, device: &Device, method: &str, target: &str) -> Reply {
        self.send(self.signed(device, method, target, "")).await
    }

    pub async fn send(&self, request: Request<Body>) -> Reply {
        send(&self.app, request).await
    }
}

pub fn request(method: &str, path: &str, body: String, signature: Option<&str>) -> Request<Body> {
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
