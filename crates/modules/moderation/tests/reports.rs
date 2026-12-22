//! Reports, cases and decisions through the module's routes, on a real
//! database: who may report, read and decide what, how reports gather in
//! cases, the queue, the staff log entries of a case read and a decision,
//! a reporter's read of their own reports, the export and account
//! deletion.
//!
//! This crate may not depend on the identity, posts or staff module, so
//! those are stand-ins:
//!
//! - An account request signed `test <account>` is that account's.
//! - A staff request signed `staff moderate` is the staff member
//!   [`MODERATOR`] with `moderate`, `staff second` another moderator,
//!   `staff revoked` the moderator [`REVOKED`], whom the log refuses as
//!   revoked since the request was accepted, `staff none` a member without
//!   `moderate`, and any other is `not_staff`.
//! - The staff log is a table of `test_staff`, written on the caller's
//!   transaction under its exclusive lock, so appends wait for each other
//!   as they do in the staff module.
//! - Published posts are rows of `test_posts.posts`, which a report
//!   locks shared and a withholding exclusively, as the post id lock of
//!   the posts module; a withheld post has `withheld_by`, which lifting
//!   the case's withholding clears. Published comments are rows of
//!   `test_comments.comments`; a withheld comment has `withheld_by`,
//!   which lifting the case's withholding clears.
//!   Deleted accounts
//!   are rows of `test_identity.deleted`, and a report takes the
//!   reporter's standing as a shared advisory lock.
//!
//! The tests in `bins/ws-api` run the module with the real collaborators.

use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use tower::ServiceExt;
use ws_core::{
    AccountStanding, AppState, AppealCaseComment, AppealableComment, Caller, CommentOf,
    HeldComment, LookupFuture, MediaDelisting, ModuleRegistry, Problem, PublishedComments,
    PublishedPosts, RequestVerifier, StaffCaller, StaffId, StaffLog, StaffLogEntry, StaffLogFuture,
    StaffRequestVerifier, StaffVerifyFuture, Standing, UnverifiedRequest, VerifyFuture,
};
use ws_moderation::Moderation;
use ws_protocol::{AccountId, ContentId, KeyId};

const MODERATOR: [u8; 16] = [0x99; 16];
const SECOND: [u8; 16] = [0x98; 16];
const REVOKED: [u8; 16] = [0x97; 16];

/// The `complaint` of a decision nobody complained about yet.
fn possible() -> Value {
    json!({"state": "possible"})
}

const TEST_SCHEMA: &str = "
    CREATE SCHEMA test_posts;
    CREATE TABLE test_posts.posts (
        post_id bytea PRIMARY KEY, account bytea NOT NULL, withheld_by bytea);
    CREATE SCHEMA test_comments;
    CREATE TABLE test_comments.comments (
        comment_id bytea PRIMARY KEY, post_id bytea NOT NULL, account bytea NOT NULL,
        withheld_by bytea);
    CREATE SCHEMA test_identity;
    CREATE TABLE test_identity.deleted (account bytea PRIMARY KEY);
    CREATE SCHEMA test_media;
    CREATE TABLE test_media.delisted (post_id bytea);
    CREATE SCHEMA test_staff;
    CREATE TABLE test_staff.log (
        seq bigint GENERATED ALWAYS AS IDENTITY, actor bytea, action text, resource bytea);
";

fn header_text(request: &UnverifiedRequest<'_>) -> String {
    request
        .headers
        .get("whitespace-signature")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned()
}

fn refused(status: StatusCode, code: &str) -> Problem {
    Problem::new(status).with_code(code)
}

struct Accounts;

impl RequestVerifier for Accounts {
    fn verify<'a>(&'a self, _pool: &'a PgPool, request: UnverifiedRequest<'a>) -> VerifyFuture<'a> {
        let text = header_text(&request);
        Box::pin(async move {
            let bytes = text
                .strip_prefix("test ")
                .and_then(unhex)
                .and_then(|bytes| <[u8; 16]>::try_from(bytes).ok())
                .ok_or_else(|| refused(StatusCode::UNAUTHORIZED, "bad_signature"))?;
            Ok(Caller::new(
                AccountId::from_bytes(bytes),
                KeyId::from_bytes([1; 32]),
            ))
        })
    }
}

struct Staff;

impl StaffRequestVerifier for Staff {
    fn verify<'a>(
        &'a self,
        _pool: &'a PgPool,
        request: UnverifiedRequest<'a>,
        permission: Option<ws_core::Permission>,
    ) -> StaffVerifyFuture<'a> {
        let text = header_text(&request);
        Box::pin(async move {
            match text.as_str() {
                "staff moderate" => {
                    Ok((StaffId::from_bytes(MODERATOR), KeyId::from_bytes([2; 32])))
                }
                "staff second" => Ok((StaffId::from_bytes(SECOND), KeyId::from_bytes([4; 32]))),
                "staff revoked" => Ok((StaffId::from_bytes(REVOKED), KeyId::from_bytes([5; 32]))),
                // Staff without `moderate`: refused only where a route asks
                // for it, as the real verifier does.
                "staff none" if permission == Some(ws_core::Permission::Moderate) => {
                    Err(refused(StatusCode::FORBIDDEN, "missing_permission"))
                }
                "staff none" => Ok((StaffId::from_bytes([9; 16]), KeyId::from_bytes([3; 32]))),
                _ => Err(refused(StatusCode::UNAUTHORIZED, "not_staff")),
            }
        })
    }
}

struct Log;

impl StaffLog for Log {
    fn append<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        caller: StaffCaller,
        entry: StaffLogEntry,
    ) -> StaffLogFuture<'a> {
        Box::pin(async move {
            if caller.staff() == StaffId::from_bytes(REVOKED) {
                return Err(refused(StatusCode::UNAUTHORIZED, "not_staff"));
            }
            let failed = |_| Problem::new(StatusCode::INTERNAL_SERVER_ERROR);
            sqlx::query("LOCK TABLE test_staff.log IN EXCLUSIVE MODE")
                .execute(&mut *conn)
                .await
                .map_err(failed)?;
            sqlx::query("INSERT INTO test_staff.log (actor, action, resource) VALUES ($1, $2, $3)")
                .bind(&caller.staff().as_bytes()[..])
                .bind(entry.action.as_str())
                .bind(entry.resource.as_bytes())
                .execute(conn)
                .await
                .map(drop)
                .map_err(|_| Problem::new(StatusCode::INTERNAL_SERVER_ERROR))
        })
    }
}

struct Posts;

impl PublishedPosts for Posts {
    fn lock_post<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<AccountId>> {
        Box::pin(async move {
            let account: Option<Vec<u8>> = sqlx::query_scalar(
                "SELECT account FROM test_posts.posts
                 WHERE post_id = $1 AND withheld_by IS NULL FOR SHARE",
            )
            .bind(&post_id.to_bytes()[..])
            .fetch_optional(conn)
            .await?;
            Ok(account
                .and_then(|bytes| <[u8; 16]>::try_from(bytes).ok())
                .map(AccountId::from_bytes))
        })
    }

    fn post_accounts<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _post_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<(ContentId, AccountId)>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn withhold<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_id: &'a ContentId,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            let withheld = sqlx::query(
                "UPDATE test_posts.posts SET withheld_by = coalesce(withheld_by, $2)
                 WHERE post_id = $1",
            )
            .bind(&post_id.to_bytes()[..])
            .bind(&case_id[..])
            .execute(conn)
            .await?;
            Ok(withheld.rows_affected() > 0)
        })
    }

    fn lift<'a>(
        &'a self,
        tx: &'a mut sqlx::Transaction<'static, sqlx::Postgres>,
        post_id: &'a ContentId,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            sqlx::query(
                "UPDATE test_posts.posts SET withheld_by = NULL
                 WHERE post_id = $1 AND withheld_by = $2",
            )
            .bind(&post_id.to_bytes()[..])
            .bind(&case_id[..])
            .execute(&mut **tx)
            .await?;
            Ok(())
        })
    }
}

struct Comments;

impl PublishedComments for Comments {
    fn published_comment<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        comment_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<CommentOf>> {
        Box::pin(async move {
            let row: Option<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
                "SELECT account, post_id FROM test_comments.comments
                 WHERE comment_id = $1 AND withheld_by IS NULL",
            )
            .bind(&comment_id.to_bytes()[..])
            .fetch_optional(conn)
            .await?;
            Ok(row.and_then(|(account, post_id)| {
                Some(CommentOf {
                    writer: AccountId::from_bytes(<[u8; 16]>::try_from(account).ok()?),
                    post_id: ContentId::from_bytes(&post_id).ok()?,
                })
            }))
        })
    }

    /// No stand-in holds a comment's bytes, so every comment reads as
    /// gone; `bins/ws-api/tests/staff.rs` reads them from the real module.
    fn held_comment<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _comment_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<HeldComment>> {
        Box::pin(async { Ok(None) })
    }

    fn withhold<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        comment_id: &'a ContentId,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            let withheld = sqlx::query(
                "UPDATE test_comments.comments SET withheld_by = coalesce(withheld_by, $2)
                 WHERE comment_id = $1",
            )
            .bind(&comment_id.to_bytes()[..])
            .bind(&case_id[..])
            .execute(conn)
            .await?;
            Ok(withheld.rows_affected() > 0)
        })
    }

    fn lift<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        comment_id: &'a ContentId,
        case_id: [u8; 16],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            sqlx::query(
                "UPDATE test_comments.comments SET withheld_by = NULL
                 WHERE comment_id = $1 AND withheld_by = $2",
            )
            .bind(&comment_id.to_bytes()[..])
            .bind(&case_id[..])
            .execute(conn)
            .await?;
            Ok(())
        })
    }

    fn appealable_comment<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        comment_id: &'a ContentId,
        account: &'a AccountId,
    ) -> LookupFuture<'a, Option<AppealableComment>> {
        Box::pin(async move {
            let row: Option<Vec<u8>> = sqlx::query_scalar(
                "SELECT post_id FROM test_comments.comments
                 WHERE comment_id = $1 AND account = $2 AND withheld_by IS NULL
                 FOR UPDATE",
            )
            .bind(&comment_id.to_bytes()[..])
            .bind(&account.as_bytes()[..])
            .fetch_optional(conn)
            .await?;
            Ok(row.and_then(|post_id| {
                Some(AppealableComment {
                    post_id: ContentId::from_bytes(&post_id).ok()?,
                })
            }))
        })
    }

    fn publish_on_appeal<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _comment_id: &'a ContentId,
        _directory: &'a dyn ws_core::KeyDirectory,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async { Ok(true) })
    }

    fn set_appeal<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _comment_id: &'a ContentId,
        _appeal: &'a str,
    ) -> LookupFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }

    fn comment_for_appeal<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _comment_id: &'a ContentId,
    ) -> LookupFuture<'a, Option<AppealCaseComment>> {
        Box::pin(async { Ok(None) })
    }
}

/// Records each post whose media a decision lists, on the decision's
/// connection.
struct Delisting;

impl MediaDelisting for Delisting {
    fn delist_post_media<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_id: &'a ContentId,
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            sqlx::query("INSERT INTO test_media.delisted (post_id) VALUES ($1)")
                .bind(&post_id.to_bytes()[..])
                .execute(conn)
                .await?;
            Ok(())
        })
    }
}

struct Standings;

impl AccountStanding for Standings {
    fn lock_standing<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<Standing>> {
        Box::pin(async move {
            for account in accounts {
                // Shared, as the real standing; an account deletion takes it
                // exclusively.
                sqlx::query("SELECT pg_advisory_xact_lock_shared(hashtext(encode($1, 'hex')))")
                    .bind(&account.as_bytes()[..])
                    .execute(&mut *conn)
                    .await?;
            }
            let deleted = self.deleted(conn, accounts).await?;
            Ok(accounts
                .iter()
                .map(|account| match deleted.contains(account) {
                    true => Standing::Deleted,
                    false => Standing::Active,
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
            .fetch_all(conn)
            .await?;
            Ok(rows
                .into_iter()
                .filter_map(|bytes| <[u8; 16]>::try_from(bytes).ok())
                .map(AccountId::from_bytes)
                .collect())
        })
    }
}

/// A stand-in key directory that is never called: the test's
/// `publish_on_appeal` ignores it, and no other path needs it.
struct KeyDir;

#[expect(
    clippy::unimplemented,
    reason = "the test's publish_on_appeal ignores the directory"
)]
impl ws_core::KeyDirectory for KeyDir {
    fn lock_device_key<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a KeyId,
    ) -> LookupFuture<'a, Option<ws_core::DeviceKeyRecord>> {
        unimplemented!()
    }
    fn device_keys<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [KeyId],
    ) -> LookupFuture<'a, Vec<(KeyId, ws_core::DeviceKeyRecord)>> {
        unimplemented!()
    }
    fn hub_clock<'a>(&'a self, _: &'a mut PgConnection) -> LookupFuture<'a, ws_protocol::UnixTime> {
        unimplemented!()
    }
    fn peek_hub_clock<'a>(
        &'a self,
        _: &'a mut PgConnection,
    ) -> LookupFuture<'a, ws_protocol::UnixTime> {
        unimplemented!()
    }
    fn hub_clock_at_least<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: ws_protocol::UnixTime,
    ) -> LookupFuture<'a, ws_protocol::UnixTime> {
        unimplemented!()
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

fn account(seed: u8) -> AccountId {
    AccountId::from_bytes([seed; 16])
}

fn post(seed: &str) -> ContentId {
    ContentId::of(seed.as_bytes())
}

struct Site {
    router: Router,
    pool: PgPool,
    state: AppState,
    registry: ModuleRegistry,
}

impl Site {
    async fn start(pool: PgPool) -> Self {
        let mut registry = ModuleRegistry::new();
        registry
            .register(Moderation::new())
            .unwrap_or_else(|err| panic!("{err}"));
        registry
            .migrate(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        sqlx::raw_sql(TEST_SCHEMA)
            .execute(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let state = AppState::new(pool.clone())
            .with_request_verifier(Accounts)
            .with_staff_verifier(Staff)
            .with_staff_log(Log)
            .with_published_posts(Posts)
            .with_published_comments(Comments)
            .with_media_delisting(Delisting)
            .with_account_standing(Standings)
            .with_key_directory(KeyDir);
        let (router, _) = registry.router().split_for_parts();
        Self {
            router: router.with_state(state.clone()),
            pool,
            state,
            registry,
        }
    }

    async fn publish(&self, post_id: ContentId, author: AccountId) {
        sqlx::query("INSERT INTO test_posts.posts (post_id, account) VALUES ($1, $2)")
            .bind(&post_id.to_bytes()[..])
            .bind(&author.as_bytes()[..])
            .execute(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    /// Publishes the comment `seed` of `writer` under `post_id`.
    async fn comment(&self, seed: &str, post_id: ContentId, writer: AccountId) -> ContentId {
        let comment_id = post(seed);
        sqlx::query(
            "INSERT INTO test_comments.comments (comment_id, post_id, account) VALUES ($1, $2, $3)",
        )
        .bind(&comment_id.to_bytes()[..])
        .bind(&post_id.to_bytes()[..])
        .bind(&writer.as_bytes()[..])
        .execute(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        comment_id
    }

    async fn send(
        &self,
        method: &str,
        path: &str,
        signature: &str,
        body: Vec<u8>,
    ) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(path)
            .header("whitespace-signature", signature)
            .header(header::CONTENT_TYPE, "application/json")
            .body(Body::from(body))
            .unwrap_or_else(|err| panic!("{err}"));
        let response = self
            .router
            .clone()
            .oneshot(request)
            .await
            .unwrap_or_else(|err| match err {});
        let status = response.status();
        let bytes = to_bytes(response.into_body(), usize::MAX)
            .await
            .unwrap_or_default();
        (
            status,
            serde_json::from_slice(&bytes).unwrap_or(Value::Null),
        )
    }

    async fn report(&self, by: AccountId, body: &Value) -> (StatusCode, Value) {
        let signature = format!("test {}", hex(by.as_bytes()));
        self.send(
            "POST",
            "/moderation/reports",
            &signature,
            body.to_string().into_bytes(),
        )
        .await
    }

    async fn complain(&self, by: AccountId, body: &Value) -> (StatusCode, Value) {
        let signature = format!("test {}", hex(by.as_bytes()));
        self.send(
            "POST",
            "/moderation/complaints",
            &signature,
            body.to_string().into_bytes(),
        )
        .await
    }

    async fn appeal(&self, by: AccountId, comment_id: &ContentId) -> (StatusCode, Value) {
        let signature = format!("test {}", hex(by.as_bytes()));
        let body = json!({"comment_id": comment_id.to_text()});
        self.send(
            "POST",
            "/moderation/appeals",
            &signature,
            body.to_string().into_bytes(),
        )
        .await
    }

    async fn staff_get(&self, path: &str, signature: &str) -> (StatusCode, Value) {
        self.send("GET", path, signature, Vec::new()).await
    }

    /// Every case of the queue, page by page.
    async fn queue(&self) -> Vec<Value> {
        let (mut cases, mut path) = (Vec::new(), "/moderation/cases".to_owned());
        loop {
            let (status, page) = self.staff_get(&path, "staff moderate").await;
            assert_eq!(status, StatusCode::OK, "{page}");
            cases.extend(page["cases"].as_array().cloned().unwrap_or_default());
            match page["next_cursor"].as_str() {
                Some(cursor) => path = format!("/moderation/cases?cursor={cursor}"),
                None => return cases,
            }
        }
    }

    async fn decide(&self, case_id: &str, signature: &str, body: &Value) -> (StatusCode, Value) {
        let path = format!("/moderation/cases/{case_id}/decision");
        self.send("POST", &path, signature, body.to_string().into_bytes())
            .await
    }

    /// The id of the first case of the queue.
    async fn first_case(&self) -> String {
        self.queue().await[0]["case_id"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }

    /// The payloads of the removal events of the outbox.
    async fn events(&self) -> Vec<Value> {
        sqlx::query_scalar(
            "SELECT payload FROM ws_core.events WHERE topic = 'moderation.post_removed' ORDER BY id",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
    }

    /// The case id and writer of each `moderation.comment_removed`, in the
    /// order published, each the whole payload and the one account the
    /// outbox records for it.
    async fn comment_removals(&self) -> Vec<(String, AccountId)> {
        let rows: Vec<(Value, Vec<String>)> = sqlx::query_as(
            "SELECT e.payload, array(SELECT encode(a.account, 'hex') FROM ws_core.event_accounts a
                                     WHERE a.event_id = e.id)
             FROM ws_core.events e WHERE e.topic = 'moderation.comment_removed' ORDER BY e.id",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        rows.into_iter()
            .map(|(payload, named)| {
                let writer = payload["writer"].as_str().unwrap_or_default();
                let case_id = payload["case_id"].as_str().unwrap_or_default();
                let expected = json!({"case_id": case_id, "writer": writer});
                assert_eq!(
                    (&payload, &named[..]),
                    (&expected, &[writer.to_owned()][..])
                );
                let account = unhex(writer).and_then(|b| b.try_into().ok());
                (
                    case_id.to_owned(),
                    AccountId::from_bytes(account.unwrap_or_default()),
                )
            })
            .collect()
    }

    /// The report id and reporter of each `moderation.report_decided`, in
    /// the order published, each the whole payload and the one account
    /// the outbox records for it.
    async fn notices(&self) -> Vec<(String, AccountId)> {
        let rows: Vec<(Value, Vec<String>)> = sqlx::query_as(
            "SELECT e.payload, array(SELECT encode(a.account, 'hex') FROM ws_core.event_accounts a
                                     WHERE a.event_id = e.id)
             FROM ws_core.events e WHERE e.topic = 'moderation.report_decided' ORDER BY e.id",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        rows.into_iter()
            .map(|(payload, named)| {
                let reporter = payload["reporter"].as_str().unwrap_or_default();
                let report = payload["report_id"].as_str().unwrap_or_default();
                let expected = json!({"report_id": report, "reporter": reporter});
                assert_eq!(
                    (&payload, &named[..]),
                    (&expected, &[reporter.to_owned()][..])
                );
                let account = unhex(reporter).and_then(|b| b.try_into().ok());
                (
                    report.to_owned(),
                    AccountId::from_bytes(account.unwrap_or_default()),
                )
            })
            .collect()
    }

    /// The complaint id and complainant of each
    /// `moderation.complaint_decided`, in the order published, each the
    /// whole payload and the one account the outbox records for erasure.
    async fn complaint_notices(&self) -> Vec<(String, AccountId)> {
        let rows: Vec<(Value, Vec<String>)> = sqlx::query_as(
            "SELECT e.payload, array(SELECT encode(a.account, 'hex') FROM ws_core.event_accounts a
                                     WHERE a.event_id = e.id)
             FROM ws_core.events e WHERE e.topic = 'moderation.complaint_decided' ORDER BY e.id",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        rows.into_iter()
            .map(|(payload, named)| {
                let complainant = payload["complainant"].as_str().unwrap_or_default();
                let complaint = payload["complaint_id"].as_str().unwrap_or_default();
                let expected = json!({"complaint_id": complaint, "complainant": complainant});
                assert_eq!(
                    (&payload, &named[..]),
                    (&expected, &[complainant.to_owned()][..])
                );
                let account = unhex(complainant).and_then(|b| b.try_into().ok());
                (
                    complaint.to_owned(),
                    AccountId::from_bytes(account.unwrap_or_default()),
                )
            })
            .collect()
    }

    /// The case that withholds `post_id`, if any.
    async fn withheld(&self, post_id: ContentId) -> Option<Vec<u8>> {
        sqlx::query_scalar("SELECT withheld_by FROM test_posts.posts WHERE post_id = $1")
            .bind(&post_id.to_bytes()[..])
            .fetch_one(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    /// The case that withholds the comment `comment_id`, if any.
    async fn comment_withheld(&self, comment_id: ContentId) -> Option<Vec<u8>> {
        sqlx::query_scalar("SELECT withheld_by FROM test_comments.comments WHERE comment_id = $1")
            .bind(&comment_id.to_bytes()[..])
            .fetch_one(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    /// The posts whose media decisions listed, in no particular order.
    async fn delisted(&self) -> Vec<Vec<u8>> {
        sqlx::query_scalar("SELECT post_id FROM test_media.delisted")
            .fetch_all(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    async fn logged(&self) -> Vec<(Vec<u8>, String, Vec<u8>)> {
        sqlx::query_as("SELECT actor, action, resource FROM test_staff.log ORDER BY seq")
            .fetch_all(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }
}

fn guideline(post_id: ContentId) -> Value {
    json!({"post_id": post_id.to_text(), "category": "spam", "ground": "guideline",
           "explanation": "Sells the same thing ten times a day."})
}

/// A report of the comment `comment_id` under `post_id`.
fn of_comment(mut body: Value, comment_id: ContentId) -> Value {
    body["comment_id"] = json!(comment_id.to_text());
    body
}

fn illegal(post_id: ContentId) -> Value {
    json!({"post_id": post_id.to_text(), "category": "hate", "ground": "illegal",
           "explanation": "Calls for violence against a group.", "good_faith": true,
           "name": "Rowan Reporter", "email": "rowan@example.org"})
}

#[sqlx::test(migrations = false)]
async fn reports_of_a_post_gather_in_one_open_case_and_a_reporter_converges(pool: PgPool) {
    let site = Site::start(pool).await;
    let (first, second) = (post("first"), post("second"));
    site.publish(first, account(1)).await;
    site.publish(second, account(1)).await;
    let (status, ada) = site.report(account(10), &guideline(first)).await;
    assert_eq!(status, StatusCode::CREATED, "{ada}");
    assert_eq!(
        ada.as_object()
            .map(|o| o.keys().cloned().collect::<Vec<_>>()),
        Some(vec!["received_at".to_owned(), "report_id".to_owned()])
    );
    let (status, bob) = site.report(account(11), &illegal(first)).await;
    assert_eq!(status, StatusCode::CREATED, "{bob}");
    assert_ne!(bob["report_id"], ada["report_id"]);
    // Ada again, with another body: her first report, unchanged.
    assert_eq!(
        site.report(account(10), &illegal(first)).await,
        (StatusCode::OK, ada.clone())
    );
    // Two reports of the second post at the same moment.
    let body = guideline(second);
    let (c, d) = tokio::join!(
        site.report(account(12), &body),
        site.report(account(13), &body),
    );
    assert_eq!((c.0, d.0), (StatusCode::CREATED, StatusCode::CREATED));
    let summary: Vec<(Value, Value, Value)> = site
        .queue()
        .await
        .into_iter()
        .map(|case| {
            (
                case["content"]["post_id"].clone(),
                case["report_count"].clone(),
                case["illegal"].clone(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            (json!(first.to_text()), json!(2), json!(true)),
            (json!(second.to_text()), json!(2), json!(false)),
        ]
    );
}

#[sqlx::test(migrations = false)]
async fn a_report_that_breaks_a_rule_is_refused_and_its_edges_pass(pool: PgPool) {
    let site = Site::start(pool).await;
    let published = post("published");
    site.publish(published, account(1)).await;
    let with = |change: Value| {
        let mut body = illegal(published);
        for (key, value) in change.as_object().into_iter().flatten() {
            match value {
                Value::Null => body.as_object_mut().map(|o| o.remove(key)),
                _ => body
                    .as_object_mut()
                    .map(|o| o.insert(key.clone(), value.clone())),
            };
        }
        body
    };
    let csam = json!({"category": "child_sexual_abuse", "name": null, "email": null});
    let guideline = json!({"ground": "guideline", "good_faith": null, "name": null, "email": null});
    // A label, the body, and the status, code and pointer of the answer.
    type Case<'a> = (&'a str, Value, StatusCode, Option<&'a str>, Option<&'a str>);
    let cases: Vec<Case> = vec![
        (
            "not an object",
            json!([1]),
            StatusCode::BAD_REQUEST,
            Some("malformed"),
            None,
        ),
        (
            "unknown member",
            with(json!({"extra": 1})),
            StatusCode::BAD_REQUEST,
            Some("malformed"),
            None,
        ),
        (
            "unknown category",
            with(json!({"category": "rude"})),
            StatusCode::BAD_REQUEST,
            Some("malformed"),
            None,
        ),
        (
            "post id not hex",
            with(json!({"post_id": "zz"})),
            StatusCode::BAD_REQUEST,
            Some("malformed"),
            None,
        ),
        (
            "comment id not hex",
            with(json!({"comment_id": "zz"})),
            StatusCode::BAD_REQUEST,
            Some("malformed"),
            None,
        ),
        (
            "post not published",
            with(json!({"post_id": post("never").to_text()})),
            StatusCode::NOT_FOUND,
            Some("post_not_found"),
            None,
        ),
        (
            "empty explanation",
            with(json!({"explanation": " \n "})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/explanation"),
        ),
        (
            "explanation of 2001",
            with(json!({"explanation": "a".repeat(2001)})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/explanation"),
        ),
        (
            "control character",
            with(json!({"explanation": "a\u{7}b"})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/explanation"),
        ),
        (
            "no good faith",
            with(json!({"good_faith": null})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/good_faith"),
        ),
        (
            "good faith false",
            with(json!({"good_faith": false})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/good_faith"),
        ),
        (
            "good faith on guideline",
            with(json!({"ground": "guideline", "name": null, "email": null})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/good_faith"),
        ),
        (
            "no name",
            with(json!({"name": null})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/name"),
        ),
        (
            "name of two lines",
            with(json!({"name": "Rowan\nReporter"})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/name"),
        ),
        (
            "name with a line separator",
            with(json!({"name": "Rowan\u{2028}Reporter"})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/name"),
        ),
        (
            "name of 201",
            with(json!({"name": "n".repeat(201)})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/name"),
        ),
        (
            "no email",
            with(json!({"email": null})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/email"),
        ),
        (
            "two at signs",
            with(json!({"email": "a@b@c"})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/email"),
        ),
        (
            "nothing after at",
            with(json!({"email": "a@"})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/email"),
        ),
        (
            "name on csam",
            with(json!({"category": "child_sexual_abuse"})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/name"),
        ),
        (
            "name on guideline",
            with(json!({"ground": "guideline", "good_faith": null})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/name"),
        ),
        (
            "explanation of 2000",
            with(json!({"explanation": "ä".repeat(2000)})),
            StatusCode::CREATED,
            None,
            None,
        ),
        (
            "csam without a name",
            with(csam),
            StatusCode::CREATED,
            None,
            None,
        ),
        (
            "guideline",
            with(guideline),
            StatusCode::CREATED,
            None,
            None,
        ),
    ];
    let mut seed = 20;
    for (label, body, status, code, pointer) in cases {
        seed += 1;
        let (got, answer) = site.report(account(seed), &body).await;
        assert_eq!(got, status, "{label}: {answer}");
        assert_eq!(answer["code"].as_str(), code, "{label}: {answer}");
        assert_eq!(answer["pointer"].as_str(), pointer, "{label}: {answer}");
    }
    sqlx::query("INSERT INTO test_identity.deleted (account) VALUES ($1)")
        .bind(&account(2).as_bytes()[..])
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let (got, answer) = site.report(account(2), &illegal(published)).await;
    assert_eq!(
        (got, &answer["code"]),
        (StatusCode::GONE, &json!("account_deleted"))
    );
}

#[sqlx::test(migrations = false)]
async fn the_queue_needs_moderate_puts_illegal_first_and_pages_oldest_first(pool: PgPool) {
    let site = Site::start(pool).await;
    let mut posts = Vec::new();
    for i in 0..52 {
        let id = post(&format!("post {i}"));
        site.publish(id, account(1)).await;
        let body = if i == 30 { illegal(id) } else { guideline(id) };
        let (status, answer) = site.report(account(10), &body).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
        posts.push(json!(id.to_text()));
    }
    let illegal_one = posts.remove(30);
    posts.insert(0, illegal_one);
    let queued: Vec<Value> = site
        .queue()
        .await
        .iter()
        .map(|case| case["content"]["post_id"].clone())
        .collect();
    assert_eq!(queued, posts);
    for (signature, status, code) in [
        ("staff none", StatusCode::FORBIDDEN, "missing_permission"),
        (
            &*format!("test {}", hex(account(10).as_bytes())),
            StatusCode::UNAUTHORIZED,
            "not_staff",
        ),
    ] {
        let (got, answer) = site.staff_get("/moderation/cases", signature).await;
        assert_eq!(
            (got, answer["code"].as_str()),
            (status, Some(code)),
            "{signature}"
        );
    }
    let (got, answer) = site
        .staff_get(
            "/moderation/cases?cursor=02ffffffffffffffff",
            "staff moderate",
        )
        .await;
    assert_eq!(
        (got, answer["code"].as_str()),
        (StatusCode::BAD_REQUEST, Some("invalid_cursor"))
    );
}

#[sqlx::test(migrations = false)]
async fn a_case_read_shows_the_notice_never_the_reporter_and_writes_the_log(pool: PgPool) {
    let site = Site::start(pool).await;
    let reported = post("reported");
    let (author, reporter) = (account(1), account(10));
    site.publish(reported, author).await;
    site.report(reporter, &illegal(reported)).await;
    site.report(account(11), &guideline(reported)).await;
    let case_id = site.queue().await[0]["case_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let path = format!("/moderation/cases/{case_id}");
    let comment_path = format!("{path}/comment");
    // Nobody but staff with `moderate` reads it or the comment it names,
    // and a refused read logs nothing.
    for read in [&path, &comment_path] {
        for (signature, status) in [
            ("staff none", StatusCode::FORBIDDEN),
            (
                &*format!("test {}", hex(reporter.as_bytes())),
                StatusCode::UNAUTHORIZED,
            ),
            (
                &*format!("test {}", hex(author.as_bytes())),
                StatusCode::UNAUTHORIZED,
            ),
        ] {
            assert_eq!(
                site.staff_get(read, signature).await.0,
                status,
                "{read} {signature}"
            );
        }
    }
    let unknown = format!("/moderation/cases/{}", hex(&[7; 16]));
    for (read, status, code) in [
        (unknown.clone(), StatusCode::NOT_FOUND, "case_not_found"),
        (
            format!("{unknown}/comment"),
            StatusCode::NOT_FOUND,
            "case_not_found",
        ),
        // A case of a post names no comment.
        (comment_path, StatusCode::NOT_FOUND, "comment_not_found"),
        (
            "/moderation/cases/07/comment".to_owned(),
            StatusCode::BAD_REQUEST,
            "malformed",
        ),
    ] {
        let (got, answer) = site.staff_get(&read, "staff moderate").await;
        assert_eq!(
            (got, answer["code"].as_str()),
            (status, Some(code)),
            "{read}"
        );
    }
    assert_eq!(site.logged().await, []);

    let (status, case) = site.staff_get(&path, "staff moderate").await;
    assert_eq!(status, StatusCode::OK, "{case}");
    assert_eq!(
        (&case["content"], &case["state"]),
        (
            &json!({"kind": "post", "author": hex(author.as_bytes()), "post_id": reported.to_text()}),
            &json!("open")
        )
    );
    let reports: Vec<Value> = case["reports"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|report| {
            json!([
                report["category"],
                report["ground"],
                report["explanation"],
                report["contact"]
            ])
        })
        .collect();
    assert_eq!(
        reports,
        [
            json!(["hate", "illegal", "Calls for violence against a group.",
                   {"name": "Rowan Reporter", "email": "rowan@example.org"}]),
            json!([
                "spam",
                "guideline",
                "Sells the same thing ten times a day.",
                null
            ]),
        ]
    );
    let text = case.to_string();
    for who in [reporter, account(11)] {
        assert!(!text.contains(&hex(who.as_bytes())), "{text}");
    }
    assert_eq!(
        site.logged().await,
        [(
            MODERATOR.to_vec(),
            "case_read".to_owned(),
            unhex(&case_id).unwrap_or_default()
        )]
    );
}

fn removal() -> Value {
    json!({"outcome": "removed", "ground": "illegal", "law": "Section 130 of the Criminal Code",
           "explanation": "The post calls for violence against a group."})
}

/// [`removal`] with the choice to delist the post's media.
fn delisting() -> Value {
    let mut body = removal();
    body["delist_media"] = json!(true);
    body
}

#[sqlx::test(migrations = false)]
async fn a_decision_closes_its_case_once_withholds_the_post_and_logs(pool: PgPool) {
    let site = Site::start(pool).await;
    let (reported, author) = (post("reported"), account(1));
    site.publish(reported, author).await;
    site.report(account(10), &illegal(reported)).await;
    let case_id = site.first_case().await;
    // Refused callers change nothing, also one the log refuses as revoked
    // after the request was accepted.
    for (signature, status) in [
        ("staff none", StatusCode::FORBIDDEN),
        ("staff revoked", StatusCode::UNAUTHORIZED),
        (
            &*format!("test {}", hex(author.as_bytes())),
            StatusCode::UNAUTHORIZED,
        ),
    ] {
        let (got, answer) = site.decide(&case_id, signature, &delisting()).await;
        assert_eq!(got, status, "{signature}: {answer}");
    }
    assert_eq!(site.queue().await.len(), 1);
    assert_eq!((site.events().await, site.logged().await), (vec![], vec![]));
    assert_eq!(site.withheld(reported).await, None);
    // A decision that does not commit lists nothing.
    assert_eq!(site.delisted().await, Vec::<Vec<u8>>::new());

    let (status, decided) = site.decide(&case_id, "staff moderate", &delisting()).await;
    assert_eq!(status, StatusCode::CREATED, "{decided}");
    let decided_at = decided["decided_at"].clone();
    assert!(decided_at.as_i64().is_some_and(|at| at > 0), "{decided}");
    assert_eq!(
        decided,
        json!({"outcome": "removed", "ground": "illegal",
               "law": "Section 130 of the Criminal Code", "rule": null, "delist_media": true,
               "withheld": true, "explanation": "The post calls for violence against a group.",
               "started_by": "report", "automated": false, "reach": "platform",
               "ends_at": null, "staff": hex(&MODERATOR), "decided_at": decided_at})
    );
    // The same decision again converges; any other is refused.
    let (status, again) = site.decide(&case_id, "staff moderate", &delisting()).await;
    assert_eq!((status, &again), (StatusCode::OK, &decided));
    let no_action = json!({"outcome": "no_action", "explanation": "Satire."});
    for (signature, body) in [
        ("staff moderate", &no_action),
        ("staff moderate", &removal()),
        ("staff second", &delisting()),
    ] {
        let (status, answer) = site.decide(&case_id, signature, body).await;
        assert_eq!(
            (status, answer["code"].as_str()),
            (StatusCode::CONFLICT, Some("case_closed")),
            "{signature}"
        );
    }
    assert!(site.queue().await.is_empty());
    // The decision listed the post's media on its own transaction, once.
    assert_eq!(site.delisted().await, [reported.to_bytes().to_vec()]);
    let (_, case) = site
        .staff_get(&format!("/moderation/cases/{case_id}"), "staff moderate")
        .await;
    assert_eq!(
        (&case["state"], &case["decision"]),
        (&json!("closed"), &decided)
    );
    let case_bytes = unhex(&case_id).unwrap_or_default();
    // The answer came after the post was withheld, so a report of it is
    // refused as of any post that is not published.
    assert_eq!(site.withheld(reported).await, Some(case_bytes.clone()));
    let (status, refused) = site.report(account(11), &guideline(reported)).await;
    assert_eq!(
        (status, refused["code"].as_str()),
        (StatusCode::NOT_FOUND, Some("post_not_found"))
    );
    assert_eq!(
        site.logged().await,
        [
            (
                MODERATOR.to_vec(),
                "case_decide".to_owned(),
                case_bytes.clone()
            ),
            (
                MODERATOR.to_vec(),
                "media_delist".to_owned(),
                case_bytes.clone()
            ),
            (MODERATOR.to_vec(), "case_read".to_owned(), case_bytes),
        ]
    );
    assert_eq!(
        site.events().await,
        [json!({"case_id": case_id, "post_id": reported.to_text(),
                "account": hex(author.as_bytes()), "delist_media": true})]
    );

    // A removal of a post that its author deleted after the report still
    // decides the case, but withholds, tells and lists nothing.
    let gone = post("gone");
    site.publish(gone, author).await;
    site.report(account(10), &illegal(gone)).await;
    let gone_case = site.first_case().await;
    sqlx::query("DELETE FROM test_posts.posts WHERE post_id = $1")
        .bind(&gone.to_bytes()[..])
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let (status, decided) = site
        .decide(&gone_case, "staff moderate", &delisting())
        .await;
    assert_eq!(
        (status, &decided["delist_media"], &decided["withheld"]),
        (StatusCode::CREATED, &json!(true), &json!(false)),
        "{decided}"
    );
    let logged: Vec<_> = site.logged().await.into_iter().skip(3).collect();
    assert_eq!(site.events().await.len(), 1);
    assert_eq!(site.delisted().await.len(), 1);
    assert_eq!(
        logged,
        [(
            MODERATOR.to_vec(),
            "case_decide".to_owned(),
            unhex(&gone_case).unwrap_or_default()
        )]
    );
}

#[sqlx::test(migrations = false)]
async fn a_decision_that_breaks_a_rule_is_refused_and_its_edges_pass(pool: PgPool) {
    let site = Site::start(pool).await;
    let with = |change: Value| {
        let mut body = removal();
        for (key, value) in change.as_object().into_iter().flatten() {
            match value {
                Value::Null => body.as_object_mut().map(|o| o.remove(key)),
                _ => body
                    .as_object_mut()
                    .map(|o| o.insert(key.clone(), value.clone())),
            };
        }
        body
    };
    let by_rule = json!({"ground": "guideline", "law": null, "rule": "spam"});
    let none = json!({"outcome": "no_action", "ground": null, "law": null});
    // A label, the body, and the status, code and pointer of the answer.
    type Case<'a> = (&'a str, Value, StatusCode, Option<&'a str>, Option<&'a str>);
    let invalid = StatusCode::UNPROCESSABLE_ENTITY;
    let cases: Vec<Case> = vec![
        (
            "unknown member",
            with(json!({"extra": 1})),
            StatusCode::BAD_REQUEST,
            Some("malformed"),
            None,
        ),
        (
            "unknown outcome",
            with(json!({"outcome": "ban"})),
            StatusCode::BAD_REQUEST,
            Some("malformed"),
            None,
        ),
        (
            "unknown rule",
            with(json!({"ground": "guideline", "law": null, "rule": "rude"})),
            StatusCode::BAD_REQUEST,
            Some("malformed"),
            None,
        ),
        (
            "empty explanation",
            with(json!({"explanation": " "})),
            invalid,
            Some("invalid_decision"),
            Some("/explanation"),
        ),
        (
            "explanation of 2001",
            with(json!({"explanation": "a".repeat(2001)})),
            invalid,
            Some("invalid_decision"),
            Some("/explanation"),
        ),
        (
            "no action with a ground",
            with(json!({"outcome": "no_action", "law": null})),
            invalid,
            Some("invalid_decision"),
            Some("/ground"),
        ),
        (
            "removal without a ground",
            with(json!({"ground": null})),
            invalid,
            Some("invalid_decision"),
            Some("/ground"),
        ),
        (
            "illegal without a law",
            with(json!({"law": null})),
            invalid,
            Some("invalid_decision"),
            Some("/law"),
        ),
        (
            "law of 201",
            with(json!({"law": "a".repeat(201)})),
            invalid,
            Some("invalid_decision"),
            Some("/law"),
        ),
        (
            "law on two lines",
            with(json!({"law": "a\nb"})),
            invalid,
            Some("invalid_decision"),
            Some("/law"),
        ),
        (
            "illegal with a rule",
            with(json!({"rule": "hate"})),
            invalid,
            Some("invalid_decision"),
            Some("/rule"),
        ),
        (
            "guideline with a law",
            with(json!({"ground": "guideline", "rule": "spam"})),
            invalid,
            Some("invalid_decision"),
            Some("/law"),
        ),
        (
            "guideline without a rule",
            with(json!({"ground": "guideline", "law": null})),
            invalid,
            Some("invalid_decision"),
            Some("/rule"),
        ),
        (
            "delist_media not a boolean",
            with(json!({"delist_media": "yes"})),
            StatusCode::BAD_REQUEST,
            Some("malformed"),
            None,
        ),
        (
            "guideline that delists media",
            with(json!({"ground": "guideline", "law": null, "rule": "spam", "delist_media": true})),
            invalid,
            Some("invalid_decision"),
            Some("/delist_media"),
        ),
        (
            "no action that delists media",
            with(
                json!({"outcome": "no_action", "ground": null, "law": null, "delist_media": true}),
            ),
            invalid,
            Some("invalid_decision"),
            Some("/delist_media"),
        ),
        (
            "unknown case",
            removal(),
            StatusCode::NOT_FOUND,
            Some("case_not_found"),
            None,
        ),
        (
            "explanation of 2000 and law of 200",
            with(json!({"explanation": "ä".repeat(2000), "law": "§".repeat(200)})),
            StatusCode::CREATED,
            None,
            None,
        ),
        ("guideline", with(by_rule), StatusCode::CREATED, None, None),
        (
            "illegal that delists media",
            delisting(),
            StatusCode::CREATED,
            None,
            None,
        ),
        ("no action", with(none), StatusCode::CREATED, None, None),
    ];
    for (i, (label, body, status, code, pointer)) in cases.into_iter().enumerate() {
        let reported = post(&format!("post {i}"));
        site.publish(reported, account(1)).await;
        site.report(account(10), &guideline(reported)).await;
        let case_id = match code {
            Some("case_not_found") => hex(&[7; 16]),
            _ => site.first_case().await,
        };
        let (got, answer) = site.decide(&case_id, "staff moderate", &body).await;
        assert_eq!(got, status, "{label}: {answer}");
        assert_eq!(answer["code"].as_str(), code, "{label}: {answer}");
        assert_eq!(answer["pointer"].as_str(), pointer, "{label}: {answer}");
        if status != StatusCode::CREATED {
            // Close the case, so the next case is first in the queue.
            let none = json!({"outcome": "no_action", "explanation": "Fine."});
            site.decide(&site.first_case().await, "staff moderate", &none)
                .await;
        }
    }
}

/// Waits until `n` backends of this test's database wait for a lock.
async fn lock_waiters(pool: &PgPool, n: i64) {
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

/// Both decisions start while the staff log is locked, so the first holds
/// its case row until the second asks for it.
#[sqlx::test(migrations = false)]
async fn two_decisions_of_a_case_at_once_leave_one(pool: PgPool) {
    let site = Site::start(pool).await;
    let reported = post("reported");
    site.publish(reported, account(1)).await;
    site.report(account(10), &illegal(reported)).await;
    let case_id = site.first_case().await;
    let (removed, no_action) = (
        removal(),
        json!({"outcome": "no_action", "explanation": "Satire."}),
    );
    let mut holder = site
        .pool
        .begin()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("LOCK TABLE test_staff.log IN EXCLUSIVE MODE")
        .execute(&mut *holder)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let release = async {
        lock_waiters(&site.pool, 2).await;
        holder.commit().await.unwrap_or_else(|err| panic!("{err}"));
    };
    let ((first, _), (second, _), ()) = tokio::join!(
        site.decide(&case_id, "staff moderate", &removed),
        site.decide(&case_id, "staff second", &no_action),
        release,
    );
    let mut statuses = [first, second];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::CREATED, StatusCode::CONFLICT]);
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM moderation.decisions")
        .fetch_one(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(rows, 1);
    assert_eq!(site.logged().await.len(), 1);
    let removal_stood = first == StatusCode::CREATED;
    assert_eq!(site.events().await.len(), usize::from(removal_stood));
}

/// A report of a post and a removal of its case at the same moment both
/// end, in either order, because both take the post before the case row.
/// The first to start waits on a lock held here, the reporter's standing
/// or the staff log, holding what it took before, until the second waits
/// too.
#[sqlx::test(migrations = false)]
async fn a_report_and_a_decision_of_its_case_at_once_both_end(pool: PgPool) {
    let site = Site::start(pool).await;
    let reporter = account(11);
    let (created, gone) = (StatusCode::CREATED, StatusCode::NOT_FOUND);
    for (report_first, expected) in [(true, [created, created]), (false, [gone, created])] {
        let reported = post(&format!("report first: {report_first}"));
        site.publish(reported, account(1)).await;
        site.report(account(10), &illegal(reported)).await;
        let case_id = site.first_case().await;
        let mut holder = site.pool.begin().await.unwrap_or_else(|e| panic!("{e}"));
        let hold = match report_first {
            true => sqlx::query("SELECT pg_advisory_xact_lock(hashtext(encode($1, 'hex')))")
                .bind(&reporter.as_bytes()[..]),
            false => sqlx::query("LOCK TABLE test_staff.log IN EXCLUSIVE MODE"),
        };
        hold.execute(&mut *holder)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        let report = async {
            if !report_first {
                lock_waiters(&site.pool, 1).await;
            }
            site.report(reporter, &guideline(reported)).await.0
        };
        let decision = async {
            if report_first {
                lock_waiters(&site.pool, 1).await;
            }
            site.decide(&case_id, "staff moderate", &removal()).await.0
        };
        let release = async {
            lock_waiters(&site.pool, 2).await;
            holder.commit().await.unwrap_or_else(|e| panic!("{e}"));
        };
        let (reported, decided, ()) = tokio::join!(report, decision, release);
        assert_eq!(
            [reported, decided],
            expected,
            "report first: {report_first}"
        );
    }
}

/// Every entry `by` reads at `/moderation/{list}`, page by page.
async fn own_list(site: &Site, by: AccountId, list: &str) -> Vec<Value> {
    let signature = format!("test {}", hex(by.as_bytes()));
    let (mut all, mut path) = (Vec::new(), format!("/moderation/{list}"));
    loop {
        let (status, page) = site.send("GET", &path, &signature, Vec::new()).await;
        assert_eq!(status, StatusCode::OK, "{page}");
        all.extend(page[list].as_array().cloned().unwrap_or_default());
        match page["next_cursor"].as_str() {
            Some(cursor) => path = format!("/moderation/{list}?cursor={cursor}"),
            None => return all,
        }
    }
}

/// Every statement `author` reads, page by page.
async fn statements(site: &Site, author: AccountId) -> Vec<Value> {
    own_list(site, author, "statements").await
}

#[sqlx::test(migrations = false)]
async fn an_author_reads_the_statement_of_each_removal_and_nothing_of_the_reports(pool: PgPool) {
    let site = Site::start(pool).await;
    let (author, reporter) = (account(1), account(10));
    let (removed, kept, gone) = (post("removed"), post("kept"), post("gone"));
    for post_id in [removed, kept, gone] {
        site.publish(post_id, author).await;
        site.report(reporter, &illegal(post_id)).await;
    }
    let mut cases = Vec::new();
    for _ in 0..3 {
        cases.push(site.first_case().await);
        let no_action = json!({"outcome": "no_action", "explanation": "Satire."});
        let body = match cases.len() {
            1 => delisting(),
            2 => no_action,
            _ => removal(),
        };
        if cases.len() == 3 {
            // The post is gone before the decision: it withholds nothing.
            sqlx::query("DELETE FROM test_posts.posts WHERE post_id = $1")
                .bind(&gone.to_bytes()[..])
                .execute(&site.pool)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
        }
        let (status, decided) = site
            .decide(&cases[cases.len() - 1], "staff moderate", &body)
            .await;
        assert_eq!(status, StatusCode::CREATED, "{decided}");
    }
    let (logged, events) = (site.logged().await, site.events().await);

    let read = statements(&site, author).await;
    let decided_at = read[0]["decided_at"].clone();
    assert_eq!(
        read,
        [json!({"case_id": cases[0],
                "content": {"kind": "post", "author": hex(author.as_bytes()),
                            "post_id": removed.to_text()},
                "outcome": "removed", "reach": "platform", "ends_at": null,
                "decided_at": decided_at, "started_by": "report", "automated": false,
                "ground": "illegal", "law": "Section 130 of the Criminal Code", "rule": null,
                "explanation": "The post calls for violence against a group.",
                "media_delisted": true, "complaint": possible(), "reversed_at": null})]
    );
    // Nothing of the reports or the moderator: no reporter, name, address,
    // report text or category.
    let text = read[0].to_string();
    for needle in [
        hex(reporter.as_bytes()),
        hex(&MODERATOR),
        "Rowan".to_owned(),
        "rowan@example.org".to_owned(),
        "Calls for".to_owned(),
        "hate".to_owned(),
    ] {
        assert!(!text.contains(&needle), "{needle} in {text}");
    }
    // Nobody else reads them, the reporter included, and reading writes
    // nothing.
    assert_eq!(statements(&site, reporter).await, Vec::<Value>::new());
    assert_eq!(statements(&site, account(2)).await, Vec::<Value>::new());
    assert_eq!((site.logged().await, site.events().await), (logged, events));

    // Newest first in pages, with decisions of the same second by case id.
    for seed in 0..50 {
        let post_id = post(&format!("more {seed}"));
        site.publish(post_id, author).await;
        site.report(reporter, &guideline(post_id)).await;
        let rule = json!({"outcome": "removed", "ground": "guideline", "rule": "spam",
                          "explanation": "The same advert again."});
        site.decide(&site.first_case().await, "staff moderate", &rule)
            .await;
    }
    let read = statements(&site, author).await;
    let order: Vec<(i64, String)> = read
        .iter()
        .map(|s| {
            (
                s["decided_at"].as_i64().unwrap_or_default(),
                s["case_id"].to_string(),
            )
        })
        .collect();
    let mut sorted = order.clone();
    sorted.sort_by(|a, b| b.cmp(a));
    sorted.dedup();
    assert_eq!((read.len(), &order), (51, &sorted));
    let signature = format!("test {}", hex(author.as_bytes()));
    let (status, refused) = site
        .send(
            "GET",
            "/moderation/statements?cursor=00",
            &signature,
            Vec::new(),
        )
        .await;
    assert_eq!(
        (status, refused["code"].as_str()),
        (StatusCode::BAD_REQUEST, Some("invalid_cursor"))
    );
}

#[sqlx::test(migrations = false)]
async fn a_reporter_reads_each_own_report_with_its_case_decision_and_nothing_else(pool: PgPool) {
    let site = Site::start(pool).await;
    let (author, ada, bob) = (account(1), account(10), account(11));
    let (reported, other) = (post("reported"), post("other"));
    site.publish(reported, author).await;
    site.publish(other, author).await;
    let (_, first) = site.report(ada, &illegal(reported)).await;
    let (_, bobs) = site.report(bob, &guideline(reported)).await;
    // Ada again while the case is open: still one report of hers.
    site.report(ada, &guideline(reported)).await;
    let mine = |received: &Value, post_id: ContentId, decision: Value| {
        json!({"report_id": received["report_id"], "received_at": received["received_at"],
               "post_id": post_id.to_text(), "decision": decision})
    };
    assert_eq!(
        own_list(&site, ada, "reports").await,
        [mine(&first, reported, Value::Null)]
    );
    let no_action = json!({"outcome": "no_action", "explanation": "Satire, not a call."});
    let case_a = site.first_case().await;
    site.decide(&case_a, "staff moderate", &no_action).await;
    // A report after the decision opens a new case, and so does one of
    // another post; each is decided on its own.
    let (_, second) = site.report(ada, &guideline(reported)).await;
    let case_b = site.first_case().await;
    let rule = json!({"outcome": "removed", "ground": "guideline", "rule": "spam",
                      "explanation": "You posted the same advert again."});
    site.decide(&case_b, "staff moderate", &rule).await;
    let (_, third) = site.report(ada, &illegal(other)).await;
    let (_, authors) = site.report(author, &guideline(other)).await;
    let case_c = site.first_case().await;
    site.decide(&case_c, "staff moderate", &delisting()).await;
    let (logged, events) = (site.logged().await, site.events().await);
    // Each decision tells each reporter of its case, once per report and
    // whatever the outcome, the author of the post as a reporter too; a
    // report in an earlier, closed case is not one of the later case.
    let report = |received: &Value| {
        received["report_id"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    let mut of_a = vec![(report(&first), ada), (report(&bobs), bob)];
    let mut of_c = vec![(report(&third), ada), (report(&authors), author)];
    of_a.sort();
    of_c.sort();
    let told = [of_a, vec![(report(&second), ada)], of_c].concat();
    assert_eq!(site.notices().await, told);

    // The order is the paging's, below: these may share a second.
    let by_id = |mut list: Vec<Value>| {
        list.sort_by_key(|r| r["report_id"].to_string());
        list
    };
    let read = by_id(own_list(&site, ada, "reports").await);
    assert!(read.iter().all(|r| r["decision"]["decided_at"].is_i64()));
    let decided_at = |of: &Value| {
        let entry = read.iter().find(|r| r["report_id"] == of["report_id"]);
        entry.map_or(Value::Null, |r| r["decision"]["decided_at"].clone())
    };
    let decided = |at: Value, outcome: &str, ground: Value| {
        json!({"decided_at": at, "outcome": outcome, "ground": ground,
               "automated": false, "complaint": possible(), "reversed_at": null,
               "replaced_by": null})
    };
    let expected = by_id(vec![
        mine(
            &third,
            other,
            decided(decided_at(&third), "removed", json!("illegal")),
        ),
        mine(
            &second,
            reported,
            decided(decided_at(&second), "removed", json!("guideline")),
        ),
        mine(
            &first,
            reported,
            decided(decided_at(&first), "no_action", Value::Null),
        ),
    ]);
    assert_eq!(read, expected);
    // Bob sees the decision of his case, on his own report alone.
    let no_action_at = decided_at(&first);
    assert_eq!(
        own_list(&site, bob, "reports").await,
        [mine(
            &bobs,
            reported,
            decided(no_action_at, "no_action", Value::Null)
        )]
    );
    // Nothing of the author, the other reports, the cases, the moderator,
    // the law, the rule, the explanations or the delisting, and nothing of
    // the reporter's own name and address.
    let text = serde_json::to_string(&read).unwrap_or_default();
    for needle in [
        hex(author.as_bytes()),
        bobs["report_id"].as_str().unwrap_or_default().to_owned(),
        case_a.clone(),
        case_b.clone(),
        case_c.clone(),
        hex(&MODERATOR),
        "Section 130".to_owned(),
        "spam".to_owned(),
        "Satire".to_owned(),
        "advert".to_owned(),
        "violence".to_owned(),
        "delist".to_owned(),
        "Rowan".to_owned(),
        "rowan@example.org".to_owned(),
    ] {
        assert!(!text.contains(&needle), "{needle} in {text}");
    }
    // The author reads only their own report, anyone else nothing, and
    // reading writes nothing.
    let authors_read = own_list(&site, author, "reports").await;
    assert_eq!(
        authors_read.iter().map(report).collect::<Vec<_>>(),
        [report(&authors)]
    );
    assert_eq!(
        own_list(&site, account(2), "reports").await,
        Vec::<Value>::new()
    );
    assert_eq!((site.logged().await, site.events().await), (logged, events));
    assert_eq!(site.notices().await, told);

    // Newest first in pages, with reports of the same second by report id.
    for seed in 0..50 {
        let post_id = post(&format!("more {seed}"));
        site.publish(post_id, author).await;
        site.report(ada, &guideline(post_id)).await;
    }
    let read = own_list(&site, ada, "reports").await;
    let order: Vec<(i64, String)> = read
        .iter()
        .map(|r| {
            (
                r["received_at"].as_i64().unwrap_or_default(),
                r["report_id"].to_string(),
            )
        })
        .collect();
    let mut sorted = order.clone();
    sorted.sort_by(|a, b| b.cmp(a));
    sorted.dedup();
    assert_eq!((read.len(), &order), (53, &sorted));
}

#[sqlx::test(migrations = false)]
async fn the_export_holds_own_reports_and_a_deletion_keeps_them_without_the_account(pool: PgPool) {
    let site = Site::start(pool).await;
    let reported = post("reported");
    let (ada, bob) = (account(10), account(11));
    site.publish(reported, account(1)).await;
    let (_, received) = site.report(ada, &illegal(reported)).await;
    site.report(bob, &guideline(reported)).await;
    let case_id = site.first_case().await;
    let no_action = json!({"outcome": "no_action", "explanation": "Satire."});
    site.decide(&case_id, "staff moderate", &no_action).await;
    let complaint = json!({"report_id": received["report_id"], "explanation": "It is not satire."});
    let (_, lodged) = site.complain(ada, &complaint).await;

    let exported = export(&site, ada).await;
    assert_eq!(
        exported,
        [
            json!({"kind": "report", "data": {
                "report_id": received["report_id"], "received_at": received["received_at"],
                "post_id": reported.to_text(), "category": "hate", "ground": "illegal",
                "explanation": "Calls for violence against a group.",
                "name": "Rowan Reporter", "email": "rowan@example.org"}}),
            json!({"kind": "complaint", "data": {
                "complaint_id": lodged["complaint_id"], "received_at": lodged["received_at"],
                "party": "reporter", "case_id": null, "report_id": received["report_id"],
                "explanation": "It is not satire.", "outcome": null, "reasons": null,
                "decided_at": null}}),
        ]
    );
    // Ada and Bob report another post, whose case is decided after the
    // deletion.
    let later = post("later");
    site.publish(later, account(1)).await;
    site.report(ada, &guideline(later)).await;
    let (_, bobs_later) = site.report(bob, &guideline(later)).await;

    let mut tx = site
        .pool
        .begin()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("INSERT INTO test_identity.deleted (account) VALUES ($1)")
        .bind(&ada.as_bytes()[..])
        .execute(&mut *tx)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    ws_core::erase_account(&mut tx, &ada)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    ws_core::Dispatcher::new(
        site.state.clone(),
        &site.registry,
        ws_core::DispatcherConfig::default(),
    )
    .unwrap_or_else(|err| panic!("{err}"))
    .run_until_idle()
    .await
    .unwrap_or_else(|err| panic!("{err}"));

    assert_eq!(export(&site, ada).await, Vec::<Value>::new());
    assert_eq!(own_list(&site, ada, "reports").await, Vec::<Value>::new());
    let linked: Vec<Option<Vec<u8>>> =
        sqlx::query_scalar("SELECT reporter FROM moderation.reports ORDER BY received_at, ground")
            .fetch_all(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(linked.iter().filter(|r| r.is_none()).count(), 2);
    // A decision after the deletion tells only the reporter who is left.
    let told = site.notices().await.len();
    site.decide(&site.first_case().await, "staff moderate", &no_action)
        .await;
    let later_report = bobs_later["report_id"].as_str().unwrap_or_default();
    assert_eq!(
        site.notices().await.split_off(told),
        [(later_report.to_owned(), bob)]
    );
    let complainants: Vec<Option<Vec<u8>>> =
        sqlx::query_scalar("SELECT complainant FROM moderation.complaints")
            .fetch_all(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(complainants, [None]);
    // A complaint of a deleted account publishes no event when decided.
    let adas_complaint = lodged["complaint_id"].as_str().unwrap_or_default();
    let (status, _) =
        decide_complaint(&site, adas_complaint, "staff moderate", "upheld", "Satire.").await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(
        site.complaint_notices().await,
        [],
        "a deleted complainant gets no event"
    );
    // A complaint after the deletion is refused, as a report is.
    let (status, refused) = site.complain(ada, &complaint).await;
    assert_eq!(
        (status, refused["code"].as_str()),
        (StatusCode::GONE, Some("account_deleted"))
    );
    // The case still holds both reports, the notice of the deleted
    // reporter and their complaint.
    let (_, case) = site
        .staff_get(&format!("/moderation/cases/{case_id}"), "staff moderate")
        .await;
    assert_eq!(case["reports"].as_array().map(Vec::len), Some(2));
    assert_eq!(case["reports"][0]["contact"]["email"], "rowan@example.org");
    assert_eq!(case["complaints"][0]["explanation"], "It is not satire.");
}

/// The records of the section `moderation` of `account`'s export.
async fn export(site: &Site, account: AccountId) -> Vec<Value> {
    let mut tx = site
        .pool
        .begin()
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
        &Standings,
        &site.registry.account_exports(),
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
    bundle
        .split(|&b| b == b'\n')
        .filter_map(|line| serde_json::from_slice::<Value>(line).ok())
        .filter(|line| line["type"] == "record")
        .map(|line| json!({"kind": line["kind"], "data": line["data"]}))
        .collect()
}

#[sqlx::test(migrations = false)]
async fn the_author_and_a_reporter_complain_about_their_own_decision_and_only_staff_see_it(
    pool: PgPool,
) {
    let site = Site::start(pool).await;
    let (author, ada, bob) = (account(1), account(10), account(11));
    let (removed, kept) = (post("removed"), post("kept"));
    site.publish(removed, author).await;
    site.publish(kept, author).await;
    let (_, adas) = site.report(ada, &illegal(removed)).await;
    let (_, bobs) = site.report(bob, &guideline(removed)).await;
    let (_, adas_kept) = site.report(ada, &guideline(kept)).await;
    let removed_case = site.first_case().await;
    site.decide(&removed_case, "staff moderate", &removal())
        .await;
    let kept_case = site.first_case().await;
    let no_action = json!({"outcome": "no_action", "explanation": "Satire."});
    site.decide(&kept_case, "staff moderate", &no_action).await;
    let logged = site.logged().await;
    let by_case = |case_id: &str| json!({"case_id": case_id, "explanation": "I disagree."});
    let by_report =
        |report: &Value| json!({"report_id": report["report_id"], "explanation": "Wrong."});

    // Nobody complains about a decision that is not theirs, and a guess
    // learns nothing: every such id is refused alike.
    for (label, by, body) in [
        ("a stranger", account(2), by_case(&removed_case)),
        ("a reporter with the case id", ada, by_case(&removed_case)),
        ("the author with a report id", author, by_report(&adas)),
        ("another reporter's report", bob, by_report(&adas)),
        (
            "a decision that withheld nothing",
            author,
            by_case(&kept_case),
        ),
        ("an unknown case", author, by_case(&"00".repeat(16))),
    ] {
        let (status, refused) = site.complain(by, &body).await;
        assert_eq!(
            (status, &refused["code"], &refused["detail"]),
            (
                StatusCode::NOT_FOUND,
                &json!("decision_not_found"),
                &json!("No decision with this id is yours to complain about.")
            ),
            "{label}"
        );
    }
    let both = json!({"case_id": removed_case, "report_id": adas["report_id"], "explanation": "x"});
    let blank = json!({"report_id": adas_kept["report_id"], "explanation": "   "});
    for (body, status, code) in [
        (both, StatusCode::BAD_REQUEST, "malformed"),
        (blank, StatusCode::UNPROCESSABLE_ENTITY, "invalid_complaint"),
    ] {
        let (got, refused) = site.complain(ada, &body).await;
        assert_eq!((got, refused["code"].as_str()), (status, Some(code)));
    }

    // A reporter complains about a removal; the author is not told.
    let (status, bobs_complaint) = site.complain(bob, &by_report(&bobs)).await;
    assert_eq!(status, StatusCode::CREATED, "{bobs_complaint}");
    let statement = &statements(&site, author).await[0];
    assert_eq!(statement["complaint"], possible());
    // The author complains, and again with other words: the first stands.
    let (status, authors) = site.complain(author, &by_case(&removed_case)).await;
    assert_eq!(status, StatusCode::CREATED, "{authors}");
    assert_eq!(
        authors
            .as_object()
            .map(|o| o.keys().cloned().collect::<Vec<_>>()),
        Some(vec!["complaint_id".to_owned(), "received_at".to_owned()])
    );
    let again = json!({"case_id": removed_case, "explanation": "Still wrong."});
    assert_eq!(
        site.complain(author, &again).await,
        (StatusCode::OK, authors.clone())
    );
    // A reporter complains about no action.
    let (status, adas_complaint) = site.complain(ada, &by_report(&adas_kept)).await;
    assert_eq!(status, StatusCode::CREATED, "{adas_complaint}");
    // Lodging writes nothing to the staff log.
    assert_eq!(site.logged().await, logged);

    let lodged = |answer: &Value| {
        json!({"state": "lodged", "complaint_id": answer["complaint_id"],
               "lodged_at": answer["received_at"]})
    };
    let complaint_of = |list: &[Value], report: &Value| {
        let entry = list.iter().find(|r| r["report_id"] == report["report_id"]);
        entry.map_or(Value::Null, |r| r["decision"]["complaint"].clone())
    };
    // Each reads their own complaint, and nobody reads another's.
    assert_eq!(
        statements(&site, author).await[0]["complaint"],
        lodged(&authors)
    );
    let bobs_list = own_list(&site, bob, "reports").await;
    assert_eq!(complaint_of(&bobs_list, &bobs), lodged(&bobs_complaint));
    let adas_list = own_list(&site, ada, "reports").await;
    assert_eq!(
        complaint_of(&adas_list, &adas_kept),
        lodged(&adas_complaint)
    );
    assert_eq!(complaint_of(&adas_list, &adas), possible());

    // Staff see the complaints of the case: party, time and text, no account.
    let path = format!("/moderation/cases/{removed_case}");
    let (_, case) = site.staff_get(&path, "staff moderate").await;
    let mut complaints = case["complaints"].as_array().cloned().unwrap_or_default();
    complaints.sort_by_key(|c| c["party"].to_string());
    assert_eq!(
        complaints,
        [
            json!({"complaint_id": authors["complaint_id"], "party": "author",
                   "received_at": authors["received_at"], "explanation": "I disagree.",
                   "decision": null}),
            json!({"complaint_id": bobs_complaint["complaint_id"], "party": "reporter",
                   "received_at": bobs_complaint["received_at"], "explanation": "Wrong.",
                   "decision": null}),
        ]
    );
}

/// Every open complaint a moderator lists, page by page.
async fn open_complaints(site: &Site) -> Vec<Value> {
    let (mut all, mut path) = (Vec::new(), "/moderation/complaints".to_owned());
    loop {
        let (status, page) = site.staff_get(&path, "staff moderate").await;
        assert_eq!(status, StatusCode::OK, "{page}");
        all.extend(page["complaints"].as_array().cloned().unwrap_or_default());
        match page["next_cursor"].as_str() {
            Some(cursor) => path = format!("/moderation/complaints?cursor={cursor}"),
            None => return all,
        }
    }
}

/// Sends a moderator's decision of the complaint `complaint`.
async fn decide_complaint(
    site: &Site,
    complaint: &str,
    signature: &str,
    outcome: &str,
    reasons: &str,
) -> (StatusCode, Value) {
    let body = json!({"outcome": outcome, "reasons": reasons});
    send_complaint_decision(site, complaint, signature, &body).await
}

/// Sends `body` as a decision of the complaint `complaint`.
async fn send_complaint_decision(
    site: &Site,
    complaint: &str,
    signature: &str,
    body: &Value,
) -> (StatusCode, Value) {
    let path = format!("/moderation/complaints/{complaint}/decision");
    site.send("POST", &path, signature, body.to_string().into_bytes())
        .await
}

/// A reversal of a reporter's complaint against no action, which removes
/// the post with [`delisting`].
fn reversal_removing() -> Value {
    let mut removal = delisting();
    removal.as_object_mut().map(|o| o.remove("outcome"));
    json!({"outcome": "reversed", "reasons": "It is a call, not satire.", "removal": removal})
}

/// The decision of `report` in the list `by` reads.
async fn decision_read(site: &Site, by: AccountId, report: &Value) -> Value {
    let list = own_list(site, by, "reports").await;
    let entry = list.iter().find(|r| r["report_id"] == report["report_id"]);
    entry.map_or(Value::Null, |r| r["decision"].clone())
}

#[sqlx::test(migrations = false)]
async fn a_moderator_decides_a_complaint_once_and_a_reversal_serves_the_post_again(pool: PgPool) {
    let site = Site::start(pool).await;
    let (author, ada) = (account(1), account(10));
    let (reversed, upheld) = (post("reversed"), post("upheld"));
    site.publish(reversed, author).await;
    site.publish(upheld, author).await;
    let (_, adas) = site.report(ada, &illegal(reversed)).await;
    let (_, adas_upheld) = site.report(ada, &guideline(upheld)).await;
    let reversed_case = site.first_case().await;
    site.decide(&reversed_case, "staff moderate", &delisting())
        .await;
    let upheld_case = site.first_case().await;
    site.decide(&upheld_case, "staff moderate", &removal())
        .await;
    let by_case = |case_id: &str| json!({"case_id": case_id, "explanation": "I disagree."});
    let (_, to_reverse) = site.complain(author, &by_case(&reversed_case)).await;
    let (_, to_uphold) = site.complain(author, &by_case(&upheld_case)).await;
    let by_report = json!({"report_id": adas["report_id"], "explanation": "Too mild."});
    let (_, reporters) = site.complain(ada, &by_report).await;
    let id = |answer: &Value| {
        answer["complaint_id"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };

    // Staff with `moderate` list the open complaints, oldest first,
    // without their text or an account.
    let listed = open_complaints(&site).await;
    let summary = |answer: &Value, case_id: &str, party: &str| {
        json!({"complaint_id": answer["complaint_id"], "case_id": case_id, "party": party,
               "received_at": answer["received_at"]})
    };
    assert_eq!(
        listed,
        [
            summary(&to_reverse, &reversed_case, "author"),
            summary(&to_uphold, &upheld_case, "author"),
            summary(&reporters, &reversed_case, "reporter"),
        ]
    );
    let logged = site.logged().await;
    // Refusals change nothing.
    let account_signature = format!("test {}", hex(author.as_bytes()));
    for signature in ["staff none", &account_signature] {
        let (status, _) = site.staff_get("/moderation/complaints", signature).await;
        assert!(status.is_client_error(), "{signature}: {status}");
    }
    for (label, complaint, signature, outcome, reasons, status, code) in [
        (
            "without moderate",
            id(&to_reverse),
            "staff none",
            "reversed",
            "Fine.",
            403,
            "missing_permission",
        ),
        (
            "an account",
            id(&to_reverse),
            &*account_signature,
            "reversed",
            "Fine.",
            401,
            "not_staff",
        ),
        (
            "unknown",
            "00".repeat(16),
            "staff moderate",
            "upheld",
            "Fine.",
            404,
            "complaint_not_found",
        ),
        (
            "malformed id",
            "zz".to_owned(),
            "staff moderate",
            "upheld",
            "Fine.",
            400,
            "malformed",
        ),
        (
            "blank reasons",
            id(&to_reverse),
            "staff moderate",
            "upheld",
            " \n",
            422,
            "invalid_decision",
        ),
        (
            "a reporter's reversal",
            id(&reporters),
            "staff moderate",
            "reversed",
            "Fine.",
            422,
            "reversal_not_built",
        ),
    ] {
        let (got, answer) = decide_complaint(&site, &complaint, signature, outcome, reasons).await;
        assert_eq!(
            (got.as_u16(), answer["code"].as_str()),
            (status, Some(code)),
            "{label}: {answer}"
        );
    }
    assert_eq!(open_complaints(&site).await, listed);
    assert_eq!(site.logged().await, logged);
    assert!(site.withheld(reversed).await.is_some());
    assert_eq!(
        site.complaint_notices().await,
        [],
        "a refused decision publishes none"
    );

    // Upheld by another moderator: the post stays withheld.
    let uphold = |signature, outcome, reasons| {
        let complaint = id(&to_uphold);
        let site = &site;
        async move { decide_complaint(site, &complaint, signature, outcome, reasons).await }
    };
    let (status, decided) = uphold("staff second", "upheld", "The post is spam.").await;
    assert_eq!(status, StatusCode::CREATED, "{decided}");
    let upheld_at = decided["decided_at"].clone();
    assert_eq!(
        decided,
        json!({"outcome": "upheld", "reasons": "The post is spam.", "staff": hex(&SECOND),
               "same_moderator": false, "decided_at": upheld_at, "removal_case_id": null})
    );
    let again = uphold("staff second", "upheld", "The post is spam.").await;
    assert_eq!(again, (StatusCode::OK, decided.clone()));
    for (signature, outcome, reasons) in [
        ("staff second", "reversed", "The post is spam."),
        ("staff second", "upheld", "Spam."),
        ("staff moderate", "upheld", "The post is spam."),
    ] {
        let (status, answer) = uphold(signature, outcome, reasons).await;
        assert_eq!(
            (status, answer["code"].as_str()),
            (StatusCode::CONFLICT, Some("complaint_decided")),
            "{signature} {outcome} {reasons}"
        );
    }
    let upheld_bytes = unhex(&upheld_case).unwrap_or_default();
    assert_eq!(site.withheld(upheld).await, Some(upheld_bytes.clone()));
    assert_eq!(
        site.complaint_notices().await,
        [(id(&to_uphold), author)],
        "upheld publishes one, repeat publishes no second"
    );

    // Reversed by the moderator of the first decision, which the hub
    // allows and records: the post is no longer withheld, and its media
    // stays delisted.
    let reverse = || {
        let complaint = id(&to_reverse);
        let site = &site;
        async move {
            let reasons = "It quotes to criticise.";
            decide_complaint(site, &complaint, "staff moderate", "reversed", reasons).await
        }
    };
    let (status, decided) = reverse().await;
    assert_eq!(status, StatusCode::CREATED, "{decided}");
    assert_eq!(decided["same_moderator"], true);
    let reversed_at = decided["decided_at"].clone();
    assert_eq!(reverse().await, (StatusCode::OK, decided.clone()));
    assert_eq!(site.withheld(reversed).await, None);
    assert_eq!(site.delisted().await, [reversed.to_bytes().to_vec()]);
    let reversed_bytes = unhex(&reversed_case).unwrap_or_default();
    let mut log = site.logged().await;
    assert_eq!(
        log.split_off(logged.len()),
        [
            (SECOND.to_vec(), "complaint_decide".to_owned(), upheld_bytes),
            (
                MODERATOR.to_vec(),
                "complaint_decide".to_owned(),
                reversed_bytes
            ),
        ]
    );
    assert_eq!(
        site.complaint_notices().await,
        [(id(&to_uphold), author), (id(&to_reverse), author)],
        "reversed publishes one, repeat publishes no second"
    );
    // The reporter's complaint stays open; the decided ones leave the list.
    assert_eq!(open_complaints(&site).await, [listed[2].clone()]);

    // The author reads each outcome with its reasons, that the removal was
    // reversed and that the media stays delisted.
    let decided_complaint = |answer: &Value, outcome: &str, at: &Value, reasons: &str| {
        json!({"state": "decided", "complaint_id": answer["complaint_id"],
               "lodged_at": answer["received_at"], "outcome": outcome, "decided_at": at,
               "reasons": reasons})
    };
    let mut read: Vec<[Value; 4]> = statements(&site, author)
        .await
        .into_iter()
        .map(|s| ["case_id", "media_delisted", "complaint", "reversed_at"].map(|m| s[m].clone()))
        .collect();
    read.sort_by_key(|entry| entry[0].to_string());
    let mut expected = vec![
        [
            json!(reversed_case),
            json!(true),
            decided_complaint(
                &to_reverse,
                "reversed",
                &reversed_at,
                "It quotes to criticise.",
            ),
            reversed_at.clone(),
        ],
        [
            json!(upheld_case),
            json!(false),
            decided_complaint(&to_uphold, "upheld", &upheld_at, "The post is spam."),
            Value::Null,
        ],
    ];
    expected.sort_by_key(|entry| entry[0].to_string());
    assert_eq!(read, expected);
    // The reporter reads that the decision was reversed, and no word of who
    // complained; their own complaint is still open.
    let adas_list = own_list(&site, ada, "reports").await;
    let decision_of = |report: &Value| {
        let entry = adas_list
            .iter()
            .find(|r| r["report_id"] == report["report_id"]);
        entry.map_or(Value::Null, |r| r["decision"].clone())
    };
    assert_eq!(
        decision_of(&adas),
        json!({"decided_at": decision_of(&adas)["decided_at"], "outcome": "removed",
               "ground": "illegal", "automated": false, "reversed_at": reversed_at,
               "replaced_by": null, "complaint": {"state": "lodged", "complaint_id": reporters["complaint_id"],
                             "lodged_at": reporters["received_at"]}})
    );
    assert_eq!(decision_of(&adas_upheld)["reversed_at"], Value::Null);
    // Staff see each complaint's decision in the case, which keeps its own.
    let path = format!("/moderation/cases/{reversed_case}");
    let (_, case) = site.staff_get(&path, "staff moderate").await;
    assert_eq!(case["decision"]["outcome"], "removed");
    assert_eq!(case["complaints"][0]["decision"], decided);
    assert_eq!(case["complaints"][1]["decision"], Value::Null);
    // The export gives the author the outcome and the reasons.
    let exported = export(&site, author).await;
    let reversal = exported
        .iter()
        .find(|r| r["data"]["complaint_id"] == to_reverse["complaint_id"])
        .map(|r| ["outcome", "reasons", "decided_at"].map(|m| r["data"][m].clone()));
    assert_eq!(
        reversal,
        Some([
            json!("reversed"),
            json!("It quotes to criticise."),
            reversed_at
        ])
    );
    // The post that is back can be reported again, which opens a new case.
    let (status, _) = site.report(account(11), &guideline(reversed)).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(
        site.queue().await[0]["content"]["post_id"],
        reversed.to_text()
    );
}

#[sqlx::test(migrations = false)]
async fn a_reversal_of_a_reporters_complaint_against_no_action_removes_the_post(pool: PgPool) {
    let site = Site::start(pool).await;
    let (author, ada, bob, carol) = (account(1), account(10), account(11), account(12));
    let kept = post("kept");
    site.publish(kept, author).await;
    let (_, adas) = site.report(ada, &illegal(kept)).await;
    let (_, bobs) = site.report(bob, &guideline(kept)).await;
    let (_, carols) = site.report(carol, &guideline(kept)).await;
    let no_action_case = site.first_case().await;
    let no_action = json!({"outcome": "no_action", "explanation": "Satire."});
    site.decide(&no_action_case, "staff moderate", &no_action)
        .await;
    let by_report =
        |report: &Value| json!({"report_id": report["report_id"], "explanation": "No."});
    let (_, adas_complaint) = site.complain(ada, &by_report(&adas)).await;
    let (_, bobs_complaint) = site.complain(bob, &by_report(&bobs)).await;
    let (_, carols_complaint) = site.complain(carol, &by_report(&carols)).await;
    let id = |answer: &Value| {
        answer["complaint_id"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    let (logged, listed) = (site.logged().await, open_complaints(&site).await);

    // A reversal without its removal, or with a removal that breaks a rule,
    // and a removal on an upheld complaint are refused and change nothing.
    let mut bad_law = reversal_removing();
    bad_law["removal"]["law"] = json!("");
    let mut upheld = reversal_removing();
    upheld["outcome"] = json!("upheld");
    for (label, body, pointer) in [
        (
            "no removal",
            json!({"outcome": "reversed", "reasons": "Yes."}),
            "/removal",
        ),
        ("an empty law", bad_law, "/removal/law"),
        ("upheld with a removal", upheld, "/removal"),
    ] {
        let (status, answer) =
            send_complaint_decision(&site, &id(&adas_complaint), "staff second", &body).await;
        assert_eq!(
            (status, &answer["code"], &answer["pointer"]),
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                &json!("invalid_decision"),
                &json!(pointer)
            ),
            "{label}"
        );
    }
    assert_eq!(site.withheld(kept).await, None);
    assert_eq!(
        (site.logged().await, open_complaints(&site).await),
        (logged.clone(), listed)
    );

    // The reversal removes the post as a case's removal does, on a new
    // case; the same decision again answers the first and removes nothing
    // twice, and another removal is refused.
    let reverse = |body: Value| {
        let (site, complaint) = (&site, id(&adas_complaint));
        async move { send_complaint_decision(site, &complaint, "staff second", &body).await }
    };
    let (status, decided) = reverse(reversal_removing()).await;
    assert_eq!(status, StatusCode::CREATED, "{decided}");
    let removal_case = decided["removal_case_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert_eq!(
        reverse(reversal_removing()).await,
        (StatusCode::OK, decided.clone())
    );
    let mut other = reversal_removing();
    other["removal"]["explanation"] = json!("Other words.");
    assert_eq!(reverse(other).await.0, StatusCode::CONFLICT);
    let removal_bytes = unhex(&removal_case).unwrap_or_default();
    assert_eq!(site.withheld(kept).await, Some(removal_bytes.clone()));
    assert_eq!(site.delisted().await, [kept.to_bytes().to_vec()]);
    let events = site.events().await;
    assert_eq!(
        (
            events.len(),
            &events[0]["case_id"],
            &events[0]["delist_media"]
        ),
        (1, &json!(removal_case), &json!(true))
    );
    let no_action_bytes = unhex(&no_action_case).unwrap_or_default();
    let mut log = site.logged().await;
    let entry = |action: &str, case: &[u8]| (SECOND.to_vec(), action.to_owned(), case.to_vec());
    assert_eq!(
        log.split_off(logged.len()),
        [
            entry("case_decide", &removal_bytes),
            entry("media_delist", &removal_bytes),
            entry("complaint_decide", &no_action_bytes),
        ]
    );

    // The author reads the removal's statement and can complain about it.
    let statement = &statements(&site, author).await[0];
    assert_eq!(
        ["case_id", "ground", "law", "explanation", "complaint"].map(|m| statement[m].clone()),
        [
            json!(removal_case),
            json!("illegal"),
            json!("Section 130 of the Criminal Code"),
            json!("The post calls for violence against a group."),
            possible(),
        ]
    );
    let (status, authors) = site
        .complain(
            author,
            &json!({"case_id": removal_case, "explanation": "Satire."}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{authors}");

    // Ada reads her complaint reversed, and both reporters read the
    // decision reversed with the removal in its place, and nothing of who
    // complained.
    let reversed_at = decided["decided_at"].clone();
    let removed_at = statement["decided_at"].clone();
    let adas_read = decision_read(&site, ada, &adas).await;
    let bobs_read = decision_read(&site, bob, &bobs).await;
    let in_place = json!({"outcome": "removed", "ground": "illegal",
                          "decided_at": removed_at, "reversed_at": null});
    for (label, decision, complaint) in [
        (
            "ada",
            &adas_read,
            json!({"state": "decided", "complaint_id": adas_complaint["complaint_id"],
                                   "lodged_at": adas_complaint["received_at"], "outcome": "reversed",
                                   "decided_at": reversed_at, "reasons": "It is a call, not satire."}),
        ),
        (
            "bob",
            &bobs_read,
            json!({"state": "lodged", "complaint_id": bobs_complaint["complaint_id"],
                                   "lodged_at": bobs_complaint["received_at"]}),
        ),
    ] {
        assert_eq!(
            ["outcome", "complaint", "reversed_at", "replaced_by"].map(|m| decision[m].clone()),
            [
                json!("no_action"),
                complaint,
                reversed_at.clone(),
                in_place.clone()
            ],
            "{label}"
        );
    }
    let text = bobs_read.to_string();
    for needle in [
        id(&adas_complaint),
        "not satire".to_owned(),
        removal_case.clone(),
    ] {
        assert!(!text.contains(&needle), "{needle} in {text}");
    }

    // Bob's complaint, still open, is reversed on its own: the post is
    // removed already, so it names no removal and makes none.
    let bobs_id = id(&bobs_complaint);
    let (status, refused) =
        send_complaint_decision(&site, &bobs_id, "staff moderate", &reversal_removing()).await;
    assert_eq!(
        (status, refused["pointer"].as_str()),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("/removal"))
    );
    let (status, bobs_decided) =
        decide_complaint(&site, &bobs_id, "staff moderate", "reversed", "Agreed.").await;
    assert_eq!(
        (status, &bobs_decided["removal_case_id"]),
        (StatusCode::CREATED, &Value::Null)
    );
    // A removal sent to the decided complaint answers as any other
    // decision of it.
    let (status, _) =
        send_complaint_decision(&site, &bobs_id, "staff moderate", &reversal_removing()).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(site.events().await.len(), 1);
    let (_, case) = site
        .staff_get(
            &format!("/moderation/cases/{no_action_case}"),
            "staff moderate",
        )
        .await;
    assert_eq!(case["complaints"][0]["decision"], decided);

    // The author's complaint reverses the removal: the post is served
    // again, and the reporters read that the removal was reversed too.
    let (status, _) = decide_complaint(
        &site,
        &id(&authors),
        "staff moderate",
        "reversed",
        "Satire.",
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(site.withheld(kept).await, None);
    let replaced = decision_read(&site, bob, &bobs).await["replaced_by"].clone();
    assert!(replaced["reversed_at"].is_i64(), "{replaced}");

    // Carol's complaint against the same decision can no longer be
    // reversed: a second removal on that decision is not built.
    let events = site.events().await.len();
    let (status, refused) = decide_complaint(
        &site,
        &id(&carols_complaint),
        "staff moderate",
        "reversed",
        "Agreed.",
    )
    .await;
    assert_eq!(
        (status, &refused["code"]),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            &json!("reversal_not_built")
        )
    );
    assert_eq!(
        (site.withheld(kept).await, site.events().await.len()),
        (None, events)
    );
}

#[sqlx::test(migrations = false)]
async fn a_reversal_removes_the_post_once_whatever_became_of_it_meanwhile(pool: PgPool) {
    let site = Site::start(pool).await;
    let (author, ada, carol) = (account(1), account(10), account(12));
    let no_action = json!({"outcome": "no_action", "explanation": "Satire."});
    for meanwhile in [
        "reported again",
        "removed by a later case",
        "deleted by its author",
    ] {
        let post_id = post(meanwhile);
        site.publish(post_id, author).await;
        let (_, adas) = site.report(ada, &guideline(post_id)).await;
        site.decide(&site.first_case().await, "staff moderate", &no_action)
            .await;
        let body = json!({"report_id": adas["report_id"], "explanation": "No."});
        let (_, complaint) = site.complain(ada, &body).await;
        let (_, carols) = site.report(carol, &guideline(post_id)).await;
        let open_case = site.queue().await.first().map(|c| c["case_id"].clone());
        let complaint = complaint["complaint_id"].as_str().unwrap_or_default();
        let later = open_case.clone().unwrap_or_default();
        let later = later.as_str().unwrap_or_default();
        match meanwhile {
            "removed by a later case" => {
                // While the later removal stands, the reversal is refused
                // and changes nothing; once the author's complaint reversed
                // that removal, the same request removes the post.
                site.decide(later, "staff moderate", &removal()).await;
                let logged = site.logged().await;
                let (status, refused) =
                    send_complaint_decision(&site, complaint, "staff second", &reversal_removing())
                        .await;
                assert_eq!(
                    (status, &refused["code"]),
                    (
                        StatusCode::UNPROCESSABLE_ENTITY,
                        &json!("reversal_not_built")
                    )
                );
                let adas_read = decision_read(&site, ada, &adas).await;
                assert_eq!(
                    (
                        site.withheld(post_id).await,
                        site.logged().await,
                        adas_read["complaint"]["state"].clone(),
                        adas_read["replaced_by"].clone(),
                    ),
                    (unhex(later), logged, json!("lodged"), Value::Null)
                );
                let body = json!({"case_id": later, "explanation": "Satire."});
                let (_, authors) = site.complain(author, &body).await;
                let authors = authors["complaint_id"].as_str().unwrap_or_default();
                decide_complaint(&site, authors, "staff moderate", "reversed", "Satire.").await;
            }
            "deleted by its author" => {
                sqlx::query("DELETE FROM test_posts.posts WHERE post_id = $1")
                    .bind(&post_id.to_bytes()[..])
                    .execute(&site.pool)
                    .await
                    .unwrap_or_else(|err| panic!("{err}"));
            }
            _ => {}
        }
        let (status, decided) =
            send_complaint_decision(&site, complaint, "staff second", &reversal_removing()).await;
        assert_eq!(status, StatusCode::CREATED, "{meanwhile}: {decided}");
        let removal_case = decided["removal_case_id"].clone();
        let mut withholding: Vec<String> = statements(&site, author)
            .await
            .into_iter()
            .filter(|s| s["content"]["post_id"] == post_id.to_text())
            .map(|s| s["case_id"].as_str().unwrap_or_default().to_owned())
            .collect();
        withholding.sort();
        let carols_outcome = decision_read(&site, carol, &carols).await["outcome"].clone();
        // An open case is decided by the removal, and its reporters read it;
        // after a reversed removal the reversal's removal withholds the post
        // on a new case, and the author reads its statement beside the
        // reversed one; a post that is gone is withheld by nobody.
        let removal = removal_case.as_str().unwrap_or_default().to_owned();
        let (decides_open, mut withheld_by) = match meanwhile {
            "reported again" => (true, vec![removal]),
            "removed by a later case" => (false, vec![later.to_owned(), removal]),
            _ => (true, vec![]),
        };
        withheld_by.sort();
        assert_eq!(
            (
                open_case.as_ref() == Some(&removal_case),
                withholding,
                carols_outcome
            ),
            (decides_open, withheld_by, json!("removed")),
            "{meanwhile}"
        );
        let replaced = decision_read(&site, ada, &adas).await["replaced_by"]["outcome"].clone();
        assert_eq!(replaced, "removed", "{meanwhile}");
        assert!(site.queue().await.is_empty(), "{meanwhile}");
        // A removal that decides the open case tells its reporters; the
        // reporter of the reversed decision was told of that one alone.
        let notices = site.notices().await;
        for (whose, received) in [(ada, &adas), (carol, &carols)] {
            let report = received["report_id"].as_str().unwrap_or_default();
            let told = notices.iter().filter(|(r, a)| r == report && *a == whose);
            assert_eq!(told.count(), 1, "{meanwhile}");
        }
    }
    // Only the removals that withheld the post delisted its media.
    let mut delisted = site.delisted().await;
    delisted.sort();
    let mut expected =
        ["reported again", "removed by a later case"].map(|p| post(p).to_bytes().to_vec());
    expected.sort();
    assert_eq!(delisted, expected);
}

/// The first page of `by`'s own reports, as the route answers it.
async fn own_reports(site: &Site, by: AccountId) -> Value {
    let signature = format!("test {}", hex(by.as_bytes()));
    let (status, page) = site
        .send("GET", "/moderation/reports", &signature, Vec::new())
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    page
}

#[sqlx::test(migrations = false)]
async fn a_report_of_a_comment_opens_a_case_the_staff_reads_name_with_its_post(pool: PgPool) {
    let site = Site::start(pool).await;
    let (author, writer, ada, bob) = (account(1), account(2), account(10), account(11));
    let under = post("under");
    site.publish(under, author).await;
    let comment = site.comment("comment", under, writer).await;
    let (status, first) = site
        .report(ada, &of_comment(guideline(under), comment))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{first}");
    let (status, _) = site.report(bob, &of_comment(illegal(under), comment)).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(
        site.report(ada, &of_comment(illegal(under), comment)).await,
        (StatusCode::OK, first.clone())
    );
    let named = json!({"kind": "comment", "author": hex(writer.as_bytes()),
                       "post_id": under.to_text(), "comment_id": comment.to_text()});
    let queue = site.queue().await;
    assert_eq!(queue.len(), 1, "{queue:?}");
    assert_eq!(
        (&queue[0]["content"], &queue[0]["report_count"]),
        (&named, &json!(2))
    );
    let case_id = site.first_case().await;
    let (_, case) = site
        .staff_get(&format!("/moderation/cases/{case_id}"), "staff moderate")
        .await;
    assert_eq!(case["content"], named);
    assert_eq!(case["reports"].as_array().map(Vec::len), Some(2));
    // A report of the post itself opens a case of its own.
    let (status, of_post) = site.report(ada, &guideline(under)).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(site.queue().await.len(), 2);

    let page = own_reports(&site, ada).await;
    assert_eq!(page["reports"].as_array().map(Vec::len), Some(1));
    assert_eq!(page["reports"][0]["report_id"], of_post["report_id"]);
    assert_eq!(
        page["comment_reports"],
        json!([{"report_id": first["report_id"], "received_at": first["received_at"],
                "post_id": under.to_text(), "comment_id": comment.to_text(),
                "decision": null}])
    );
    let exported = export(&site, ada).await;
    let named_in_export: Vec<&Value> = exported
        .iter()
        .map(|record| &record["data"]["comment_id"])
        .collect();
    assert!(
        named_in_export.contains(&&json!(comment.to_text())),
        "{exported:?}"
    );
}

#[sqlx::test(migrations = false)]
async fn a_comment_others_cannot_see_under_the_post_gets_one_answer(pool: PgPool) {
    let site = Site::start(pool).await;
    let (author, writer) = (account(1), account(2));
    let (under, other, withheld, never) = (
        post("under"),
        post("other"),
        post("withheld"),
        post("never"),
    );
    let (gone_writer, gone_author) = (account(3), account(4));
    let of_gone_author = post("of a deleted author");
    for (post_id, by) in [
        (under, author),
        (other, author),
        (withheld, author),
        (of_gone_author, gone_author),
    ] {
        site.publish(post_id, by).await;
    }
    sqlx::query("UPDATE test_posts.posts SET withheld_by = $2 WHERE post_id = $1")
        .bind(&withheld.to_bytes()[..])
        .bind(&[7u8; 16][..])
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    for gone in [gone_writer, gone_author] {
        sqlx::query("INSERT INTO test_identity.deleted (account) VALUES ($1)")
            .bind(&gone.as_bytes()[..])
            .execute(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }
    let shown = site.comment("shown", under, writer).await;
    // A label, the post the report names, and the comment.
    let cases = [
        ("unknown comment", under, post("unknown")),
        ("under another post", other, shown),
        (
            "post withheld",
            withheld,
            site.comment("w", withheld, writer).await,
        ),
        (
            "post not published",
            never,
            site.comment("n", never, writer).await,
        ),
        (
            "writer deleted",
            under,
            site.comment("g", under, gone_writer).await,
        ),
        (
            "post's author deleted",
            of_gone_author,
            site.comment("a", of_gone_author, writer).await,
        ),
    ];
    for (label, post_id, comment) in cases {
        let (status, answer) = site
            .report(account(10), &of_comment(guideline(post_id), comment))
            .await;
        assert_eq!(
            (status, answer["code"].as_str()),
            (StatusCode::NOT_FOUND, Some("comment_not_found")),
            "{label}: {answer}"
        );
    }
    assert_eq!(site.queue().await, Vec::<Value>::new());
}

/// The comment statements `writer` reads on the first page.
async fn comment_statements(site: &Site, writer: AccountId) -> Value {
    let signature = format!("test {}", hex(writer.as_bytes()));
    let (status, page) = site
        .send("GET", "/moderation/statements", &signature, Vec::new())
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    page["comment_statements"].clone()
}

/// The writer's complaint against the removal of the case `case_id`,
/// reversed by a moderator.
async fn writer_reverses(site: &Site, writer: AccountId, case_id: &str) -> Value {
    let body = json!({"case_id": case_id, "explanation": "It quotes the threat."});
    let (_, lodged) = site.complain(writer, &body).await;
    let complaint = lodged["complaint_id"].as_str().unwrap_or_default();
    let (status, decided) =
        decide_complaint(site, complaint, "staff second", "reversed", "It quotes it.").await;
    assert_eq!(status, StatusCode::CREATED, "{decided}");
    decided
}

#[sqlx::test(migrations = false)]
async fn a_comment_case_closes_on_no_action_and_a_reporters_reversal_removes_the_comment(
    pool: PgPool,
) {
    let site = Site::start(pool).await;
    let (under, writer, ada, bob) = (post("under"), account(2), account(10), account(11));
    site.publish(under, account(1)).await;
    let comment = site.comment("comment", under, writer).await;
    let reported = of_comment(guideline(under), comment);
    let (_, adas) = site.report(ada, &reported).await;
    let (_, bobs) = site.report(bob, &reported).await;
    let case_id = site.first_case().await;
    let no_action = json!({"outcome": "no_action", "explanation": "Rude, not abusive."});
    let (status, _) = site.decide(&case_id, "staff moderate", &no_action).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(site.queue().await, Vec::<Value>::new());
    // Closed, the case answers a removal as any closed case does.
    let (status, closed) = site.decide(&case_id, "staff moderate", &removal()).await;
    assert_eq!(
        (status, closed["code"].as_str()),
        (StatusCode::CONFLICT, Some("case_closed")),
        "{closed}"
    );
    let decision = &own_reports(&site, ada).await["comment_reports"][0]["decision"];
    assert_eq!(
        (&decision["outcome"], &decision["complaint"]),
        (&json!("no_action"), &possible())
    );
    let mut complaints = Vec::new();
    for (by, report) in [(ada, &adas), (bob, &bobs)] {
        let body = json!({"report_id": report["report_id"], "explanation": "It is abusive."});
        let (_, lodged) = site.complain(by, &body).await;
        complaints.push(
            lodged["complaint_id"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        );
    }
    let reverse = |body: Value| {
        let (site, complaint) = (&site, &complaints[0]);
        async move { send_complaint_decision(site, complaint, "staff second", &body).await }
    };

    // A comment has no media to delist, and while a later case's removal
    // stands, the reversal makes no second one.
    site.report(account(12), &reported).await;
    let later = site.first_case().await;
    site.decide(&later, "staff moderate", &removal()).await;
    let mut removing = reversal_removing();
    for (label, code, pointer) in [
        (
            "delisting",
            "invalid_decision",
            Some("/removal/delist_media"),
        ),
        ("plain", "reversal_not_built", None),
    ] {
        let (status, refused) = reverse(removing.clone()).await;
        assert_eq!(
            (
                status,
                refused["code"].as_str(),
                refused["pointer"].as_str()
            ),
            (StatusCode::UNPROCESSABLE_ENTITY, Some(code), pointer),
            "{label}: {refused}"
        );
        removing["removal"]["delist_media"] = json!(false);
    }
    assert_eq!(site.comment_withheld(comment).await, unhex(&later));
    assert_eq!(open_complaints(&site).await.len(), 2);

    // Once that removal is reversed and a report opens a case again, the
    // reversal removes the comment on that case, and the writer reads it.
    writer_reverses(&site, writer, &later).await;
    site.report(account(13), &reported).await;
    let open = site.first_case().await;
    let logged = site.logged().await.len();
    let (status, decided) = reverse(removing.clone()).await;
    assert_eq!(
        (status, &decided["removal_case_id"]),
        (StatusCode::CREATED, &json!(open)),
        "{decided}"
    );
    assert_eq!(site.comment_withheld(comment).await, unhex(&open));
    assert_eq!(site.queue().await, Vec::<Value>::new());
    let statements = comment_statements(&site, writer).await;
    let statement = statements.as_array().and_then(|all| {
        all.iter()
            .find(|statement| statement["case_id"] == json!(open))
    });
    assert_eq!(statement.map(|s| &s["complaint"]), Some(&possible()));
    let entry = |action: &str, case: &str| {
        (
            SECOND.to_vec(),
            action.to_owned(),
            unhex(case).unwrap_or_default(),
        )
    };
    assert_eq!(
        site.logged().await.split_off(logged),
        [
            entry("case_decide", &open),
            entry("complaint_decide", &case_id)
        ]
    );
    assert_eq!(site.events().await, Vec::<Value>::new());
    assert_eq!(
        site.comment_removals().await,
        [(later.clone(), writer), (open.clone(), writer)]
    );

    // Bob's reversal of the same decision names no removal and makes none.
    let (status, bobs) =
        decide_complaint(&site, &complaints[1], "staff second", "reversed", "Agreed.").await;
    assert_eq!(
        (status, &bobs["removal_case_id"]),
        (StatusCode::CREATED, &Value::Null)
    );

    // With no open case, the removal is a new case of the comment.
    let other = site.comment("other", under, writer).await;
    let (_, report) = site.report(ada, &of_comment(guideline(under), other)).await;
    site.decide(&site.first_case().await, "staff moderate", &no_action)
        .await;
    let body = json!({"report_id": report["report_id"], "explanation": "No."});
    let (_, lodged) = site.complain(ada, &body).await;
    let complaint = lodged["complaint_id"].as_str().unwrap_or_default();
    let (_, decided) = send_complaint_decision(&site, complaint, "staff second", &removing).await;
    let removal_case = decided["removal_case_id"].as_str().unwrap_or_default();
    assert_eq!(site.comment_withheld(other).await, unhex(removal_case));
}

#[sqlx::test(migrations = false)]
async fn a_removal_withholds_the_comment_and_a_reversal_of_the_writers_complaint_lifts_it(
    pool: PgPool,
) {
    let site = Site::start(pool).await;
    let (author, writer, ada) = (account(1), account(2), account(10));
    let under = post("under");
    site.publish(under, author).await;
    let comment = site.comment("comment", under, writer).await;
    let (_, report) = site.report(ada, &of_comment(illegal(under), comment)).await;
    let case_id = site.first_case().await;
    let case_bytes = unhex(&case_id).unwrap_or_default();
    // A comment has no media: a delisting is refused, and changes nothing.
    let (status, refused) = site.decide(&case_id, "staff moderate", &delisting()).await;
    assert_eq!(
        (
            status,
            refused["code"].as_str(),
            refused["pointer"].as_str()
        ),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_decision"),
            Some("/delist_media")
        ),
        "{refused}"
    );
    assert_eq!(site.queue().await.len(), 1);
    assert_eq!(site.comment_withheld(comment).await, None);

    let (status, decided) = site.decide(&case_id, "staff moderate", &removal()).await;
    assert_eq!(
        (status, &decided["withheld"], &decided["delist_media"]),
        (StatusCode::CREATED, &json!(true), &json!(false)),
        "{decided}"
    );
    let (status, again) = site.decide(&case_id, "staff moderate", &removal()).await;
    assert_eq!((status, &again), (StatusCode::OK, &decided));
    assert_eq!(
        site.comment_withheld(comment).await,
        Some(case_bytes.clone())
    );
    // No longer published, so a new report of it is refused.
    let (status, refused) = site
        .report(account(11), &of_comment(guideline(under), comment))
        .await;
    assert_eq!(
        (status, refused["code"].as_str()),
        (StatusCode::NOT_FOUND, Some("comment_not_found"))
    );
    assert_eq!(
        site.logged().await,
        [(MODERATOR.to_vec(), "case_decide".to_owned(), case_bytes)]
    );
    // The writer and the reporter are told, and no module of posts.
    assert_eq!(site.events().await, Vec::<Value>::new());
    assert_eq!(site.comment_removals().await, [(case_id.clone(), writer)]);
    assert_eq!(
        site.notices().await,
        [(
            report["report_id"].as_str().unwrap_or_default().to_owned(),
            ada
        )]
    );
    let decision = &own_reports(&site, ada).await["comment_reports"][0]["decision"];
    assert_eq!(
        (&decision["outcome"], &decision["ground"]),
        (&json!("removed"), &json!("illegal"))
    );

    // The writer reads the statement apart from those of posts; nobody
    // else reads it.
    let read = |by: AccountId| {
        let signature = format!("test {}", hex(by.as_bytes()));
        let site = &site;
        async move {
            let (status, page) = site
                .send("GET", "/moderation/statements", &signature, Vec::new())
                .await;
            assert_eq!(status, StatusCode::OK, "{page}");
            page
        }
    };
    let page = read(writer).await;
    assert_eq!(
        page,
        json!({"statements": [], "next_cursor": null,
               "comment_statements": [{"case_id": case_id,
                   "content": {"kind": "comment", "author": hex(writer.as_bytes()),
                               "post_id": under.to_text(), "comment_id": comment.to_text()},
                   "outcome": "removed", "reach": "platform", "ends_at": null,
                   "decided_at": decided["decided_at"], "started_by": "report",
                   "automated": false, "ground": "illegal",
                   "law": "Section 130 of the Criminal Code", "rule": null,
                   "explanation": "The post calls for violence against a group.",
                   "media_delisted": false, "complaint": possible(), "reversed_at": null}]})
    );
    for other in [author, ada] {
        assert_eq!(read(other).await["comment_statements"], json!([]));
    }

    // The writer's complaint reversed serves the comment again; the
    // writer and the reporter read the reversal.
    let decided = writer_reverses(&site, writer, &case_id).await;
    assert_eq!(site.comment_withheld(comment).await, None);
    let statement = &read(writer).await["comment_statements"][0];
    assert_eq!(
        [
            &statement["reversed_at"],
            &statement["complaint"]["outcome"]
        ],
        [&decided["decided_at"], &json!("reversed")]
    );
    assert_eq!(
        own_reports(&site, ada).await["comment_reports"][0]["decision"]["reversed_at"],
        decided["decided_at"]
    );
    let complaint_decide = (
        SECOND.to_vec(),
        "complaint_decide".to_owned(),
        unhex(&case_id),
    );
    assert_eq!(
        site.logged()
            .await
            .pop()
            .map(|(by, action, case)| (by, action, Some(case))),
        Some(complaint_decide)
    );
    assert_eq!(site.events().await, Vec::<Value>::new());

    // A removal of a comment that is gone stands, and withholds nothing.
    let gone = site.comment("gone", under, writer).await;
    site.report(ada, &of_comment(guideline(under), gone)).await;
    let gone_case = site.first_case().await;
    sqlx::query("DELETE FROM test_comments.comments WHERE comment_id = $1")
        .bind(&gone.to_bytes()[..])
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let (status, decided) = site.decide(&gone_case, "staff moderate", &removal()).await;
    assert_eq!(
        (status, &decided["withheld"]),
        (StatusCode::CREATED, &json!(false)),
        "{decided}"
    );
    assert_eq!(
        read(writer).await["comment_statements"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    // Neither the reversal nor the removal that withheld nothing tells
    // the writer.
    assert_eq!(site.comment_removals().await, [(case_id, writer)]);
}

// --- Appeal tests ---

#[sqlx::test(migrations = false)]
async fn a_writer_appeals_a_held_comment_and_the_moderator_decides(pool: PgPool) {
    let site = Site::start(pool).await;
    let (author, writer) = (account(1), account(20));
    let posted = post("post for appeal");
    site.publish(posted, author).await;
    let comment_id = site.comment("held comment", posted, writer).await;

    // The writer appeals the held comment.
    let (status, received) = site.appeal(writer, &comment_id).await;
    assert_eq!(status, StatusCode::CREATED, "{received}");
    let case_id = received["case_id"].as_str().unwrap_or_default().to_owned();
    assert!(!case_id.is_empty());

    // A repeat answers the first, unchanged.
    let (status, again) = site.appeal(writer, &comment_id).await;
    assert_eq!(status, StatusCode::OK, "{again}");
    assert_eq!(again["case_id"], received["case_id"]);

    // Another account cannot appeal the same comment.
    let (status, _) = site.appeal(account(21), &comment_id).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // An unknown comment gets 404.
    let unknown = post("unknown");
    let (status, _) = site.appeal(writer, &unknown).await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // The queue lists the appeal case with started_by 'appeal'.
    let cases = site.queue().await;
    assert_eq!(cases.len(), 1);
    assert_eq!(cases[0]["started_by"], "appeal");
    assert_eq!(cases[0]["content"]["kind"], "comment");
    assert_eq!(cases[0]["report_count"], 0);

    // The case read shows no reports and started_by 'appeal'.
    let path = format!("/moderation/cases/{case_id}");
    let (status, case) = site.staff_get(&path, "staff moderate").await;
    assert_eq!(status, StatusCode::OK, "{case}");
    assert_eq!(case["started_by"], "appeal");
    assert_eq!(case["reports"].as_array().map(Vec::len), Some(0));
    assert_eq!(case["state"], "open");

    // A report-case outcome on an appeal case is refused.
    let (status, answer) = site
        .decide(
            &case_id,
            "staff moderate",
            &json!({"outcome": "no_action", "explanation": "Fine."}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert_eq!(answer["code"], "invalid_decision");

    let (status, answer) = site.decide(
        &case_id,
        "staff moderate",
        &json!({"outcome": "removed", "ground": "guideline", "rule": "harassment", "explanation": "Bad."}),
    ).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert_eq!(answer["code"], "invalid_decision");

    // appeal_rejected keeps the comment as it is.
    let (status, decision) = site
        .decide(
            &case_id,
            "staff moderate",
            &json!({"outcome": "appeal_rejected", "explanation": "The reviewer was right."}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{decision}");
    assert_eq!(decision["outcome"], "appeal_rejected");
    assert_eq!(decision["started_by"], "appeal");

    // The case is closed and left the queue.
    assert!(site.queue().await.is_empty());

    // The staff log holds case_read and case_decide.
    let log: Vec<String> = sqlx::query_scalar("SELECT action FROM test_staff.log ORDER BY seq")
        .fetch_all(&site.pool)
        .await
        .unwrap();
    assert!(log.contains(&"case_read".to_owned()));
    assert!(log.contains(&"case_decide".to_owned()));

    // The writer reads the rejection as a statement.
    let sig = format!("test {}", hex(writer.as_bytes()));
    let (status, statements) = site
        .send("GET", "/moderation/statements", &sig, Vec::new())
        .await;
    assert_eq!(status, StatusCode::OK, "{statements}");
    let comment_stmts = statements["comment_statements"].as_array();
    assert_eq!(comment_stmts.map(Vec::len), Some(1));
    let stmt = &comment_stmts.unwrap()[0];
    assert_eq!(stmt["outcome"], "appeal_rejected");
    assert_eq!(stmt["started_by"], "appeal");
    assert_eq!(stmt["case_id"], case_id);
}

#[sqlx::test(migrations = false)]
async fn appeal_upheld_publishes_the_comment(pool: PgPool) {
    let site = Site::start(pool).await;
    let (author, writer) = (account(1), account(20));
    let posted = post("post for upheld");
    site.publish(posted, author).await;
    let comment_id = site.comment("upheld comment", posted, writer).await;

    // Lodge the appeal.
    let (status, received) = site.appeal(writer, &comment_id).await;
    assert_eq!(status, StatusCode::CREATED, "{received}");
    let case_id = received["case_id"].as_str().unwrap_or_default().to_owned();

    // appeal_upheld publishes the comment (the stand-in returns true).
    let (status, decision) = site
        .decide(
            &case_id,
            "staff moderate",
            &json!({"outcome": "appeal_upheld", "explanation": "The reviewer was wrong."}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{decision}");
    assert_eq!(decision["outcome"], "appeal_upheld");

    // The case is closed.
    assert!(site.queue().await.is_empty());

    // An appeal outcome on a report case is refused.
    let other_post = post("other post");
    site.publish(other_post, author).await;
    site.report(account(10), &guideline(other_post)).await;
    let report_case = site.first_case().await;
    let (status, answer) = site
        .decide(
            &report_case,
            "staff moderate",
            &json!({"outcome": "appeal_upheld", "explanation": "Wrong."}),
        )
        .await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{answer}");
    assert_eq!(answer["code"], "invalid_decision");
}
