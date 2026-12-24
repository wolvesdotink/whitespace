//! Helpers shared by the costs tests: the module on a database from
//! `sqlx::test`, a stand-in verifier of signed requests and a stand-in
//! account standing, and requests to the route.
//!
//! The integration tests in `tests/` and the unit tests in `src/tests.rs`
//! both include this file. In the second case it is part of the crate,
//! which names itself `ws_costs` for that reason.
//!
//! This crate may not depend on the identity module, so the verifier here
//! trusts a `Whitespace-Signature: test <account>` header. What the module
//! must get right is that it takes the account only from the verified
//! caller. The tests in `bins/ws-api` run the route with real signatures.

#![allow(dead_code, reason = "each test target uses part of these helpers")]

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Request, StatusCode};
use serde_json::{Value, json};
use sqlx::PgPool;
use time::Date;
use tower::ServiceExt;
use ws_core::{
    AppState, Caller, ModuleRegistry, PlatformEntry, Problem, RequestVerifier, UnverifiedRequest,
    UsageEntry, UsageKind, UsageRecorded, VerifyFuture,
};
use ws_costs::{Costs, ManualClock};
use ws_protocol::{AccountId, KeyId};

/// Upper bound for any wait. Tests that pass never wait this long.
pub const WAIT_LIMIT: Duration = Duration::from_secs(30);

/// An account id from a seed byte.
pub fn account(seed: u8) -> AccountId {
    AccountId::from_bytes([seed; 16])
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The day `text`, which must be one.
pub fn day(text: &str) -> Date {
    ws_core::parse_day(text).unwrap_or_else(|| panic!("not a day: {text}"))
}

/// An event that charges `amount` of `kind` to `account` on `on`, and
/// counts it for the platform too.
pub fn usage(account: AccountId, on: &str, kind: UsageKind, amount: u128) -> UsageRecorded {
    UsageRecorded {
        source: "test".to_owned(),
        entries: vec![UsageEntry::new(&account, day(on), kind, amount)],
        platform: vec![PlatformEntry::new(day(on), kind, amount)],
    }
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
}

/// 2030-01-01T00:00:00Z: the system time a site starts at, after every
/// day the tests record usage on, so the route serves all of them.
pub const LATER: u64 = 1_893_456_000;

/// The costs module on a test database, with the stand-ins.
#[derive(Clone)]
pub struct Site {
    pub router: Router,
    pub pool: PgPool,
    pub registry: Arc<ModuleRegistry>,
    /// The system time the route reads, at [`LATER`] until a test sets it.
    pub clock: Arc<ManualClock>,
    /// The day the database's `costs.ledger_today()` answers, once a
    /// take-in of the test has set it.
    ledger_day: Arc<tokio::sync::Mutex<Option<Date>>>,
}

impl Site {
    pub async fn start(pool: PgPool) -> Self {
        let clock = Arc::new(ManualClock::new(LATER));
        let mut registry = ModuleRegistry::new();
        registry
            .register(Costs::with_clock(clock.clone()))
            .unwrap_or_else(|err| panic!("{err}"));
        registry
            .migrate(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        TestStanding::install(&pool).await;
        let (router, _) = registry.router().split_for_parts();
        Self {
            router: router.with_state(state(&pool)),
            pool,
            registry: Arc::new(registry),
            clock,
            ledger_day: Arc::default(),
        }
    }

    /// Has the operator state `stated` about the hosting.
    pub fn state(&mut self, stated: ws_costs::Stated) {
        let (router, _) = self.registry.router().split_for_parts();
        self.router = router.with_state(state(&self.pool).with_extension(stated));
    }

    /// Publishes `event` through the outbox, as a source does, and returns
    /// its id.
    pub async fn publish(&self, event: &UsageRecorded) -> uuid::Uuid {
        let mut tx = self
            .pool
            .begin()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let id = ws_core::publish(&mut tx, event)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
        id
    }

    /// Works off the outbox: runs the dispatcher until nothing is due.
    pub async fn run_outbox(&self) {
        let dispatcher = ws_core::Dispatcher::new(
            state(&self.pool),
            &self.registry,
            ws_core::DispatcherConfig::default(),
        )
        .unwrap_or_else(|err| panic!("{err}"));
        dispatcher
            .run_until_idle()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    /// Sets every delivery back to pending, as a redelivery after a lost
    /// acknowledgement does.
    pub async fn redeliver_all(&self) {
        sqlx::query(
            "UPDATE ws_core.deliveries SET status = 'pending', attempts = 0, \
             next_attempt_at = now()",
        )
        .execute(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    }

    /// The records of the costs section of `account`'s export, each as
    /// `{"kind": ..., "data": ...}`, read in one read-only transaction at
    /// `REPEATABLE READ`, as the export route reads them.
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
        let (mut sink, mut chunks) = ws_core::ExportSink::channel(16_384, 1 << 20);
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
                assert_eq!(value["section"], "costs");
                records.push(json!({"kind": value["kind"], "data": value["data"]}));
            }
        }
        records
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
                .unwrap_or_else(|_| Value::String(String::from_utf8_lossy(&bytes).into_owned()))
        };
        Reply {
            status: parts.status,
            headers: parts.headers,
            body,
        }
    }

    /// `GET /costs/usage` with `query`, signed as `caller` if given.
    pub async fn usage(&self, caller: Option<AccountId>, query: &str) -> Reply {
        let path = if query.is_empty() {
            "/costs/usage".to_owned()
        } else {
            format!("/costs/usage?{query}")
        };
        self.send(request("GET", &path, caller, Body::empty()))
            .await
    }

    /// `GET /costs/months` with `query`, unsigned.
    pub async fn months(&self, query: &str) -> Reply {
        let path = if query.is_empty() {
            "/costs/months".to_owned()
        } else {
            format!("/costs/months?{query}")
        };
        self.send(request("GET", &path, None, Body::empty())).await
    }

    /// Takes in the manual file `text` with the database's clock on the
    /// UTC day of the site's clock.
    pub async fn take_in(&self, text: &str) -> Result<ws_costs::TakenIn, ws_costs::TakeInError> {
        let today = ws_core::day_of(ws_costs::Clock::now(&*self.clock));
        self.take_in_on(today, text).await
    }

    /// Takes in the manual file `text` with the database's clock on `today`.
    pub async fn take_in_on(
        &self,
        today: Date,
        text: &str,
    ) -> Result<ws_costs::TakenIn, ws_costs::TakeInError> {
        self.set_ledger_day(today).await;
        let file = ws_costs::ManualFile::new(text.as_bytes().to_vec());
        ws_costs::take_in(&self.pool, &file).await
    }

    /// Sets the database's clock, as the ledger reads it, to `today`: the
    /// test replaces `costs.ledger_today()`, as only the database owner
    /// can. Two take-ins at once on the same day replace it once.
    pub async fn set_ledger_day(&self, today: Date) {
        let mut set = self.ledger_day.lock().await;
        if *set == Some(today) {
            return;
        }
        // The day is digits and dashes from `format_day`.
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "CREATE OR REPLACE FUNCTION costs.ledger_today() RETURNS date LANGUAGE sql \
             VOLATILE AS $$ SELECT DATE '{}' $$",
            ws_core::format_day(today)
        )))
        .execute(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        *set = Some(today);
    }

    /// Every row of `costs.ledger_entries`, as text, in source and id
    /// order.
    pub async fn ledger(&self) -> Vec<Vec<String>> {
        sqlx::query_scalar(
            "SELECT ARRAY[source, id, month::text, category, amount::text, \
                          coalesce(corrects, ''), note, entered_on::text] \
             FROM costs.ledger_entries ORDER BY source, id",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
    }

    /// Every row of the ledger's three tables, as text.
    pub async fn ledger_tables(&self) -> Vec<String> {
        sqlx::query_scalar(
            "SELECT t::text FROM costs.ledger_entries t \
             UNION ALL SELECT t::text FROM costs.ledger_currency t \
             UNION ALL SELECT t::text FROM costs.month_accounts t ORDER BY 1",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
    }

    /// Every row of `costs.account_days` of `account`, as `(day, kind,
    /// amount)` text.
    pub async fn rows(&self, account: AccountId) -> Vec<(String, String, String)> {
        sqlx::query_as(
            "SELECT day::text, kind, amount::text FROM costs.account_days \
             WHERE account = $1 ORDER BY day, kind",
        )
        .bind(&account.as_bytes()[..])
        .fetch_all(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
    }
}

/// The app state of the tests: the pool and the two stand-ins.
pub fn state(pool: &PgPool) -> AppState {
    AppState::new(pool.clone())
        .with_request_verifier(TestVerifier)
        .with_account_standing(TestStanding)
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
    builder.body(body).unwrap_or_else(|err| panic!("{err}"))
}

/// A stand-in for the identity module's account standing, in the test
/// schema `test_identity`. An account is active once
/// [`TestStanding::add`] recorded it, and deleted once
/// [`TestStanding::delete`] did. Every other account is unknown. The locks
/// are the ones the identity module takes: a writer locks the account row
/// `FOR SHARE`, and a deletion locks it `FOR UPDATE`.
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
        for sql in [
            "SELECT 1 FROM test_identity.accounts WHERE account = $1 FOR UPDATE",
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
}

impl ws_core::AccountCount for TestStanding {
    fn count_accounts<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
    ) -> ws_core::LookupFuture<'a, u64> {
        Box::pin(async move {
            let count: i64 = sqlx::query_scalar("SELECT count(*) FROM test_identity.accounts")
                .fetch_one(&mut *conn)
                .await?;
            Ok(u64::try_from(count).unwrap_or_default())
        })
    }

    fn count_among<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
        accounts: &'a [AccountId],
    ) -> ws_core::LookupFuture<'a, u64> {
        Box::pin(async move {
            let ids: Vec<Vec<u8>> = accounts.iter().map(|a| a.as_bytes().to_vec()).collect();
            let count: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM test_identity.accounts WHERE account = ANY($1)",
            )
            .bind(&ids)
            .fetch_one(&mut *conn)
            .await?;
            Ok(u64::try_from(count).unwrap_or_default())
        })
    }
}

/// The accounts that upload to a storage node, as the media module would
/// name them.
#[derive(Default)]
pub struct TestNodes(pub Vec<AccountId>);

impl ws_core::ConnectedNodes for TestNodes {
    fn node_address<'a>(
        &'a self,
        _conn: &'a mut sqlx::PgConnection,
        _provider: &'a ws_protocol::ProviderId,
    ) -> ws_core::LookupFuture<'a, Option<ws_core::NodeAddress>> {
        Box::pin(async { Ok(None) })
    }

    fn uploading_accounts<'a>(
        &'a self,
        _conn: &'a mut sqlx::PgConnection,
    ) -> ws_core::LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async { Ok(self.0.clone()) })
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

/// Waits until `count` statements of this test's database wait for a lock.
pub async fn until_statements_wait(pool: &PgPool, count: i64) {
    let deadline = Instant::now() + WAIT_LIMIT;
    loop {
        let blocked: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM pg_locks l JOIN pg_stat_activity a ON a.pid = l.pid \
             WHERE a.datname = current_database() AND NOT l.granted",
        )
        .fetch_one(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        if blocked >= count {
            return;
        }
        assert!(Instant::now() < deadline, "{blocked} of {count} waited");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}
