//! Helpers shared by the comments tests: the module on a database from
//! `sqlx::test`, stand-ins for the request verifier, the key directory,
//! the published posts, the account standing, the signing directory and
//! the reviewer, signed comments, and requests to the routes.
//!
//! This crate may not depend on the identity, posts or directory module,
//! so those are stand-ins:
//!
//! - The verifier trusts a `Whitespace-Signature: test <account>` header.
//! - The key directory keeps device keys, a hand-set system time and the
//!   stored hub clock in the test schema `test_directory`, and reads and
//!   stores the hub clock as the identity module does. [`Site::revoke`]
//!   records a revocation at the current hub clock.
//! - The published posts are rows of `test_posts.posts`, locked `FOR SHARE`
//!   by a comment and `FOR UPDATE` by a deletion, which publishes
//!   `posts.post_deleted` in the same transaction.
//! - The account standing is two tables of `test_identity`. A deletion
//!   locks the account row, deletes its device keys and publishes
//!   `identity.account_deleted`.
//! - The blocks and the follows are tables of `test_social`.
//! - The signing directory signs nothing: it answers each key with bytes
//!   that name it, and records every call.
//! - The reviewer answers by the text: a text that starts with
//!   `rephrase` gets rephrase with `mockery`, one that starts with `hold`
//!   gets hold with `threat`, every other one passes. It never answers a
//!   text that starts with `hang`, fails on one that starts with `fail`,
//!   and panics on one that starts with `panic`. It can be set to fail
//!   every review, to fail some of its calls by a fixed pattern, to give
//!   one verdict to every text, and to wait at a gate the test opens,
//!   for every text or only for those that start with `slow`.
//!
//! The tests in `bins/ws-api` run the routes with the real collaborators.

#![allow(dead_code, reason = "each test target uses part of these helpers")]

#[path = "../../../../ws-core/tests/support/site.rs"]
pub mod site;

pub use site::TestBlockCheck;

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Request, StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use tokio::sync::{Notify, mpsc};
use tower::ServiceExt;
use utoipa::openapi::OpenApi;
use ws_comments::{Comments, Round};
use ws_core::{
    AnsweredStanding, AppState, Caller, CommentReviewer, DeviceKeyRecord, FollowGraph,
    HubDirectory, HubRecordSigner, KeyDirectory, LookupError, LookupFuture, ModuleRegistry,
    Problem, RequestVerifier, ReviewError, ReviewFuture, ReviewInput, ReviewReason, SignedAnswers,
    UnverifiedRequest, Verdict, VerifyFuture,
};
use ws_crypto::{SignatureAlgorithm, SigningKey, VerifyingKey};
use ws_protocol::comment::Comment;
use ws_protocol::post::SignedPublication;
use ws_protocol::{AccountId, ContentId, KeyId, UnixTime};

/// The hub clock when a site starts.
pub const START: u64 = 1_800_000_000;

/// The key id the stand-in verifier gives every caller.
pub const REQUEST_KEY_ID: [u8; 32] = [0x5a; 32];

/// The stand-in for the follow graph.
pub struct TestGraph;

impl TestGraph {
    async fn install(pool: &PgPool) {
        sqlx::query(
            "CREATE TABLE IF NOT EXISTS test_social.follows (follower bytea, followee bytea)",
        )
        .execute(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    }

    pub async fn follow(pool: &PgPool, follower: AccountId, followee: AccountId) {
        sqlx::query("INSERT INTO test_social.follows VALUES ($1, $2)")
            .bind(&follower.as_bytes()[..])
            .bind(&followee.as_bytes()[..])
            .execute(pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }
}

impl FollowGraph for TestGraph {
    /// Empty: the module asks only about followers.
    fn following<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _account: &'a AccountId,
    ) -> LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn followers_among<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        others: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async move {
            let others: Vec<&[u8]> = others.iter().map(|a| &a.as_bytes()[..]).collect();
            let rows: Vec<[u8; 16]> = sqlx::query_scalar(
                "SELECT follower FROM test_social.follows
                 WHERE followee = $1 AND follower = ANY($2)",
            )
            .bind(&account.as_bytes()[..])
            .bind(&others)
            .fetch_all(conn)
            .await?;
            Ok(rows.into_iter().map(AccountId::from_bytes).collect())
        })
    }
}

/// The seed of the hub media key of every site.
pub const MEDIA_SEED: [u8; 32] = [0x6d; 32];

/// The stand-in for the hub media key, which only the hub binary holds: a
/// key from a seed, with an optional signing window, that signs the two
/// records of the [`HubRecordSigner`] as the hub's key does.
#[derive(Clone)]
pub struct TestMediaKey {
    key: Arc<SigningKey>,
    window: Option<(UnixTime, UnixTime)>,
}

impl TestMediaKey {
    /// The ML-DSA-65 key that `seed` generates, with no window.
    pub fn from_seed(seed: &[u8; 32]) -> Self {
        Self {
            key: Arc::new(SigningKey::from_random_seed(
                SignatureAlgorithm::MlDsa65,
                seed,
            )),
            window: None,
        }
    }

    /// The key that may sign from `from` up to, but not at, `until`.
    #[must_use]
    pub fn with_signing_window(mut self, from: UnixTime, until: UnixTime) -> Self {
        self.window = Some((from, until));
        self
    }

    /// The key id of the verifying key.
    pub fn key_id(&self) -> KeyId {
        KeyId::of(self.key.verifying_key())
    }

    /// The verifying key.
    pub fn verifying_key(&self) -> &VerifyingKey {
        self.key.verifying_key()
    }
}

impl HubRecordSigner for TestMediaKey {
    fn key_id(&self) -> KeyId {
        Self::key_id(self)
    }

    fn verifying_key(&self) -> &VerifyingKey {
        Self::verifying_key(self)
    }

    fn check_signing(&self, at: UnixTime) -> Result<(), String> {
        match self.window {
            Some((from, until)) if at < from || at >= until => {
                Err("the test media key is outside its window".to_owned())
            }
            _ => Ok(()),
        }
    }

    fn sign_publication(
        &self,
        record: &ws_protocol::post::Publication,
    ) -> Result<SignedPublication, ws_protocol::Error> {
        record.sign(&self.key)
    }

    fn sign_comment_record(
        &self,
        record: &ws_protocol::comment::CommentRecord,
    ) -> Result<ws_protocol::comment::SignedCommentRecord, ws_protocol::Error> {
        record.sign(&self.key)
    }
}

/// An account id from a seed byte.
pub fn account(seed: u8) -> AccountId {
    AccountId::from_bytes([seed; 16])
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The bytes of lowercase hex `text`, such as a comment id.
pub fn unhex(text: &str) -> Vec<u8> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).unwrap_or_else(|err| panic!("{err}")))
        .collect()
}

pub fn b64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

pub fn unb64(text: &str) -> Vec<u8> {
    URL_SAFE_NO_PAD
        .decode(text)
        .unwrap_or_else(|err| panic!("{err}: {text}"))
}

/// The id of a post of the stand-in posts, from a seed text.
pub fn post(seed: &str) -> ContentId {
    ContentId::of(seed.as_bytes())
}

/// The comment id of an envelope, as the routes write it.
pub fn comment_id(envelope: &[u8]) -> String {
    ContentId::of(envelope).to_text()
}

/// The ML-DSA-65 key of a seed byte.
pub fn device_key(seed: u8) -> SigningKey {
    SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &[seed; 32])
}

/// The stand-in verifier: `Whitespace-Signature: test <account>` signs as
/// `account`.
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
                KeyId::from_bytes(REQUEST_KEY_ID),
            ))
        })
    }
}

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
    CREATE SCHEMA IF NOT EXISTS test_posts;
    CREATE TABLE IF NOT EXISTS test_posts.posts (
        post_id bytea PRIMARY KEY,
        account bytea NOT NULL,
        deleted boolean NOT NULL DEFAULT false
    );
    CREATE SCHEMA IF NOT EXISTS test_identity;
    CREATE TABLE IF NOT EXISTS test_identity.accounts (account bytea PRIMARY KEY);
    CREATE TABLE IF NOT EXISTS test_identity.deleted (account bytea PRIMARY KEY);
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

/// One call into the [`TestHubDirectory`]: the device keys and the hub
/// keys asked for.
pub type HubCall = (Vec<KeyId>, Vec<KeyId>);

/// The stand-in signing directory, see the module docs.
#[derive(Clone, Default)]
pub struct TestHubDirectory {
    calls: Arc<Mutex<Vec<HubCall>>>,
}

impl TestHubDirectory {
    /// The answer bytes the stand-in gives for the device key `key`.
    pub fn standing(key: &KeyId) -> Vec<u8> {
        [&b"standing:"[..], key.as_bytes()].concat()
    }

    /// The answer bytes the stand-in gives for the hub key `key`.
    pub fn certificate(key: &KeyId) -> Vec<u8> {
        [&b"certificate:"[..], key.as_bytes()].concat()
    }

    /// The calls so far, and forgets them.
    pub fn take_calls(&self) -> Vec<HubCall> {
        std::mem::take(&mut *self.calls.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl HubDirectory for TestHubDirectory {
    fn answers<'a>(
        &'a self,
        state: &'a AppState,
        device_keys: &'a [KeyId],
        hub_keys: &'a [KeyId],
    ) -> LookupFuture<'a, SignedAnswers> {
        Box::pin(async move {
            self.calls
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push((device_keys.to_vec(), hub_keys.to_vec()));
            let mut standings = Vec::with_capacity(device_keys.len());
            let mut key_standings = Vec::with_capacity(device_keys.len());
            for key_id in device_keys {
                let row: Option<DeviceRow> = sqlx::query_as(
                    "SELECT key_id, account, device_key, revoked_at FROM test_directory.devices
                     WHERE key_id = $1",
                )
                .bind(&key_id.as_bytes()[..])
                .fetch_optional(state.pool())
                .await
                .map_err(lookup)?;
                // A key the hub has no record of gets no answer.
                let Some(row) = row else { continue };
                let (key_id, record) = device_record(row);
                key_standings.push(Self::standing(&key_id));
                standings.push(AnsweredStanding {
                    key_id,
                    account: record.account,
                    revoked_at: record.revoked_at,
                });
            }
            Ok(SignedAnswers {
                standings,
                key_standings,
                hub_key_certificates: hub_keys.iter().map(Self::certificate).collect(),
            })
        })
    }

    fn check_configuration<'a>(&'a self, _conn: &'a mut PgConnection) -> LookupFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }

    fn check_hub_keys(&self, _hub_keys: &[KeyId], _now: UnixTime) -> Result<(), LookupError> {
        Ok(())
    }

    fn certified_hub_keys(&self, _ids: &[KeyId]) -> Vec<KeyId> {
        Vec::new()
    }
}

/// The stand-in published posts, see the module docs.
pub struct TestPosts;

fn post_rows(rows: Vec<(Vec<u8>, Vec<u8>)>) -> Vec<(ContentId, AccountId)> {
    rows.into_iter()
        .filter_map(|(post, account)| {
            Some((
                ContentId::from_bytes(&post).ok()?,
                AccountId::from_bytes(<[u8; 16]>::try_from(account).ok()?),
            ))
        })
        .collect()
}

impl ws_core::PublishedPosts for TestPosts {
    fn lock_post<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_id: &'a ContentId,
        _reader: Option<&'a AccountId>,
    ) -> LookupFuture<'a, Option<AccountId>> {
        Box::pin(async move {
            let rows: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
                "SELECT post_id, account FROM test_posts.posts
                 WHERE post_id = $1 AND NOT deleted FOR SHARE",
            )
            .bind(post_id.to_bytes().to_vec())
            .fetch_all(&mut *conn)
            .await?;
            Ok(post_rows(rows).into_iter().next().map(|(_, a)| a))
        })
    }

    fn post_accounts<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_ids: &'a [ContentId],
        _reader: Option<&'a AccountId>,
    ) -> LookupFuture<'a, Vec<(ContentId, AccountId)>> {
        Box::pin(async move {
            let ids: Vec<Vec<u8>> = post_ids.iter().map(|p| p.to_bytes().to_vec()).collect();
            let rows: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
                "SELECT post_id, account FROM test_posts.posts
                 WHERE post_id = ANY($1) AND NOT deleted",
            )
            .bind(&ids)
            .fetch_all(&mut *conn)
            .await?;
            Ok(post_rows(rows))
        })
    }

    fn withhold<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _post_id: &'a ContentId,
        _case_id: [u8; 16],
    ) -> LookupFuture<'a, bool> {
        Box::pin(async { Err(ws_core::LookupError::Internal("these tests decide no case")) })
    }

    fn lift<'a>(
        &'a self,
        _tx: &'a mut sqlx::Transaction<'static, sqlx::Postgres>,
        _post_id: &'a ContentId,
        _case_id: [u8; 16],
        _next: Option<[u8; 16]>,
    ) -> LookupFuture<'a, ()> {
        Box::pin(async {
            Err(ws_core::LookupError::Internal(
                "these tests decide no complaint",
            ))
        })
    }

    fn held_post<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a ContentId,
        _: &'a dyn ws_core::ManifestRecords,
    ) -> LookupFuture<'a, Option<ws_core::HeldPost>> {
        Box::pin(async { Ok(None) })
    }
}

/// The stand-in account standing, see the module docs.
pub struct TestStanding;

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
            .await?;
            let deleted: Vec<Vec<u8>> = sqlx::query_scalar(
                "SELECT account FROM test_identity.deleted WHERE account = ANY($1)",
            )
            .bind(&ids)
            .fetch_all(&mut *conn)
            .await?;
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
            .await?;
            Ok(rows
                .into_iter()
                .filter_map(|b| <[u8; 16]>::try_from(b).ok())
                .map(AccountId::from_bytes)
                .collect())
        })
    }
}

/// A gate the stand-in reviewer waits at: it tells the test that a review
/// arrived, then waits until the test opens the gate.
pub struct Gate {
    arrived: mpsc::UnboundedSender<()>,
    open: Notify,
    opened: AtomicBool,
}

/// The test's side of a [`Gate`].
pub struct GateHandle {
    pub arrived: mpsc::UnboundedReceiver<()>,
    gate: Arc<Gate>,
}

impl GateHandle {
    /// Waits until a review arrived at the gate.
    pub async fn arrival(&mut self) {
        self.arrived
            .recv()
            .await
            .unwrap_or_else(|| panic!("the gate was dropped"));
    }

    /// Lets every review at the gate, and every later one, go on.
    pub fn open(&self) {
        self.gate.opened.store(true, Ordering::SeqCst);
        self.gate.open.notify_waiters();
    }

    /// Lets one review at the gate, or the next to arrive, go on.
    pub fn open_one(&self) {
        self.gate.open.notify_one();
    }
}

#[derive(Default)]
struct ReviewerState {
    failing: AtomicBool,
    answers_outside: AtomicBool,
    inputs: Mutex<Vec<ReviewInput>>,
    gate: Mutex<Option<Arc<Gate>>>,
    slow_gate: Mutex<Option<Arc<Gate>>>,
    calls: AtomicU64,
    /// `(k, m)`: of every m calls, the first k fail.
    pattern: Mutex<Option<(u64, u64)>>,
    verdict: Mutex<Option<Verdict>>,
    hung_for: Mutex<Vec<std::time::Duration>>,
}

/// Records, when a review that never answers is dropped, how long on
/// tokio's clock it waited.
struct Hanging<'a> {
    started: tokio::time::Instant,
    state: &'a ReviewerState,
}

impl Drop for Hanging<'_> {
    fn drop(&mut self) {
        self.state
            .hung_for
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(self.started.elapsed());
    }
}

/// The stand-in reviewer, see the module docs.
#[derive(Clone, Default)]
pub struct TestReviewer {
    state: Arc<ReviewerState>,
}

impl TestReviewer {
    /// Makes every review fail until [`TestReviewer::recover`].
    pub fn fail(&self) {
        self.state.failing.store(true, Ordering::SeqCst);
    }

    /// Makes reviews answer again.
    pub fn recover(&self) {
        self.state.failing.store(false, Ordering::SeqCst);
    }

    /// The texts the reviewer got, sorted: a round asks about its comments
    /// at once, in no fixed order.
    pub fn texts(&self) -> Vec<String> {
        let mut texts: Vec<String> = self.inputs().into_iter().map(|i| i.text).collect();
        texts.sort();
        texts
    }

    /// Every input the reviewer got, in the order they arrived.
    pub fn inputs(&self) -> Vec<ReviewInput> {
        self.state
            .inputs
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// Makes every later review wait at a gate.
    pub fn gate(&self) -> GateHandle {
        let (handle, gate) = new_gate();
        *self.state.gate.lock().unwrap_or_else(|e| e.into_inner()) = Some(gate);
        handle
    }

    /// Makes every later review of a text that starts with `slow` wait at
    /// a gate.
    pub fn slow_gate(&self) -> GateHandle {
        let (handle, gate) = new_gate();
        *self
            .state
            .slow_gate
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some(gate);
        handle
    }

    /// Makes the first `k` of every `m` calls from now on fail, whatever
    /// the text, as a reviewer under load does.
    pub fn fail_calls(&self, k: u64, m: u64) {
        self.state.calls.store(0, Ordering::SeqCst);
        *self.state.pattern.lock().unwrap_or_else(|e| e.into_inner()) = Some((k, m));
    }

    /// Gives `verdict` to every text the reviewer answers.
    pub fn always(&self, verdict: Verdict) {
        *self.state.verdict.lock().unwrap_or_else(|e| e.into_inner()) = Some(verdict);
    }

    /// How long, on tokio's clock, each review that never answers waited
    /// until the loop dropped it.
    pub fn hung_for(&self) -> Vec<std::time::Duration> {
        self.state
            .hung_for
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
    }

    /// How many times the reviewer was asked about `text`.
    pub fn calls_about(&self, text: &str) -> usize {
        self.inputs().iter().filter(|i| i.text == text).count()
    }
}

fn new_gate() -> (GateHandle, Arc<Gate>) {
    let (arrived, receiver) = mpsc::unbounded_channel();
    let gate = Arc::new(Gate {
        arrived,
        open: Notify::new(),
        opened: AtomicBool::new(false),
    });
    (
        GateHandle {
            arrived: receiver,
            gate: gate.clone(),
        },
        gate,
    )
}

async fn pass_gate(gate: Option<Arc<Gate>>) {
    if let Some(gate) = gate {
        let opened = gate.open.notified();
        if !gate.opened.load(Ordering::SeqCst) {
            let _ = gate.arrived.send(());
            opened.await;
        }
    }
}

impl CommentReviewer for TestReviewer {
    fn review<'a>(&'a self, input: &'a ReviewInput) -> ReviewFuture<'a> {
        Box::pin(async move {
            self.state
                .inputs
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(input.clone());
            let gate = self
                .state
                .gate
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            pass_gate(gate).await;
            if input.text.starts_with("slow") {
                let gate = self
                    .state
                    .slow_gate
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone();
                pass_gate(gate).await;
            }
            if self.state.failing.load(Ordering::SeqCst) {
                return Err(ReviewError("the stand-in reviewer is down".to_owned()));
            }
            let call = self.state.calls.fetch_add(1, Ordering::SeqCst);
            let pattern = *self.state.pattern.lock().unwrap_or_else(|e| e.into_inner());
            if let Some((k, m)) = pattern
                && call % m < k
            {
                return Err(ReviewError(
                    "the stand-in reviewer is overloaded".to_owned(),
                ));
            }
            if input.text.starts_with("hang") {
                let _hanging = Hanging {
                    started: tokio::time::Instant::now(),
                    state: &self.state,
                };
                std::future::pending::<()>().await;
            }
            if input.text.starts_with("fail") {
                return Err(ReviewError(
                    "the stand-in reviewer cannot judge this".to_owned(),
                ));
            }
            assert!(
                !input.text.starts_with("panic"),
                "the stand-in reviewer panics on this text"
            );
            let verdict = *self.state.verdict.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(verdict) = verdict {
                return Ok(verdict);
            }
            Ok(if input.text.starts_with("rephrase") {
                Verdict::Rephrase(ReviewReason::Mockery)
            } else if input.text.starts_with("hold") {
                Verdict::Hold(ReviewReason::Threat)
            } else {
                Verdict::Pass
            })
        })
    }
}

/// A writer: an account and one of its device keys.
pub struct Writer {
    pub account: AccountId,
    pub key: SigningKey,
}

impl Writer {
    /// A comment of the writer on `post` with `text`, created at
    /// [`START`], as envelope bytes.
    pub fn comment(&self, post: ContentId, text: &str) -> Vec<u8> {
        self.comment_at(post, text, START)
    }

    /// The same, created at `created_at`.
    pub fn comment_at(&self, post: ContentId, text: &str, created_at: u64) -> Vec<u8> {
        Comment::new(self.account, post, UnixTime::from_secs(created_at), text)
            .and_then(|comment| comment.sign(&self.key))
            .unwrap_or_else(|err| panic!("{err}"))
            .as_bytes()
            .to_vec()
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
    /// Asserts a problem with this status and code.
    #[track_caller]
    pub fn assert_refused(&self, status: StatusCode, code: &str) {
        assert_eq!(self.status, status, "{:#}", self.body);
        assert_eq!(self.body["code"], code, "{:#}", self.body);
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

    /// The comment ids of a page.
    #[track_caller]
    pub fn comment_ids(&self) -> Vec<String> {
        self.assert_status(StatusCode::OK)["comments"]
            .as_array()
            .unwrap_or_else(|| panic!("no comments: {:#}", self.body))
            .iter()
            .map(|c| c["comment_id"].as_str().unwrap_or_default().to_owned())
            .collect()
    }

    /// The `next_cursor` of a page.
    pub fn cursor(&self) -> Option<String> {
        self.body["next_cursor"].as_str().map(str::to_owned)
    }
}

/// A pool on the database of `pool` that sets no timer a paused tokio
/// clock could fire early: a test that pauses the clock, which then jumps
/// to the next timer whenever every task waits, uses it.
pub async fn quiet_pool(pool: &PgPool) -> PgPool {
    sqlx::postgres::PgPoolOptions::new()
        .max_connections(4)
        .test_before_acquire(false)
        .idle_timeout(None)
        .max_lifetime(None)
        .acquire_timeout(std::time::Duration::from_secs(86_400))
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap_or_else(|err| panic!("{err}"))
}

/// The comments module on a test database, with the stand-ins.
#[derive(Clone)]
pub struct Site {
    pub router: Router,
    pub pool: PgPool,
    pub state: AppState,
    pub openapi: OpenApi,
    pub registry: Arc<ModuleRegistry>,
    pub hub: TestHubDirectory,
    pub reviewer: TestReviewer,
}

impl Site {
    /// A site with the stand-in reviewer.
    pub async fn start(pool: PgPool) -> Self {
        Self::build(pool, true).await
    }

    /// A site without a reviewer, as the worker runs today.
    pub async fn without_reviewer(pool: PgPool) -> Self {
        Self::build(pool, false).await
    }

    async fn build(pool: PgPool, with_reviewer: bool) -> Self {
        let mut registry = ModuleRegistry::new();
        registry
            .register(Comments::new())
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
            "INSERT INTO test_directory.clock (value)
             SELECT $1 WHERE NOT EXISTS (SELECT 1 FROM test_directory.clock)",
            "INSERT INTO test_directory.system_time (value)
             SELECT $1 WHERE NOT EXISTS (SELECT 1 FROM test_directory.system_time)",
        ] {
            sqlx::query(sql)
                .bind(i64::try_from(START).unwrap_or(0))
                .execute(&pool)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
        }
        TestBlockCheck::install(&pool).await;
        TestGraph::install(&pool).await;
        let hub = TestHubDirectory::default();
        let reviewer = TestReviewer::default();
        let mut state = AppState::new(pool.clone())
            .with_request_verifier(TestVerifier)
            .with_key_directory(TestDirectory)
            .with_account_standing(TestStanding)
            .with_block_check(TestBlockCheck)
            .with_follow_graph(TestGraph)
            .with_reading_access(ws_core::ReadableByAll)
            .with_published_posts(TestPosts)
            .with_content_cases(NoCases)
            .with_hub_directory(hub.clone())
            .with_account_exports(registry.account_exports())
            .with_record_signer(TestMediaKey::from_seed(&MEDIA_SEED));
        if with_reviewer {
            state = state.with_comment_reviewer(reviewer.clone());
        }
        let (router, openapi) = registry.router().split_for_parts();
        Self {
            router: router.with_state(state.clone()),
            pool,
            state,
            openapi,
            registry: Arc::new(registry),
            hub,
            reviewer,
        }
    }

    // The stand-ins.

    /// A writer with a device key of seed `seed`, recorded in good
    /// standing for an active `account`.
    pub async fn writer(&self, account: AccountId, seed: u8) -> Writer {
        let writer = Writer {
            account,
            key: device_key(seed),
        };
        self.add_account(account).await;
        let key = writer.key.verifying_key();
        sqlx::query(
            "INSERT INTO test_directory.devices (key_id, account, device_key) VALUES ($1, $2, $3)",
        )
        .bind(&KeyId::of(key).as_bytes()[..])
        .bind(&account.as_bytes()[..])
        .bind(key.as_bytes())
        .execute(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        writer
    }

    /// Records `account` as active.
    pub async fn add_account(&self, account: AccountId) {
        sqlx::query(
            "INSERT INTO test_identity.accounts (account) VALUES ($1) ON CONFLICT DO NOTHING",
        )
        .bind(&account.as_bytes()[..])
        .execute(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    }

    /// Records `post` as published by `account`, which becomes active.
    pub async fn publish_post(&self, post: ContentId, account: AccountId) {
        self.add_account(account).await;
        sqlx::query("INSERT INTO test_posts.posts (post_id, account) VALUES ($1, $2)")
            .bind(post.to_bytes().to_vec())
            .bind(&account.as_bytes()[..])
            .execute(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    /// Deletes `post` as the posts module does: marks it deleted and
    /// publishes `posts.post_deleted`, in one transaction.
    pub async fn delete_post(&self, post: ContentId) {
        let mut tx = self
            .pool
            .begin()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let account: Vec<u8> = sqlx::query_scalar(
            "UPDATE test_posts.posts SET deleted = true WHERE post_id = $1 RETURNING account",
        )
        .bind(post.to_bytes().to_vec())
        .fetch_one(&mut *tx)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        let event = ws_core::PostDeleted {
            post_id: post.to_text(),
            account: hex(&account),
        };
        ws_core::publish(&mut tx, &event)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    }

    /// Deletes `account` as the identity module does: locks its row,
    /// deletes its device keys, records it deleted and publishes the
    /// deletion event, in one transaction.
    pub async fn delete_account(&self, account: AccountId) {
        self.delete_account_with(account, true).await;
    }

    /// Deletes `account` as [`Site::delete_account`] does, but leaves its
    /// device keys in the stand-in directory, as a directory that answers
    /// from older state would: so only the account's standing tells that
    /// its comments must not be served.
    pub async fn delete_account_keeping_its_keys(&self, account: AccountId) {
        self.delete_account_with(account, false).await;
    }

    async fn delete_account_with(&self, account: AccountId, drop_keys: bool) {
        let id = &account.as_bytes()[..];
        let mut tx = self
            .pool
            .begin()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let keys = if drop_keys {
            "DELETE FROM test_directory.devices WHERE account = $1"
        } else {
            "SELECT 1 FROM test_directory.devices WHERE account = $1"
        };
        for sql in [
            "SELECT 1 FROM test_identity.accounts WHERE account = $1 FOR UPDATE",
            keys,
            "DELETE FROM test_identity.accounts WHERE account = $1",
            "INSERT INTO test_identity.deleted (account) VALUES ($1)",
        ] {
            sqlx::query(sql)
                .bind(id)
                .execute(&mut *tx)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
        }
        ws_core::erase_account(&mut tx, &account)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    }

    /// Records a revocation of `writer`'s key at the current hub clock.
    pub async fn revoke(&self, writer: &Writer) {
        sqlx::query(
            "UPDATE test_directory.devices
             SET revoked_at = (SELECT GREATEST(c.value, s.value)
                               FROM test_directory.clock c, test_directory.system_time s)
             WHERE key_id = $1",
        )
        .bind(&KeyId::of(writer.key.verifying_key()).as_bytes()[..])
        .execute(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    }

    /// Sets the system time the stand-in hub clock reads.
    pub async fn set_time(&self, secs: u64) {
        sqlx::query("UPDATE test_directory.system_time SET value = $1")
            .bind(i64::try_from(secs).unwrap_or(i64::MAX))
            .execute(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    // The module.

    /// One round of the review.
    pub async fn review(&self) -> Round {
        ws_comments::review_round(&self.state)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    /// Rounds of the review until one finds nothing due, and what they
    /// did together.
    pub async fn review_until_idle(&self) -> Round {
        let mut all = Round::default();
        loop {
            let round = self.review().await;
            if round == Round::default() {
                return all;
            }
            all.decided += round.decided;
            all.failed += round.failed;
            all.unreviewable += round.unreviewable;
            all.unchanged += round.unchanged;
        }
    }

    /// The state of the comment `envelope` of `writer`, as the writer
    /// reads it.
    pub async fn state_of(&self, writer: AccountId, envelope: &[u8]) -> Value {
        self.own(writer, &comment_id(envelope)).await.body["state"].clone()
    }

    /// Withholds the comment `id` for the case `case_id`, as a moderator's
    /// removal does through `PublishedComments`, and answers whether it is
    /// withheld.
    pub async fn withhold(&self, id: &str, case_id: [u8; 16]) -> bool {
        let id = ContentId::from_text(id).unwrap_or_else(|err| panic!("{err:?}"));
        let mut conn = self
            .pool
            .acquire()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        ws_core::PublishedComments::withhold(&ws_comments::CommentRecords, &mut conn, &id, case_id)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    /// Lifts the withholding of the comment `id` by the case `case_id`, as
    /// a reversal on a complaint does through `PublishedComments`.
    pub async fn lift(&self, id: &str, case_id: [u8; 16]) {
        let id = ContentId::from_text(id).unwrap_or_else(|err| panic!("{err:?}"));
        let mut conn = self
            .pool
            .acquire()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        ws_core::PublishedComments::lift(&ws_comments::CommentRecords, &mut conn, &id, case_id)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    /// Works off the outbox: runs the dispatcher until nothing is due.
    pub async fn run_outbox(&self) {
        let dispatcher = ws_core::Dispatcher::new(
            self.state.clone(),
            &self.registry,
            ws_core::DispatcherConfig::default(),
        )
        .unwrap_or_else(|err| panic!("{err}"));
        dispatcher
            .run_until_idle()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    /// Every row of the module's tables that names `account` as writer or
    /// as the post's account, and every position of its posts.
    pub async fn rows_naming(&self, account: AccountId) -> i64 {
        sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM comments.comments
                     WHERE account = $1 OR post_account = $1)
                  + (SELECT count(*) FROM comments.commented_posts WHERE post_account = $1)
                  + (SELECT count(*) FROM comments.closed_posts WHERE post_account = $1)",
        )
        .bind(&account.as_bytes()[..])
        .fetch_one(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
    }

    /// What the review decided of `writer`'s comments, as the statements ask.
    pub async fn decisions(&self, writer: AccountId) -> Vec<ws_core::ReviewDecision> {
        let page = ws_core::ReviewDecisions::Page {
            without: &[],
            after: None,
            limit: 50,
        };
        let mut conn = self
            .pool
            .acquire()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        ws_core::PublishedComments::review_decisions(
            &ws_comments::CommentRecords,
            &mut conn,
            &writer,
            page,
        )
        .await
        .unwrap_or_else(|err| panic!("{err}"))
    }

    /// Every row of the module's tables that names `post`.
    pub async fn rows_of_post(&self, post: ContentId) -> i64 {
        sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM comments.comments WHERE post_id = $1)
                  + (SELECT count(*) FROM comments.commented_posts WHERE post_id = $1)
                  + (SELECT count(*) FROM comments.closed_posts WHERE post_id = $1)
                  + (SELECT count(*) FROM comments.pins WHERE post_id = $1)",
        )
        .bind(post.to_bytes().to_vec())
        .fetch_one(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
    }

    /// The records of the comments section of `account`'s export, each as
    /// `{"kind": ..., "data": ...}`.
    pub async fn export(&self, account: AccountId) -> Vec<Value> {
        let exports = self.registry.account_exports();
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
        let (sink, mut chunks) = ws_core::ExportSink::channel(16_384, 65_536);
        let mut sink = sink.with_cases(Some(std::sync::Arc::new(NoCases)));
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
                assert_eq!(value["section"], "comments");
                records.push(json!({"kind": value["kind"], "data": value["data"]}));
            }
        }
        records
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

    /// A request without a body, signed as `caller` if given.
    pub async fn call(&self, method: &str, path: &str, caller: Option<AccountId>) -> Reply {
        self.send(request(method, path, caller, Body::empty()))
            .await
    }

    /// `PUT /comments/{comment_id}` as `caller` with the JSON `body`.
    pub async fn put_raw(&self, caller: AccountId, comment_id: &str, body: &Value) -> Reply {
        let path = format!("/comments/{comment_id}");
        let bytes = serde_json::to_vec(body).unwrap_or_else(|err| panic!("{err}"));
        self.send(request("PUT", &path, Some(caller), Body::from(bytes)))
            .await
    }

    /// Sends `envelope` as `caller`.
    pub async fn comment(&self, caller: AccountId, envelope: &[u8]) -> Reply {
        self.put_raw(
            caller,
            &comment_id(envelope),
            &json!({"comment": b64(envelope)}),
        )
        .await
    }

    /// Sends `envelope` as `caller` in place of the comment `replaces`.
    pub async fn replace(&self, caller: AccountId, envelope: &[u8], replaces: &str) -> Reply {
        self.put_raw(
            caller,
            &comment_id(envelope),
            &json!({"comment": b64(envelope), "replaces": replaces}),
        )
        .await
    }

    /// `GET /comments/{comment_id}` as `caller`.
    pub async fn own(&self, caller: AccountId, comment_id: &str) -> Reply {
        self.call("GET", &format!("/comments/{comment_id}"), Some(caller))
            .await
    }

    /// `DELETE /comments/{comment_id}` as `caller`.
    pub async fn delete(&self, caller: AccountId, comment_id: &str) -> Reply {
        self.call("DELETE", &format!("/comments/{comment_id}"), Some(caller))
            .await
    }

    /// `GET /comments/mine` as `caller` with the query `query`.
    pub async fn mine(&self, caller: AccountId, query: &str) -> Reply {
        self.call("GET", &with_query("/comments/mine", query), Some(caller))
            .await
    }

    /// `GET /comments/by-post/{post}` unsigned, with the query `query`.
    pub async fn page(&self, post: ContentId, query: &str) -> Reply {
        let path = format!("/comments/by-post/{}", post.to_text());
        self.call("GET", &with_query(&path, query), None).await
    }

    /// `PUT /comments/by-post/{post}/closed` as `caller`.
    pub async fn close(&self, caller: AccountId, post: ContentId) -> Reply {
        let path = format!("/comments/by-post/{}/closed", post.to_text());
        self.call("PUT", &path, Some(caller)).await
    }

    /// `PUT /comments/by-post/{post}/closed?except=followers` as `caller`.
    pub async fn limit(&self, caller: AccountId, post: ContentId) -> Reply {
        let path = format!("/comments/by-post/{}/closed", post.to_text());
        let path = with_query(&path, "except=followers");
        self.call("PUT", &path, Some(caller)).await
    }

    /// `DELETE /comments/by-post/{post}/closed` as `caller`.
    pub async fn open(&self, caller: AccountId, post: ContentId) -> Reply {
        let path = format!("/comments/by-post/{}/closed", post.to_text());
        self.call("DELETE", &path, Some(caller)).await
    }

    /// Every published comment id of `post`, oldest first, read page by
    /// page with `limit`.
    pub async fn all_published(&self, post: ContentId, limit: u32) -> Vec<String> {
        let mut ids = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let query = match &cursor {
                Some(c) => format!("limit={limit}&cursor={c}"),
                None => format!("limit={limit}"),
            };
            let reply = self.page(post, &query).await;
            ids.extend(reply.comment_ids());
            match reply.cursor() {
                Some(next) => cursor = Some(next),
                None => return ids,
            }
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
        builder = builder.header(
            "whitespace-signature",
            format!("test {}", hex(caller.as_bytes())),
        );
    }
    builder
        .header(header::CONTENT_TYPE, "application/json")
        .body(body)
        .unwrap_or_else(|err| panic!("{err}"))
}

/// No moderation case needs any content.
struct NoCases;

impl ws_core::ContentCases for NoCases {
    fn needed<'a>(
        &'a self,
        _conn: &'a mut sqlx::PgConnection,
        _content_ids: &'a [ContentId],
        _deleted: bool,
    ) -> LookupFuture<'a, Vec<(ContentId, [u8; 16])>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}
