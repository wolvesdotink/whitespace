//! Helpers shared by the identity tests: a hub with a manual clock on a
//! database from `sqlx::test`, and the client side of the protocol.
//!
//! The integration tests in `tests/` and the unit tests in `src/tests`
//! both include this file. In the second case it is part of the crate,
//! which names itself `ws_identity` for that reason.

#![allow(dead_code, reason = "each test target uses part of these helpers")]

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Request, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use ws_core::{AppState, ExportHeaderSigner, ModuleRegistry};
use ws_crypto::{ContentHash, DecapsulationKey, KemAlgorithm, SignatureAlgorithm, SigningKey};
use ws_identity::{
    CurrentTerms, Identity, IdentityDirectory, IdentityVerifier, ManualClock, SignUp,
};
use ws_protocol::directory::{HubKeyCertificate, HubKeyRole, HubKeyState, HubKeyring};
use ws_protocol::identity::{
    AccountDeletion, Audience, BackupKey, DeviceCertificate, DeviceRevocation, DeviceState,
    ExpectedExport, ExportHeader, ExportOpenError, HttpRequest, Opener, OpenerEntry, OpenerKind,
    OpenerRequest, OpenerShare, Openers, RequestNonce, RequestSignature, RootKeyChange,
    RootKeyChangeFields, SignOut, SignedExportHeader, backup_key_pair, open_sealed_export,
    request_id,
};
use ws_protocol::{AccountId, KeyId, StructureType, UnixTime};

/// The time the manual clock starts at.
pub const T0: u64 = 1_800_000_000;

/// Upper bound for any wait. Tests that pass never wait this long.
pub const WAIT_LIMIT: Duration = Duration::from_secs(30);

/// How many tests of one test binary hold a site at once.
///
/// `sqlx::test` gives all tests of one process their connections from one
/// pool of at most 20, and each test at most 5 of them. A test that parks a
/// transaction at a hook while another connection waits for its lock holds
/// several connections at once. Without a bound, enough such tests could
/// hold all 20 while each waits for one more, and the waits would time out.
/// Three sites at a time hold at most 15, so the harness and the tests
/// without a site always find one. The observer that counts lock waiters
/// uses a connection of its own outside the pool, see [`lock_waiters`].
pub const DATABASE_SLOTS: usize = 3;

static SLOTS: tokio::sync::Semaphore = tokio::sync::Semaphore::const_new(DATABASE_SLOTS);

/// One of the [`DATABASE_SLOTS`], held for as long as any clone of the site
/// that took it lives.
pub async fn database_slot() -> Arc<tokio::sync::SemaphorePermit<'static>> {
    Arc::new(SLOTS.acquire().await.unwrap_or_else(|err| panic!("{err}")))
}

/// Waits until `n` backends in the database of `pool` wait for a lock.
///
/// It polls on a connection of its own, opened outside `pool`, so a test
/// whose pool connections all wait for locks can still observe them.
pub async fn lock_waiters(pool: &PgPool, n: i64) {
    use sqlx::Connection;
    let mut conn = sqlx::PgConnection::connect_with(&pool.connect_options())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let deadline = Instant::now() + WAIT_LIMIT;
    loop {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(DISTINCT l.pid) FROM pg_locks l
             JOIN pg_stat_activity a ON a.pid = l.pid
             WHERE a.datname = current_database() AND NOT l.granted",
        )
        .fetch_one(&mut conn)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        if waiting >= n {
            assert_eq!(waiting, n, "more backends wait than expected");
            break;
        }
        assert!(
            Instant::now() < deadline,
            "only {waiting} of {n} backends ever waited for a lock"
        );
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
    conn.close().await.unwrap_or_else(|err| panic!("{err}"));
}

/// How long [`single_connection_pool`] waits for its connection: longer
/// than [`WAIT_LIMIT`], so a test that bounds a call by `WAIT_LIMIT` fails
/// if the call waits for a second connection of that pool.
pub const SINGLE_POOL_ACQUIRE: Duration = Duration::from_secs(60);

/// A pool of one connection to the database of `pool`, as a hub with
/// `WS_DATABASE_POOL_SIZE=1` has. Close it before the test ends.
pub async fn single_connection_pool(pool: &PgPool) -> PgPool {
    sqlx::postgres::PgPoolOptions::new()
        .max_connections(1)
        .acquire_timeout(SINGLE_POOL_ACQUIRE)
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap_or_else(|err| panic!("{err}"))
}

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

pub fn deletion(root: &SigningKey, account: AccountId, audience: &Audience, at: u64) -> Vec<u8> {
    AccountDeletion::new(account, *audience, UnixTime::from_secs(at))
        .sign(root)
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

/// The account id in the answer to a reservation.
pub fn account_of(reservation: &Value) -> AccountId {
    let text = reservation["account"]
        .as_str()
        .unwrap_or_else(|| panic!("{reservation}"));
    let bytes: Vec<u8> = (0..16)
        .map(|i| u8::from_str_radix(&text[2 * i..2 * i + 2], 16).unwrap_or_default())
        .collect();
    AccountId::from_bytes(bytes.try_into().unwrap_or_else(|_| panic!("{text}")))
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
    state: AppState,
    pub pool: PgPool,
    pub clock: Arc<ManualClock>,
    pub audience: Audience,
    /// The hub root key, whose key id is the audience.
    pub hub_root: Arc<SigningKey>,
    /// This test's database slot, see [`DATABASE_SLOTS`].
    pub slot: Arc<tokio::sync::SemaphorePermit<'static>>,
    /// Set it to false, and the export signer's configuration check
    /// refuses, as when another process activated another hub key
    /// configuration.
    pub configuration_active: Arc<AtomicBool>,
}

impl Hub {
    pub async fn start(pool: PgPool) -> Self {
        Self::start_with(pool, |identity, verifier| (identity, verifier)).await
    }

    /// A hub whose module and verifier `configure` may change first, for
    /// example to add test hooks.
    pub async fn start_with(
        pool: PgPool,
        configure: impl FnOnce(Identity, IdentityVerifier) -> (Identity, IdentityVerifier),
    ) -> Self {
        let slot = database_slot().await;
        let clock = Arc::new(ManualClock::new(T0));
        let hub_root = Arc::new(root_key());
        let audience = Audience::of(hub_root.verifying_key());
        let (identity, verifier) = configure(
            Identity::with_clock(clock.clone()),
            IdentityVerifier::with_clock(audience, clock.clone()),
        );
        let mut registry = ModuleRegistry::new();
        registry
            .register(identity)
            .unwrap_or_else(|err| panic!("{err}"));
        registry
            .migrate(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        // The row the test signer's configuration check takes shared, as
        // the directory's check takes its configuration row.
        sqlx::raw_sql(
            "CREATE SCHEMA IF NOT EXISTS test_fence;
             CREATE TABLE IF NOT EXISTS test_fence.configuration (singleton boolean PRIMARY KEY);
             INSERT INTO test_fence.configuration VALUES (true) ON CONFLICT DO NOTHING;",
        )
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        let signer = TestExportSigner::new(&hub_root);
        let configuration_active = Arc::clone(&signer.active);
        let state = AppState::new(pool.clone())
            .with_request_verifier(verifier)
            .with_account_standing(IdentityDirectory::with_clock(clock.clone()))
            .with_account_exports(registry.account_exports())
            .with_export_signer(signer);
        let (router, _) = registry.router().split_for_parts();
        Self {
            router: router.with_state(state.clone()),
            state,
            pool,
            clock,
            audience,
            hub_root,
            slot,
            configuration_active,
        }
    }

    /// This hub after a restart with the terms `texts`, none for none.
    pub fn publishing(&self, texts: &[&str]) -> Self {
        let texts = texts.iter().map(|text| (*text).to_owned());
        self.restarted(self.state.clone().with_extension(CurrentTerms::new(texts)))
    }

    /// This hub after a restart that opens it to `sign_up`.
    pub fn open_to(&self, sign_up: SignUp) -> Self {
        self.restarted(self.state.clone().with_extension(sign_up))
    }

    /// This hub after a restart with `acts_for`, which says who may act for an
    /// organisation.
    pub fn acting(&self, acts_for: impl ws_core::ActsFor) -> Self {
        self.restarted(self.state.clone().with_acts_for(acts_for))
    }

    /// This hub after a restart that opens it to accounts of organisations.
    pub fn with_voices(&self) -> Self {
        self.restarted(self.state.clone().with_extension(ws_core::VoicesOpen))
    }

    fn restarted(&self, state: AppState) -> Self {
        let mut registry = ModuleRegistry::new();
        registry
            .register(Identity::with_clock(self.clock.clone()))
            .unwrap_or_else(|err| panic!("{err}"));
        let (router, _) = registry.router().split_for_parts();
        Self {
            router: router.with_state(state),
            ..self.clone()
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

    /// Sends `request` and returns the status, the headers and the body as
    /// bytes, for bodies that are not one JSON value.
    pub async fn send_raw(&self, request: Request<Body>) -> (StatusCode, HeaderMap, Vec<u8>) {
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
        (parts.status, parts.headers, bytes.to_vec())
    }

    /// The deletion `envelope` of `account`, in a request signed by `signer`.
    pub fn deletion_request(
        &self,
        account: &Account,
        envelope: &[u8],
        signer: &SigningKey,
    ) -> Request<Body> {
        self.signed_post(
            &format!("/identity/accounts/{}/deletion", account.hex()),
            &json!({"deletion": b64(envelope)}),
            signer,
            account.id,
        )
    }

    /// Sends the deletion `envelope` from the device that created the
    /// account, which is never new.
    pub async fn delete(&self, account: &Account, envelope: &[u8]) -> Reply {
        let request = self.deletion_request(account, envelope, &account.device);
        self.send(request).await
    }

    /// Deletes `account` with a deletion signed now by its root key.
    pub async fn delete_account(&self, account: &Account) -> Reply {
        let envelope = deletion(&account.root, account.id, &self.audience, self.now());
        self.delete(account, &envelope).await
    }

    /// The signed export request of `account`'s data, signed by `device` of
    /// `signer` at the current time, with a fresh recipient key.
    pub fn export_request(
        &self,
        account: AccountId,
        device: &SigningKey,
        signer: AccountId,
    ) -> Request<Body> {
        self.begin_export(account, device, signer).0
    }

    /// As [`export_request`](Self::export_request), with what the device
    /// keeps to open the answer.
    pub fn begin_export(
        &self,
        account: AccountId,
        device: &SigningKey,
        signer: AccountId,
    ) -> (Request<Body>, Recipient) {
        let key = DecapsulationKey::generate(KemAlgorithm::MlKem1024)
            .unwrap_or_else(|err| panic!("{err}"));
        let path = format!("/identity/accounts/{}/export", hex(account.as_bytes()));
        let body = json!({"recipient_key": b64(key.encapsulation_key().as_bytes())}).to_string();
        let header = sign(
            device,
            signer,
            &self.audience,
            "POST",
            &path,
            "",
            body.as_bytes(),
            self.now(),
            None,
        );
        let request = request_id(
            &RequestSignature::from_header(&header).unwrap_or_else(|err| panic!("{err}")),
        );
        let recipient = Recipient {
            key,
            account,
            request,
        };
        let request = Request::post(&path)
            .header("content-type", "application/json")
            .header("whitespace-signature", header)
            .body(Body::from(body))
            .unwrap_or_else(|err| panic!("{err}"));
        (request, recipient)
    }

    /// Verifies and decrypts a sealed export as the device does, with a
    /// keyring that holds only the hub root key.
    pub fn open_export(
        &self,
        recipient: &Recipient,
        bytes: &[u8],
    ) -> Result<Vec<u8>, ExportOpenError> {
        let keyring =
            HubKeyring::new(self.hub_root.verifying_key()).unwrap_or_else(|err| panic!("{err}"));
        open_sealed_export(
            bytes,
            &recipient.key,
            keyring,
            ExpectedExport {
                account: recipient.account,
                request: recipient.request,
                recipient: recipient.key.encapsulation_key(),
            },
            UnixTime::from_secs(self.now()),
        )
        .map(|bundle| bundle.to_vec())
    }

    /// Sends `request` and reads the body until it ends or fails. Returns
    /// the status, the headers, every byte that arrived and whether the
    /// body ended with an error.
    pub async fn send_stream(
        &self,
        request: Request<Body>,
    ) -> (StatusCode, HeaderMap, Vec<u8>, bool) {
        use futures_util::StreamExt;
        let response = self
            .router
            .clone()
            .oneshot(request)
            .await
            .unwrap_or_else(|err| match err {});
        let (parts, body) = response.into_parts();
        let mut stream = body.into_data_stream();
        let mut bytes = Vec::new();
        let mut failed = false;
        while let Some(piece) = stream.next().await {
            match piece {
                Ok(piece) => bytes.extend_from_slice(&piece),
                Err(_) => {
                    failed = true;
                    break;
                }
            }
        }
        (parts.status, parts.headers, bytes, failed)
    }

    /// Exports `account` as its device does, and returns the lines of the
    /// opened bundle.
    pub async fn export_lines(&self, account: &Account) -> Vec<Value> {
        let (request, recipient) = self.begin_export(account.id, &account.device, account.id);
        let (status, _, bytes, failed) = self.send_stream(request).await;
        assert_eq!(
            status,
            StatusCode::OK,
            "{}",
            String::from_utf8_lossy(&bytes)
        );
        assert!(!failed);
        let plaintext = self
            .open_export(&recipient, &bytes)
            .unwrap_or_else(|err| panic!("{err}"));
        ws_core::check_bundle(&plaintext).unwrap_or_else(|err| panic!("{err}"));
        json_lines(&plaintext)
    }

    pub async fn post(&self, path: &str, body: Value) -> Reply {
        self.send(post_request(path, &body.to_string())).await
    }

    /// A POST signed by `signer` for `account`, at the current time.
    pub fn signed_post(
        &self,
        path: &str,
        body: &Value,
        signer: &SigningKey,
        account: AccountId,
    ) -> Request<Body> {
        self.signed_request("POST", path, body.to_string(), signer, account)
    }

    /// A request of any method, signed by `signer` of `account`.
    pub fn signed_request(
        &self,
        method: &str,
        path: &str,
        body: String,
        signer: &SigningKey,
        account: AccountId,
    ) -> Request<Body> {
        let header = sign(
            signer,
            account,
            &self.audience,
            method,
            path,
            "",
            body.as_bytes(),
            self.now(),
            None,
        );
        Request::builder()
            .method(method)
            .uri(path)
            .header("content-type", "application/json")
            .header("whitespace-signature", header)
            .body(Body::from(body))
            .unwrap_or_else(|err| panic!("{err}"))
    }

    pub async fn reserve(&self, root: &SigningKey) -> AccountId {
        let reply = self
            .post(
                "/identity/reservations",
                json!({"root_key": b64(root.verifying_key().as_bytes())}),
            )
            .await;
        account_of(reply.assert_status(StatusCode::CREATED))
    }

    /// The request that creates `account` with `certificate`, signed by
    /// `signer`, which should be the device key the certificate certifies.
    pub fn creation(
        &self,
        account: AccountId,
        certificate: &[u8],
        signer: &SigningKey,
    ) -> Request<Body> {
        self.signed_post(
            "/identity/accounts",
            &json!({"account": hex(account.as_bytes()), "certificate": b64(certificate)}),
            signer,
            account,
        )
    }

    /// Creates `account` with `certificate`, signed by `signer`.
    pub async fn complete(
        &self,
        account: AccountId,
        certificate: &[u8],
        signer: &SigningKey,
    ) -> Reply {
        self.send(self.creation(account, certificate, signer)).await
    }

    /// Creates an account with one device through the routes.
    pub async fn create_account(&self) -> Account {
        let root = root_key();
        let device = device_key();
        let id = self.reserve(&root).await;
        let reply = self
            .complete(id, &certificate(&root, id, &device, self.now()), &device)
            .await;
        reply.assert_status(StatusCode::CREATED);
        Account { id, root, device }
    }

    /// Adds `certificate` to `account`, in a request signed by `signer`,
    /// which should be the device key the certificate certifies.
    pub async fn add_certificate(
        &self,
        account: &Account,
        certificate: &[u8],
        signer: &SigningKey,
    ) -> Reply {
        let request = self.signed_post(
            &format!("/identity/accounts/{}/certificates", account.hex()),
            &json!({"certificate": b64(certificate)}),
            signer,
            account.id,
        );
        self.send(request).await
    }

    /// Certifies `device` for `account` through the routes.
    pub async fn add_device(&self, account: &Account, device: &SigningKey) {
        let certificate = certificate(&account.root, account.id, device, self.now());
        self.add_certificate(account, &certificate, device)
            .await
            .assert_status(StatusCode::CREATED);
    }

    /// The request with which `signer` asks for the revocation `envelope`.
    pub fn revocation_request(
        &self,
        account: &Account,
        envelope: &[u8],
        signer: &SigningKey,
    ) -> Request<Body> {
        self.signed_post(
            &format!("/identity/accounts/{}/revocations", account.hex()),
            &json!({"revocation": b64(envelope)}),
            signer,
            account.id,
        )
    }

    /// Sends the revocation `envelope` from the device that created the
    /// account, which is never new.
    pub async fn revoke(&self, account: &Account, envelope: &[u8]) -> Reply {
        let request = self.revocation_request(account, envelope, &account.device);
        self.send(request).await
    }

    /// Adds two new devices, of which the first blocks the second. Returns
    /// the second, which is paused, and the revocation that waits.
    pub async fn add_paused_device(&self, account: &Account) -> (SigningKey, Vec<u8>) {
        let mut devices = [(); 2].map(|()| device_key());
        devices.sort_by_key(key_id);
        for device in &devices {
            self.add_device(account, device).await;
        }
        let [signer, paused] = devices;
        let envelope = revocation(&account.root, account.id, key_id(&paused), self.now());
        let request = self.revocation_request(account, &envelope, &signer);
        self.send(request).await.assert_status(StatusCode::ACCEPTED);
        (paused, envelope)
    }

    /// A change of the account's root key to `new_root`, signed now, after
    /// the change `previous`.
    pub fn root_key_change(
        &self,
        account: &Account,
        new_root: &SigningKey,
        previous: Option<&[u8]>,
        kept: &[&SigningKey],
        ended: &[&SigningKey],
    ) -> Vec<u8> {
        let kept = kept.iter().map(|key| (key_id(key), DeviceState::GoesOn));
        let ended = ended.iter().map(|key| (key_id(key), DeviceState::Ended));
        let fields = RootKeyChangeFields {
            account: account.id,
            audience: self.audience,
            previous_change: previous.map(ContentHash::of),
            signed_at: UnixTime::from_secs(self.now()),
            devices: kept.chain(ended).collect(),
            extensions: Vec::new(),
        };
        RootKeyChange::sign(fields, &account.root, new_root)
            .unwrap_or_else(|err| panic!("{err}"))
            .as_bytes()
            .to_vec()
    }

    /// Sends the root key change `envelope` in a request signed by `signer`.
    pub async fn change_root_key(
        &self,
        account: &Account,
        envelope: &[u8],
        signer: &SigningKey,
    ) -> Reply {
        let request = self.signed_post(
            &format!("/identity/accounts/{}/root-key-changes", account.hex()),
            &json!({"change": b64(envelope)}),
            signer,
            account.id,
        );
        self.send(request).await
    }

    /// The backup key statement `number` of `root`, signed now for `account`.
    pub fn backup_key(&self, account: &Account, root: &SigningKey, number: u32) -> Vec<u8> {
        let now = UnixTime::from_secs(self.now());
        backup_key_pair(root)
            .and_then(|pair| BackupKey::new(account.id, pair.encapsulation_key(), number, now))
            .and_then(|statement| statement.sign(root))
            .unwrap_or_else(|err| panic!("{err}"))
            .as_bytes()
            .to_vec()
    }

    /// The entry of the key file whose bytes are all `byte`, for `account`.
    pub fn key_file(&self, account: &Account, byte: u8) -> OpenerEntry {
        self.key_file_for(account.id, &account.root, byte)
    }

    fn key_file_for(&self, account: AccountId, root: &SigningKey, byte: u8) -> OpenerEntry {
        let (root, now) = (root.verifying_key(), self.at_now());
        let kind = OpenerKind::KeyFile;
        Opener::from_secret(&[byte; 32])
            .entry(&self.audience, account, root, kind, "file", now)
            .unwrap_or_else(|err| panic!("{err}"))
    }

    fn at_now(&self) -> UnixTime {
        UnixTime::from_secs(self.now())
    }

    /// The body with the list of `account` that has this `number` and a key file
    /// for each of `files`, whose bytes are all that one, with a copy for each.
    pub fn openers(&self, account: &Account, files: &[u8], number: u32) -> Value {
        self.openers_for(account.id, [&account.root; 2], files, number)
    }

    /// As [`openers`](Self::openers), with key files that were made for the root
    /// key `made_for`, signed by `root`.
    pub fn openers_for(
        &self,
        account: AccountId,
        [made_for, root]: [&SigningKey; 2],
        files: &[u8],
        number: u32,
    ) -> Value {
        let now = self.at_now();
        let entries: Vec<_> = files
            .iter()
            .map(|file| self.key_file_for(account, made_for, *file))
            .collect();
        let shares = entries.iter().map(|entry| {
            let share = OpenerShare::seal(account, root, entry.public_key());
            b64(share.unwrap_or_else(|err| panic!("{err}")).as_bytes())
        });
        let shares: Vec<String> = shares.collect();
        let list = Openers::new(self.audience, account, entries, number, now)
            .and_then(|list| list.sign(root))
            .unwrap_or_else(|err| panic!("{err}"));
        json!({"openers": b64(list.as_bytes()), "shares": shares})
    }

    /// The body with which `device` asks for `entry`, signed now.
    pub fn asks(&self, account: &Account, device: &SigningKey, entry: &OpenerEntry) -> Value {
        let request = OpenerRequest::new(self.audience, account.id, entry.clone(), self.at_now());
        let request = request.sign(device).unwrap_or_else(|err| panic!("{err}"));
        json!({"request": b64(request.as_bytes())})
    }

    /// The account's first device asks for another key file. Returns the body
    /// it sent.
    pub async fn ask_for_opener(&self, account: &Account) -> Value {
        let body = self.asks(account, &account.device, &self.key_file(account, 8));
        let path = "/identity/opener-request";
        self.send(self.put_request(account, &account.device, path, &body))
            .await
            .assert_status(StatusCode::NO_CONTENT);
        body
    }

    /// A request that puts `body` to `path`, signed by `device`.
    pub fn put_request(
        &self,
        account: &Account,
        device: &SigningKey,
        path: &str,
        body: &Value,
    ) -> Request<Body> {
        self.signed_request("PUT", path, body.to_string(), device, account.id)
    }

    /// Gives `account` its first list of openers. Returns the body it sent.
    pub async fn put_first_opener(&self, account: &Account) -> Value {
        let body = self.openers(account, &[7], 1);
        self.send(self.put_request(account, &account.device, "/identity/openers", &body))
            .await
            .assert_status(StatusCode::NO_CONTENT);
        body
    }

    /// The request with which a device of `account` sets the backup key.
    pub fn backup_key_request(&self, account: &Account, envelope: &[u8]) -> Request<Body> {
        let body = json!({"statement": b64(envelope)}).to_string();
        let (path, device) = ("/identity/backup-key", &account.device);
        self.signed_request("PUT", path, body, device, account.id)
    }

    pub async fn put_backup_key(&self, account: &Account, envelope: &[u8]) -> Reply {
        self.send(self.backup_key_request(account, envelope)).await
    }

    /// The statement that the hub has for `account`, in base64url, or null.
    pub async fn read_backup_key(&self, account: &Account) -> Value {
        let (path, device) = ("/identity/backup-key", &account.device);
        let request = self.signed_request("GET", path, String::new(), device, account.id);
        let reply = self.send(request).await;
        reply.assert_status(StatusCode::OK)["statement"].clone()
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
        lock_waiters(&self.pool, n).await;
    }
}

/// The `Whitespace-Signature` value for a request.
#[expect(
    clippy::too_many_arguments,
    reason = "one per part of the request under test"
)]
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

/// Two identical copies of `request`, signature header included.
pub async fn copies(request: Request<Body>) -> (Request<Body>, Request<Body>) {
    let (parts, body) = request.into_parts();
    let bytes = to_bytes(body, usize::MAX)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let copy = || {
        let mut builder = Request::builder()
            .method(parts.method.clone())
            .uri(parts.uri.clone());
        for (name, value) in &parts.headers {
            builder = builder.header(name, value);
        }
        builder
            .body(Body::from(bytes.clone()))
            .unwrap_or_else(|err| panic!("{err}"))
    };
    (copy(), copy())
}

/// The number of replay records of `key`.
pub async fn replay_records_of(pool: &PgPool, key: KeyId) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM identity.replay_records WHERE key_id = $1")
        .bind(&key.as_bytes()[..])
        .fetch_one(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
}

/// The value of the hub clock stored in the database.
pub async fn stored_clock(pool: &PgPool) -> u64 {
    let value: i64 = sqlx::query_scalar("SELECT value FROM identity.clock")
        .fetch_one(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    u64::try_from(value).unwrap_or_else(|err| panic!("{err}"))
}

/// The lines of a JSON Lines body, each parsed.
pub fn json_lines(bytes: &[u8]) -> Vec<Value> {
    assert_eq!(bytes.last(), Some(&b'\n'), "a bundle ends with a newline");
    bytes[..bytes.len() - 1]
        .split(|&b| b == b'\n')
        .map(|line| serde_json::from_slice(line).unwrap_or_else(|err| panic!("{err}")))
        .collect()
}

pub fn post_request(path: &str, body: &str) -> Request<Body> {
    Request::post(path)
        .header("content-type", "application/json")
        .body(Body::from(body.to_owned()))
        .unwrap_or_else(|err| panic!("{err}"))
}

/// What a device keeps while it waits for its export: the decapsulation
/// key, and the account and request id the answer must name.
pub struct Recipient {
    pub key: DecapsulationKey,
    pub account: AccountId,
    pub request: ws_crypto::ContentHash,
}

/// The hub's signer of export headers in these tests: a directory key
/// certified by the test hub's root key.
pub struct TestExportSigner {
    key: SigningKey,
    certificate: Vec<u8>,
    keyring: HubKeyring,
    /// Whether the configuration check passes, see
    /// [`Hub::configuration_active`].
    active: Arc<AtomicBool>,
}

/// Until when the certificate of [`TestExportSigner`] is valid.
pub const SIGNER_VALID_UNTIL: u64 = T0 + 30 * 86_400;

impl TestExportSigner {
    pub fn new(hub_root: &SigningKey) -> Self {
        let key =
            SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap_or_else(|err| panic!("{err}"));
        let certificate = HubKeyCertificate::new(
            HubKeyRole::Directory,
            key.verifying_key(),
            UnixTime::from_secs(T0 - 3600),
            UnixTime::from_secs(SIGNER_VALID_UNTIL),
            HubKeyState::Active,
        )
        .and_then(|c| c.sign(hub_root))
        .unwrap_or_else(|err| panic!("{err}"))
        .as_bytes()
        .to_vec();
        let mut keyring =
            HubKeyring::new(hub_root.verifying_key()).unwrap_or_else(|err| panic!("{err}"));
        keyring
            .add(&certificate, UnixTime::from_secs(T0))
            .unwrap_or_else(|err| panic!("{err}"));
        Self {
            key,
            certificate,
            keyring,
            active: Arc::new(AtomicBool::new(true)),
        }
    }
}

impl ExportHeaderSigner for TestExportSigner {
    fn sign(&self, header: &ExportHeader) -> Result<SignedExportHeader, ws_protocol::Error> {
        header.sign(&self.key)
    }

    fn certificates(&self) -> Vec<Vec<u8>> {
        vec![self.certificate.clone()]
    }

    fn check_usable(&self, at: UnixTime) -> Result<(), ws_protocol::Error> {
        ws_protocol::identity::check_export_signer(&self.keyring, &key_id(&self.key), at)
    }

    /// Takes the row of `test_fence.configuration` shared on the export's
    /// connection, as the directory's check takes its configuration row.
    /// Only a test that stands for a start takes the row exclusively.
    fn check_configuration<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
    ) -> ws_core::LookupFuture<'a, ()> {
        Box::pin(async move {
            sqlx::query("SELECT 1 FROM test_fence.configuration WHERE singleton FOR SHARE")
                .execute(&mut *conn)
                .await?;
            if self.active.load(Ordering::SeqCst) {
                Ok(())
            } else {
                Err(ws_core::LookupError::HubKeyUnusable(
                    "another process activated a different hub key configuration".to_owned(),
                ))
            }
        })
    }
}
