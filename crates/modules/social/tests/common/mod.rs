//! Helpers shared by the social tests: the module on a database from
//! `sqlx::test`, a stand-in verifier of signed requests, and requests to
//! the routes.
//!
//! The integration tests in `tests/` and the unit tests in `src/tests`
//! both include this file. In the second case it is part of the crate,
//! which names itself `ws_social` for that reason.
//!
//! This crate may not depend on the identity module, so the verifier here
//! is a stand-in: it trusts a `Whitespace-Signature: test <account>`
//! header. What the module must get right is that it takes the account
//! only from the verified caller. The tests in `bins/ws-api` run the same
//! routes with real signatures.

#![allow(dead_code)]

use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Request, StatusCode, header};
use serde_json::Value;
use sqlx::PgPool;
use tower::ServiceExt;
use utoipa::openapi::OpenApi;
use ws_core::{
    AppState, Caller, ModuleRegistry, Problem, RequestVerifier, UnverifiedRequest, VerifyFuture,
};
use ws_protocol::{AccountId, KeyId};
use ws_social::Social;

/// Upper bound for any wait. Tests that pass never wait this long.
pub const WAIT_LIMIT: Duration = Duration::from_secs(30);

/// An account id from a seed byte. A smaller seed is a smaller id.
pub fn account(seed: u8) -> AccountId {
    AccountId::from_bytes([seed; 16])
}

/// An account id from a number, for tests that need many accounts. These
/// ids start with 0xee, so they sort after every id of [`account`] below
/// that seed.
pub fn many(n: u32) -> AccountId {
    let mut bytes = [0xee; 16];
    bytes[12..].copy_from_slice(&n.to_be_bytes());
    AccountId::from_bytes(bytes)
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The account id as the routes write it.
pub fn id(account: AccountId) -> String {
    hex(account.as_bytes())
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
        assert_eq!(self.body["status"], status.as_u16());
        assert!(self.body["pointer"].is_null(), "{:#}", self.body);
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

    /// The account ids of a page.
    #[track_caller]
    pub fn accounts(&self) -> Vec<String> {
        self.assert_status(StatusCode::OK)["accounts"]
            .as_array()
            .unwrap_or_else(|| panic!("no accounts: {:#}", self.body))
            .iter()
            .map(|entry| entry["account"].as_str().unwrap_or_default().to_owned())
            .collect()
    }

    /// The `next_cursor` of a page.
    pub fn next_cursor(&self) -> Option<String> {
        self.body["next_cursor"].as_str().map(str::to_owned)
    }
}

/// The social module on a test database, with the stand-in verifier.
#[derive(Clone)]
pub struct Site {
    pub router: Router,
    pub pool: PgPool,
    /// The API description of the module's routes, as the registry builds
    /// it: the paths start with `/social`.
    pub openapi: OpenApi,
}

impl Site {
    pub async fn start(pool: PgPool) -> Self {
        Self::start_with(pool, |social| social).await
    }

    /// A site whose module `configure` may change first, for example to
    /// add test hooks.
    pub async fn start_with(pool: PgPool, configure: impl FnOnce(Social) -> Social) -> Self {
        let social = configure(Social::new());
        let mut registry = ModuleRegistry::new();
        registry
            .register(social)
            .unwrap_or_else(|err| panic!("{err}"));
        registry
            .migrate(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let state = AppState::new(pool.clone()).with_request_verifier(TestVerifier);
        let (router, openapi) = registry.router().split_for_parts();
        Self {
            router: router.with_state(state),
            pool,
            openapi,
        }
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

    /// A request to `path`, signed as `caller` if it is given.
    pub async fn call(&self, method: &str, path: &str, caller: Option<AccountId>) -> Reply {
        self.send(request(method, path, caller, Body::empty()))
            .await
    }

    /// `PUT /social/following/{followee}` as `follower`.
    pub async fn follow(&self, follower: AccountId, followee: AccountId) -> Reply {
        let path = format!("/social/following/{}", id(followee));
        self.call("PUT", &path, Some(follower)).await
    }

    /// `DELETE /social/following/{followee}` as `follower`.
    pub async fn unfollow(&self, follower: AccountId, followee: AccountId) -> Reply {
        let path = format!("/social/following/{}", id(followee));
        self.call("DELETE", &path, Some(follower)).await
    }

    /// `GET /social/following/{followee}` as `follower`.
    pub async fn is_following(&self, follower: AccountId, followee: AccountId) -> Reply {
        let path = format!("/social/following/{}", id(followee));
        self.call("GET", &path, Some(follower)).await
    }

    /// `DELETE /social/followers/{follower}` as `account`.
    pub async fn remove(&self, account: AccountId, follower: AccountId) -> Reply {
        let path = format!("/social/followers/{}", id(follower));
        self.call("DELETE", &path, Some(account)).await
    }

    /// `GET /social/following` as `account`, with `query` after a `?` if it
    /// is not empty.
    pub async fn following(&self, account: AccountId, query: &str) -> Reply {
        self.call(
            "GET",
            &with_query("/social/following", query),
            Some(account),
        )
        .await
    }

    /// `GET /social/followers` as `account`, with `query`.
    pub async fn followers(&self, account: AccountId, query: &str) -> Reply {
        self.call(
            "GET",
            &with_query("/social/followers", query),
            Some(account),
        )
        .await
    }

    /// `GET /social/me` as `account`.
    pub async fn me(&self, account: AccountId) -> Reply {
        self.call("GET", "/social/me", Some(account)).await
    }

    /// The counts of `account` as `GET /social/me` answers them.
    pub async fn counts(&self, account: AccountId) -> (u64, u64) {
        let reply = self.me(account).await;
        let body = reply.assert_status(StatusCode::OK);
        (
            body["following_count"].as_u64().unwrap_or(u64::MAX),
            body["follower_count"].as_u64().unwrap_or(u64::MAX),
        )
    }

    /// Walks a whole list with pages of `limit`, and returns the accounts.
    pub async fn walk(&self, account: AccountId, followers: bool, limit: u32) -> Vec<String> {
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let mut query = format!("limit={limit}");
            if let Some(cursor) = &cursor {
                query.push_str(&format!("&cursor={cursor}"));
            }
            let reply = if followers {
                self.followers(account, &query).await
            } else {
                self.following(account, &query).await
            };
            out.extend(reply.accounts());
            match reply.next_cursor() {
                Some(next) => cursor = Some(next),
                None => return out,
            }
        }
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

    /// Makes `account` follow `n` accounts of [`many`] at once, straight in
    /// the tables, as the store would: rows, positions and counts. For
    /// tests that need an account near the follow limit.
    pub async fn fill_following(&self, account: AccountId, n: u32) {
        let mut tx = self
            .pool
            .begin()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let others: Vec<Vec<u8>> = (0..n).map(|i| many(i).as_bytes().to_vec()).collect();
        sqlx::query("INSERT INTO social.accounts (account) VALUES ($1) ON CONFLICT DO NOTHING")
            .bind(account.as_bytes().to_vec())
            .execute(&mut *tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query(
            "INSERT INTO social.accounts (account, follower_count, follower_issued)
             SELECT other, 1, 1 FROM unnest($1::bytea[]) AS other",
        )
        .bind(&others)
        .execute(&mut *tx)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        let issued: i64 = sqlx::query_scalar(
            "UPDATE social.accounts
             SET following_count = following_count + $2,
                 following_issued = following_issued + $2
             WHERE account = $1
             RETURNING following_issued - $2",
        )
        .bind(account.as_bytes().to_vec())
        .bind(i64::from(n))
        .fetch_one(&mut *tx)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query(
            "INSERT INTO social.follows (follower, followee, following_position, follower_position)
             SELECT $1, other, $3 + n, 1 FROM unnest($2::bytea[]) WITH ORDINALITY AS t (other, n)",
        )
        .bind(account.as_bytes().to_vec())
        .bind(&others)
        .bind(issued)
        .execute(&mut *tx)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    }

    /// Asserts that every stored count equals the rows it counts, and that
    /// no account follows more than the limit.
    pub async fn assert_counts_match_rows(&self) {
        let wrong: Vec<(Vec<u8>, i32, i64, i64, i64)> = sqlx::query_as(
            "SELECT a.account, a.following_count, a.follower_count,
                    (SELECT count(*) FROM social.follows f WHERE f.follower = a.account),
                    (SELECT count(*) FROM social.follows f WHERE f.followee = a.account)
             FROM social.accounts a
             WHERE a.following_count
                       <> (SELECT count(*) FROM social.follows f WHERE f.follower = a.account)
                OR a.follower_count
                       <> (SELECT count(*) FROM social.follows f WHERE f.followee = a.account)",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        assert!(wrong.is_empty(), "counts differ from the rows: {wrong:?}");
        let over: i64 =
            sqlx::query_scalar("SELECT count(*) FROM social.accounts WHERE following_count > $1")
                .bind(i64::from(ws_social::FOLLOWING_LIMIT))
                .fetch_one(&self.pool)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(over, 0, "an account follows more than the limit");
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

fn with_query(path: &str, query: &str) -> String {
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
