//! One module behind its routes on a database from `sqlx::test`, for the
//! tests of module crates: a stand-in verifier of signed requests, stand-ins
//! for the account standing and the block check, and requests.
//!
//! A module's `tests/common/mod.rs` includes this file by its path.

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use serde_json::Value;
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use tower::ServiceExt;
use ws_core::{
    ActingRole, AppState, BlockCheck, Caller, LookupFuture, Module, ModuleRegistry,
    OrganisationAccounts, OrganisationFuture, Problem, RequestVerifier, RootKeyChanged,
    UnverifiedRequest, VerifyFuture,
};
use ws_protocol::{AccountId, KeyId, UnixTime};

pub use ws_core::hex;

/// An account id from a seed byte.
pub fn account(seed: u8) -> AccountId {
    AccountId::from_bytes([seed; 16])
}

/// The stand-in verifier: `Whitespace-Signature: test <account>` signs
/// as `account`.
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
            let account = header
                .strip_prefix(b"test ")
                .and_then(ws_core::parse_hex)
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
    pub headers: axum::http::HeaderMap,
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
            self.header("content-type"),
            Some("application/problem+json")
        );
    }

    #[track_caller]
    pub fn assert_status(&self, status: StatusCode) -> &Value {
        assert_eq!(self.status, status, "{:#}", self.body);
        &self.body
    }

    /// The values of `field` in the list `key` of a page.
    #[track_caller]
    pub fn column(&self, key: &str, field: &str) -> Vec<&str> {
        let rows = self.assert_status(StatusCode::OK)[key].as_array().unwrap();
        rows.iter()
            .map(|row| row[field].as_str().unwrap())
            .collect()
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers.get(name).and_then(|v| v.to_str().ok())
    }
}

/// A stand-in for the identity module's account standing, in the test
/// schema `test_identity`.
pub struct TestStanding;

impl TestStanding {
    pub async fn install(pool: &PgPool) {
        for sql in [
            "CREATE SCHEMA IF NOT EXISTS test_identity",
            "CREATE TABLE IF NOT EXISTS test_identity.accounts (account bytea PRIMARY KEY)",
            "CREATE TABLE IF NOT EXISTS test_identity.deleted (account bytea PRIMARY KEY)",
            "CREATE TABLE IF NOT EXISTS test_identity.closed (account bytea PRIMARY KEY)",
            "CREATE TABLE IF NOT EXISTS test_identity.suspended (account bytea PRIMARY KEY)",
        ] {
            sqlx::query(sql).execute(pool).await.unwrap();
        }
    }

    pub async fn add(pool: &PgPool, account: AccountId) {
        sqlx::query(
            "INSERT INTO test_identity.accounts (account) VALUES ($1) ON CONFLICT DO NOTHING",
        )
        .bind(&account.as_bytes()[..])
        .execute(pool)
        .await
        .unwrap();
    }

    pub async fn delete(pool: &PgPool, account: AccountId) {
        let id = &account.as_bytes()[..];
        let mut tx = pool.begin().await.unwrap();
        sqlx::query("SELECT 1 FROM test_identity.accounts WHERE account = $1 FOR UPDATE")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await
            .unwrap();
        sqlx::query("DELETE FROM test_identity.accounts WHERE account = $1")
            .bind(id)
            .execute(&mut *tx)
            .await
            .unwrap();
        sqlx::query("INSERT INTO test_identity.deleted (account) VALUES ($1)")
            .bind(id)
            .execute(&mut *tx)
            .await
            .unwrap();
        ws_core::erase_account(&mut tx, &account).await.unwrap();
        tx.commit().await.unwrap();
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

    fn hidden<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
        accounts: &'a [AccountId],
    ) -> ws_core::LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async move {
            let ids: Vec<&[u8]> = accounts.iter().map(|a| &a.as_bytes()[..]).collect();
            let rows: Vec<[u8; 16]> = sqlx::query_scalar(
                "SELECT account FROM (TABLE test_identity.deleted UNION TABLE test_identity.closed) a
                 WHERE account = ANY($1)",
            )
            .bind(ids)
            .fetch_all(conn)
            .await?;
            Ok(rows.into_iter().map(AccountId::from_bytes).collect())
        })
    }

    fn barred<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
        accounts: &'a [AccountId],
    ) -> ws_core::LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async move {
            let mut barred = self.hidden(conn, accounts).await?;
            let rows: Vec<[u8; 16]> =
                sqlx::query_scalar("SELECT account FROM test_identity.suspended")
                    .fetch_all(conn)
                    .await?;
            let suspended = rows.into_iter().map(AccountId::from_bytes);
            barred.extend(suspended.filter(|account| accounts.contains(account)));
            Ok(barred)
        })
    }
}

impl TestStanding {
    /// Suspends an account, as a moderator does, until [`resume`](Self::resume).
    pub async fn suspend(pool: &PgPool, account: AccountId) {
        let suspend = sqlx::query("INSERT INTO test_identity.suspended VALUES ($1)");
        let suspend = suspend.bind(&account.as_bytes()[..]).execute(pool);
        suspend.await.unwrap();
    }

    /// Ends every suspension.
    pub async fn resume(pool: &PgPool) {
        let end = sqlx::query("DELETE FROM test_identity.suspended");
        end.execute(pool).await.unwrap();
    }

    /// Closes an account, as a moderator does.
    pub async fn close(pool: &PgPool, account: AccountId) {
        let close = sqlx::query("INSERT INTO test_identity.closed VALUES ($1)");
        let close = close.bind(&account.as_bytes()[..]).execute(pool);
        close.await.unwrap();
    }

    /// Lifts every closing.
    pub async fn reopen(pool: &PgPool) {
        let lift = sqlx::query("DELETE FROM test_identity.closed");
        lift.execute(pool).await.unwrap();
    }
}

/// A stand-in for the accounts of organisations, which says yes to every
/// decision about a key. One that ended counts as deleted for
/// [`TestStanding`].
pub struct TestAccounts;

impl OrganisationAccounts for TestAccounts {
    fn refuse_new_device<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: KeyId,
    ) -> OrganisationFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }

    fn lock_organisation<'a>(
        &'a self,
        _: &'a mut Transaction<'static, Postgres>,
        _: &'a AccountId,
    ) -> OrganisationFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }

    fn reserve<'a>(
        &'a self,
        _: &'a mut Transaction<'static, Postgres>,
        _: &'a AccountId,
        _: &'a [u8],
        _: KeyId,
        _: &'a Caller,
    ) -> OrganisationFuture<'a, UnixTime> {
        Box::pin(async { Ok(UnixTime::from_secs(1)) })
    }

    fn approve<'a>(
        &'a self,
        _: &'a mut Transaction<'static, Postgres>,
        _: &'a AccountId,
        _: KeyId,
        _: KeyId,
        _: &'a Caller,
    ) -> OrganisationFuture<'a, UnixTime> {
        Box::pin(async { Ok(UnixTime::from_secs(2)) })
    }

    fn revoke<'a>(
        &'a self,
        _: &'a mut Transaction<'static, Postgres>,
        _: &'a AccountId,
        _: &'a [u8],
    ) -> OrganisationFuture<'a, UnixTime> {
        Box::pin(async { Ok(UnixTime::from_secs(3)) })
    }

    fn change_root_key<'a>(
        &'a self,
        _: &'a AppState,
        _: &'a mut Transaction<'static, Postgres>,
        _: &'a AccountId,
        envelope: &'a [u8],
        _: &'a Caller,
    ) -> OrganisationFuture<'a, RootKeyChanged> {
        // Without a word it is a planned change, and else the code of a replacement.
        let code = String::from_utf8(envelope.to_vec()).unwrap();
        Box::pin(async {
            Ok(RootKeyChanged {
                recorded_at: UnixTime::from_secs(4),
                new: true,
                replacement: (!code.is_empty()).then_some(code),
            })
        })
    }

    fn end<'a>(
        &'a self,
        tx: &'a mut Transaction<'static, Postgres>,
        organisation: &'a AccountId,
    ) -> OrganisationFuture<'a, ()> {
        Box::pin(async move {
            let end = sqlx::query("INSERT INTO test_identity.deleted (account) VALUES ($1)");
            let end = end.bind(&organisation.as_bytes()[..]);
            end.execute(&mut **tx).await.unwrap();
            Ok(())
        })
    }

    fn end_shares<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _organisation: &'a AccountId,
        _person: &'a AccountId,
        _role: ActingRole,
    ) -> OrganisationFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }
}

/// A stand-in for the social module's blocks, in the test schema
/// `test_social`.
pub struct TestBlockCheck;

impl TestBlockCheck {
    pub async fn install(pool: &PgPool) {
        for sql in [
            "CREATE SCHEMA IF NOT EXISTS test_social",
            "CREATE TABLE IF NOT EXISTS test_social.blocks (blocker bytea, blocked bytea)",
        ] {
            sqlx::query(sql).execute(pool).await.unwrap();
        }
    }

    pub async fn block(pool: impl sqlx::PgExecutor<'_>, blocker: AccountId, blocked: AccountId) {
        sqlx::query("INSERT INTO test_social.blocks (blocker, blocked) VALUES ($1, $2)")
            .bind(&blocker.as_bytes()[..])
            .bind(&blocked.as_bytes()[..])
            .execute(pool)
            .await
            .unwrap();
    }

    /// Lifts every block.
    pub async fn unblock(pool: impl sqlx::PgExecutor<'_>) {
        let lifted = sqlx::query("DELETE FROM test_social.blocks");
        lifted.execute(pool).await.unwrap();
    }
}

impl BlockCheck for TestBlockCheck {
    fn blocked_among<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
        account: &'a AccountId,
        others: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async move {
            let others: Vec<&[u8]> = others.iter().map(|a| &a.as_bytes()[..]).collect();
            let rows: Vec<[u8; 16]> = sqlx::query_scalar(
                "SELECT blocked FROM test_social.blocks
                 WHERE blocker = $1 AND blocked = ANY($2)
                 UNION
                 SELECT blocker FROM test_social.blocks
                 WHERE blocked = $1 AND blocker = ANY($2)",
            )
            .bind(&account.as_bytes()[..])
            .bind(&others)
            .fetch_all(conn)
            .await?;
            Ok(rows.into_iter().map(AccountId::from_bytes).collect())
        })
    }

    /// Waits for a [`TestBlockCheck::block`] in progress.
    fn lock_blocked_between<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
        a: &'a AccountId,
        b: &'a AccountId,
    ) -> LookupFuture<'a, [bool; 2]> {
        Box::pin(async move {
            sqlx::query("LOCK TABLE test_social.blocks IN SHARE MODE")
                .execute(&mut *conn)
                .await?;
            let (a_blocks, b_blocks) = sqlx::query_as(
                "SELECT EXISTS (SELECT 1 FROM test_social.blocks WHERE (blocker, blocked) = ($1, $2)),
                        EXISTS (SELECT 1 FROM test_social.blocks WHERE (blocker, blocked) = ($2, $1))",
            )
            .bind(&a.as_bytes()[..])
            .bind(&b.as_bytes()[..])
            .fetch_one(conn)
            .await?;
            Ok([a_blocks, b_blocks])
        })
    }
}

/// Waits until `n` backends of this test's database wait for a lock.
pub async fn lock_waiters(pool: &PgPool, n: i64) {
    let deadline = Instant::now() + Duration::from_secs(30);
    loop {
        let waiting: i64 = sqlx::query_scalar(
            "SELECT count(DISTINCT l.pid) FROM pg_locks l
             JOIN pg_stat_activity a ON a.pid = l.pid
             WHERE a.datname = current_database() AND NOT l.granted",
        )
        .fetch_one(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        if waiting >= n {
            return;
        }
        assert!(Instant::now() < deadline, "only {waiting} of {n} waited");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// One module on a test database.
#[derive(Clone)]
pub struct Site {
    pub router: Router,
    pub pool: PgPool,
    pub registry: Arc<ModuleRegistry>,
    /// The name of the module: its section of the export, and the first
    /// segment of its paths.
    pub name: &'static str,
}

impl Site {
    pub async fn with(pool: PgPool, module: impl Module) -> Self {
        Self::with_state(pool, module, |state| state).await
    }

    /// The same with what else the module takes from the state.
    pub async fn with_state(
        pool: PgPool,
        module: impl Module,
        add: impl FnOnce(AppState) -> AppState,
    ) -> Self {
        let name = module.name();
        let mut registry = ModuleRegistry::new();
        registry.register(module).unwrap();
        registry.migrate(&pool).await.unwrap();
        TestStanding::install(&pool).await;
        TestBlockCheck::install(&pool).await;
        let state = AppState::new(pool.clone())
            .with_request_verifier(TestVerifier)
            .with_account_standing(TestStanding)
            .with_block_check(TestBlockCheck)
            .with_organisation_accounts(TestAccounts)
            .with_account_exports(registry.account_exports());
        let (router, _openapi) = registry.router().split_for_parts();
        Self {
            router: router.with_state(add(state)),
            pool,
            registry: Arc::new(registry),
            name,
        }
    }

    /// Works off the outbox.
    pub async fn run_outbox(&self) {
        let dispatcher = ws_core::Dispatcher::new(
            AppState::new(self.pool.clone())
                .with_account_standing(TestStanding)
                .with_organisation_accounts(TestAccounts),
            &self.registry,
            ws_core::DispatcherConfig::default(),
        )
        .unwrap();
        dispatcher.run_until_idle().await.unwrap();
        let open: Vec<(String, String)> = sqlx::query_as(
            "SELECT d.handler, d.status FROM ws_core.deliveries d WHERE d.status <> 'done'",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap();
        assert!(open.is_empty(), "deliveries that are not done: {open:?}");
    }

    /// The records of the module's section of `account`'s export.
    pub async fn export(&self, account: AccountId) -> Vec<Value> {
        let exports = self.registry.account_exports();
        let mut tx = self.pool.begin().await.unwrap();
        sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ, READ ONLY")
            .execute(&mut *tx)
            .await
            .unwrap();
        let header = ws_core::BundleHeader {
            account: hex(account.as_bytes()),
            hub: String::new(),
            exported_at: 0,
        };
        let (mut sink, mut chunks) = ws_core::ExportSink::channel(16_384, 65_536);
        ws_core::write_bundle(
            &mut tx,
            &TestStanding,
            Some(&TestBlockCheck),
            &exports,
            &account,
            &header,
            &mut sink,
        )
        .await
        .unwrap();
        drop(sink);
        tx.commit().await.unwrap();
        let mut records = Vec::new();
        let mut bundle = Vec::new();
        while let Some(chunk) = chunks.recv().await {
            bundle.extend_from_slice(&chunk.bytes);
        }
        for line in bundle.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
            let value: Value = serde_json::from_slice(line).unwrap();
            if value["type"] == "record" {
                assert_eq!(value["section"], self.name);
                records.push(value);
            }
        }
        records
    }

    pub async fn send(&self, request: Request<Body>) -> Reply {
        let response = self.router.clone().oneshot(request).await.unwrap();
        let (parts, body) = response.into_parts();
        let bytes = to_bytes(body, usize::MAX).await.unwrap();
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

    /// A request to `path` below the module's, signed as `caller`.
    pub async fn call(&self, method: &str, path: &str, caller: AccountId, body: Body) -> Reply {
        let signature = format!("test {}", hex(caller.as_bytes()));
        let request = Request::builder()
            .method(method)
            .uri(format!("/{}{path}", self.name))
            .header("whitespace-signature", signature)
            .header(header::CONTENT_TYPE, "application/json")
            .body(body)
            .unwrap();
        self.send(request).await
    }

    /// A request without a body to `path` as `caller`.
    pub async fn ask(&self, method: &str, caller: AccountId, path: &str) -> Reply {
        self.call(method, path, caller, Body::empty()).await
    }

    /// A request with a JSON body to `path` as `caller`.
    pub async fn tell(&self, method: &str, caller: AccountId, path: &str, body: Value) -> Reply {
        let body = Body::from(body.to_string());
        self.call(method, path, caller, body).await
    }

    /// The new active account of `seed`.
    pub async fn person(&self, seed: u8) -> AccountId {
        TestStanding::add(&self.pool, account(seed)).await;
        account(seed)
    }

    /// Deletes the account of `seed` and runs the handlers.
    pub async fn erase(&self, seed: u8) {
        TestStanding::delete(&self.pool, account(seed)).await;
        self.run_outbox().await;
    }

    /// The number a query answers.
    pub async fn count(&self, sql: &'static str) -> i64 {
        sqlx::query_scalar(sql).fetch_one(&self.pool).await.unwrap()
    }

    /// Runs statements without parameters.
    pub async fn run(&self, statements: &[&'static str]) {
        for sql in statements {
            sqlx::query(*sql).execute(&self.pool).await.unwrap();
        }
    }

    /// Follows the list at `path` in pages of one and returns `field` of
    /// every row of `key`.
    pub async fn follow(&self, who: AccountId, path: &str, key: &str, field: &str) -> Vec<String> {
        let mut found = Vec::new();
        let mut query = "limit=1".to_owned();
        loop {
            let reply = self.ask("GET", who, &format!("{path}?{query}")).await;
            let rows = reply.column(key, field);
            // A short page or an empty one would tell of a row left out.
            assert_eq!(rows.len(), 1, "{path}");
            found.push(rows[0].to_owned());
            let Some(cursor) = reply.body["next_cursor"].as_str() else {
                return found;
            };
            query = format!("limit=1&cursor={cursor}");
        }
    }

    /// Waits until `count` requests wait for a lock.
    pub async fn until_waiting(&self, count: i64) {
        let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(20);
        loop {
            let waiting: i64 = sqlx::query_scalar(
                "SELECT count(DISTINCT l.pid) FROM pg_locks l
                 JOIN pg_stat_activity a ON a.pid = l.pid
                 WHERE a.datname = current_database() AND NOT l.granted",
            )
            .fetch_one(&self.pool)
            .await
            .unwrap();
            if waiting >= count {
                return;
            }
            assert!(tokio::time::Instant::now() < deadline, "nobody waits");
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    }
}
