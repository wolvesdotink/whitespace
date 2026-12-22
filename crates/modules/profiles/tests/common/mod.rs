//! Helpers shared by the profiles tests: the module with a manual clock on
//! a database from `sqlx::test`, a stand-in verifier of signed requests,
//! and requests to the routes.
//!
//! The integration tests in `tests/` and the unit tests in `src/tests`
//! both include this file. In the second case it is part of the crate,
//! which names itself `ws_profiles` for that reason.
//!
//! This crate may not depend on the identity module, so the verifier here
//! is a stand-in: it trusts a `Whitespace-Signature: test <account>`
//! header. What the module must get right is that it takes the account
//! only from the verified caller. The tests in `bins/ws-api` run the same
//! routes with real signatures.

#![allow(dead_code, reason = "each test target uses part of these helpers")]

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Request, StatusCode, header};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use ws_core::{
    AppState, Caller, ModuleRegistry, Problem, RequestVerifier, UnverifiedRequest, VerifyFuture,
};
use ws_profiles::{Clock, ManualClock, Profiles};
use ws_protocol::{AccountId, KeyId};

/// The time the manual clock starts at.
pub const T0: u64 = 1_800_000_000;

/// One day in seconds.
pub const DAY: u64 = 86_400;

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

/// The words in any name this module declares that would make it look
/// like a count. Each name is split at `_` and at lowercase to uppercase
/// steps, and no part may be one of these.
pub const COUNT_WORDS: &[&str] = &[
    "count",
    "counts",
    "counter",
    "counters",
    "follower",
    "followers",
    "following",
    "followings",
    "likes",
    "views",
    "viewers",
    "total",
    "totals",
    "tally",
    "reach",
];

/// The words of an identifier: split at `_`, `-` and `.`, and at each
/// lowercase letter or digit followed by an uppercase letter, in
/// lowercase.
pub fn words(name: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut previous_lower = false;
    for c in name.chars() {
        if matches!(c, '_' | '-' | '.' | ' ') {
            if !word.is_empty() {
                words.push(std::mem::take(&mut word));
            }
            previous_lower = false;
            continue;
        }
        if c.is_uppercase() && previous_lower && !word.is_empty() {
            words.push(std::mem::take(&mut word));
        }
        previous_lower = c.is_lowercase() || c.is_ascii_digit();
        word.extend(c.to_lowercase());
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

/// Whether `name` looks like a count.
pub fn is_count_name(name: &str) -> bool {
    words(name)
        .iter()
        .any(|word| COUNT_WORDS.contains(&word.as_str()))
}

/// Every object key in `value`, at any depth.
pub fn json_keys(value: &Value, out: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                out.push(key.clone());
                json_keys(value, out);
            }
        }
        Value::Array(items) => items.iter().for_each(|item| json_keys(item, out)),
        _ => {}
    }
}

/// Asserts that no key in `value` looks like a count.
#[track_caller]
pub fn assert_no_count_keys(value: &Value) {
    let mut keys = Vec::new();
    json_keys(value, &mut keys);
    for key in keys {
        assert!(
            !is_count_name(&key),
            "{key} looks like a count in {value:#}"
        );
    }
}

/// An account id from a seed byte.
pub fn account(seed: u8) -> AccountId {
    AccountId::from_bytes([seed; 16])
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The stand-in signature header for `account`.
pub fn signature(account: AccountId) -> String {
    format!("test {}", hex(account.as_bytes()))
}

/// The stand-in verifier: `Whitespace-Signature: test <account>` signs as
/// `account`. No header is `missing_signature`, anything else is
/// `bad_signature`.
pub struct TestVerifier;

impl RequestVerifier for TestVerifier {
    fn verify<'a>(&'a self, _pool: &'a PgPool, request: UnverifiedRequest<'a>) -> VerifyFuture<'a> {
        let header = request
            .headers
            .get("whitespace-signature")
            .map(|v| v.as_bytes().to_vec());
        Box::pin(async move {
            let refuse = |status: StatusCode, code: &str| {
                Problem::new(status)
                    .with_code(code)
                    .with_detail("Refused by the test verifier.")
            };
            let Some(header) = header else {
                return Err(refuse(StatusCode::UNAUTHORIZED, "missing_signature"));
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
                .ok_or_else(|| refuse(StatusCode::UNAUTHORIZED, "bad_signature"))?;
            Ok(Caller::new(
                AccountId::from_bytes(account),
                KeyId::from_bytes([0x5a; 32]),
            ))
        })
    }
}

/// A response with its body read.
#[derive(Debug)]
pub struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Value,
}

impl Reply {
    /// Asserts a problem with this status and code, and with `pointer`
    /// if it is given, no pointer otherwise.
    #[track_caller]
    pub fn assert_refused(&self, status: StatusCode, code: &str, pointer: Option<&str>) {
        assert_eq!(self.status, status, "{:#}", self.body);
        assert_eq!(self.body["code"], code, "{:#}", self.body);
        assert_eq!(self.body["status"], status.as_u16());
        assert_eq!(self.body["pointer"].as_str(), pointer, "{:#}", self.body);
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
}

/// The profiles module on a test database, with a manual clock and the
/// stand-in verifier.
#[derive(Clone)]
pub struct Site {
    pub router: Router,
    pub pool: PgPool,
    pub clock: Arc<ManualClock>,
    pub registry: Arc<ModuleRegistry>,
    /// This test's database slot, see [`DATABASE_SLOTS`].
    pub slot: Arc<tokio::sync::SemaphorePermit<'static>>,
}

impl Site {
    pub async fn start(pool: PgPool) -> Self {
        Self::start_with(pool, |profiles| profiles).await
    }

    /// A site whose module `configure` may change first, for example to
    /// add test hooks.
    pub async fn start_with(pool: PgPool, configure: impl FnOnce(Profiles) -> Profiles) -> Self {
        let slot = database_slot().await;
        let clock = Arc::new(ManualClock::new(T0));
        let profiles = configure(Profiles::with_clock(clock.clone()));
        let mut registry = ModuleRegistry::new();
        registry
            .register(profiles)
            .unwrap_or_else(|err| panic!("{err}"));
        registry
            .migrate(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        TestStanding::install(&pool).await;
        let state = AppState::new(pool.clone())
            .with_request_verifier(TestVerifier)
            .with_account_standing(TestStanding)
            .with_reading_access(ws_core::ReadableByAll)
            .with_account_exports(registry.account_exports());
        let (router, _) = registry.router().split_for_parts();
        Self {
            router: router.with_state(state),
            pool,
            clock,
            registry: Arc::new(registry),
            slot,
        }
    }

    /// Works off the outbox: runs the dispatcher of this site's module until
    /// nothing is due.
    pub async fn run_outbox(&self) {
        let dispatcher = ws_core::Dispatcher::new(
            AppState::new(self.pool.clone()),
            &self.registry,
            ws_core::DispatcherConfig::default(),
        )
        .unwrap_or_else(|err| panic!("{err}"));
        dispatcher
            .run_until_idle()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    pub fn now(&self) -> u64 {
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
        // Without the middleware of ws-api, the framework's own errors,
        // such as 413 and 405, have plain text bodies.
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

    /// `PUT /profiles/me` with `body`, signed as `account`.
    pub async fn put(&self, account: AccountId, body: &Value) -> Reply {
        self.send(put_request(account, &body.to_string())).await
    }

    /// `PUT /profiles/me` with a handle and a display name, signed as
    /// `account`.
    pub async fn put_handle(&self, account: AccountId, handle: &str) -> Reply {
        self.put(
            account,
            &json!({"handle": handle, "display_name": "Quill Fern"}),
        )
        .await
    }

    /// `GET /profiles/me`, signed as `account`.
    pub async fn own(&self, account: AccountId) -> Reply {
        self.send(signed("GET", "/profiles/me", account, Body::empty()))
            .await
    }

    /// `DELETE /profiles/me`, signed as `account`.
    pub async fn delete(&self, account: AccountId) -> Reply {
        self.send(signed("DELETE", "/profiles/me", account, Body::empty()))
            .await
    }

    /// An unsigned GET.
    pub async fn get(&self, path: &str) -> Reply {
        self.send(
            Request::get(path)
                .body(Body::empty())
                .unwrap_or_else(|err| panic!("{err}")),
        )
        .await
    }

    /// The number of events of `topic` in the outbox, as another
    /// connection sees it.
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

    /// The rows of the handles table as (handle, account hex, held until).
    /// A hold for no account, which an account deletion leaves, has an
    /// empty account.
    pub async fn handle_rows(&self) -> Vec<(String, String, Option<i64>)> {
        let rows: Vec<(String, Option<Vec<u8>>, Option<i64>)> = sqlx::query_as(
            "SELECT handle, account, held_until FROM profiles.handles ORDER BY handle",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        rows.into_iter()
            .map(|(handle, account, until)| {
                (
                    handle,
                    account.as_deref().map(hex).unwrap_or_default(),
                    until,
                )
            })
            .collect()
    }

    /// The records of the profiles section of `account`'s export, each as
    /// `{"kind": ..., "data": ...}`, read the way the export route of the
    /// identity module reads them: in one read-only transaction at
    /// `REPEATABLE READ`.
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
            exported_at: self.now(),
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
        let mut records = Vec::new();
        let mut bundle = Vec::new();
        while let Some(chunk) = chunks.recv().await {
            bundle.extend_from_slice(&chunk.bytes);
        }
        for line in bundle.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
            let value: Value = serde_json::from_slice(line).unwrap_or_else(|err| panic!("{err}"));
            if value["type"] == "record" {
                assert_eq!(value["section"], "profiles");
                records.push(json!({"kind": value["kind"], "data": value["data"]}));
            }
        }
        records
    }

    /// Asserts what must hold between the tables at any commit: every
    /// profile's handle is in use by its account, and every handle in use
    /// belongs to a profile.
    pub async fn assert_consistent(&self) {
        let orphans: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM profiles.handles h
             WHERE h.held_until IS NULL AND NOT EXISTS (
                 SELECT 1 FROM profiles.profiles p
                 WHERE p.handle = h.handle AND p.account = h.account)",
        )
        .fetch_one(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(orphans, 0, "a handle in use has no profile");
        let held: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM profiles.profiles p JOIN profiles.handles h
             ON h.handle = p.handle WHERE h.held_until IS NOT NULL",
        )
        .fetch_one(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(held, 0, "a profile uses a held handle");
    }

    /// Waits until `n` backends in this test's database wait for a lock.
    pub async fn wait_for_lock_waiters(&self, n: i64) {
        lock_waiters(&self.pool, n).await;
    }
}

/// A request signed as `account` with the stand-in header.
pub fn signed(method: &str, path: &str, account: AccountId, body: Body) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .header(header::CONTENT_TYPE, "application/json")
        .header("whitespace-signature", signature(account))
        .body(body)
        .unwrap_or_else(|err| panic!("{err}"))
}

/// `PUT /profiles/me` with a raw body, signed as `account`.
pub fn put_request(account: AccountId, body: &str) -> Request<Body> {
    signed("PUT", "/profiles/me", account, Body::from(body.to_owned()))
}

/// A stand-in for the identity module's account standing, in the test
/// schema `test_identity`, which only these tests create. An account is
/// active once [`TestStanding::add`] recorded it, and deleted once
/// [`TestStanding::delete`] did. Every other account is unknown.
///
/// The locks are the ones the identity module takes: a writer locks the
/// account row `FOR SHARE`, and a deletion locks it `FOR UPDATE` before it
/// moves the account to `deleted` and publishes the deletion event in the
/// same transaction.
pub struct TestStanding;

impl TestStanding {
    /// Creates the stand-in's tables.
    pub async fn install(pool: &PgPool) {
        for sql in [
            "CREATE SCHEMA IF NOT EXISTS test_identity",
            "CREATE TABLE IF NOT EXISTS test_identity.accounts (account bytea PRIMARY KEY)",
            "CREATE TABLE IF NOT EXISTS test_identity.deleted (account bytea PRIMARY KEY)",
        ] {
            sqlx::query(sql)
                .execute(pool)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
        }
    }

    /// Records `account` as active.
    pub async fn add(pool: &PgPool, account: AccountId) {
        sqlx::query(
            "INSERT INTO test_identity.accounts (account) VALUES ($1) ON CONFLICT DO NOTHING",
        )
        .bind(&account.as_bytes()[..])
        .execute(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    }

    /// Deletes `account` as the identity module does: locks its row, moves
    /// it to `deleted` and calls `ws_core::erase_account`, in one
    /// transaction.
    pub async fn delete(pool: &PgPool, account: AccountId) {
        let id = &account.as_bytes()[..];
        let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
        sqlx::query("SELECT 1 FROM test_identity.accounts WHERE account = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query("DELETE FROM test_identity.accounts WHERE account = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query("INSERT INTO test_identity.deleted (account) VALUES ($1)")
            .bind(id)
            .execute(&mut *tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        ws_core::erase_account(&mut tx, &account)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    }
}

impl ws_core::AccountStanding for TestStanding {
    fn lock_standing<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
        accounts: &'a [AccountId],
    ) -> ws_core::LookupFuture<'a, Vec<ws_core::Standing>> {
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
        conn: &'a mut sqlx::PgConnection,
        accounts: &'a [AccountId],
    ) -> ws_core::LookupFuture<'a, Vec<AccountId>> {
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
