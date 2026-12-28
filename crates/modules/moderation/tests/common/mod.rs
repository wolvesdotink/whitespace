//! Helpers shared by the moderation tests: the module on a database from
//! `sqlx::test`, its collaborators, and requests to the routes.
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

#![allow(dead_code, reason = "each test target uses part of these helpers")]

#[path = "../../../../ws-core/tests/support/site.rs"]
pub mod site;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use tower::ServiceExt;
use ws_core::{
    AccountStanding, AppState, BlockCheck, Caller, CollaborationRequests, CommentLimit, CommentOf,
    HeldComment, HeldPage, HeldPost, HeldProfile, HeldRequest, HeldStory, LookupFuture,
    ManifestRecords, MediaDelisting, ModuleRegistry, PageWords, Problem, ProfileField,
    ProfileWords, PublishedComments, PublishedPages, PublishedPosts, PublishedProfiles,
    PublishedStories, ReportedRequest, RequestPlace, RequestVerifier, ReviewCounts, StaffAction,
    StaffCaller, StaffId, StaffLog, StaffLogEntry, StaffLogFuture, StaffRequestVerifier,
    StaffVerifyFuture, Standing, ThreadPeople, UnverifiedRequest, VerifyFuture,
};
use ws_moderation::Moderation;
use ws_protocol::{AccountId, ContentId, KeyId};

use site::TestBlockCheck;

pub const MODERATOR: [u8; 16] = [0x99; 16];

pub const SECOND: [u8; 16] = [0x98; 16];

pub const REVOKED: [u8; 16] = [0x97; 16];

/// The `complaint` of a decision nobody complained about yet.
pub fn possible() -> Value {
    json!({"state": "possible"})
}

pub const TEST_SCHEMA: &str = "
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
    CREATE TABLE test_staff.moderators (staff bytea PRIMARY KEY);
    CREATE TABLE test_staff.log (
        seq bigint GENERATED ALWAYS AS IDENTITY, actor bytea, action text, resource bytea);
";

pub fn header_text(request: &UnverifiedRequest<'_>) -> String {
    request
        .headers
        .get("whitespace-signature")
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_owned()
}

pub fn refused(status: StatusCode, code: &str) -> Problem {
    Problem::new(status).with_code(code)
}

pub struct Accounts;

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

pub struct Staff;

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

pub struct Log;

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

    /// Every entry of this log was written at second 240.
    fn last_by_other<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        reader: StaffId,
        entry: StaffLogEntry,
        since: StaffAction,
        _: i64,
    ) -> LookupFuture<'a, Option<(StaffId, i64)>> {
        Box::pin(async move {
            let actor: Option<[u8; 16]> = sqlx::query_scalar(
                "SELECT actor FROM test_staff.log
                 WHERE resource = $1 AND actor <> $2 AND action = $3
                   AND seq > (SELECT coalesce(max(seq), 0) FROM test_staff.log
                              WHERE resource = $1 AND action = $4)
                 ORDER BY seq DESC LIMIT 1",
            )
            .bind(entry.resource.as_bytes())
            .bind(&reader.as_bytes()[..])
            .bind(entry.action.as_str())
            .bind(since.as_str())
            .fetch_optional(conn)
            .await?;
            Ok(actor.map(|actor| (StaffId::from_bytes(actor), 240)))
        })
    }

    /// The rows of `test_staff.moderators`, which is empty until a test
    /// writes one: the hub then has one moderator. The owner is [`SECOND`].
    fn others_with<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        staff: StaffId,
        permission: ws_core::Permission,
    ) -> LookupFuture<'a, Vec<StaffId>> {
        Box::pin(async move {
            if permission == ws_core::Permission::ManageStaff {
                return Ok(vec![StaffId::from_bytes(SECOND)]);
            }
            assert_eq!(permission, ws_core::Permission::Moderate);
            let others: Vec<[u8; 16]> =
                sqlx::query_scalar("SELECT staff FROM test_staff.moderators WHERE staff <> $1")
                    .bind(&staff.as_bytes()[..])
                    .fetch_all(conn)
                    .await?;
            Ok(others.into_iter().map(StaffId::from_bytes).collect())
        })
    }
}

pub struct Posts;

impl PublishedPosts for Posts {
    fn lock_post<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        post_id: &'a ContentId,
        _reader: Option<&'a AccountId>,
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
        _reader: Option<&'a AccountId>,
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
        next: Option<[u8; 16]>,
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            sqlx::query(
                "UPDATE test_posts.posts SET withheld_by = $3
                 WHERE post_id = $1 AND withheld_by = $2",
            )
            .bind(&post_id.to_bytes()[..])
            .bind(&case_id[..])
            .bind(next.as_ref().map(|next| &next[..]))
            .execute(&mut **tx)
            .await?;
            Ok(())
        })
    }

    /// No stand-in holds a post's bytes, see [`Comments`].
    fn held_post<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a ContentId,
        _: &'a dyn ManifestRecords,
    ) -> LookupFuture<'a, Option<HeldPost>> {
        Box::pin(async { Ok(None) })
    }
}

pub struct Comments;

impl PublishedComments for Comments {
    /// No test here publishes a post.
    fn limit_comments<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a ContentId,
        _: &'a AccountId,
        _: CommentLimit,
    ) -> LookupFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }

    /// The counting began on 1 March 2025; each year has 41 verdicts.
    fn review_counts<'a>(
        &'a self,
        _: &'a mut PgConnection,
        year: i32,
    ) -> LookupFuture<'a, Option<ReviewCounts>> {
        let month = if year == 2025 { "03" } else { "01" };
        let counts = ReviewCounts {
            counted_from: format!("{year}-{month}-01"),
            verdicts: vec![("published".to_owned(), 40), ("held_threat".to_owned(), 1)],
        };
        Box::pin(async move { Ok((year >= 2025).then_some(counts)) })
    }

    fn published_comment<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        comment_id: &'a ContentId,
        lock: bool,
    ) -> LookupFuture<'a, Option<CommentOf>> {
        Box::pin(async move {
            if lock {
                sqlx::query("SELECT FROM test_comments.comments WHERE comment_id = $1 FOR SHARE")
                    .bind(&comment_id.to_bytes()[..])
                    .execute(&mut *conn)
                    .await?;
            }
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
                    project: None,
                })
            }))
        })
    }

    fn recent_writers<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _author: &'a AccountId,
        _post_ids: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<CommentOf>> {
        Box::pin(async { Ok(Vec::new()) })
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
    ) -> LookupFuture<'a, Option<ContentId>> {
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
            Ok(row.and_then(|post_id| ContentId::from_bytes(&post_id).ok()))
        })
    }

    fn publish_on_appeal<'a>(
        &'a self,
        _tx: &'a mut sqlx::Transaction<'static, sqlx::Postgres>,
        _comment_id: &'a ContentId,
        _post_id: &'a ContentId,
        _state: &'a ws_core::AppState,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async { Ok(true) })
    }

    fn set_appeal<'a>(
        &'a self,
        _tx: &'a mut sqlx::Transaction<'static, sqlx::Postgres>,
        _comment_id: &'a ContentId,
        _appeal: &'a str,
    ) -> LookupFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }
}

/// Holds no story: `bins/ws-api/tests/story_reports.rs` runs the cases of
/// stories against the real module.
pub struct NoStories;

impl PublishedStories for NoStories {
    fn lock_live<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a ContentId,
    ) -> LookupFuture<'a, Option<ws_core::LiveStory>> {
        Box::pin(async { Ok(None) })
    }

    fn live_among<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [ContentId],
    ) -> LookupFuture<'a, Vec<(ContentId, ws_core::LiveStory)>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn held_story<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a ContentId,
    ) -> LookupFuture<'a, Option<HeldStory>> {
        Box::pin(async { Ok(None) })
    }

    fn withhold<'a>(
        &'a self,
        _: &'a mut Transaction<'static, Postgres>,
        _: &'a ContentId,
        _: [u8; 16],
    ) -> LookupFuture<'a, bool> {
        Box::pin(async { Ok(false) })
    }

    fn lift<'a>(
        &'a self,
        _: &'a mut Transaction<'static, Postgres>,
        _: &'a ContentId,
        _: [u8; 16],
        _: Option<[u8; 16]>,
    ) -> LookupFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }
}

/// Holds no profile: `bins/ws-api/tests/profile_reports.rs` runs the cases
/// of profiles against the real module.
pub struct NoProfiles;

impl PublishedProfiles for NoProfiles {
    fn lock_shown<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a AccountId,
    ) -> LookupFuture<'a, Option<ProfileWords>> {
        Box::pin(async { Ok(None) })
    }

    fn held_profile<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a AccountId,
        _: Option<&'a ProfileWords>,
    ) -> LookupFuture<'a, Option<HeldProfile>> {
        Box::pin(async { Ok(None) })
    }

    fn withhold<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a AccountId,
        _: &'a ProfileWords,
        _: &'a [ProfileField],
        _: [u8; 16],
    ) -> LookupFuture<'a, Vec<ProfileField>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn lift<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a AccountId,
        _: [u8; 16],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }
}

/// Holds no organisation: `bins/ws-api/tests/organisation_reports.rs` runs
/// the cases of organisations against the real module.
pub struct NoOrganisations;

impl PublishedPages for NoOrganisations {
    fn lock_shown<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [u8; 16],
    ) -> LookupFuture<'a, Option<PageWords>> {
        Box::pin(async { Ok(None) })
    }

    fn held_page<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [u8; 16],
    ) -> LookupFuture<'a, Option<HeldPage>> {
        Box::pin(async { Ok(None) })
    }

    fn withhold<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [u8; 16],
        _: Option<&'a str>,
        _: [u8; 16],
    ) -> LookupFuture<'a, Option<Vec<AccountId>>> {
        Box::pin(async { Ok(None) })
    }

    fn lift<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [u8; 16],
        _: [u8; 16],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }

    fn owned<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a AccountId,
    ) -> LookupFuture<'a, Vec<[u8; 16]>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn owners<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [u8; 16],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// Holds no request to work together: `bins/ws-api/tests/request_reports.rs`
/// runs the cases of requests against the real module.
pub struct NoRequests;

impl CollaborationRequests for NoRequests {
    fn request_places<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a dyn AccountStanding,
        _: &'a dyn BlockCheck,
        _: &'a AccountId,
        _: &'a [[u8; 16]],
    ) -> LookupFuture<'a, Vec<([u8; 16], RequestPlace)>> {
        Box::pin(async { Ok(Vec::new()) })
    }

    fn reported_request<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [u8; 16],
        _: &'a AccountId,
        _: bool,
    ) -> LookupFuture<'a, Option<ReportedRequest>> {
        Box::pin(async { Ok(None) })
    }

    fn held_request<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [u8; 16],
        _: &'a AccountId,
    ) -> LookupFuture<'a, Option<HeldRequest>> {
        Box::pin(async { Ok(None) })
    }

    fn withhold_request<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [u8; 16],
        _: [u8; 16],
    ) -> LookupFuture<'a, bool> {
        Box::pin(async { Ok(false) })
    }

    fn lift_request<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a [u8; 16],
        _: [u8; 16],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }

    fn thread_people<'a>(
        &'a self,
        _: &'a AppState,
        _: &'a mut PgConnection,
        _: &'a [u8; 16],
    ) -> LookupFuture<'a, ThreadPeople> {
        Box::pin(async { Ok(ThreadPeople::default()) })
    }

    fn offered_threads<'a>(
        &'a self,
        _: &'a AppState,
        _: &'a mut PgConnection,
        _: &'a AccountId,
        _: &'a [[u8; 16]],
    ) -> LookupFuture<'a, Vec<([u8; 16], AccountId)>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

/// Records each post whose media a decision lists, on the decision's
/// connection.
pub struct Delisting;

impl MediaDelisting for Delisting {
    fn delist_media<'a>(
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

    fn keep_media<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a ContentId,
        _: [u8; 16],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }

    fn release_media<'a>(&'a self, _: &'a mut PgConnection, _: [u8; 16]) -> LookupFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }
}

pub struct Standings;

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

/// Suspends nobody: `bins/ws-api/tests/suspension.rs` does, with the real modules.
pub struct NoSuspensions;

#[expect(clippy::unimplemented, reason = "no test of the module suspends")]
impl ws_core::AccountSuspension for NoSuspensions {
    fn lock<'a>(&'a self, _: &'a mut PgConnection, _: &'a AccountId) -> LookupFuture<'a, bool> {
        unimplemented!()
    }
    fn suspend<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: &'a AccountId,
        _: [u8; 16],
        _: Option<ws_protocol::UnixTime>,
    ) -> LookupFuture<'a, bool> {
        unimplemented!()
    }
    fn lift<'a>(&'a self, _: &'a mut PgConnection, _: [u8; 16]) -> LookupFuture<'a, ()> {
        Box::pin(async { Ok(()) })
    }
}

/// A stand-in key directory whose keys nothing asks for: the test's
/// `publish_on_appeal` ignores the state, and no other path needs them.
pub struct KeyDir;

#[expect(
    clippy::unimplemented,
    reason = "the test's publish_on_appeal ignores the state"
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
        Box::pin(async { Ok(ws_protocol::UnixTime::from_secs(0)) })
    }
    fn hub_clock_at_least<'a>(
        &'a self,
        _: &'a mut PgConnection,
        _: ws_protocol::UnixTime,
    ) -> LookupFuture<'a, ws_protocol::UnixTime> {
        unimplemented!()
    }
}

pub fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

pub fn unhex(text: &str) -> Option<Vec<u8>> {
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(text.get(i..i + 2)?, 16).ok())
        .collect()
}

pub fn account(seed: u8) -> AccountId {
    AccountId::from_bytes([seed; 16])
}

pub fn post(seed: &str) -> ContentId {
    ContentId::of(seed.as_bytes())
}

pub struct Site {
    pub router: Router,
    pub pool: PgPool,
    pub state: AppState,
    pub registry: ModuleRegistry,
}

impl Site {
    pub async fn start(pool: PgPool) -> Self {
        let mut registry = ModuleRegistry::new();
        registry
            .register(Moderation::new(NoOrganisations, NoOrganisations, Comments))
            .unwrap_or_else(|err| panic!("{err}"));
        registry
            .migrate(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        sqlx::raw_sql(TEST_SCHEMA)
            .execute(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        TestBlockCheck::install(&pool).await;
        let state = AppState::new(pool.clone())
            .with_request_verifier(Accounts)
            .with_staff_verifier(Staff)
            .with_staff_log(Log)
            .with_published_posts(Posts)
            .with_published_comments(Comments)
            .with_published_stories(NoStories)
            .with_published_profiles(NoProfiles)
            .with_published_organisations(NoOrganisations)
            .with_published_projects(NoOrganisations)
            .with_collaboration_requests(NoRequests)
            .with_media_delisting(Delisting)
            .with_account_standing(Standings)
            .with_block_check(TestBlockCheck)
            .with_account_suspension(NoSuspensions)
            .with_key_directory(KeyDir);
        let (router, _) = registry.router().split_for_parts();
        Self {
            router: router.with_state(state.clone()),
            pool,
            state,
            registry,
        }
    }

    pub async fn publish(&self, post_id: ContentId, author: AccountId) {
        sqlx::query("INSERT INTO test_posts.posts (post_id, account) VALUES ($1, $2)")
            .bind(&post_id.to_bytes()[..])
            .bind(&author.as_bytes()[..])
            .execute(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    /// Publishes the comment `seed` of `writer` under `post_id`.
    pub async fn comment(&self, seed: &str, post_id: ContentId, writer: AccountId) -> ContentId {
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

    pub async fn send(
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

    pub async fn report(&self, by: AccountId, body: &Value) -> (StatusCode, Value) {
        let signature = format!("test {}", hex(by.as_bytes()));
        self.send(
            "POST",
            "/moderation/reports",
            &signature,
            body.to_string().into_bytes(),
        )
        .await
    }

    pub async fn complain(&self, by: AccountId, body: &Value) -> (StatusCode, Value) {
        let signature = format!("test {}", hex(by.as_bytes()));
        self.send(
            "POST",
            "/moderation/complaints",
            &signature,
            body.to_string().into_bytes(),
        )
        .await
    }

    pub async fn appeal(&self, by: AccountId, comment_id: &ContentId) -> (StatusCode, Value) {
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

    pub async fn staff_get(&self, path: &str, signature: &str) -> (StatusCode, Value) {
        self.send("GET", path, signature, Vec::new()).await
    }

    /// Every case of the queue, page by page.
    pub async fn queue(&self) -> Vec<Value> {
        self.queue_from("/moderation/cases".to_owned()).await
    }

    /// Every case from the page `path` on.
    pub async fn queue_from(&self, mut path: String) -> Vec<Value> {
        let mut cases = Vec::new();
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

    pub async fn decide(
        &self,
        case_id: &str,
        signature: &str,
        body: &Value,
    ) -> (StatusCode, Value) {
        let path = format!("/moderation/cases/{case_id}/decision");
        self.send("POST", &path, signature, body.to_string().into_bytes())
            .await
    }

    /// The id of the first case of the queue.
    pub async fn first_case(&self) -> String {
        self.queue().await[0]["case_id"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    }

    /// The payloads of the removal events of the outbox.
    pub async fn events(&self) -> Vec<Value> {
        sqlx::query_scalar(
            "SELECT payload FROM ws_core.events WHERE topic = 'moderation.post_removed' ORDER BY id",
        )
        .fetch_all(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
    }

    /// The case id and writer of each `moderation.comment_removed`.
    pub async fn comment_removals(&self) -> Vec<(String, AccountId)> {
        self.published("comment_removed", "case_id", "writer").await
    }

    /// The report id and reporter of each `moderation.report_decided`.
    pub async fn notices(&self) -> Vec<(String, AccountId)> {
        self.published("report_decided", "report_id", "reporter")
            .await
    }

    /// The complaint id and complainant of each
    /// `moderation.complaint_decided`.
    pub async fn complaint_notices(&self) -> Vec<(String, AccountId)> {
        self.published("complaint_decided", "complaint_id", "complainant")
            .await
    }

    /// The members `id` and `account` of each event `moderation.{topic}`,
    /// in the order published: they are the whole payload, and the outbox
    /// records that one account for the erasure.
    pub async fn published(
        &self,
        topic: &str,
        id: &str,
        account: &str,
    ) -> Vec<(String, AccountId)> {
        let rows: Vec<(Value, Vec<String>)> = sqlx::query_as(
            "SELECT e.payload, array(SELECT encode(a.account, 'hex') FROM ws_core.event_accounts a
                                     WHERE a.event_id = e.id)
             FROM ws_core.events e WHERE e.topic = 'moderation.' || $1 ORDER BY e.id",
        )
        .bind(topic)
        .fetch_all(&self.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        rows.into_iter()
            .map(|(payload, named)| {
                let named_id = payload[id].as_str().unwrap_or_default();
                let to = payload[account].as_str().unwrap_or_default();
                assert_eq!(payload, json!({id: named_id, account: to}));
                assert_eq!(named, [to]);
                let bytes = unhex(to).and_then(|b| b.try_into().ok());
                (
                    named_id.to_owned(),
                    AccountId::from_bytes(bytes.unwrap_or_default()),
                )
            })
            .collect()
    }

    /// The case that withholds `post_id`, if any.
    pub async fn withheld(&self, post_id: ContentId) -> Option<Vec<u8>> {
        sqlx::query_scalar("SELECT withheld_by FROM test_posts.posts WHERE post_id = $1")
            .bind(&post_id.to_bytes()[..])
            .fetch_one(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    /// The case that withholds the comment `comment_id`, if any.
    pub async fn comment_withheld(&self, comment_id: ContentId) -> Option<Vec<u8>> {
        sqlx::query_scalar("SELECT withheld_by FROM test_comments.comments WHERE comment_id = $1")
            .bind(&comment_id.to_bytes()[..])
            .fetch_one(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    /// The posts whose media decisions listed, in no particular order.
    pub async fn delisted(&self) -> Vec<Vec<u8>> {
        sqlx::query_scalar("SELECT post_id FROM test_media.delisted")
            .fetch_all(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    pub async fn logged(&self) -> Vec<(Vec<u8>, String, Vec<u8>)> {
        sqlx::query_as("SELECT actor, action, resource FROM test_staff.log ORDER BY seq")
            .fetch_all(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }
}

pub fn guideline(post_id: ContentId) -> Value {
    json!({"post_id": post_id.to_text(), "category": "spam", "ground": "guideline",
           "explanation": "Sells the same thing ten times a day."})
}

/// A report of the comment `comment_id` under `post_id`.
pub fn of_comment(mut body: Value, comment_id: ContentId) -> Value {
    body["comment_id"] = json!(comment_id.to_text());
    body
}

pub fn illegal(post_id: ContentId) -> Value {
    json!({"post_id": post_id.to_text(), "category": "hate", "ground": "illegal",
           "explanation": "Calls for violence against a group.", "good_faith": true,
           "name": "Rowan Reporter", "email": "rowan@example.org"})
}

pub fn removal() -> Value {
    json!({"outcome": "removed", "ground": "illegal", "law": "Section 130 of the Criminal Code",
           "explanation": "The post calls for violence against a group."})
}

/// [`removal`] with the choice to delist the post's media.
pub fn delisting() -> Value {
    let mut body = removal();
    body["delist_media"] = json!(true);
    body
}

/// Every entry `by` reads at `/moderation/{list}`, page by page.
pub async fn own_list(site: &Site, by: AccountId, list: &str) -> Vec<Value> {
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
pub async fn statements(site: &Site, author: AccountId) -> Vec<Value> {
    own_list(site, author, "statements").await
}

/// The records of the section `moderation` of `account`'s export.
pub async fn export(site: &Site, account: AccountId) -> Vec<Value> {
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
        None,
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

/// Every open complaint a moderator lists, page by page.
pub async fn open_complaints(site: &Site) -> Vec<Value> {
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
pub async fn decide_complaint(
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
pub async fn send_complaint_decision(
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
pub fn reversal_removing() -> Value {
    let mut removal = delisting();
    removal.as_object_mut().map(|o| o.remove("outcome"));
    json!({"outcome": "reversed", "reasons": "It is a call, not satire.", "removal": removal})
}

/// The first page of `by`'s own reports, as the route answers it.
pub async fn own_reports(site: &Site, by: AccountId) -> Value {
    let signature = format!("test {}", hex(by.as_bytes()));
    let (status, page) = site
        .send("GET", "/moderation/reports", &signature, Vec::new())
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    page
}

// --- Appeal tests ---
