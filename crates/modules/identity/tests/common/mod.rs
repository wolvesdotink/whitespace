//! Helpers shared by the identity integration tests: a hub with a manual
//! clock on a database from `sqlx::test`, and the client side of the
//! protocol.

#![allow(dead_code)]

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Request, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use ws_core::{AppState, ModuleRegistry};
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_identity::{Identity, IdentityVerifier, ManualClock};
use ws_protocol::identity::{
    Audience, DeviceCertificate, DeviceRevocation, HttpRequest, RequestNonce, RequestSignature,
    SignOut,
};
use ws_protocol::{AccountId, KeyId, StructureType, UnixTime};

/// The time the manual clock starts at.
pub const T0: u64 = 1_800_000_000;

/// Upper bound for any wait. Tests that pass never wait this long.
const WAIT_LIMIT: Duration = Duration::from_secs(30);

pub fn root_key() -> SigningKey {
    SigningKey::generate(SignatureAlgorithm::MlDsa87).unwrap_or_else(|err| panic!("{err}"))
}

pub fn device_key() -> SigningKey {
    SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|err| panic!("{err}"))
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn b64(bytes: &[u8]) -> String {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes)
}

pub fn unb64(text: &str) -> Vec<u8> {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(text)
        .unwrap_or_else(|err| panic!("{err}"))
}

pub fn key_id(key: &SigningKey) -> KeyId {
    KeyId::of(key.verifying_key())
}

pub fn certificate(root: &SigningKey, account: AccountId, device: &SigningKey, at: u64) -> Vec<u8> {
    DeviceCertificate::new(account, device.verifying_key(), UnixTime::from_secs(at))
        .and_then(|c| c.sign(root))
        .unwrap_or_else(|err| panic!("{err}"))
        .as_bytes()
        .to_vec()
}

pub fn revocation(root: &SigningKey, account: AccountId, revoked: KeyId, at: u64) -> Vec<u8> {
    DeviceRevocation::new(account, revoked, UnixTime::from_secs(at))
        .sign(root)
        .unwrap_or_else(|err| panic!("{err}"))
        .as_bytes()
        .to_vec()
}

pub fn sign_out(device: &SigningKey, account: AccountId, at: u64) -> Vec<u8> {
    SignOut::new(account, UnixTime::from_secs(at))
        .sign(device)
        .unwrap_or_else(|err| panic!("{err}"))
        .as_bytes()
        .to_vec()
}

/// An envelope built by hand, for cases the protocol crate refuses to
/// build: `signer` signs it with the context of `structure`, whatever its
/// parameter set, and the header names `key_id`.
pub fn raw_envelope(
    structure: StructureType,
    key_id: KeyId,
    signer: &SigningKey,
    payload: &[u8],
) -> Vec<u8> {
    let mut bytes = b"wssp".to_vec();
    bytes.push(1);
    bytes.push(structure.code());
    bytes.extend_from_slice(key_id.as_bytes());
    bytes.extend_from_slice(
        &u32::try_from(payload.len())
            .unwrap_or(u32::MAX)
            .to_be_bytes(),
    );
    bytes.extend_from_slice(payload);
    let signature = signer
        .sign(&structure.context(), &bytes)
        .unwrap_or_else(|err| panic!("{err}"));
    bytes.extend_from_slice(signature.as_bytes());
    bytes
}

/// A response with its body read.
#[derive(Debug)]
pub struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Value,
}

impl Reply {
    /// Asserts a problem with this status and code.
    #[track_caller]
    pub fn assert_refused(&self, status: StatusCode, code: &str) {
        assert_eq!(self.status, status, "{:#}", self.body);
        assert_eq!(self.body["code"], code, "{:#}", self.body);
        assert_eq!(self.body["status"], status.as_u16());
        assert_eq!(
            self.headers.get("content-type").map(|v| v.as_bytes()),
            Some(&b"application/problem+json"[..])
        );
        let challenge = self.headers.get("www-authenticate").map(|v| v.as_bytes());
        if status == StatusCode::UNAUTHORIZED {
            assert_eq!(challenge, Some(&b"Whitespace-Signature"[..]));
        } else {
            assert_eq!(challenge, None);
        }
    }

    #[track_caller]
    pub fn assert_status(&self, status: StatusCode) -> &Value {
        assert_eq!(self.status, status, "{:#}", self.body);
        &self.body
    }
}

/// An account created through the routes, with its keys.
pub struct Account {
    pub id: AccountId,
    pub root: SigningKey,
    pub device: SigningKey,
}

impl Account {
    pub fn hex(&self) -> String {
        hex(self.id.as_bytes())
    }
}

/// A hub on a test database, with a manual clock.
#[derive(Clone)]
pub struct Hub {
    pub router: Router,
    pub pool: PgPool,
    pub clock: Arc<ManualClock>,
    pub audience: Audience,
}

impl Hub {
    pub async fn start(pool: PgPool) -> Self {
        let clock = Arc::new(ManualClock::new(T0));
        let mut registry = ModuleRegistry::new();
        registry
            .register(Identity::with_clock(clock.clone()))
            .unwrap_or_else(|err| panic!("{err}"));
        registry
            .migrate(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let audience = Audience::of(root_key().verifying_key());
        let state = AppState::new(pool.clone())
            .with_request_verifier(IdentityVerifier::with_clock(audience, clock.clone()));
        let (router, _) = registry.router().split_for_parts();
        Self {
            router: router.with_state(state),
            pool,
            clock,
            audience,
        }
    }

    pub fn now(&self) -> u64 {
        use ws_identity::Clock;
        self.clock.now().as_secs()
    }

    pub async fn send(&self, request: Request<Body>) -> Reply {
        let response = self
            .router
            .clone()
            .oneshot(request)
            .await
            .unwrap_or_else(|err| match err {});
        let (parts, body) = response.into_parts();
        let bytes = to_bytes(body, usize::MAX)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let body = if bytes.is_empty() {
            Value::Null
        } else {
            serde_json::from_slice(&bytes)
                .unwrap_or_else(|err| panic!("not JSON ({err}): {bytes:?}"))
        };
        Reply {
            status: parts.status,
            headers: parts.headers,
            body,
        }
    }

    pub async fn post(&self, path: &str, body: Value) -> Reply {
        self.send(post_request(path, &body.to_string())).await
    }

    pub async fn reserve(&self, root: &SigningKey) -> AccountId {
        let reply = self
            .post(
                "/identity/reservations",
                json!({"root_key": b64(root.verifying_key().as_bytes())}),
            )
            .await;
        let body = reply.assert_status(StatusCode::CREATED);
        let text = body["account"].as_str().unwrap_or_else(|| panic!("{body}"));
        let bytes: Vec<u8> = (0..16)
            .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap_or_default())
            .collect();
        AccountId::from_bytes(bytes.try_into().unwrap_or_else(|_| panic!("{text}")))
    }

    pub async fn complete(&self, account: AccountId, certificate: &[u8]) -> Reply {
        self.post(
            "/identity/accounts",
            json!({"account": hex(account.as_bytes()), "certificate": b64(certificate)}),
        )
        .await
    }

    /// Creates an account with one device through the routes.
    pub async fn create_account(&self) -> Account {
        let root = root_key();
        let device = device_key();
        let id = self.reserve(&root).await;
        let reply = self
            .complete(id, &certificate(&root, id, &device, self.now()))
            .await;
        reply.assert_status(StatusCode::CREATED);
        Account { id, root, device }
    }

    pub async fn add_certificate(&self, account: &Account, certificate: &[u8]) -> Reply {
        self.post(
            &format!("/identity/accounts/{}/certificates", account.hex()),
            json!({"certificate": b64(certificate)}),
        )
        .await
    }

    /// Certifies `device` for `account` through the routes.
    pub async fn add_device(&self, account: &Account, device: &SigningKey) {
        let certificate = certificate(&account.root, account.id, device, self.now());
        self.add_certificate(account, &certificate)
            .await
            .assert_status(StatusCode::CREATED);
    }

    pub async fn revoke(&self, account: &Account, envelope: &[u8]) -> Reply {
        self.post(
            &format!("/identity/accounts/{}/revocations", account.hex()),
            json!({"revocation": b64(envelope)}),
        )
        .await
    }

    pub async fn sign_out(&self, account: &Account, envelope: &[u8]) -> Reply {
        self.post(
            &format!("/identity/accounts/{}/sign-outs", account.hex()),
            json!({"sign_out": b64(envelope)}),
        )
        .await
    }

    /// A signed GET of the keys of `target`, signed by `device` of
    /// `account` at `time`.
    pub fn signed_keys_request(
        &self,
        account: AccountId,
        device: &SigningKey,
        target: AccountId,
        time: u64,
    ) -> Request<Body> {
        let path = format!("/identity/accounts/{}/keys", hex(target.as_bytes()));
        let header = sign(
            device,
            account,
            &self.audience,
            "GET",
            &path,
            "",
            b"",
            time,
            None,
        );
        Request::get(&path)
            .header("whitespace-signature", header)
            .body(Body::empty())
            .unwrap_or_else(|err| panic!("{err}"))
    }

    /// Sends a signed GET of the account's own keys, signed by `device`.
    pub async fn read_keys(&self, account: &Account, device: &SigningKey) -> Reply {
        let request = self.signed_keys_request(account.id, device, account.id, self.now());
        self.send(request).await
    }

    /// Waits until `n` backends in this test's database wait for a lock.
    pub async fn wait_for_lock_waiters(&self, n: i64) {
        let deadline = Instant::now() + WAIT_LIMIT;
        loop {
            let waiting: i64 = sqlx::query_scalar(
                "SELECT count(DISTINCT l.pid) FROM pg_locks l
                 JOIN pg_stat_activity a ON a.pid = l.pid
                 WHERE a.datname = current_database() AND NOT l.granted",
            )
            .fetch_one(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
            if waiting >= n {
                assert_eq!(waiting, n, "more backends wait than expected");
                return;
            }
            assert!(
                Instant::now() < deadline,
                "only {waiting} of {n} backends ever waited for a lock"
            );
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    }
}

/// The `Whitespace-Signature` value for a request.
#[allow(clippy::too_many_arguments)]
pub fn sign(
    device: &SigningKey,
    account: AccountId,
    audience: &Audience,
    method: &str,
    path: &str,
    query: &str,
    body: &[u8],
    time: u64,
    nonce: Option<[u8; 16]>,
) -> String {
    let request = HttpRequest::new(method, path, query, body);
    let time = UnixTime::from_secs(time);
    match nonce {
        Some(nonce) => RequestSignature::sign_with_nonce(
            device,
            account,
            audience,
            &request,
            time,
            RequestNonce::from_bytes(nonce),
        ),
        None => RequestSignature::sign(device, account, audience, &request, time),
    }
    .unwrap_or_else(|err| panic!("{err}"))
    .to_header_value()
}

pub fn post_request(path: &str, body: &str) -> Request<Body> {
    Request::post(path)
        .header("content-type", "application/json")
        .body(Body::from(body.to_owned()))
        .unwrap_or_else(|err| panic!("{err}"))
}
