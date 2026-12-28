//! Organisations with an account of their own, with the real identity and
//! organisations modules.

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_api::config::{Limits, RateLimits};
use ws_core::{ProjectsOpen, VoicesOpen, parse_hex};
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::{AccountId, KeyId};

use super::Reply;
use super::devices::{Device, Setup, hex};
use super::reports::{Site, id, text};

pub fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn key_id(device: &Device) -> KeyId {
    KeyId::of(device.key.verifying_key())
}

/// A new organisation of `owner`, as the account it will have: its root key
/// and a first voice key, with the request that enrols the latter.
pub async fn organisation(setup: &Setup, owner: &Device) -> (Device, Request<Body>) {
    let key =
        SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|err| panic!("{err}"));
    let creation_key = hex(&KeyId::of(key.verifying_key()).as_bytes()[..16]);
    let body = json!({"name": "Moss Works", "creation_key": creation_key});
    let reply = tell(setup, owner, "POST", "/organisations", &body).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    let id = text(&reply.json()["id"]);
    let id = parse_hex(id.as_bytes()).unwrap_or_else(|| panic!("{id}"));
    let root = Arc::new(
        SigningKey::generate(SignatureAlgorithm::MlDsa87).unwrap_or_else(|err| panic!("{err}")),
    );
    setup.enrolment(&Device {
        account: AccountId::from_bytes(id),
        key,
        root,
    })
}

pub async fn tell(setup: &Setup, by: &Device, method: &str, path: &str, body: &Value) -> Reply {
    let request = setup.signed(by, method, path, &body.to_string());
    setup.send(request).await
}

/// `by` approves the first voice key of `org`.
pub async fn reserve(setup: &Setup, by: &Device, org: &Device) -> Reply {
    let body = json!({"key_id": hex(key_id(org).as_bytes()),
                      "root_key": b64(org.root.verifying_key().as_bytes())});
    let path = format!("{}/voice-key/approval", path(org));
    tell(setup, by, "PUT", &path, &body).await
}

pub fn path(org: &Device) -> String {
    format!("/organisations/{}", hex(org.account.as_bytes()))
}

/// Verifies the website of `org`, which opens its page.
pub async fn verify(setup: &Setup, org: &Device) {
    sqlx::query("INSERT INTO organisations.verified_websites VALUES ($1, $2)")
        .bind(format!("https://{}.example.org", id(org)))
        .bind(&org.account.as_bytes()[..])
        .execute(setup.state.pool())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
}

/// A hub with these limits, whose organisations have a voice and whose
/// projects can go public.
pub async fn limited(pool: PgPool, rate: RateLimits) -> Site {
    let mut site = Site::start(pool).await;
    open_voices(&mut site.setup, rate);
    site
}

/// Lets organisations have a voice and projects go public.
pub fn open_voices(setup: &mut Setup, rate: RateLimits) {
    let limits = Limits {
        rate,
        ..Limits::default()
    };
    let state = setup.state.clone().with_extension(VoicesOpen);
    setup.state = state.with_extension(ProjectsOpen);
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    let app = ws_api::app(&registry, setup.state.clone(), limits);
    setup.app = app.unwrap_or_else(|err| panic!("{err}"));
}

/// A new organisation of the owner with an account of its own and a public page.
pub async fn with_account(site: &Site) -> Device {
    let (org, enrolment) = organisation(&site.setup, &site.owner).await;
    let reserved = reserve(&site.setup, &site.owner, &org).await;
    assert_eq!(reserved.status, StatusCode::OK, "{:?}", reserved.body);
    let enrolled = site.setup.send(enrolment).await;
    assert_eq!(enrolled.status, StatusCode::CREATED, "{:?}", enrolled.body);
    verify(&site.setup, &org).await;
    org
}
