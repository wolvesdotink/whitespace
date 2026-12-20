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
//!   the posts module; a withheld post has `withheld_by`. Deleted accounts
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
    AccountStanding, AppState, Caller, LookupFuture, MediaDelisting, ModuleRegistry, Problem,
    PublishedPosts, RequestVerifier, StaffCaller, StaffId, StaffLog, StaffLogEntry, StaffLogFuture,
    StaffRequestVerifier, StaffVerifyFuture, Standing, UnverifiedRequest, VerifyFuture,
};
use ws_moderation::Moderation;
use ws_protocol::{AccountId, ContentId, KeyId};

const MODERATOR: [u8; 16] = [0x99; 16];
const SECOND: [u8; 16] = [0x98; 16];
const REVOKED: [u8; 16] = [0x97; 16];

/// How long after a decision the hub takes a complaint: 184 days.
const COMPLAINT_SECONDS: i64 = 15_897_600;

/// The `complaint` of a decision of `decided_at` nobody complained about
/// yet.
fn possible(decided_at: &Value) -> Value {
    json!({"state": "possible",
           "until": decided_at.as_i64().unwrap_or_default() + COMPLAINT_SECONDS})
}

const TEST_SCHEMA: &str = "
    CREATE SCHEMA test_posts;
    CREATE TABLE test_posts.posts (
        post_id bytea PRIMARY KEY, account bytea NOT NULL, withheld_by bytea);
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
            .with_media_delisting(Delisting)
            .with_account_standing(Standings);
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

    /// The payloads of the events of the outbox.
    async fn events(&self) -> Vec<Value> {
        sqlx::query_scalar("SELECT payload FROM ws_core.events ORDER BY id")
            .fetch_all(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    /// The case that withholds `post_id`, if any.
    async fn withheld(&self, post_id: ContentId) -> Option<Vec<u8>> {
        sqlx::query_scalar("SELECT withheld_by FROM test_posts.posts WHERE post_id = $1")
            .bind(&post_id.to_bytes()[..])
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
    // Nobody but staff with `moderate` reads it, and a refused read logs nothing.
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
            site.staff_get(&path, signature).await.0,
            status,
            "{signature}"
        );
    }
    let unknown = site
        .staff_get(
            &format!("/moderation/cases/{}", hex(&[7; 16])),
            "staff moderate",
        )
        .await;
    assert_eq!(
        (unknown.0, unknown.1["code"].as_str()),
        (StatusCode::NOT_FOUND, Some("case_not_found"))
    );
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
                "media_delisted": true, "complaint": possible(&decided_at)})]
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
    let case_c = site.first_case().await;
    site.decide(&case_c, "staff moderate", &delisting()).await;
    let (logged, events) = (site.logged().await, site.events().await);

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
               "automated": false, "complaint": possible(&at)})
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
    // The author and anyone else read nothing, and reading writes nothing.
    assert_eq!(
        own_list(&site, author, "reports").await,
        Vec::<Value>::new()
    );
    assert_eq!(
        own_list(&site, account(2), "reports").await,
        Vec::<Value>::new()
    );
    assert_eq!((site.logged().await, site.events().await), (logged, events));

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
                "explanation": "It is not satire."}}),
        ]
    );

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
    assert_eq!(linked.iter().filter(|r| r.is_none()).count(), 1);
    let complainants: Vec<Option<Vec<u8>>> =
        sqlx::query_scalar("SELECT complainant FROM moderation.complaints")
            .fetch_all(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(complainants, [None]);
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
async fn the_author_and_a_reporter_complain_about_their_own_decision_in_time_and_only_staff_see_it(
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
    assert_eq!(statement["complaint"], possible(&statement["decided_at"]));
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
    let adas_removed = complaint_of(&adas_list, &adas);
    assert_eq!(adas_removed["state"], "possible");

    // Staff see the complaints of the case: party, time and text, no account.
    let path = format!("/moderation/cases/{removed_case}");
    let (_, case) = site.staff_get(&path, "staff moderate").await;
    let mut complaints = case["complaints"].as_array().cloned().unwrap_or_default();
    complaints.sort_by_key(|c| c["party"].to_string());
    assert_eq!(
        complaints,
        [
            json!({"party": "author", "received_at": authors["received_at"],
                   "explanation": "I disagree."}),
            json!({"party": "reporter", "received_at": bobs_complaint["received_at"],
                   "explanation": "Wrong."}),
        ]
    );

    // Once 184 days have passed, a new complaint is too late, and a
    // repeated one still answers the first.
    sqlx::query("UPDATE moderation.decisions SET decided_at = decided_at - $2 WHERE case_id = $1")
        .bind(unhex(&removed_case))
        .bind(COMPLAINT_SECONDS + 2)
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let (status, refused) = site.complain(ada, &by_report(&adas)).await;
    assert_eq!(
        (status, refused["code"].as_str()),
        (StatusCode::CONFLICT, Some("complaint_expired"))
    );
    let adas_list = own_list(&site, ada, "reports").await;
    assert_eq!(complaint_of(&adas_list, &adas), json!({"state": "expired"}));
    assert_eq!(
        site.complain(author, &again).await,
        (StatusCode::OK, authors)
    );
}
