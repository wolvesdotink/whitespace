//! Helpers shared by the projects tests: the module on a database
//! from `sqlx::test`, a stand-in verifier of signed requests, and
//! requests to the routes.

#![allow(
    dead_code,
    reason = "shared test helpers used by different test targets"
)]

use std::sync::Arc;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use ws_core::{
    AppState, BlockCheck, Caller, LookupFuture, ModuleRegistry, Problem, RequestVerifier,
    UnverifiedRequest, VerifyFuture,
};
use ws_projects::Projects;
use ws_protocol::{AccountId, KeyId};

/// An account id from a seed byte.
pub fn account(seed: u8) -> AccountId {
    AccountId::from_bytes([seed; 16])
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Parses a 32-character hex string into 16 bytes.
pub fn parse_hex_id(s: &str) -> [u8; 16] {
    let mut out = [0u8; 16];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&s[2 * i..2 * i + 2], 16).unwrap();
    }
    out
}

/// The stand-in signature header for `account`.
pub fn signature(account: AccountId) -> String {
    format!("test {}", hex(account.as_bytes()))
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
        ] {
            sqlx::query(sql)
                .execute(pool)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
        }
    }

    pub async fn add(pool: &PgPool, account: AccountId) {
        sqlx::query(
            "INSERT INTO test_identity.accounts (account) VALUES ($1) ON CONFLICT DO NOTHING",
        )
        .bind(&account.as_bytes()[..])
        .execute(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    }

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

/// A stand-in for the social module's blocks, in the test schema
/// `test_social`.
pub struct TestBlockCheck;

impl TestBlockCheck {
    pub async fn install(pool: &PgPool) {
        for sql in [
            "CREATE SCHEMA test_social",
            "CREATE TABLE test_social.blocks (blocker bytea, blocked bytea)",
        ] {
            sqlx::query(sql).execute(pool).await.unwrap();
        }
    }

    pub async fn block(pool: &PgPool, blocker: AccountId, blocked: AccountId) {
        sqlx::query("INSERT INTO test_social.blocks (blocker, blocked) VALUES ($1, $2)")
            .bind(&blocker.as_bytes()[..])
            .bind(&blocked.as_bytes()[..])
            .execute(pool)
            .await
            .unwrap();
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
}

/// The projects module on a test database.
#[derive(Clone)]
pub struct Site {
    pub router: Router,
    pub pool: PgPool,
    pub registry: Arc<ModuleRegistry>,
}

impl Site {
    pub async fn start(pool: PgPool) -> Self {
        let mut registry = ModuleRegistry::new();
        registry
            .register(Projects::new())
            .unwrap_or_else(|err| panic!("{err}"));
        registry
            .migrate(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        TestStanding::install(&pool).await;
        TestBlockCheck::install(&pool).await;
        let state = AppState::new(pool.clone())
            .with_request_verifier(TestVerifier)
            .with_account_standing(TestStanding)
            .with_block_check(TestBlockCheck)
            .with_account_exports(registry.account_exports());
        let (router, _openapi) = registry.router().split_for_parts();
        Self {
            router: router.with_state(state),
            pool,
            registry: Arc::new(registry),
        }
    }

    /// Works off the outbox.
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
        let open: Vec<(String, String)> = sqlx::query_as(
            "SELECT d.handler, d.status FROM ws_core.deliveries d WHERE d.status <> 'done'",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        assert!(open.is_empty(), "deliveries that are not done: {open:?}");
    }

    /// The records of the projects section of `account`'s export.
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
        let (mut sink, mut chunks) = ws_core::ExportSink::channel(16_384, 65_536);
        ws_core::write_bundle(
            &mut tx,
            &TestStanding,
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
                assert_eq!(value["section"], "projects");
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

    /// A request to `path`, signed as `caller`, with the given body.
    pub async fn call(
        &self,
        method: &str,
        path: &str,
        caller: Option<AccountId>,
        body: Body,
    ) -> Reply {
        let mut builder = Request::builder().method(method).uri(path);
        if let Some(caller) = caller {
            builder = builder.header("whitespace-signature", signature(caller));
        }
        let request = builder
            .header(header::CONTENT_TYPE, "application/json")
            .body(body)
            .unwrap_or_else(|err| panic!("{err}"));
        self.send(request).await
    }

    /// `POST /projects` as `caller`.
    pub async fn create(
        &self,
        caller: AccountId,
        name: &str,
        description: &str,
        creation_key: &str,
    ) -> Reply {
        let body = json!({
            "name": name,
            "description": description,
            "creation_key": creation_key,
        });
        self.call(
            "POST",
            "/projects",
            Some(caller),
            Body::from(serde_json::to_vec(&body).unwrap()),
        )
        .await
    }

    /// `GET /projects/{id}` as `caller`.
    pub async fn get_one(&self, caller: AccountId, project_id: &str) -> Reply {
        self.call(
            "GET",
            &format!("/projects/{project_id}"),
            Some(caller),
            Body::empty(),
        )
        .await
    }

    /// `GET /projects` as `caller`, with optional query.
    pub async fn list_mine(&self, caller: AccountId, query: &str) -> Reply {
        let path = if query.is_empty() {
            "/projects".to_owned()
        } else {
            format!("/projects?{query}")
        };
        self.call("GET", &path, Some(caller), Body::empty()).await
    }

    /// The number of projects in the database.
    pub async fn project_count(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM projects.projects")
            .fetch_one(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    /// The number of memberships of `account` (persons only).
    pub async fn membership_count(&self, account: AccountId) -> i64 {
        sqlx::query_scalar(
            "SELECT count(*) FROM projects.members WHERE member = $1 AND member_kind = 0",
        )
        .bind(&account.as_bytes()[..])
        .fetch_one(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
    }

    /// The number of creation keys held by `account`.
    pub async fn creation_key_count(&self, account: AccountId) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM projects.creation_keys WHERE account = $1")
            .bind(&account.as_bytes()[..])
            .fetch_one(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    /// Inserts a member row directly.
    pub async fn insert_member(&self, project_id: &[u8; 16], account: AccountId, role: i16) {
        sqlx::query(
            "INSERT INTO projects.members (project, member_kind, member, role) VALUES ($1, 0, $2, $3)",
        )
        .bind(&project_id[..])
        .bind(&account.as_bytes()[..])
        .bind(role)
        .execute(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    }

    /// An active account.
    pub async fn person(&self, seed: u8) -> AccountId {
        TestStanding::add(&self.pool, account(seed)).await;
        account(seed)
    }

    /// The id of a new project of a new account `owner`.
    pub async fn project_of(&self, owner: u8) -> String {
        let owner = self.person(owner).await;
        let reply = self.create(owner, "Alpha", "", &hex(&[1; 16])).await;
        reply.assert_status(StatusCode::CREATED);
        reply.body["id"].as_str().unwrap().to_owned()
    }

    /// A request without a body to `/projects{path}` as `caller`.
    pub async fn ask(&self, method: &str, caller: AccountId, path: &str) -> Reply {
        let path = format!("/projects{path}");
        self.call(method, &path, Some(caller), Body::empty()).await
    }

    /// `POST /projects/{id}/invitations` as `caller`.
    pub async fn invite(
        &self,
        caller: AccountId,
        project: &str,
        target: AccountId,
        role: &str,
    ) -> Reply {
        let body = json!({"account": hex(target.as_bytes()), "role": role}).to_string();
        let path = format!("/projects/{project}/invitations");
        self.call("POST", &path, Some(caller), Body::from(body))
            .await
    }

    /// The path of a new open invitation, below `/projects`.
    pub async fn invited(
        &self,
        caller: AccountId,
        project: &str,
        target: AccountId,
        role: &str,
    ) -> String {
        let reply = self.invite(caller, project, target, role).await;
        reply.assert_status(StatusCode::CREATED);
        let id = reply.body["id"].as_str().unwrap();
        format!("/{project}/invitations/{id}")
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
