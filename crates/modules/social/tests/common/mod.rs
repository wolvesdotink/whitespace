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

#![allow(dead_code, reason = "each test target uses part of these helpers")]

use std::sync::Arc;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{HeaderMap, Request, StatusCode, header};
use serde_json::{Value, json};
use sqlx::PgPool;
use tower::ServiceExt;
use utoipa::openapi::OpenApi;
use ws_core::{
    AppState, Caller, ModuleRegistry, PageKind, Problem, RequestVerifier, UnverifiedRequest,
    VerifyFuture,
};
use ws_protocol::{AccountId, ContentId, KeyId};
use ws_social::Social;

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
    pub registry: Arc<ModuleRegistry>,
    /// This test's database slot, see [`DATABASE_SLOTS`].
    pub slot: Arc<tokio::sync::SemaphorePermit<'static>>,
}

impl Site {
    pub async fn start(pool: PgPool) -> Self {
        Self::start_with(pool, |social| social).await
    }

    /// A site whose module `configure` may change first, for example to
    /// add test hooks.
    pub async fn start_with(pool: PgPool, configure: impl FnOnce(Social) -> Social) -> Self {
        let slot = database_slot().await;
        let social = configure(Social::new(
            TestPosts,
            TestStories,
            vec![Box::new(TestPages(PageKind::Project))],
        ));
        let mut registry = ModuleRegistry::new();
        registry
            .register(social)
            .unwrap_or_else(|err| panic!("{err}"));
        registry
            .migrate(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        TestStanding::install(&pool).await;
        TestPosts::install(&pool).await;
        TestStories::install(&pool).await;
        TestPages::install(&pool).await;
        let state = AppState::new(pool.clone())
            .with_request_verifier(TestVerifier)
            .with_account_standing(TestStanding)
            .with_published_posts(TestPosts)
            .with_published_stories(TestStories)
            .with_extension(ws_core::VoicesOpen)
            .with_pages(TestPages(PageKind::Organisation))
            .with_pages(TestPages(PageKind::Project))
            .with_account_exports(registry.account_exports());
        let (router, openapi) = registry.router().split_for_parts();
        Self {
            router: router.with_state(state),
            pool,
            openapi,
            registry: Arc::new(registry),
            slot,
        }
    }

    /// Works off the outbox: runs the dispatcher of this site's module until
    /// nothing is due, and asserts that every delivery is done. The
    /// dispatcher keeps a failed delivery for a later try and reports no
    /// error, so without this a handler that fails would pass a test that
    /// only looks at the rows.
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

    /// The records of the social section of `account`'s export, each as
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
        let mut records = Vec::new();
        let mut bundle = Vec::new();
        while let Some(chunk) = chunks.recv().await {
            bundle.extend_from_slice(&chunk.bytes);
        }
        for line in bundle.split(|&b| b == b'\n').filter(|l| !l.is_empty()) {
            let value: Value = serde_json::from_slice(line).unwrap_or_else(|err| panic!("{err}"));
            if value["type"] == "record" {
                assert_eq!(value["section"], "social");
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

    /// `GET /social/pages/{page}` as `caller`.
    pub async fn page(&self, caller: AccountId, page: AccountId) -> Reply {
        let path = format!("/social/pages/{}", id(page));
        self.call("GET", &path, Some(caller)).await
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

    /// `PUT /social/blocks/{blocked}` as `blocker`.
    pub async fn block(&self, blocker: AccountId, blocked: AccountId) -> Reply {
        let path = format!("/social/blocks/{}", id(blocked));
        self.call("PUT", &path, Some(blocker)).await
    }

    /// `DELETE /social/blocks/{blocked}` as `blocker`.
    pub async fn unblock(&self, blocker: AccountId, blocked: AccountId) -> Reply {
        let path = format!("/social/blocks/{}", id(blocked));
        self.call("DELETE", &path, Some(blocker)).await
    }

    /// `GET /social/blocks/{blocked}` as `blocker`.
    pub async fn is_blocked(&self, blocker: AccountId, blocked: AccountId) -> Reply {
        let path = format!("/social/blocks/{}", id(blocked));
        self.call("GET", &path, Some(blocker)).await
    }

    /// `GET /social/blocks` as `account`, with `query`.
    pub async fn blocks(&self, account: AccountId, query: &str) -> Reply {
        self.call("GET", &with_query("/social/blocks", query), Some(account))
            .await
    }

    /// Walks the whole blocks list with pages of `limit`, and returns the accounts.
    pub async fn walk_blocks(&self, account: AccountId, limit: u32) -> Vec<String> {
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let mut query = format!("limit={limit}");
            if let Some(cursor) = &cursor {
                query.push_str(&format!("&cursor={cursor}"));
            }
            let reply = self.blocks(account, &query).await;
            out.extend(reply.accounts());
            match reply.next_cursor() {
                Some(next) => cursor = Some(next),
                None => return out,
            }
        }
    }

    /// The rows of `social.blocks` that name `account`.
    pub async fn block_rows_naming(&self, account: AccountId) -> i64 {
        let id = account.as_bytes().to_vec();
        sqlx::query_scalar("SELECT count(*) FROM social.blocks WHERE blocker = $1 OR blocked = $1")
            .bind(&id)
            .fetch_one(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    /// `PUT /social/post-likes/{post}` as `liker`.
    pub async fn like(&self, liker: AccountId, post: ContentId) -> Reply {
        let path = format!("/social/post-likes/{}", post.to_text());
        self.call("PUT", &path, Some(liker)).await
    }

    /// `DELETE /social/post-likes/{post}` as `liker`.
    pub async fn unlike(&self, liker: AccountId, post: ContentId) -> Reply {
        let path = format!("/social/post-likes/{}", post.to_text());
        self.call("DELETE", &path, Some(liker)).await
    }

    /// `GET /social/post-likes?post_ids=...` as `liker`.
    pub async fn likes(&self, liker: AccountId, posts: &[ContentId]) -> Reply {
        let ids: Vec<String> = posts.iter().map(ContentId::to_text).collect();
        let path = format!("/social/post-likes?post_ids={}", ids.join(","));
        self.call("GET", &path, Some(liker)).await
    }

    /// Whether `liker` likes each of `posts`, as `GET /social/post-likes`
    /// answers.
    pub async fn liked(&self, liker: AccountId, posts: &[ContentId]) -> Vec<bool> {
        let reply = self.likes(liker, posts).await;
        let body = reply.assert_status(StatusCode::OK);
        let likes = body["likes"]
            .as_array()
            .unwrap_or_else(|| panic!("no likes: {body:#}"));
        for (entry, post) in likes.iter().zip(posts) {
            assert_eq!(entry["post_id"], post.to_text(), "{body:#}");
        }
        assert_eq!(likes.len(), posts.len(), "{body:#}");
        likes
            .iter()
            .map(|entry| {
                entry["liked"]
                    .as_bool()
                    .unwrap_or_else(|| panic!("{body:#}"))
            })
            .collect()
    }

    /// `GET /social/post-likes/{post}/likers` as `caller`, with `query`.
    pub async fn likers(&self, caller: AccountId, post: ContentId, query: &str) -> Reply {
        let path = format!("/social/post-likes/{}/likers", post.to_text());
        self.call("GET", &with_query(&path, query), Some(caller))
            .await
    }

    /// The total of `post`'s likes and every account that likes it, newest
    /// like first, as its author `author` reads them in pages of `limit`.
    pub async fn walk_likers(
        &self,
        author: AccountId,
        post: ContentId,
        limit: u32,
    ) -> (u64, Vec<String>) {
        let mut out = Vec::new();
        let mut cursor: Option<String> = None;
        let mut total = None;
        loop {
            let mut query = format!("limit={limit}");
            if let Some(cursor) = &cursor {
                query.push_str(&format!("&cursor={cursor}"));
            }
            let reply = self.likers(author, post, &query).await;
            let page_total = reply.assert_status(StatusCode::OK)["total"]
                .as_u64()
                .unwrap_or_else(|| panic!("no total: {:#}", reply.body));
            assert_eq!(*total.get_or_insert(page_total), page_total);
            out.extend(reply.accounts());
            match reply.next_cursor() {
                Some(next) => cursor = Some(next),
                None => return (page_total, out),
            }
        }
    }

    /// `method` on `/social/story-likes{rest}` as `caller`.
    pub async fn stories(&self, method: &str, caller: AccountId, rest: &str) -> Reply {
        let path = format!("/social/story-likes{rest}");
        self.call(method, &path, Some(caller)).await
    }

    /// `PUT /social/story-likes/{story}` as `liker`.
    pub async fn like_story(&self, liker: AccountId, story: ContentId) -> Reply {
        let rest = format!("/{}", story.to_text());
        self.stories("PUT", liker, &rest).await
    }

    /// The first page of the stories `liker` likes, all of them if they are
    /// few.
    pub async fn liked_stories(&self, liker: AccountId) -> Value {
        let reply = self.stories("GET", liker, "").await;
        reply.assert_status(StatusCode::OK)["story_ids"].clone()
    }

    /// `GET /social/story-likes/{story}/likers` as `caller`.
    pub async fn story_likers(&self, caller: AccountId, story: ContentId) -> Reply {
        let rest = format!("/{}/likers", story.to_text());
        self.stories("GET", caller, &rest).await
    }

    /// The rows of `social.post_likes` and `social.liked_posts` of `post`.
    pub async fn like_rows(&self, post: ContentId) -> (i64, i64) {
        sqlx::query_as(
            "SELECT (SELECT count(*) FROM social.post_likes WHERE post_id = $1),
                    (SELECT count(*) FROM social.liked_posts WHERE post_id = $1)",
        )
        .bind(post.to_bytes().to_vec())
        .fetch_one(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
    }

    /// Asserts that every stored total of likes equals the likes it counts.
    pub async fn assert_like_totals_match_rows(&self) {
        let wrong: Vec<(Vec<u8>, i64, i64)> = sqlx::query_as(
            "SELECT p.post_id, p.like_total,
                    (SELECT count(*) FROM social.post_likes l WHERE l.post_id = p.post_id)
             FROM social.liked_posts p
             WHERE p.like_total
                       <> (SELECT count(*) FROM social.post_likes l WHERE l.post_id = p.post_id)",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        assert!(wrong.is_empty(), "totals differ from the rows: {wrong:?}");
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

    /// Makes `n` accounts of [`many`], from `first` on, follow `account`,
    /// straight in the tables, as the store would: rows, positions and
    /// counts. The accounts must have no row yet.
    pub async fn fill_followers(&self, account: AccountId, first: u32, n: u32) {
        let mut tx = self
            .pool
            .begin()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let others: Vec<Vec<u8>> = (first..first + n)
            .map(|i| many(i).as_bytes().to_vec())
            .collect();
        sqlx::query("INSERT INTO social.accounts (account) VALUES ($1) ON CONFLICT DO NOTHING")
            .bind(account.as_bytes().to_vec())
            .execute(&mut *tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query(
            "INSERT INTO social.accounts (account, following_count, following_issued)
             SELECT other, 1, 1 FROM unnest($1::bytea[]) AS other",
        )
        .bind(&others)
        .execute(&mut *tx)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        let issued: i64 = sqlx::query_scalar(
            "UPDATE social.accounts
             SET follower_count = follower_count + $2,
                 follower_issued = follower_issued + $2
             WHERE account = $1
             RETURNING follower_issued - $2",
        )
        .bind(account.as_bytes().to_vec())
        .bind(i64::from(n))
        .fetch_one(&mut *tx)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query(
            "INSERT INTO social.follows (follower, followee, following_position, follower_position)
             SELECT other, $1, 1, $3 + n FROM unnest($2::bytea[]) WITH ORDINALITY AS t (other, n)",
        )
        .bind(account.as_bytes().to_vec())
        .bind(&others)
        .bind(issued)
        .execute(&mut *tx)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    }

    /// The rows of `social.follows` and `social.accounts` that name
    /// `account`.
    pub async fn rows_naming(&self, account: AccountId) -> (i64, i64) {
        let id = account.as_bytes().to_vec();
        let follows: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM social.follows WHERE follower = $1 OR followee = $1",
        )
        .bind(&id)
        .fetch_one(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        let accounts: i64 =
            sqlx::query_scalar("SELECT count(*) FROM social.accounts WHERE account = $1")
                .bind(&id)
                .fetch_one(&self.pool)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
        (follows, accounts)
    }

    /// Asserts that every stored count equals the rows it counts, and that
    /// no account follows or blocks more than the limit.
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
        let wrong_blocks: Vec<(Vec<u8>, i32, i64)> = sqlx::query_as(
            "SELECT a.account, a.block_count,
                    (SELECT count(*) FROM social.blocks b WHERE b.blocker = a.account)
             FROM social.accounts a
             WHERE a.block_count
                       <> (SELECT count(*) FROM social.blocks b WHERE b.blocker = a.account)",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        assert!(
            wrong_blocks.is_empty(),
            "block counts differ from the rows: {wrong_blocks:?}"
        );
        let over: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM social.accounts WHERE following_count > $1 OR block_count > $2",
        )
        .bind(i64::from(ws_social::FOLLOWING_LIMIT))
        .bind(i64::from(ws_social::BLOCK_LIMIT))
        .fetch_one(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(over, 0, "an account follows or blocks more than the limit");
    }

    /// Waits until `n` backends in this test's database wait for a lock.
    pub async fn wait_for_lock_waiters(&self, n: i64) {
        lock_waiters(&self.pool, n).await;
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

/// A stand-in for the identity module's account standing, in the test
/// schema `test_identity`, which only these tests create. An account is
/// deleted once [`TestStanding::delete`] recorded it. [`PROJECT`] and
/// [`NOTHING`] are no accounts, and every other id is a person's.
/// [`TestStanding::add`] gives an account a row to lock.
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

/// The one account of [`TestStanding`] that is an organisation's.
pub const ORGANISATION: AccountId = AccountId::from_bytes([0x5a; 16]);
/// The id of the one project.
pub const PROJECT: AccountId = AccountId::from_bytes([0x5b; 16]);
/// An id that nothing has.
pub const NOTHING: AccountId = AccountId::from_bytes([0x5c; 16]);

impl ws_core::AccountStanding for TestStanding {
    fn lock_standing<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
        accounts: &'a [AccountId],
    ) -> ws_core::LookupFuture<'a, Vec<ws_core::Standing>> {
        Box::pin(async move {
            let ids: Vec<Vec<u8>> = accounts.iter().map(|a| a.as_bytes().to_vec()).collect();
            sqlx::query(
                "SELECT account FROM test_identity.accounts WHERE account = ANY($1)
                 ORDER BY account FOR SHARE",
            )
            .bind(&ids)
            .execute(&mut *conn)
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
                    if deleted.contains(id) {
                        ws_core::Standing::Deleted
                    } else if id == ORGANISATION.as_bytes() {
                        ws_core::Standing::Organisation
                    } else if [PROJECT, NOTHING].iter().any(|none| id == none.as_bytes()) {
                        ws_core::Standing::Unknown
                    } else {
                        ws_core::Standing::Active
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

/// A stand-in for the pages of one kind, [`ORGANISATION`] or [`PROJECT`], in
/// the test schema `test_pages`. A follow locks a public page `FOR SHARE`, as
/// the real ones do.
pub struct TestPages(pub PageKind);

impl TestPages {
    /// Creates the stand-in's table with both pages, neither public.
    pub async fn install(pool: &PgPool) {
        Self::run(
            pool,
            "CREATE SCHEMA test_pages;
             CREATE TABLE test_pages.pages (page bytea, public boolean, members bytea[]);
             INSERT INTO test_pages.pages VALUES
                 (decode(repeat('5a', 16), 'hex'), false), (decode(repeat('5b', 16), 'hex'), false)",
        )
        .await;
    }

    /// Changes the table.
    pub async fn run(pool: &PgPool, sql: &'static str) {
        let done = sqlx::raw_sql(sql).execute(pool).await;
        done.unwrap_or_else(|err| panic!("{err}"));
    }

    /// Makes both pages public, or takes both from the public.
    pub async fn publish(pool: &PgPool, public: bool) {
        let sql = if public {
            "UPDATE test_pages.pages SET public = true"
        } else {
            "UPDATE test_pages.pages SET public = false"
        };
        Self::run(pool, sql).await;
    }

    fn page(&self) -> AccountId {
        if self.0 == PageKind::Project {
            PROJECT
        } else {
            ORGANISATION
        }
    }
}

impl ws_core::Pages for TestPages {
    fn kind(&self) -> PageKind {
        self.0
    }

    fn lock_public<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
        page: &'a AccountId,
    ) -> ws_core::LookupFuture<'a, bool> {
        let sql = "SELECT 1 FROM test_pages.pages WHERE page = $1 AND public FOR SHARE";
        Box::pin(async move {
            let locked = sqlx::query(sql).bind(&page.as_bytes()[..]).execute(conn);
            Ok(*page == self.page() && locked.await?.rows_affected() == 1)
        })
    }

    fn known<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
        ids: &'a [AccountId],
    ) -> ws_core::LookupFuture<'a, Vec<(AccountId, ws_core::PageStanding)>> {
        let (page, sql) = (
            self.page(),
            "SELECT public FROM test_pages.pages WHERE page = $1",
        );
        Box::pin(async move {
            let public = sqlx::query_scalar(sql).bind(&page.as_bytes()[..]);
            let public: Option<bool> = public.fetch_optional(conn).await?;
            let known = public.filter(|_| ids.contains(&page));
            let hidden = (page, ws_core::PageStanding::Unverified);
            let shown = (page, ws_core::PageStanding::Shown);
            let known = known.map(|public| if public { shown } else { hidden });
            Ok(known.into_iter().collect())
        })
    }

    fn has_member<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
        page: &'a AccountId,
        person: &'a AccountId,
    ) -> ws_core::LookupFuture<'a, bool> {
        let sql = "SELECT 1 FROM test_pages.pages WHERE page = $1 AND $2 = ANY(members)";
        Box::pin(async move {
            let member = sqlx::query(sql).bind(&page.as_bytes()[..]);
            let member = member.bind(&person.as_bytes()[..]).execute(conn).await?;
            Ok(*page == self.page() && member.rows_affected() == 1)
        })
    }

    fn read_by<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
        ids: &'a [AccountId],
        person: &'a AccountId,
    ) -> ws_core::LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async move {
            let asked = self.0 == PageKind::Project && ids.contains(&PROJECT);
            let read = asked && self.has_member(conn, &PROJECT, person).await?;
            Ok(read.then_some(PROJECT).into_iter().collect())
        })
    }
}

/// A story id from a number.
pub fn story(n: u32) -> ContentId {
    ContentId::of(&[&b"story"[..], &n.to_be_bytes()].concat())
}

/// A stand-in for the stories module's live stories, in the test schema
/// `test_stories`. A story is live from [`TestStories::publish`] until
/// [`TestStories::end`]. A like locks its row `FOR SHARE`, as the real one.
pub struct TestStories;

impl TestStories {
    /// Creates the stand-in's table.
    pub async fn install(pool: &PgPool) {
        TestPages::run(
            pool,
            "CREATE SCHEMA test_stories;
             CREATE TABLE test_stories.stories (
                 story_id bytea PRIMARY KEY, account bytea, project bytea
             )",
        )
        .await;
    }

    /// Records `story` as live and of `account`.
    pub async fn publish(pool: &PgPool, story: ContentId, account: AccountId) {
        Self::publish_in(pool, story, account, None).await;
    }

    /// The same for the members of `project` alone, if there is one.
    pub async fn publish_in(
        pool: &PgPool,
        story: ContentId,
        account: AccountId,
        project: Option<AccountId>,
    ) {
        sqlx::query("INSERT INTO test_stories.stories VALUES ($1, $2, $3)")
            .bind(story.to_bytes().to_vec())
            .bind(account.as_bytes().to_vec())
            .bind(project.map(|project| project.as_bytes().to_vec()))
            .execute(pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    /// Ends `story` of `account` and publishes `stories.story_ended`, in one
    /// transaction, as the stories module does.
    pub async fn end(pool: &PgPool, story: ContentId, account: AccountId) {
        let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
        sqlx::query("DELETE FROM test_stories.stories WHERE story_id = $1")
            .bind(story.to_bytes().to_vec())
            .execute(&mut *tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let event = ws_core::StoryEnded {
            story_id: story.to_text(),
            account: id(account),
        };
        ws_core::publish(&mut tx, &event)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    }
}

impl ws_core::PublishedStories for TestStories {
    fn lock_live<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
        story_id: &'a ContentId,
    ) -> ws_core::LookupFuture<'a, Option<ws_core::LiveStory>> {
        Box::pin(async move {
            sqlx::query("SELECT 1 FROM test_stories.stories WHERE story_id = $1 FOR SHARE")
                .bind(story_id.to_bytes().to_vec())
                .execute(&mut *conn)
                .await?;
            let live = self.live_among(conn, std::slice::from_ref(story_id));
            Ok(live.await?.pop().map(|(_, story)| story))
        })
    }

    fn live_among<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
        story_ids: &'a [ContentId],
    ) -> ws_core::LookupFuture<'a, Vec<(ContentId, ws_core::LiveStory)>> {
        Box::pin(async move {
            let ids: Vec<Vec<u8>> = story_ids.iter().map(|s| s.to_bytes().to_vec()).collect();
            let sql = "SELECT story_id, account FROM test_stories.stories WHERE story_id = ANY($1)";
            let rows = sqlx::query_as(sql).bind(&ids).fetch_all(&mut *conn).await?;
            let closed = self.for_members(conn, story_ids).await?;
            let live = post_rows(rows).into_iter().map(|(id, author)| {
                let project = closed.iter().find(|(story, _)| *story == id);
                let project = project.map(|(_, project)| *project);
                (id, ws_core::LiveStory { author, project })
            });
            Ok(live.collect())
        })
    }

    fn for_members<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
        story_ids: &'a [ContentId],
    ) -> ws_core::LookupFuture<'a, Vec<(ContentId, AccountId)>> {
        Box::pin(async move {
            let ids: Vec<Vec<u8>> = story_ids.iter().map(|s| s.to_bytes().to_vec()).collect();
            let sql = "SELECT story_id, project FROM test_stories.stories
                       WHERE story_id = ANY($1) AND project IS NOT NULL";
            let rows = sqlx::query_as(sql).bind(&ids).fetch_all(conn).await?;
            Ok(post_rows(rows))
        })
    }

    fn held_story<'a>(
        &'a self,
        _: &'a mut sqlx::PgConnection,
        _: &'a ContentId,
    ) -> ws_core::LookupFuture<'a, Option<ws_core::HeldStory>> {
        Box::pin(async { Ok(None) })
    }

    fn withhold<'a>(
        &'a self,
        _: &'a mut sqlx::Transaction<'static, sqlx::Postgres>,
        _: &'a ContentId,
        _: [u8; 16],
    ) -> ws_core::LookupFuture<'a, bool> {
        Box::pin(async { Err(ws_core::LookupError::Internal("these tests decide no case")) })
    }

    fn lift<'a>(
        &'a self,
        _: &'a mut sqlx::Transaction<'static, sqlx::Postgres>,
        _: &'a ContentId,
        _: [u8; 16],
        _: Option<[u8; 16]>,
    ) -> ws_core::LookupFuture<'a, ()> {
        Box::pin(async { Err(ws_core::LookupError::Internal("these tests decide no case")) })
    }
}

/// A post id from a seed byte.
pub fn post(seed: u8) -> ContentId {
    ContentId::of(&[b'p', seed])
}

/// A stand-in for the posts module's published posts, in the test schema
/// `test_posts`, which only these tests create. A post is published once
/// [`TestPosts::publish`] recorded it, and deleted once
/// [`TestPosts::delete`] did.
///
/// The locks are the ones the posts module takes, as row locks: a like
/// locks the post's row `FOR SHARE`, and a deletion locks it `FOR UPDATE`
/// before it marks the post deleted and publishes `posts.post_deleted` in
/// the same transaction.
pub struct TestPosts;

impl TestPosts {
    /// Creates the stand-in's table.
    pub async fn install(pool: &PgPool) {
        for sql in [
            "CREATE SCHEMA IF NOT EXISTS test_posts",
            "CREATE TABLE IF NOT EXISTS test_posts.posts (
                 post_id bytea PRIMARY KEY,
                 account bytea NOT NULL,
                 deleted boolean NOT NULL DEFAULT false
             )",
        ] {
            sqlx::query(sql)
                .execute(pool)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
        }
    }

    /// Records `post` as published by `account`.
    pub async fn publish(pool: &PgPool, post: ContentId, account: AccountId) {
        sqlx::query("INSERT INTO test_posts.posts (post_id, account) VALUES ($1, $2)")
            .bind(post.to_bytes().to_vec())
            .bind(account.as_bytes().to_vec())
            .execute(pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    /// Locks `post` as a deletion does, in a transaction of its own, and
    /// returns it. [`TestPosts::finish_delete`] deletes the post in it.
    pub async fn begin_delete(
        pool: &PgPool,
        post: ContentId,
    ) -> sqlx::Transaction<'static, sqlx::Postgres> {
        let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
        sqlx::query("SELECT 1 FROM test_posts.posts WHERE post_id = $1 FOR UPDATE")
            .bind(post.to_bytes().to_vec())
            .fetch_optional(&mut *tx)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        tx
    }

    /// Marks `post` deleted and publishes `posts.post_deleted` in `tx`, and
    /// commits.
    pub async fn finish_delete(
        mut tx: sqlx::Transaction<'static, sqlx::Postgres>,
        post: ContentId,
    ) {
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

    /// Deletes `post` as the posts module does.
    pub async fn delete(pool: &PgPool, post: ContentId) {
        let tx = Self::begin_delete(pool, post).await;
        Self::finish_delete(tx, post).await;
    }
}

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
        conn: &'a mut sqlx::PgConnection,
        post_id: &'a ContentId,
        _reader: Option<&'a AccountId>,
    ) -> ws_core::LookupFuture<'a, Option<AccountId>> {
        Box::pin(async move {
            let rows: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
                "SELECT post_id, account FROM test_posts.posts
                 WHERE post_id = $1 AND NOT deleted FOR SHARE",
            )
            .bind(post_id.to_bytes().to_vec())
            .fetch_all(&mut *conn)
            .await?;
            Ok(post_rows(rows)
                .into_iter()
                .next()
                .map(|(_, account)| account))
        })
    }

    fn post_accounts<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
        post_ids: &'a [ContentId],
        _reader: Option<&'a AccountId>,
    ) -> ws_core::LookupFuture<'a, Vec<(ContentId, AccountId)>> {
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
        _conn: &'a mut sqlx::PgConnection,
        _post_id: &'a ContentId,
        _case_id: [u8; 16],
    ) -> ws_core::LookupFuture<'a, bool> {
        Box::pin(async { Err(ws_core::LookupError::Internal("these tests decide no case")) })
    }

    fn lift<'a>(
        &'a self,
        _tx: &'a mut sqlx::Transaction<'static, sqlx::Postgres>,
        _post_id: &'a ContentId,
        _case_id: [u8; 16],
        _next: Option<[u8; 16]>,
    ) -> ws_core::LookupFuture<'a, ()> {
        Box::pin(async {
            Err(ws_core::LookupError::Internal(
                "these tests decide no complaint",
            ))
        })
    }

    fn held_post<'a>(
        &'a self,
        _: &'a mut sqlx::PgConnection,
        _: &'a ContentId,
        _: &'a dyn ws_core::ManifestRecords,
    ) -> ws_core::LookupFuture<'a, Option<ws_core::HeldPost>> {
        Box::pin(async { Ok(None) })
    }
}
