//! Helpers shared by the directory tests: the module on a database from
//! `sqlx::test`, a stand-in for the identity module's records and clock,
//! the hub's keys, a viewer, and requests to the routes.
//!
//! The integration tests in `tests/` and the unit tests in `src/tests`
//! both include this file. In the second case it is part of the crate,
//! which names itself `ws_directory` for that reason.
//!
//! This crate may not depend on the identity module, so its records are a
//! stand-in in the test schema `test_identity`. They hold real envelopes:
//! root keys, device certificates signed by them, and revocations and
//! sign-outs, so the answers the module signs verify. The stand-in locks
//! as the identity module does: a lookup locks a key's row `FOR SHARE`,
//! and [`Site::revoke`] locks it `FOR NO KEY UPDATE`, then reads the hub
//! clock and records that reading as R, keeping the first R. The hub
//! clock is the later of a hand-set system time and the stored value,
//! stored with an `UPDATE` that locks the clock row until the commit when
//! it moves the value forward, as in the identity module.
//!
//! The tests in `bins/ws-api` run the same routes with the real identity
//! module.

#![allow(dead_code, reason = "each test target uses part of these helpers")]

use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Request, StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::Value;
use sqlx::{PgConnection, PgPool};
use tower::ServiceExt;
use utoipa::openapi::OpenApi;
use ws_core::{
    AppState, DeviceKeyRecord, KeyDirectory, KeyRecords, LookupError, LookupFuture, ModuleRegistry,
    RecordedDevice, RecordedRevocation, RecordedRootKey,
};
use ws_crypto::{ContentHash, SignatureAlgorithm, SigningKey, VerifyingKey};
use ws_directory::{
    CertificateFile, Directory, DirectoryKey, ProviderSetting, SignedDirectory, StartError,
    StartSettings,
};
use ws_protocol::directory::{
    DirectoryState, HubKeyCertificate, HubKeyRole, HubKeyState, HubKeyring, RootKeyPins,
    SignedRootKeyStatement, VerifiedKeyStanding,
};
use ws_protocol::identity::{
    Audience, DeviceCertificate, DeviceRevocation, DeviceState, RootKeyChange, RootKeyChangeFields,
    SignOut,
};
use ws_protocol::{AccountId, Error, KeyId, UnixTime};

/// Upper bound for any wait. Tests that pass never wait this long.
pub const WAIT_LIMIT: Duration = Duration::from_secs(30);

/// The hub clock when a site starts.
pub const START: u64 = 1_800_000_000;

/// How long the directory key's certificate holds after [`START`], by
/// default: 30 days.
pub const DEFAULT_LIFETIME: u64 = 30 * 86_400;

/// The seeds of the test hub keys: obvious test values.
pub const ROOT_SEED: [u8; 32] = [0x01; 32];
pub const MEDIA_SEED: [u8; 32] = [0x02; 32];
pub const DIRECTORY_SEED: [u8; 32] = [0x03; 32];

pub fn t(secs: u64) -> UnixTime {
    UnixTime::from_secs(secs)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unb64(text: &str) -> Vec<u8> {
    URL_SAFE_NO_PAD
        .decode(text)
        .unwrap_or_else(|err| panic!("{err}: {text}"))
}

pub fn hub_root() -> SigningKey {
    SigningKey::from_random_seed(SignatureAlgorithm::MlDsa87, &ROOT_SEED)
}

pub fn working(seed: &[u8; 32]) -> SigningKey {
    SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, seed)
}

/// A certificate for the working key of `seed`, signed by the test root.
pub fn certificate(
    seed: &[u8; 32],
    role: HubKeyRole,
    issued_at: u64,
    valid_until: u64,
    state: HubKeyState,
) -> CertificateFile {
    let bytes = HubKeyCertificate::new(
        role,
        working(seed).verifying_key(),
        t(issued_at),
        t(valid_until),
        state,
    )
    .and_then(|c| c.sign(&hub_root()))
    .unwrap_or_else(|err| panic!("{err}"))
    .as_bytes()
    .to_vec();
    CertificateFile {
        name: format!("{role:?}-{issued_at}-{valid_until}"),
        bytes,
    }
}

/// The hub's certificates: the directory key certified from [`START`] for
/// `lifetime` seconds, and the media key for 30 days.
pub fn hub_certificates(lifetime: u64) -> Vec<CertificateFile> {
    vec![
        certificate(
            &DIRECTORY_SEED,
            HubKeyRole::Directory,
            START,
            START + lifetime,
            HubKeyState::Active,
        ),
        certificate(
            &MEDIA_SEED,
            HubKeyRole::Media,
            START,
            START + DEFAULT_LIFETIME,
            HubKeyState::Active,
        ),
    ]
}

/// An account of the stand-in: its id and root key.
pub struct Account {
    pub id: AccountId,
    pub root: SigningKey,
}

/// A device of an account: its key.
pub struct Device {
    pub account: AccountId,
    pub key: SigningKey,
}

impl Device {
    pub fn key_id(&self) -> KeyId {
        KeyId::of(self.key.verifying_key())
    }
}

/// One answer of the app.
#[derive(Debug)]
pub struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Value,
}

impl Reply {
    #[track_caller]
    pub fn ok(&self) -> &Value {
        assert_eq!(self.status, StatusCode::OK, "{:#}", self.body);
        &self.body
    }

    #[track_caller]
    pub fn assert_refused(&self, status: StatusCode, code: &str) {
        assert_eq!(self.status, status, "{:#}", self.body);
        assert_eq!(self.body["code"], code, "{:#}", self.body);
        assert_eq!(self.cache_control(), "no-store");
    }

    pub fn cache_control(&self) -> &str {
        self.headers
            .get(header::CACHE_CONTROL)
            .and_then(|v| v.to_str().ok())
            .unwrap_or_default()
    }

    /// The bytes of the base64url member `name`.
    pub fn bytes(&self, name: &str) -> Vec<u8> {
        unb64(self.ok()[name].as_str().unwrap_or_default())
    }

    /// The bytes of each base64url string of the list member `name`.
    pub fn list(&self, name: &str) -> Vec<Vec<u8>> {
        self.ok()[name]
            .as_array()
            .into_iter()
            .flatten()
            .map(|v| unb64(v.as_str().unwrap_or_default()))
            .collect()
    }
}

const TEST_SCHEMA: &str = "
CREATE SCHEMA IF NOT EXISTS test_identity;
CREATE TABLE IF NOT EXISTS test_identity.clock (value bigint NOT NULL);
CREATE TABLE IF NOT EXISTS test_identity.system_time (value bigint NOT NULL);
CREATE TABLE IF NOT EXISTS test_identity.accounts (
    account bytea PRIMARY KEY,
    root_key bytea NOT NULL,
    recorded_at bigint NOT NULL
);
CREATE TABLE IF NOT EXISTS test_identity.devices (
    key_id bytea PRIMARY KEY,
    account bytea NOT NULL REFERENCES test_identity.accounts,
    certificate bytea NOT NULL,
    certified_at bigint NOT NULL,
    revocation bytea,
    revoked_at bigint,
    left_out boolean
);
CREATE TABLE IF NOT EXISTS test_identity.changes (
    number bigserial PRIMARY KEY,
    account bytea NOT NULL REFERENCES test_identity.accounts,
    envelope bytea NOT NULL
);
";

fn lookup(err: sqlx::Error) -> LookupError {
    LookupError::Database(err)
}

fn from_db(value: i64) -> UnixTime {
    t(value.unsigned_abs())
}

type DeviceRow = (Vec<u8>, Vec<u8>, Vec<u8>, i64, Option<Vec<u8>>, Option<i64>);

fn key_of(bytes: &[u8]) -> KeyId {
    KeyId::from_bytes(bytes.try_into().unwrap_or([0; 32]))
}

fn texts(ids: &[KeyId]) -> Vec<Vec<u8>> {
    ids.iter().map(|id| id.as_bytes().to_vec()).collect()
}

fn account_of(bytes: &[u8]) -> AccountId {
    AccountId::from_bytes(bytes.try_into().unwrap_or([0; 16]))
}

fn recorded(row: DeviceRow) -> (KeyId, RecordedDevice) {
    let (key_id, account, certificate, certified_at, revocation, revoked_at) = row;
    let device = RecordedDevice {
        account: account_of(&account),
        certificate,
        certified_at: from_db(certified_at),
        revocation: revocation
            .zip(revoked_at)
            .map(|(envelope, at)| RecordedRevocation {
                envelope,
                revoked_at: from_db(at),
            }),
    };
    (key_of(&key_id), device)
}

/// The stand-in for the identity module's records and clock, see the
/// module docs.
pub struct TestIdentity;

impl KeyDirectory for TestIdentity {
    fn lock_device_key<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        key_id: &'a KeyId,
    ) -> LookupFuture<'a, Option<DeviceKeyRecord>> {
        Box::pin(async move {
            let keys = std::slice::from_ref(key_id);
            let devices = self.lock_recorded_devices(conn, keys).await?;
            Ok(devices.into_iter().next().map(|(_, d)| DeviceKeyRecord {
                account: d.account,
                key: Vec::new(),
                revoked_at: d.revocation.map(|r| r.revoked_at),
            }))
        })
    }

    fn device_keys<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _key_ids: &'a [KeyId],
    ) -> LookupFuture<'a, Vec<(KeyId, DeviceKeyRecord)>> {
        Box::pin(async move { Err(LookupError::Internal("the directory reads no key list")) })
    }

    fn hub_clock<'a>(&'a self, conn: &'a mut PgConnection) -> LookupFuture<'a, UnixTime> {
        self.hub_clock_at_least(conn, t(0))
    }

    fn peek_hub_clock<'a>(&'a self, conn: &'a mut PgConnection) -> LookupFuture<'a, UnixTime> {
        Box::pin(async move {
            let value: i64 = sqlx::query_scalar(
                "SELECT GREATEST((SELECT value FROM test_identity.system_time), value)
                 FROM test_identity.clock",
            )
            .fetch_one(&mut *conn)
            .await
            .map_err(lookup)?;
            Ok(from_db(value))
        })
    }

    fn hub_clock_at_least<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        floor: UnixTime,
    ) -> LookupFuture<'a, UnixTime> {
        Box::pin(async move {
            let system: i64 = sqlx::query_scalar("SELECT value FROM test_identity.system_time")
                .fetch_one(&mut *conn)
                .await
                .map_err(lookup)?;
            let reading = system.max(i64::try_from(floor.as_secs()).unwrap_or(i64::MAX));
            sqlx::query("UPDATE test_identity.clock SET value = $1 WHERE value < $1")
                .bind(reading)
                .execute(&mut *conn)
                .await
                .map_err(lookup)?;
            let value: i64 = sqlx::query_scalar("SELECT value FROM test_identity.clock")
                .fetch_one(&mut *conn)
                .await
                .map_err(lookup)?;
            Ok(from_db(value))
        })
    }
}

impl KeyRecords for TestIdentity {
    fn recorded_devices<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        key_ids: &'a [KeyId],
    ) -> LookupFuture<'a, Vec<(KeyId, RecordedDevice)>> {
        Box::pin(async move {
            let rows: Vec<DeviceRow> = sqlx::query_as(
                "SELECT key_id, account, certificate, certified_at, revocation, revoked_at
                 FROM test_identity.devices WHERE key_id = ANY($1) AND left_out IS NOT TRUE",
            )
            .bind(texts(key_ids))
            .fetch_all(&mut *conn)
            .await
            .map_err(lookup)?;
            Ok(rows.into_iter().map(recorded).collect())
        })
    }

    fn lock_recorded_devices<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        key_ids: &'a [KeyId],
    ) -> LookupFuture<'a, Vec<(KeyId, RecordedDevice)>> {
        Box::pin(async move {
            // The locks first, then the records in a statement of its own, so
            // the records are read after the locks were granted.
            let locked: Vec<Vec<u8>> = sqlx::query_scalar(
                "SELECT key_id FROM test_identity.devices WHERE key_id = ANY($1)
                 ORDER BY key_id FOR SHARE",
            )
            .bind(texts(key_ids))
            .fetch_all(&mut *conn)
            .await
            .map_err(lookup)?;
            let locked: Vec<KeyId> = locked.iter().map(|id| key_of(id)).collect();
            self.recorded_devices(conn, &locked).await
        })
    }

    fn account_device_keys<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Option<Vec<KeyId>>> {
        Box::pin(async move {
            let exists: bool = sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM test_identity.accounts WHERE account = $1)",
            )
            .bind(&account.as_bytes()[..])
            .fetch_one(&mut *conn)
            .await
            .map_err(lookup)?;
            if !exists {
                return Ok(None);
            }
            let ids: Vec<Vec<u8>> = sqlx::query_scalar(
                "SELECT key_id FROM test_identity.devices WHERE account = $1 ORDER BY key_id",
            )
            .bind(&account.as_bytes()[..])
            .fetch_all(&mut *conn)
            .await
            .map_err(lookup)?;
            Ok(Some(ids.iter().map(|id| key_of(id)).collect()))
        })
    }

    fn root_key<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Option<RecordedRootKey>> {
        Box::pin(async move {
            let row: Option<(Vec<u8>, i64, Vec<Vec<u8>>)> = sqlx::query_as(
                "SELECT root_key, recorded_at,
                        ARRAY(SELECT envelope FROM test_identity.changes c
                              WHERE c.account = a.account ORDER BY number)
                 FROM test_identity.accounts a WHERE account = $1",
            )
            .bind(&account.as_bytes()[..])
            .fetch_optional(&mut *conn)
            .await
            .map_err(lookup)?;
            Ok(row.map(|(root_key, at, changes)| RecordedRootKey {
                root_key,
                recorded_at: from_db(at),
                changes,
            }))
        })
    }

    /// As the identity module does, with the account row locked shared.
    fn lock_root_keys<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<(AccountId, RecordedRootKey)>> {
        Box::pin(async move {
            let mut found = Vec::new();
            for account in accounts {
                sqlx::query("SELECT 1 FROM test_identity.accounts WHERE account = $1 FOR SHARE")
                    .bind(&account.as_bytes()[..])
                    .execute(&mut *conn)
                    .await
                    .map_err(lookup)?;
                let root_key = self.root_key(conn, account).await?;
                found.extend(root_key.map(|root_key| (*account, root_key)));
            }
            Ok(found)
        })
    }
}

/// The directory module on a test database, with the stand-in.
#[derive(Clone)]
pub struct Site {
    pub router: Router,
    pub pool: PgPool,
    pub state: AppState,
    pub openapi: OpenApi,
}

impl Site {
    pub async fn start(pool: PgPool) -> Self {
        Self::build(pool, hub_certificates(DEFAULT_LIFETIME), Vec::new(), |d| d).await
    }

    /// A site whose directory `configure` may change first, for example
    /// to add test hooks.
    pub async fn start_with(
        pool: PgPool,
        configure: impl FnOnce(SignedDirectory) -> SignedDirectory,
    ) -> Self {
        Self::build(
            pool,
            hub_certificates(DEFAULT_LIFETIME),
            Vec::new(),
            configure,
        )
        .await
    }

    /// A site whose directory starts with the certificate files
    /// `certificates`, the test directory key as its only working key, and
    /// `providers`.
    pub async fn build(
        pool: PgPool,
        certificates: Vec<CertificateFile>,
        providers: Vec<ProviderSetting>,
        configure: impl FnOnce(SignedDirectory) -> SignedDirectory,
    ) -> Self {
        let mut registry = ModuleRegistry::new();
        registry
            .register(Directory::new())
            .unwrap_or_else(|err| panic!("{err}"));
        registry
            .migrate(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        sqlx::raw_sql(TEST_SCHEMA)
            .execute(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        for sql in [
            "INSERT INTO test_identity.clock (value)
             SELECT $1 WHERE NOT EXISTS (SELECT 1 FROM test_identity.clock)",
            "INSERT INTO test_identity.system_time (value)
             SELECT $1 WHERE NOT EXISTS (SELECT 1 FROM test_identity.system_time)",
        ] {
            sqlx::query(sql)
                .bind(i64::try_from(START).unwrap_or(0))
                .execute(&pool)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
        }
        let (directory, _) = Self::start_directory(&pool, certificates, providers)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let directory = configure(directory);
        let state = AppState::new(pool.clone())
            .with_key_directory(TestIdentity)
            .with_key_records(TestIdentity)
            .with_hub_directory(directory);
        let (router, openapi) = registry.router().split_for_parts();
        Self {
            router: router.with_state(state.clone()),
            pool,
            state,
            openapi,
        }
    }

    /// Reads connected nodes from `nodes` from now on.
    pub fn use_nodes(&mut self, nodes: impl ws_core::ConnectedNodes) {
        self.state = self.state.clone().with_connected_nodes(nodes);
        let mut registry = ModuleRegistry::new();
        registry
            .register(Directory::new())
            .unwrap_or_else(|err| panic!("{err}"));
        self.router = Router::from(registry.router()).with_state(self.state.clone());
    }

    /// Starts a directory as the binary does, with the stand-in's clock:
    /// the certificate files `certificates`, the test directory key as its
    /// only working key, and `providers`.
    pub async fn start_directory(
        pool: &PgPool,
        certificates: Vec<CertificateFile>,
        providers: Vec<ProviderSetting>,
    ) -> Result<(SignedDirectory, UnixTime), StartError> {
        let signer = DirectoryKey::from_seed(&DIRECTORY_SEED);
        let settings = StartSettings {
            root_key: hub_root().verifying_key().clone(),
            certificates,
            working: vec![(HubKeyRole::Directory, signer.verifying_key().clone())],
            directory_key: signer,
            providers,
            check: None,
        };
        SignedDirectory::start(pool, &TestIdentity, settings).await
    }

    // The stand-in.

    /// Moves the system time to `at`, also back. A reading of the hub clock
    /// is never below the stored one.
    pub async fn set_clock(&self, at: u64) {
        sqlx::query("UPDATE test_identity.system_time SET value = $1")
            .bind(i64::try_from(at).unwrap_or(i64::MAX))
            .execute(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    /// The hub clock, read and stored.
    pub async fn clock(&self) -> u64 {
        let mut tx = self
            .pool
            .begin()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let now = TestIdentity
            .hub_clock(&mut tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
        now.as_secs()
    }

    /// Records an account whose root key has seed `seed`, at the hub clock.
    pub async fn account(&self, seed: u8) -> Account {
        let root = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa87, &[seed; 32]);
        let id = AccountId::from_bytes([seed; 16]);
        let at = self.clock().await;
        sqlx::query("INSERT INTO test_identity.accounts VALUES ($1, $2, $3)")
            .bind(&id.as_bytes()[..])
            .bind(root.verifying_key().as_bytes())
            .bind(i64::try_from(at).unwrap_or(0))
            .execute(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        Account { id, root }
    }

    /// Records a device key of seed `seed` for `account`, certified by its
    /// root key at the hub clock.
    pub async fn device(&self, account: &Account, seed: u8) -> Device {
        self.device_of_seed(account, &[seed; 32]).await
    }

    /// As [`device`](Self::device), with a full seed.
    pub async fn device_of_seed(&self, account: &Account, seed: &[u8; 32]) -> Device {
        let at = self.clock().await;
        self.device_issued_at(account, seed, at).await
    }

    /// Records a device key of `seed` for `account` at the hub clock, with
    /// a certificate issued at `issued_at`. Only the stand-in records a
    /// certificate issued more than the skew after the hub clock: the
    /// identity module refuses one.
    pub async fn device_issued_at(
        &self,
        account: &Account,
        seed: &[u8; 32],
        issued_at: u64,
    ) -> Device {
        let key = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, seed);
        let at = self.clock().await;
        let certificate = DeviceCertificate::new(account.id, key.verifying_key(), t(issued_at))
            .and_then(|c| c.sign(&account.root))
            .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query(
            "INSERT INTO test_identity.devices (key_id, account, certificate, certified_at)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(&KeyId::of(key.verifying_key()).as_bytes()[..])
        .bind(&account.id.as_bytes()[..])
        .bind(certificate.as_bytes())
        .bind(i64::try_from(at).unwrap_or(0))
        .execute(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        Device {
            account: account.id,
            key,
        }
    }

    /// Revokes `device` with a revocation signed by `account`'s root key,
    /// as the identity module records one: locks the key's row, reads the
    /// hub clock, and records that reading as R, unless a revocation is
    /// recorded already. Returns the R the records hold.
    pub async fn revoke(&self, account: &Account, device: &Device) -> u64 {
        let mut tx = self
            .pool
            .begin()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
            .execute(&mut *tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query("SELECT 1 FROM test_identity.devices WHERE key_id = $1 FOR NO KEY UPDATE")
            .bind(&device.key_id().as_bytes()[..])
            .execute(&mut *tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let r = TestIdentity
            .hub_clock(&mut tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let envelope = DeviceRevocation::new(account.id, device.key_id(), r)
            .sign(&account.root)
            .unwrap_or_else(|err| panic!("{err}"));
        self.record_revocation(&mut tx, device, envelope.as_bytes(), r)
            .await;
        let kept: i64 =
            sqlx::query_scalar("SELECT revoked_at FROM test_identity.devices WHERE key_id = $1")
                .bind(&device.key_id().as_bytes()[..])
                .fetch_one(&mut *tx)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
        tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
        kept.unsigned_abs()
    }

    /// Signs `device` out, with a sign-out signed by the device key, as
    /// [`revoke`](Self::revoke) records a revocation.
    pub async fn sign_out(&self, device: &Device) -> u64 {
        let mut tx = self
            .pool
            .begin()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query("SELECT 1 FROM test_identity.devices WHERE key_id = $1 FOR NO KEY UPDATE")
            .bind(&device.key_id().as_bytes()[..])
            .execute(&mut *tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let r = TestIdentity
            .hub_clock(&mut tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let envelope = SignOut::new(device.account, r)
            .sign(&device.key)
            .unwrap_or_else(|err| panic!("{err}"));
        self.record_revocation(&mut tx, device, envelope.as_bytes(), r)
            .await;
        tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
        r.as_secs()
    }

    /// Replaces the root key of `account` with the one of seed `seed`, as
    /// section 9.6 of `docs/protocol/identity.md` has it: records a change
    /// that lists `devices`, and records it as the revocation, at the hub
    /// clock, of every device key that does not go on and has none.
    /// Returns the change's envelope.
    pub async fn change_root_key(
        &self,
        account: &mut Account,
        seed: u8,
        devices: &[(&Device, DeviceState)],
    ) -> Vec<u8> {
        let mut tx = self
            .pool
            .begin()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let id = account.id.as_bytes().to_vec();
        for lock in [
            "SELECT 1 FROM test_identity.accounts WHERE account = $1 FOR NO KEY UPDATE",
            "SELECT 1 FROM test_identity.devices WHERE account = $1
             ORDER BY key_id FOR NO KEY UPDATE",
        ] {
            sqlx::query(lock)
                .bind(&id)
                .execute(&mut *tx)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
        }
        let before = TestIdentity
            .root_key(&mut tx, &account.id)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
            .and_then(|recorded| recorded.changes.last().map(|c| ContentHash::of(c)));
        let at = TestIdentity
            .hub_clock(&mut tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let new = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa87, &[seed; 32]);
        let fields = RootKeyChangeFields {
            account: account.id,
            audience: Audience::of(hub_root().verifying_key()),
            previous_change: before,
            signed_at: at,
            devices: devices.iter().map(|(d, s)| (d.key_id(), *s)).collect(),
            extensions: Vec::new(),
        };
        let change = RootKeyChange::sign(fields, &account.root, &new)
            .unwrap_or_else(|err| panic!("{err}"))
            .as_bytes()
            .to_vec();
        let listed = |as_: DeviceState| -> Vec<Vec<u8>> {
            let listed = devices.iter().filter(|(_, state)| *state == as_);
            let ids = listed.map(|(device, _)| device.key_id().as_bytes().to_vec());
            ids.collect()
        };
        let (kept, ended) = (listed(DeviceState::GoesOn), listed(DeviceState::Ended));
        let at = i64::try_from(at.as_secs()).unwrap_or(0);
        for query in [
            sqlx::query("INSERT INTO test_identity.changes (account, envelope) VALUES ($1, $2)")
                .bind(&id)
                .bind(&change),
            sqlx::query(
                "UPDATE test_identity.accounts SET root_key = $2, recorded_at = $3
                 WHERE account = $1",
            )
            .bind(&id)
            .bind(new.verifying_key().as_bytes())
            .bind(at),
            sqlx::query(
                "UPDATE test_identity.devices SET revocation = $2, revoked_at = $3
                 WHERE account = $1 AND revoked_at IS NULL AND key_id <> ALL($4)",
            )
            .bind(&id)
            .bind(&change)
            .bind(at)
            .bind(&kept),
            // The first change that ends a key decides whether it left it out.
            sqlx::query(
                "UPDATE test_identity.devices SET left_out = key_id <> ALL($3)
                 WHERE account = $1 AND left_out IS NULL AND key_id <> ALL($2)",
            )
            .bind(&id)
            .bind(&kept)
            .bind(&ended),
        ] {
            query
                .execute(&mut *tx)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
        }
        tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
        account.root = new;
        change
    }

    async fn record_revocation(
        &self,
        conn: &mut PgConnection,
        device: &Device,
        envelope: &[u8],
        r: UnixTime,
    ) {
        sqlx::query(
            "UPDATE test_identity.devices SET revocation = $2, revoked_at = $3
             WHERE key_id = $1 AND revoked_at IS NULL",
        )
        .bind(&device.key_id().as_bytes()[..])
        .bind(envelope)
        .bind(i64::try_from(r.as_secs()).unwrap_or(0))
        .execute(conn)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    }

    /// How many answers the module stored.
    pub async fn stored_standings(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM directory.key_standings")
            .fetch_one(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    /// Waits until `n` backends in this test's database wait for a lock.
    pub async fn wait_for_lock_waiters(&self, n: i64) {
        self.wait_for_waiters(n, None).await;
    }

    /// Waits until `n` backends in this test's database wait for an
    /// advisory lock, such as the directory's signing lock, and none
    /// waits for any other lock.
    pub async fn wait_for_advisory_lock_waiters(&self, n: i64) {
        self.wait_for_waiters(n, Some("advisory")).await;
        self.wait_for_waiters(n, None).await;
    }

    /// Waits until `n` backends in this test's database wait for a lock of
    /// `locktype`, or of any type.
    async fn wait_for_waiters(&self, n: i64, locktype: Option<&str>) {
        let deadline = Instant::now() + WAIT_LIMIT;
        loop {
            let waiting: i64 = sqlx::query_scalar(
                "SELECT count(DISTINCT l.pid) FROM pg_locks l
                 JOIN pg_stat_activity a ON a.pid = l.pid
                 WHERE a.datname = current_database() AND NOT l.granted
                   AND ($1::text IS NULL OR l.locktype = $1)",
            )
            .bind(locktype)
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

    // Requests.

    pub async fn get(&self, path: &str) -> Reply {
        let request = Request::get(path)
            .body(Body::empty())
            .unwrap_or_else(|err| panic!("{err}"));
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
        Reply {
            status: parts.status,
            headers: parts.headers,
            body: serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        }
    }

    pub async fn standing(&self, device: &Device) -> Reply {
        self.get(&format!(
            "/directory/key-standings/{}",
            hex(device.key_id().as_bytes())
        ))
        .await
    }

    /// A viewer that learned the hub's certificates and pinned the root key
    /// of `account`, from the hub's answers, at `at`.
    pub async fn viewer(&self, account: &Account, at: u64) -> DirectoryState {
        let mut state = DirectoryState::new(
            HubKeyring::new(hub_root().verifying_key()).unwrap_or_else(|err| panic!("{err}")),
            RootKeyPins::new(),
        );
        for certificate in self.get("/directory/hub-keys").await.list("certificates") {
            state
                .keyring_mut()
                .add(&certificate, t(at))
                .unwrap_or_else(|err| panic!("{err}"));
        }
        self.pin(&mut state, account, at).await;
        state
    }

    /// Pins the root key of `account` in `viewer` from the hub's answer, or
    /// follows its root key changes there, at `at`. Returns the answer.
    pub async fn pin(&self, viewer: &mut DirectoryState, account: &Account, at: u64) -> Reply {
        let path = format!(
            "/directory/accounts/{}/root-key",
            hex(account.id.as_bytes())
        );
        let reply = self.get(&path).await;
        let changes = reply.list("changes");
        let changes: Vec<&[u8]> = changes.iter().map(Vec::as_slice).collect();
        let pinned = SignedRootKeyStatement::from_bytes(&reply.bytes("statement"))
            .and_then(|statement| viewer.pin(&account.id, &statement, &changes, t(at)))
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(pinned.contents().root_key(), account.root.verifying_key());
        reply
    }
}

/// Verifies a key standing answer for a viewer of `account` at `at`.
pub async fn verify_standing(
    site: &Site,
    account: &Account,
    bytes: &[u8],
    at: u64,
) -> Result<VerifiedKeyStanding, Error> {
    site.viewer(account, at).await.verify_standing(bytes, t(at))
}

/// The verifying key of the test directory key.
pub fn directory_key() -> VerifyingKey {
    working(&DIRECTORY_SEED).verifying_key().clone()
}
