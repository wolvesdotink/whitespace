//! Helpers shared by the media tests: the module on a database from
//! `sqlx::test`, stand-ins for the request verifier, the key directory and
//! the hosted provider, signed manifests, and requests to the routes.
//!
//! The integration tests in `tests/` and the unit tests in `src/tests`
//! both include this file. In the second case it is part of the crate,
//! which names itself `ws_media` for that reason.
//!
//! This crate may not depend on the identity module, so the verifier and
//! the key directory are stand-ins, the same as in the posts tests:
//!
//! - The verifier trusts a `Whitespace-Signature: test <account>` header.
//! - The key directory keeps device keys, a hand-set system time and the
//!   stored hub clock in the test schema `test_directory`. It locks a
//!   key's row `FOR SHARE`, and reads the hub clock as the identity module
//!   does: the later of the system time and the stored value, stored with
//!   an `UPDATE` that locks the clock row until the commit when it moves
//!   the value forward. [`Site::revoke`] revokes a key as the identity
//!   module does: it locks the row `FOR NO KEY UPDATE`, then reads the
//!   clock, and records that reading as R.
//!
//! The hosted provider is [`FakeStorage`], which keeps objects in memory,
//! applies leases as section 10.4 says, and answers each with a real
//! acknowledgement. `tests/provider.rs` and the tests in `bins/ws-api` use
//! a real provider instead.

#![allow(dead_code, reason = "each test target uses part of these helpers")]

pub mod images;

use std::collections::HashMap;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Request, StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use tower::ServiceExt;
use ws_core::{
    AppState, Caller, DeviceKeyRecord, KeyDirectory, LookupError, LookupFuture, ManifestUse,
    ModuleRegistry, Problem, RequestVerifier, UnverifiedRequest, VerifyFuture,
};
use ws_crypto::{SignatureAlgorithm, SigningKey, VerifyingKey};
use ws_imaging::Preview;
use ws_media::{
    Apply, Fetched, GrantKey, HostedMedia, HostedStorage, LeaseAnswer, Limits, Media, MediaRecords,
    ScanSize, Scanner, Shown, StorageFailure, StorageFuture,
};
use ws_protocol::{
    AccountId, ConnectionStatement, ContentId, KeyId, LeaseAcknowledgement, Manifest, MediaType,
    ObjectEntry, ObjectRole, ObjectState, ProviderId, SignedLease, UnixTime, encode_connect_code,
};
use ws_storage::{AccountUsage, ByteRange};

/// Upper bound for any wait. Tests that pass never wait this long.
pub const WAIT_LIMIT: Duration = Duration::from_secs(30);

/// The hub clock when a site starts.
pub const START: u64 = 1_800_000_000;

/// The key id the stand-in verifier gives every caller.
pub const REQUEST_KEY_ID: [u8; 32] = [0x5a; 32];

/// The seed of the hub grant key of every site.
pub const GRANT_SEED: [u8; 32] = [0x67; 32];

/// The provider id of the hosted provider of every site.
pub const PROVIDER: ProviderId = ProviderId::from_bytes([0x70; 32]);

/// The base URL of the hosted provider of every site.
pub const BASE_URL: &str = "https://hub.example/hosted-storage";

/// The lease term of every site: two days, the shortest allowed.
pub const TERM: u64 = 2 * 86_400;

/// An account id from a seed byte.
pub fn account(seed: u8) -> AccountId {
    AccountId::from_bytes([seed; 16])
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The account id as the routes write it.
pub fn id(account: AccountId) -> String {
    hex(account.as_bytes())
}

pub fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn unb64(text: &str) -> Vec<u8> {
    URL_SAFE_NO_PAD
        .decode(text)
        .unwrap_or_else(|err| panic!("{err}: {text}"))
}

/// The address of every test node.
pub const NODE_URL: &str = "https://node.example.org";

/// The identity key of the node of a seed byte.
pub fn node_identity(seed: u8) -> SigningKey {
    SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &[seed; 32])
}

/// The provider id of the node of a seed byte.
pub fn node_id(seed: u8) -> ProviderId {
    ProviderId::of(node_identity(seed).verifying_key())
}

/// The stand-in for the hub root key.
pub fn hub_root() -> SigningKey {
    SigningKey::from_random_seed(SignatureAlgorithm::MlDsa87, &[9; 32])
}

/// The code that the node of `seed` prints for `account` at `at`, for the hub
/// with this root key.
pub fn connect_code(root: &SigningKey, seed: u8, account: AccountId, url: &str, at: u64) -> String {
    let (root, at) = (KeyId::of(root.verifying_key()), UnixTime::from_secs(at));
    let statement = ConnectionStatement::new(root, account, url.as_bytes(), at)
        .unwrap_or_else(|err| panic!("{err}"));
    let key = node_identity(seed);
    let signed = statement.sign(&key).unwrap_or_else(|err| panic!("{err}"));
    encode_connect_code(&signed, key.verifying_key()).unwrap_or_else(|err| panic!("{err}"))
}

/// The stand-in signature header for `account`.
pub fn signature(account: AccountId) -> String {
    format!("test {}", hex(account.as_bytes()))
}

/// The ML-DSA-65 key of a seed byte. Tests make their own keys.
pub fn device_key(seed: u8) -> SigningKey {
    SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &[seed; 32])
}

/// Test bytes: `len` bytes in a pattern that `seed` changes.
pub fn object(seed: u8, len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| {
            u8::try_from(i % 251)
                .unwrap_or(0)
                .wrapping_mul(31)
                .wrapping_add(seed)
        })
        .collect()
}

/// The manifest id of envelope bytes, as the routes write it.
pub fn manifest_id(envelope: &[u8]) -> String {
    ContentId::of(envelope).to_text()
}

fn t(secs: u64) -> UnixTime {
    UnixTime::from_secs(secs)
}

fn db(secs: u64) -> i64 {
    i64::try_from(secs).unwrap_or(i64::MAX)
}

/// The stand-in verifier: `Whitespace-Signature: test <account>` signs as
/// `account`, with [`REQUEST_KEY_ID`], or with a key id of 32 times the byte
/// `xx` after `/xx`. No header is `missing_signature`, anything else is
/// `bad_signature`.
pub struct TestVerifier;

impl RequestVerifier for TestVerifier {
    fn verify<'a>(&'a self, _pool: &'a PgPool, request: UnverifiedRequest<'a>) -> VerifyFuture<'a> {
        let header = request
            .headers
            .get("whitespace-signature")
            .map(|v| v.as_bytes().to_vec());
        Box::pin(async move {
            let refuse = |code: &str| {
                Problem::new(StatusCode::UNAUTHORIZED)
                    .with_code(code)
                    .with_detail("Refused by the test verifier.")
            };
            let Some(header) = header else {
                return Err(refuse("missing_signature"));
            };
            let text = String::from_utf8(header).unwrap_or_default();
            let (text, device) = text.split_once('/').unwrap_or((&text, "5a"));
            let device = u8::from_str_radix(device, 16).map_err(|_| refuse("bad_signature"))?;
            let account = text
                .strip_prefix("test ")
                .filter(|rest| rest.len() == 32)
                .and_then(|rest| {
                    (0..16)
                        .map(|i| u8::from_str_radix(&rest[2 * i..2 * i + 2], 16).ok())
                        .collect::<Option<Vec<u8>>>()
                })
                .and_then(|bytes| <[u8; 16]>::try_from(bytes).ok())
                .ok_or_else(|| refuse("bad_signature"))?;
            Ok(Caller::new(
                AccountId::from_bytes(account),
                KeyId::from_bytes([device; 32]),
            ))
        })
    }
}

/// The schema of the stand-in key directory.
const TEST_SCHEMA: &str = "
    CREATE SCHEMA IF NOT EXISTS test_directory;
    CREATE TABLE IF NOT EXISTS test_directory.devices (
        key_id bytea PRIMARY KEY,
        account bytea NOT NULL,
        device_key bytea NOT NULL,
        revoked_at bigint
    );
    CREATE TABLE IF NOT EXISTS test_directory.clock (value bigint NOT NULL);
    CREATE TABLE IF NOT EXISTS test_directory.system_time (value bigint NOT NULL);
    CREATE SCHEMA IF NOT EXISTS test_identity;
    CREATE TABLE IF NOT EXISTS test_identity.accounts (account bytea PRIMARY KEY);
    CREATE TABLE IF NOT EXISTS test_identity.deleted (account bytea PRIMARY KEY);
    CREATE SCHEMA IF NOT EXISTS test_posts;
    CREATE TABLE IF NOT EXISTS test_posts.names (manifest_id bytea PRIMARY KEY, need text NOT NULL);
    CREATE TABLE IF NOT EXISTS test_posts.posts (post_id bytea PRIMARY KEY, manifest_id bytea);
    CREATE TABLE IF NOT EXISTS test_posts.members (group_id bytea NOT NULL, key_id bytea NOT NULL);
";

fn lookup(err: sqlx::Error) -> LookupError {
    LookupError::Database(err)
}

type DeviceRow = (Vec<u8>, Vec<u8>, Vec<u8>, Option<i64>);

fn device_record(row: DeviceRow) -> (KeyId, DeviceKeyRecord) {
    let (key_id, account, key, revoked_at) = row;
    (
        KeyId::from_bytes(key_id.try_into().unwrap_or([0; 32])),
        DeviceKeyRecord {
            account: AccountId::from_bytes(account.try_into().unwrap_or([0; 16])),
            key,
            revoked_at: revoked_at.map(|at| UnixTime::from_secs(at.unsigned_abs())),
        },
    )
}

/// The stand-in key directory, see the module docs.
pub struct TestDirectory;

impl KeyDirectory for TestDirectory {
    fn lock_device_key<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        key_id: &'a KeyId,
    ) -> LookupFuture<'a, Option<DeviceKeyRecord>> {
        Box::pin(async move {
            let row: Option<DeviceRow> = sqlx::query_as(
                "SELECT key_id, account, device_key, revoked_at FROM test_directory.devices
                 WHERE key_id = $1 FOR SHARE",
            )
            .bind(&key_id.as_bytes()[..])
            .fetch_optional(&mut *conn)
            .await
            .map_err(lookup)?;
            Ok(row.map(|row| device_record(row).1))
        })
    }

    fn device_keys<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        key_ids: &'a [KeyId],
    ) -> LookupFuture<'a, Vec<(KeyId, DeviceKeyRecord)>> {
        Box::pin(async move {
            let ids: Vec<Vec<u8>> = key_ids.iter().map(|id| id.as_bytes().to_vec()).collect();
            let rows: Vec<DeviceRow> = sqlx::query_as(
                "SELECT key_id, account, device_key, revoked_at FROM test_directory.devices
                 WHERE key_id = ANY($1)",
            )
            .bind(&ids)
            .fetch_all(&mut *conn)
            .await
            .map_err(lookup)?;
            Ok(rows.into_iter().map(device_record).collect())
        })
    }

    fn hub_clock<'a>(&'a self, conn: &'a mut PgConnection) -> LookupFuture<'a, UnixTime> {
        self.hub_clock_at_least(conn, UnixTime::from_secs(0))
    }

    fn peek_hub_clock<'a>(&'a self, conn: &'a mut PgConnection) -> LookupFuture<'a, UnixTime> {
        Box::pin(async move {
            let value: i64 = sqlx::query_scalar(
                "SELECT GREATEST((SELECT value FROM test_directory.system_time), value)
                 FROM test_directory.clock",
            )
            .fetch_one(&mut *conn)
            .await
            .map_err(lookup)?;
            Ok(UnixTime::from_secs(value.unsigned_abs()))
        })
    }

    fn hub_clock_at_least<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        floor: UnixTime,
    ) -> LookupFuture<'a, UnixTime> {
        Box::pin(async move {
            let system: i64 = sqlx::query_scalar("SELECT value FROM test_directory.system_time")
                .fetch_one(&mut *conn)
                .await
                .map_err(lookup)?;
            let reading = system.max(i64::try_from(floor.as_secs()).unwrap_or(i64::MAX));
            sqlx::query("UPDATE test_directory.clock SET value = $1 WHERE value < $1")
                .bind(reading)
                .execute(&mut *conn)
                .await
                .map_err(lookup)?;
            let value: i64 = sqlx::query_scalar("SELECT value FROM test_directory.clock")
                .fetch_one(&mut *conn)
                .await
                .map_err(lookup)?;
            Ok(UnixTime::from_secs(value.unsigned_abs()))
        })
    }
}

/// A response with its body read.
#[derive(Debug, Clone, PartialEq)]
pub struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Value,
}

impl Reply {
    /// Asserts a problem with this status and code, and no `objects`.
    #[track_caller]
    pub fn assert_refused(&self, status: StatusCode, code: &str) {
        self.assert_problem(status, code);
        assert!(self.body["objects"].is_null(), "{:#}", self.body);
    }

    /// Asserts a problem with this status and code, about `objects`.
    #[track_caller]
    pub fn assert_refused_objects(&self, status: StatusCode, code: &str, objects: &[ContentId]) {
        self.assert_problem(status, code);
        let expected: Vec<String> = objects.iter().map(ContentId::to_text).collect();
        assert_eq!(self.body["objects"], json!(expected), "{:#}", self.body);
    }

    #[track_caller]
    fn assert_problem(&self, status: StatusCode, code: &str) {
        assert_eq!(self.status, status, "{:#}", self.body);
        assert_eq!(self.body["code"], code, "{:#}", self.body);
        assert_eq!(self.body["status"], status.as_u16());
        assert_eq!(
            self.header("content-type"),
            Some("application/problem+json")
        );
    }

    #[track_caller]
    pub fn assert_status(&self, status: StatusCode) -> &Value {
        assert_eq!(self.status, status, "{:#}", self.body);
        &self.body
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }

    pub fn text(&self, name: &str) -> Option<String> {
        self.body[name].as_str().map(str::to_owned)
    }
}

/// What [`FakeStorage`] holds and records.
#[derive(Default)]
pub struct FakeState {
    /// The objects it serves, by content id.
    pub objects: HashMap<ContentId, Vec<u8>>,
    /// The latest retain until of every lease it accepted, by content id.
    pub retain: HashMap<ContentId, u64>,
    /// Every lease it accepted: its reference, issued at and retain until.
    pub leases: Vec<(ContentId, u64, u64)>,
    /// The usage it reports for every account.
    pub usage: AccountUsage,
    /// Whether it answers every call as not ready.
    pub unavailable: bool,
    /// Objects whose fetch it answers as not ready.
    pub unavailable_objects: Vec<ContentId>,
    /// Objects whose fetch it answers as absent, while it still reports
    /// their size: an object that goes away between the two questions.
    pub gone_at_fetch: Vec<ContentId>,
    /// How many objects the hub fetched.
    pub fetches: u32,
    /// Manifests whose leases it fails to accept, as a storage failure.
    pub failing: Vec<ContentId>,
    /// A refusal code it answers every valid lease with, changing nothing.
    pub refusing: Option<&'static str>,
    /// The size each account's live hold charges, by account and object.
    pub charged: HashMap<(AccountId, ContentId), u64>,
    /// Objects it reports absent in the acknowledgement of a lease it
    /// applied, as a provider that checked again after its decision would.
    pub absent_after_decision: Vec<ContentId>,
}

/// The stand-in hosted provider. It verifies each lease with the hub grant
/// key at its own clock, which [`Site::set_clock`] moves with the hub
/// clock, raises the retain until of each object, and answers with an
/// acknowledgement that reports an object present if it holds it. A lease
/// delivered with [`Apply::IfAllPresent`] changes nothing unless it holds
/// every listed object.
pub struct FakeStorage {
    provider: ProviderId,
    grant_key: VerifyingKey,
    clock: AtomicU64,
    pub state: Mutex<FakeState>,
}

impl FakeStorage {
    pub fn new() -> Self {
        Self::of(PROVIDER)
    }

    /// The same, for another provider than the hosted one.
    pub fn of(provider: ProviderId) -> Self {
        Self {
            provider,
            grant_key: GrantKey::from_seed(&GRANT_SEED).verifying_key().clone(),
            clock: AtomicU64::new(START),
            state: Mutex::new(FakeState::default()),
        }
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, FakeState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Stores `bytes`, as a completed upload would, and returns its id.
    pub fn put(&self, bytes: &[u8]) -> ContentId {
        let id = ContentId::of(bytes);
        self.state().objects.insert(id, bytes.to_vec());
        id
    }

    /// Stores `bytes` under `id`, which need not be their content id.
    pub fn put_as(&self, id: ContentId, bytes: &[u8]) {
        self.state().objects.insert(id, bytes.to_vec());
    }

    /// Deletes the object `id`, as the provider does when it ends.
    pub fn lose(&self, id: ContentId) {
        self.state().objects.remove(&id);
    }

    /// The leases accepted for the manifest `reference`, as issued at and
    /// retain until.
    pub fn leases_for(&self, reference: ContentId) -> Vec<(u64, u64)> {
        self.state()
            .leases
            .iter()
            .filter(|(r, _, _)| *r == reference)
            .map(|(_, issued, until)| (*issued, *until))
            .collect()
    }

    pub fn retain_until(&self, id: ContentId) -> Option<u64> {
        self.state().retain.get(&id).copied()
    }

    pub fn set_clock(&self, at: u64) {
        self.clock.store(at, Ordering::SeqCst);
    }

    pub fn clock(&self) -> UnixTime {
        t(self.clock.load(Ordering::SeqCst))
    }
}

impl HostedStorage for FakeStorage {
    fn kept_object(&self, _: ContentId, _: ScanSize) -> StorageFuture<'_, Option<Vec<u8>>> {
        Box::pin(async { Ok(None) })
    }

    fn provider_id(&self) -> ProviderId {
        self.provider
    }

    fn account_usage(&self, _account: AccountId) -> StorageFuture<'_, AccountUsage> {
        Box::pin(async move {
            let state = self.state();
            if state.unavailable {
                return Err(StorageFailure::Unavailable);
            }
            Ok(state.usage)
        })
    }

    fn upload_usage(
        &self,
        account: AccountId,
        id: ContentId,
        size: u64,
    ) -> StorageFuture<'_, AccountUsage> {
        Box::pin(async move {
            let state = self.state();
            if state.unavailable {
                return Err(StorageFailure::Unavailable);
            }
            let mut usage = state.usage;
            if state.charged.get(&(account, id)) != Some(&size) {
                usage.pending_bytes = usage.pending_bytes.saturating_add(size);
            }
            Ok(usage)
        })
    }

    fn object_size(&self, id: ContentId) -> StorageFuture<'_, Option<u64>> {
        Box::pin(async move {
            let state = self.state();
            if state.unavailable {
                return Err(StorageFailure::Unavailable);
            }
            Ok(state
                .objects
                .get(&id)
                .and_then(|bytes| u64::try_from(bytes.len()).ok()))
        })
    }

    /// The tests of videos upload to a real provider, as those of derived
    /// objects do.
    fn held_size(&self, _: AccountId, _: ContentId) -> StorageFuture<'_, Option<u64>> {
        Box::pin(async { Err(StorageFailure::Unavailable) })
    }

    fn read_range(&self, _: ContentId, _: ByteRange) -> StorageFuture<'_, Option<Vec<u8>>> {
        Box::pin(async { Err(StorageFailure::Unavailable) })
    }

    fn fetch_object(&self, id: ContentId, size: ScanSize) -> StorageFuture<'_, Fetched> {
        Box::pin(async move {
            let mut state = self.state();
            if state.unavailable || state.unavailable_objects.contains(&id) {
                return Err(StorageFailure::Unavailable);
            }
            state.fetches += 1;
            if state.gone_at_fetch.contains(&id) {
                return Ok(Fetched::Absent);
            }
            Ok(match state.objects.get(&id) {
                None => Fetched::Absent,
                Some(bytes) if u64::try_from(bytes.len()).ok() != Some(size.get()) => {
                    Fetched::SizeMismatch
                }
                Some(bytes) if ContentId::of(bytes) != id => Fetched::HashMismatch,
                Some(bytes) => Fetched::Verified(bytes.clone()),
            })
        })
    }

    /// The tests of derived objects upload to a real provider.
    fn store_object(
        &self,
        _: Vec<u8>,
        _: tokio::sync::mpsc::Receiver<Vec<u8>>,
    ) -> StorageFuture<'_, Result<(), &'static str>> {
        Box::pin(async { Err(StorageFailure::Unavailable) })
    }

    fn deliver_lease(&self, envelope: Vec<u8>, apply: Apply) -> StorageFuture<'_, LeaseAnswer> {
        Box::pin(async move {
            let now = t(self.clock.load(Ordering::SeqCst));
            let verified = match SignedLease::from_bytes(&envelope)
                .and_then(|signed| signed.verify(&self.grant_key, &self.provider, now))
            {
                Ok(verified) => verified,
                Err(err) => return Ok(LeaseAnswer::Refused(err.code())),
            };
            let mut state = self.state();
            if state.unavailable {
                return Err(StorageFailure::Unavailable);
            }
            let lease = verified.contents();
            if state.failing.contains(&lease.reference()) {
                return Err(StorageFailure::Failed("a failing lease".to_owned()));
            }
            if let Some(code) = state.refusing {
                return Ok(LeaseAnswer::Refused(code));
            }
            let until = lease.retain_until().map_or(u64::MAX, UnixTime::as_secs);
            let absent: Vec<ContentId> = lease
                .objects()
                .iter()
                .filter(|id| !state.objects.contains_key(id))
                .copied()
                .collect();
            if apply == Apply::IfAllPresent && !absent.is_empty() {
                return Ok(LeaseAnswer::NotApplied(absent));
            }
            let mut states = Vec::new();
            for id in lease.objects() {
                let retain = state.retain.entry(*id).or_insert(0);
                *retain = (*retain).max(until);
                states.push(
                    if state.objects.contains_key(id) && !state.absent_after_decision.contains(id) {
                        ObjectState::Present
                    } else {
                        ObjectState::Absent
                    },
                );
            }
            state
                .leases
                .push((lease.reference(), lease.issued_at().as_secs(), until));
            let bytes = LeaseAcknowledgement::new(&verified, states)
                .and_then(|ack| ack.to_bytes())
                .unwrap_or_else(|err| panic!("{err}"));
            Ok(LeaseAnswer::Acknowledged(bytes))
        })
    }
}

/// The stand-in for the messaging module: the devices of each group.
pub struct TestConversations;

impl ws_core::Conversations for TestConversations {
    fn is_member<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [u8; 32],
        _: &'a AccountId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async { Err(LookupError::Internal("the media module does not ask this")) })
    }

    fn can_send<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        group_id: &'a [u8; 32],
        key_id: &'a KeyId,
    ) -> LookupFuture<'a, bool> {
        let sql =
            "SELECT EXISTS (SELECT 1 FROM test_posts.members WHERE group_id = $1 AND key_id = $2)";
        let query = sqlx::query_scalar(sql).bind(&group_id[..]);
        let query = query.bind(&key_id.as_bytes()[..]);
        Box::pin(async move { query.fetch_one(conn).await.map_err(lookup) })
    }

    fn goes_on<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        group_id: &'a [u8; 32],
    ) -> LookupFuture<'a, bool> {
        let sql = "SELECT EXISTS (SELECT 1 FROM test_posts.members WHERE group_id = $1)";
        let query = sqlx::query_scalar(sql).bind(&group_id[..]);
        Box::pin(async move { query.fetch_one(conn).await.map_err(lookup) })
    }

    fn thread<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [u8; 16],
    ) -> LookupFuture<'a, Option<ws_core::ThreadGroup>> {
        Box::pin(async { Err(LookupError::Internal("the media module does not ask this")) })
    }
}

/// A scanner that accepts every object, for the tests of everything but
/// the scan. `tests/scan.rs` and `src/tests/scan.rs` use real or counting
/// scanners.
pub struct PassScanner;

impl Scanner for PassScanner {
    fn version(&self) -> &str {
        "test: accepts everything"
    }

    fn max_input_bytes(&self) -> u64 {
        u64::MAX
    }

    fn scan(
        &self,
        bytes: &[u8],
        _: ws_imaging::ImageType,
    ) -> Result<Shown, ws_imaging::DeriveError> {
        Ok(test_shown(bytes))
    }
}

/// The stand-in for the hub media key.
pub fn media_key() -> SigningKey {
    SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &[0x6d; 32])
}

struct TestMediaKey(SigningKey);

impl ws_core::DerivationSigner for TestMediaKey {
    fn check_signing(&self, _: UnixTime) -> Result<(), String> {
        Ok(())
    }

    fn sign_derivation(
        &self,
        record: &ws_protocol::Derivation,
    ) -> Result<ws_protocol::SignedDerivation, ws_protocol::Error> {
        record.sign(&self.0)
    }
}

/// What the test scanners derive from `bytes`: the same hints each time, and a
/// preview and fingerprints of its own, as many as a picture has at most.
pub fn test_shown(bytes: &[u8]) -> Shown {
    let [_, fingerprint @ ..] = ContentId::of(bytes).to_bytes();
    let preview = Preview {
        image_type: ws_imaging::ImageType::Webp,
        width: 4,
        height: 3,
        bytes: ContentId::of(bytes).to_bytes().repeat(10),
    };
    Shown {
        hints: test_hints(),
        preview,
        fingerprints: (0..4).map(|n| fingerprint.map(|byte| byte ^ n)).collect(),
    }
}

/// The display hints the test scanners give for every image they accept.
pub fn test_hints() -> ws_imaging::DisplayHints {
    ws_imaging::DisplayHints {
        width: 4,
        height: 3,
        blurhash: "LEHV6nWB2yk8pyo0adR*.7kCMdnj".to_owned(),
        dominant_colour: [0x40, 0x80, 0xc0],
        luminance: 500,
    }
}

/// The stand-in for the posts module's answer to "who needs this manifest
/// for a post": the manifest ids in `test_posts.names`, which
/// [`Site::need_manifest`] adds; and to "which manifest does this post
/// name": `test_posts.posts`, which [`Site::post_naming`] adds.
pub struct TestPosts;

impl ws_core::ManifestUsers for TestPosts {
    fn manifest_use<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        manifest_id: &'a ContentId,
    ) -> LookupFuture<'a, ManifestUse> {
        Box::pin(async move {
            let need: Option<String> =
                sqlx::query_scalar("SELECT need FROM test_posts.names WHERE manifest_id = $1")
                    .bind(manifest_id.to_bytes().as_slice())
                    .fetch_optional(&mut *conn)
                    .await
                    .map_err(lookup)?;
            Ok(match need.as_deref() {
                None => ManifestUse::Unused,
                Some("Kept") => ManifestUse::Kept,
                Some("Withheld") => ManifestUse::Withheld,
                Some(_) => ManifestUse::Served,
            })
        })
    }

    fn content_manifest<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<ContentId>> {
        Box::pin(async move {
            let id: Option<Vec<u8>> =
                sqlx::query_scalar("SELECT manifest_id FROM test_posts.posts WHERE post_id = $1")
                    .bind(post_id.to_bytes().as_slice())
                    .fetch_optional(&mut *conn)
                    .await
                    .map_err(lookup)?;
            Ok(id.map(|id| ContentId::from_bytes(&id).unwrap_or_else(|err| panic!("{err}"))))
        })
    }
}

/// `hosted` with [`PassScanner`].
pub fn passing(hosted: HostedMedia) -> HostedMedia {
    hosted.with_scanner(Arc::new(PassScanner), std::num::NonZeroUsize::MIN)
}

/// A creator: an account and one of its device keys.
pub struct Creator {
    pub account: AccountId,
    pub key: SigningKey,
}

/// One object of a manifest to sign.
#[derive(Debug, Clone)]
pub struct Item {
    pub id: ContentId,
    pub size: u64,
    pub media_type: MediaType,
    pub role: ObjectRole,
    pub locations: Vec<ProviderId>,
}

impl Item {
    /// An original JPEG of `bytes`, with no location.
    pub fn of(bytes: &[u8]) -> Self {
        Self {
            id: ContentId::of(bytes),
            size: u64::try_from(bytes.len()).unwrap_or(0),
            media_type: MediaType::Jpeg,
            role: ObjectRole::Original,
            locations: Vec::new(),
        }
    }

    /// A segment of `bytes` that the hub derived.
    pub fn segment(bytes: &[u8]) -> Self {
        Self {
            media_type: MediaType::Mp4,
            role: ObjectRole::HlsSegment,
            ..Self::of(bytes)
        }
    }

    pub fn at(mut self, locations: Vec<ProviderId>) -> Self {
        self.locations = locations;
        self
    }

    pub fn entry(&self) -> ObjectEntry {
        ObjectEntry::new(
            self.id,
            self.size,
            self.media_type,
            self.role,
            self.locations.clone(),
        )
        .unwrap_or_else(|err| panic!("{err}"))
    }
}

impl Creator {
    /// A manifest of `items` created at `created_at`, a story ending at
    /// `expires_at` if it is given, as envelope bytes.
    pub fn manifest_with(
        &self,
        items: &[Item],
        created_at: u64,
        expires_at: Option<u64>,
    ) -> Vec<u8> {
        let entries = items.iter().map(Item::entry).collect();
        let mut manifest = Manifest::new(self.account, t(created_at), entries)
            .unwrap_or_else(|err| panic!("{err}"));
        if let Some(expires_at) = expires_at {
            manifest = manifest
                .with_expiry(t(expires_at))
                .unwrap_or_else(|err| panic!("{err}"));
        }
        manifest
            .sign(&self.key)
            .unwrap_or_else(|err| panic!("{err}"))
            .as_bytes()
            .to_vec()
    }

    /// A manifest without an expiry time of the objects `objects`, created
    /// at [`START`].
    pub fn manifest(&self, objects: &[&[u8]]) -> Vec<u8> {
        let items: Vec<Item> = objects.iter().map(|bytes| Item::of(bytes)).collect();
        self.manifest_with(&items, START, None)
    }

    pub fn key_id(&self) -> KeyId {
        KeyId::of(self.key.verifying_key())
    }
}

/// The media module on a test database, with the stand-ins.
#[derive(Clone)]
pub struct Site {
    pub router: Router,
    pub pool: PgPool,
    pub state: AppState,
    pub storage: Arc<FakeStorage>,
}

impl Site {
    pub async fn start(pool: PgPool) -> Self {
        Self::start_with(pool, |media| media).await
    }

    /// A site whose module `configure` may change first, for example to
    /// add test hooks.
    pub async fn start_with(pool: PgPool, configure: impl FnOnce(Media) -> Media) -> Self {
        Self::build(
            pool,
            configure,
            Some(Limits {
                lease_term_secs: TERM,
                ..Limits::default()
            }),
        )
        .await
    }

    /// A site with hosted storage off.
    pub async fn without_storage(pool: PgPool) -> Self {
        Self::build(pool, |media| media, None).await
    }

    /// A site with `limits`, or with hosted storage off for `None`.
    pub async fn build(
        pool: PgPool,
        configure: impl FnOnce(Media) -> Media,
        limits: Option<Limits>,
    ) -> Self {
        let storage = Arc::new(FakeStorage::new());
        let hosted = limits.map(|limits| {
            passing(
                HostedMedia::new(
                    storage.clone(),
                    GrantKey::from_seed(&GRANT_SEED),
                    BASE_URL,
                    limits,
                )
                .unwrap_or_else(|err| panic!("{err}")),
            )
        });
        Self::build_with(pool, configure, hosted, storage).await
    }

    /// A site with `hosted` as its hosted storage, if given. `storage` is
    /// the fake the helpers reach, which `hosted` need not use.
    pub async fn build_with(
        pool: PgPool,
        configure: impl FnOnce(Media) -> Media,
        hosted: Option<HostedMedia>,
        storage: Arc<FakeStorage>,
    ) -> Self {
        let media = configure(Media::new());
        let mut registry = ModuleRegistry::new();
        registry
            .register(media)
            .unwrap_or_else(|err| panic!("{err}"));
        registry
            .migrate(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        sqlx::raw_sql(TEST_SCHEMA)
            .execute(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query(
            "INSERT INTO test_directory.clock (value)
             SELECT $1 WHERE NOT EXISTS (SELECT 1 FROM test_directory.clock)",
        )
        .bind(db(START))
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query(
            "INSERT INTO test_directory.system_time (value)
             SELECT value FROM test_directory.clock
             WHERE NOT EXISTS (SELECT 1 FROM test_directory.system_time)",
        )
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        let mut state = AppState::new(pool.clone())
            .with_request_verifier(TestVerifier)
            .with_key_directory(TestDirectory)
            .with_account_standing(TestStanding)
            .with_manifest_records(MediaRecords)
            .with_manifest_users(TestPosts)
            .with_conversations(TestConversations)
            .with_derivation_signer(TestMediaKey(media_key()));
        if let Some(hosted) = hosted {
            state = state.with_extension(hosted);
        }
        let (router, _) = registry.router().split_for_parts();
        Self {
            router: router.with_state(state.clone()),
            pool,
            state,
            storage,
        }
    }

    /// The same site, whose hub reaches people's nodes through `nodes`.
    pub fn with_nodes(self, nodes: ws_media::Nodes) -> Self {
        self.with(nodes)
    }

    /// The same site, whose app has the extension `added`.
    pub fn with<T: Send + Sync + 'static>(mut self, added: T) -> Self {
        self.state = self.state.with_extension(added);
        let mut registry = ModuleRegistry::new();
        registry
            .register(Media::new())
            .unwrap_or_else(|err| panic!("{err}"));
        let (router, _) = registry.router().split_for_parts();
        self.router = router.with_state(self.state.clone());
        self
    }

    // The stand-ins.

    /// Records that a post names `manifest_id`, or no longer does, as the
    /// posts module would.
    pub async fn name_manifest(&self, manifest_id: &ContentId, named: bool) {
        let need = if named {
            ManifestUse::Served
        } else {
            ManifestUse::Unused
        };
        self.need_manifest(manifest_id, need).await;
    }

    /// Records who needs `manifest_id` for a post, as the posts module would.
    pub async fn need_manifest(&self, manifest_id: &ContentId, need: ManifestUse) {
        let query = if need == ManifestUse::Unused {
            "DELETE FROM test_posts.names WHERE manifest_id = $1 AND $2 <> ''"
        } else {
            "INSERT INTO test_posts.names (manifest_id, need) VALUES ($1, $2)
             ON CONFLICT (manifest_id) DO UPDATE SET need = excluded.need"
        };
        sqlx::query(query)
            .bind(manifest_id.to_bytes().as_slice())
            .bind(format!("{need:?}"))
            .execute(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    /// Records a post `post_id` that names `manifest_id`, as the posts
    /// module would, and returns the post id.
    pub async fn post_naming(&self, post: &[u8], manifest_id: &ContentId) -> ContentId {
        let post_id = ContentId::of(post);
        self.name_manifest(manifest_id, true).await;
        sqlx::query("INSERT INTO test_posts.posts (post_id, manifest_id) VALUES ($1, $2)")
            .bind(post_id.to_bytes().as_slice())
            .bind(manifest_id.to_bytes().as_slice())
            .execute(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        post_id
    }

    /// A creator with a device key of seed `seed`, recorded in good
    /// standing for `account`.
    pub async fn creator(&self, account: AccountId, seed: u8) -> Creator {
        let creator = Creator {
            account,
            key: device_key(seed),
        };
        self.add_key(account, creator.key.verifying_key()).await;
        creator
    }

    /// Deletes `account` as the identity module does, see
    /// [`TestStanding::delete`].
    pub async fn delete_account(&self, account: AccountId) {
        TestStanding::delete(&self.pool, account).await;
    }

    /// Works off the outbox: runs the dispatcher of the media module until
    /// nothing is due, as the worker does. The module's handlers read the
    /// pool and the posts module's answers.
    pub async fn run_outbox(&self) {
        let mut registry = ModuleRegistry::new();
        registry
            .register(Media::new())
            .unwrap_or_else(|err| panic!("{err}"));
        let dispatcher = ws_core::Dispatcher::new(
            AppState::new(self.pool.clone())
                .with_key_directory(TestDirectory)
                .with_account_standing(TestStanding)
                .with_manifest_users(TestPosts),
            &registry,
            ws_core::DispatcherConfig::default(),
        )
        .unwrap_or_else(|err| panic!("{err}"));
        dispatcher
            .run_until_idle()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    /// Publishes that a deleted post of `account` named `manifest_id`, as
    /// the posts module does, and works off the outbox.
    pub async fn release(&self, account: AccountId, manifest_id: &ContentId) {
        let event = ws_core::ManifestReleased {
            manifest_id: manifest_id.to_text(),
            account: hex(account.as_bytes()),
        };
        let mut tx = self
            .pool
            .begin()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        ws_core::publish(&mut tx, &event)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
        self.run_outbox().await;
    }

    /// Whether the erasure of `account` is still pending.
    pub async fn erasure_pending(&self, account: AccountId) -> bool {
        let mut conn = self
            .pool
            .acquire()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        ws_core::erasure_pending(&mut conn, &account)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    /// Records `key` as a device key of `account`, and `account` as
    /// active.
    pub async fn add_key(&self, account: AccountId, key: &VerifyingKey) {
        sqlx::query(
            "INSERT INTO test_identity.accounts (account) VALUES ($1) ON CONFLICT DO NOTHING",
        )
        .bind(&account.as_bytes()[..])
        .execute(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query(
            "INSERT INTO test_directory.devices (key_id, account, device_key) VALUES ($1, $2, $3)",
        )
        .bind(&KeyId::of(key).as_bytes()[..])
        .bind(&account.as_bytes()[..])
        .bind(key.as_bytes())
        .execute(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    }

    /// Moves the system time, and the fake provider's clock, to `at`, so
    /// the next reading of the hub clock is `at`. It stores nothing in the
    /// hub clock: the next reading does. The tests never move the system
    /// time back, so a test that tries fails here.
    pub async fn set_clock(&self, at: u64) {
        let before: i64 = sqlx::query_scalar(
            "UPDATE test_directory.system_time SET value = $1
             RETURNING (SELECT value FROM test_directory.system_time)",
        )
        .bind(db(at))
        .fetch_one(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        assert!(
            before.unsigned_abs() <= at,
            "the hub clock never goes back: {before} to {at}"
        );
        self.storage.set_clock(at);
    }

    /// The stored hub clock.
    pub async fn stored_clock(&self) -> u64 {
        let value: i64 = sqlx::query_scalar("SELECT value FROM test_directory.clock")
            .fetch_one(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        value.unsigned_abs()
    }

    /// Revokes `key_id` as the identity module does: locks the key, reads
    /// the clock, and records that reading as R. Returns R.
    pub async fn revoke(&self, key_id: KeyId) -> u64 {
        let mut tx = self
            .pool
            .begin()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
            .execute(&mut *tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query("SELECT 1 FROM test_directory.devices WHERE key_id = $1 FOR NO KEY UPDATE")
            .bind(&key_id.as_bytes()[..])
            .execute(&mut *tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let r = TestDirectory
            .hub_clock(&mut tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
            .as_secs();
        sqlx::query("UPDATE test_directory.devices SET revoked_at = $2 WHERE key_id = $1")
            .bind(&key_id.as_bytes()[..])
            .bind(db(r))
            .execute(&mut *tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
        r
    }

    /// Records a revocation of `key_id` at `at`, straight in the table.
    pub async fn revoke_at(&self, key_id: KeyId, at: u64) {
        sqlx::query("UPDATE test_directory.devices SET revoked_at = $2 WHERE key_id = $1")
            .bind(&key_id.as_bytes()[..])
            .bind(db(at))
            .execute(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    // Requests.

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
                .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
        };
        Reply {
            status: parts.status,
            headers: parts.headers,
            body,
        }
    }

    /// A request to `path` with `body`, signed as `caller` if it is given.
    pub async fn call_with(
        &self,
        method: &str,
        path: &str,
        caller: Option<AccountId>,
        body: Vec<u8>,
    ) -> Reply {
        self.send(request(method, path, caller, Body::from(body)))
            .await
    }

    /// A request to `path`, signed as `caller` if it is given.
    pub async fn call(&self, method: &str, path: &str, caller: Option<AccountId>) -> Reply {
        self.call_with(method, path, caller, Vec::new()).await
    }

    /// `POST /media/grants` as `caller`.
    pub async fn grant(
        &self,
        caller: AccountId,
        id: ContentId,
        size: u64,
        media_type: u16,
        role: u8,
    ) -> Reply {
        let body = json!({
            "content_id": id.to_text(),
            "size": size,
            "media_type": media_type,
            "role": role,
        });
        self.call_with(
            "POST",
            "/media/grants",
            Some(caller),
            body.to_string().into_bytes(),
        )
        .await
    }

    /// Registers `envelope` as `caller`, at the manifest id of the envelope.
    pub async fn register_as(&self, caller: AccountId, envelope: &[u8]) -> Reply {
        let body = json!({ "manifest": b64(envelope) })
            .to_string()
            .into_bytes();
        let path = format!("/media/manifests/{}", manifest_id(envelope));
        // A registration that waits for a scan turn nobody frees fails
        // here, not at the test runner's limit.
        tokio::time::timeout(
            WAIT_LIMIT * 4,
            self.call_with("PUT", &path, Some(caller), body),
        )
        .await
        .unwrap_or_else(|_| panic!("the registration at {path} got no answer"))
    }

    /// Registers `envelope` as its creator.
    pub async fn register(&self, creator: &Creator, envelope: &[u8]) -> Reply {
        self.register_as(creator.account, envelope).await
    }

    /// `GET /media/manifests/{manifest_id}`, signed as the account the
    /// hub recorded for the manifest, its creator, or as account 0 for a
    /// manifest id the hub has no row for.
    pub async fn read(&self, manifest_id: &str) -> Reply {
        let key = ContentId::from_text(manifest_id)
            .map(|id| id.to_bytes().to_vec())
            .unwrap_or_default();
        let creator: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT account FROM media.manifests WHERE manifest_id = $1")
                .bind(key)
                .fetch_optional(&self.pool)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
        let caller = creator.map_or_else(
            || account(0),
            |bytes| AccountId::from_bytes(bytes.try_into().unwrap_or([0; 16])),
        );
        self.read_as(Some(caller), manifest_id).await
    }

    /// `GET /media/manifests/{manifest_id}`, signed as `caller` if it is
    /// given.
    pub async fn read_as(&self, caller: Option<AccountId>, manifest_id: &str) -> Reply {
        self.call("GET", &format!("/media/manifests/{manifest_id}"), caller)
            .await
    }

    /// Moves the system time to `at`, also back, without storing anything
    /// in the hub clock: a system clock that someone set back.
    pub async fn set_system_time(&self, at: u64) {
        sqlx::query("UPDATE test_directory.system_time SET value = $1")
            .bind(db(at))
            .execute(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        self.storage.set_clock(at);
    }

    /// The stored renewal schedule of `manifest_id`: next attempt and
    /// failures.
    pub async fn schedule(&self, manifest_id: &str) -> Option<(u64, u32)> {
        let id = ContentId::from_text(manifest_id).unwrap_or_else(|err| panic!("{err}"));
        let row: Option<(i64, i32)> = sqlx::query_as(
            "SELECT next_attempt_at, failures FROM media.leases WHERE manifest_id = $1",
        )
        .bind(&id.to_bytes()[..])
        .fetch_optional(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        row.map(|(at, failures)| (at.unsigned_abs(), failures.unsigned_abs()))
    }

    /// The content ids of `manifest_id` the hub marks lost, in order.
    pub async fn lost(&self, manifest_id: &str) -> Vec<ContentId> {
        let id = ContentId::from_text(manifest_id).unwrap_or_else(|err| panic!("{err}"));
        let rows: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT content_id FROM media.manifest_objects
             WHERE manifest_id = $1 AND lost_at IS NOT NULL ORDER BY position",
        )
        .bind(&id.to_bytes()[..])
        .fetch_all(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        rows.iter()
            .map(|bytes| ContentId::from_bytes(bytes).unwrap_or_else(|err| panic!("{err}")))
            .collect()
    }

    /// `DELETE /media/manifests/{manifest_id}` as `caller`.
    pub async fn delete(&self, caller: AccountId, manifest_id: &str) -> Reply {
        self.call(
            "DELETE",
            &format!("/media/manifests/{manifest_id}"),
            Some(caller),
        )
        .await
    }

    /// Runs one renewal pass, as the binary's loop does.
    pub async fn renew(&self) -> ws_media::RenewReport {
        ws_media::renew_leases(&self.state)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    /// The records of the module's section of `account`'s export, as
    /// `{"kind", "data"}`, in bundle order.
    pub async fn export(&self, account: AccountId) -> Vec<Value> {
        use ws_core::Module;
        let exports: Vec<_> = Media::new().account_export().into_iter().collect();
        let mut tx = self
            .pool
            .begin()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let header = ws_core::BundleHeader {
            account: hex(account.as_bytes()),
            hub: String::new(),
            exported_at: 0,
        };
        // Large enough for every test bundle, so the writer never waits
        // for this reader.
        let (mut sink, mut chunks) = ws_core::ExportSink::channel(16_384, 65_536);
        ws_core::write_bundle(
            &mut tx,
            &TestStanding,
            None,
            &exports,
            &account,
            &header,
            &mut sink,
        )
        .await
        .unwrap_or_else(|err| panic!("{err:?}"));
        drop(sink);
        tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
        let mut bundle = Vec::new();
        while let Some(chunk) = chunks.recv().await {
            bundle.extend_from_slice(&chunk.bytes);
        }
        let mut records = Vec::new();
        for line in bundle.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
            let value: Value = serde_json::from_slice(line).unwrap_or_else(|err| panic!("{err}"));
            if value["type"] == "record" {
                assert_eq!(value["section"], "media");
                records.push(json!({"kind": value["kind"], "data": value["data"]}));
            }
        }
        records
    }

    /// The number of rows in `media.manifests`.
    pub async fn rows(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM media.manifests")
            .fetch_one(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    /// The stored lease of `manifest_id`: issued at, retain until, renew.
    pub async fn lease(&self, manifest_id: &str) -> Option<(u64, u64, bool)> {
        let id = ContentId::from_text(manifest_id).unwrap_or_else(|err| panic!("{err}"));
        let row: Option<(i64, i64, bool)> = sqlx::query_as(
            "SELECT issued_at, retain_until, renew FROM media.leases WHERE manifest_id = $1",
        )
        .bind(&id.to_bytes()[..])
        .fetch_optional(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        row.map(|(issued, until, renew)| (issued.unsigned_abs(), until.unsigned_abs(), renew))
    }

    /// The number of events of `topic` in the outbox.
    pub async fn events(&self, topic: &str) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM ws_core.events WHERE topic = $1")
            .bind(topic)
            .fetch_one(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    /// Every event in the outbox, oldest first, as topic and payload.
    pub async fn all_events(&self) -> Vec<(String, Value)> {
        sqlx::query_as("SELECT topic, payload FROM ws_core.events ORDER BY occurred_at, id")
            .fetch_all(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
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

pub fn with_query(path: &str, query: &str) -> String {
    if query.is_empty() {
        path.to_owned()
    } else {
        format!("{path}?{query}")
    }
}

/// A request, signed as `caller` with the stand-in header if it is given.
pub fn request(method: &str, path: &str, caller: Option<AccountId>, body: Body) -> Request<Body> {
    let mut builder = Request::builder().method(method).uri(path);
    if let Some(caller) = caller {
        builder = builder.header("whitespace-signature", signature(caller));
    }
    builder
        .header(header::CONTENT_TYPE, "application/json")
        .body(body)
        .unwrap_or_else(|err| panic!("{err}"))
}

/// A stand-in for the identity module's account standing, in the test
/// schema `test_identity`. An account is active once a key of it was
/// recorded, and deleted once [`TestStanding::delete`] deleted it. Every
/// other account is unknown.
///
/// The locks are the ones the identity module takes: a writer locks the
/// account row `FOR SHARE`, and a deletion locks it `FOR UPDATE`, then
/// every device key of the account, before it moves the account to
/// `deleted` and publishes the deletion event in the same transaction.
pub struct TestStanding;

impl TestStanding {
    /// Deletes `account` as the identity module does: locks its row, then
    /// its device keys, deletes the keys, moves the account to `deleted`
    /// and calls `ws_core::erase_account`, in one transaction.
    pub async fn delete(pool: &PgPool, account: AccountId) {
        let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
        Self::lock(&mut tx, account).await;
        Self::delete_locked(&mut tx, account).await;
        tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    }

    /// The first step of [`delete`](Self::delete): locks the account's row
    /// and then its device keys, in `tx`.
    pub async fn lock(tx: &mut Transaction<'_, Postgres>, account: AccountId) {
        let id = &account.as_bytes()[..];
        for sql in [
            "SELECT 1 FROM test_identity.accounts WHERE account = $1 FOR UPDATE",
            "SELECT 1 FROM test_directory.devices WHERE account = $1 ORDER BY key_id FOR UPDATE",
        ] {
            sqlx::query(sql)
                .bind(id)
                .fetch_all(&mut **tx)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
        }
    }

    /// The rest of [`delete`](Self::delete), once [`lock`](Self::lock)
    /// ran in `tx`.
    pub async fn delete_locked(tx: &mut Transaction<'_, Postgres>, account: AccountId) {
        let id = &account.as_bytes()[..];
        for sql in [
            "DELETE FROM test_directory.devices WHERE account = $1",
            "DELETE FROM test_identity.accounts WHERE account = $1",
            "INSERT INTO test_identity.deleted (account) VALUES ($1)",
        ] {
            sqlx::query(sql)
                .bind(id)
                .execute(&mut **tx)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
        }
        ws_core::erase_account(tx, &account)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }
}

impl ws_core::AccountStanding for TestStanding {
    fn lock_standing<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<ws_core::Standing>> {
        Box::pin(async move {
            let ids: Vec<Vec<u8>> = accounts.iter().map(|a| a.as_bytes().to_vec()).collect();
            let active: Vec<Vec<u8>> = sqlx::query_scalar(
                "SELECT account FROM test_identity.accounts WHERE account = ANY($1)
                 ORDER BY account FOR SHARE",
            )
            .bind(&ids)
            .fetch_all(&mut *conn)
            .await
            .map_err(lookup)?;
            let deleted: Vec<Vec<u8>> = sqlx::query_scalar(
                "SELECT account FROM test_identity.deleted WHERE account = ANY($1)",
            )
            .bind(&ids)
            .fetch_all(&mut *conn)
            .await
            .map_err(lookup)?;
            Ok(ids
                .iter()
                .map(|id| {
                    if active.contains(id) {
                        ws_core::Standing::Active
                    } else if deleted.contains(id) {
                        ws_core::Standing::Deleted
                    } else {
                        ws_core::Standing::Unknown
                    }
                })
                .collect())
        })
    }

    fn deleted<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async move {
            let ids: Vec<Vec<u8>> = accounts.iter().map(|a| a.as_bytes().to_vec()).collect();
            let rows: Vec<Vec<u8>> = sqlx::query_scalar(
                "SELECT account FROM test_identity.deleted WHERE account = ANY($1)",
            )
            .bind(&ids)
            .fetch_all(&mut *conn)
            .await
            .map_err(lookup)?;
            Ok(rows
                .into_iter()
                .filter_map(|b| <[u8; 16]>::try_from(b).ok())
                .map(AccountId::from_bytes)
                .collect())
        })
    }
}
