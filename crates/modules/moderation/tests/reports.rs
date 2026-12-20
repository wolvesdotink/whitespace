//! Reports and cases through the module's routes, on a real database:
//! who may report and read what, how reports gather in cases, the queue,
//! the staff log entry of a case read, the export and account deletion.
//!
//! This crate may not depend on the identity, posts or staff module, so
//! those are stand-ins:
//!
//! - An account request signed `test <account>` is that account's.
//! - A staff request signed `staff moderate` is the staff member
//!   [`MODERATOR`] with `moderate`, `staff none` a member without it, and
//!   any other is `not_staff`.
//! - The staff log is a table of `test_staff`, written on the caller's
//!   transaction.
//! - Published posts are rows of `test_posts.posts`; deleted accounts rows
//!   of `test_identity.deleted`.
//!
//! The tests in `bins/ws-api` run the module with the real collaborators.

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use tower::ServiceExt;
use ws_core::{
    AccountStanding, AppState, Caller, LookupFuture, ModuleRegistry, Problem, PublishedPosts,
    RequestVerifier, StaffCaller, StaffId, StaffLog, StaffLogEntry, StaffLogFuture,
    StaffRequestVerifier, StaffVerifyFuture, Standing, UnverifiedRequest, VerifyFuture,
};
use ws_moderation::Moderation;
use ws_protocol::{AccountId, ContentId, KeyId};

const MODERATOR: [u8; 16] = [0x99; 16];

const TEST_SCHEMA: &str = "
    CREATE SCHEMA test_posts;
    CREATE TABLE test_posts.posts (post_id bytea PRIMARY KEY, account bytea NOT NULL);
    CREATE SCHEMA test_identity;
    CREATE TABLE test_identity.deleted (account bytea PRIMARY KEY);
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
                "SELECT account FROM test_posts.posts WHERE post_id = $1 FOR SHARE",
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
}

struct Standings;

impl AccountStanding for Standings {
    fn lock_standing<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<Standing>> {
        Box::pin(async move {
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

#[sqlx::test(migrations = false)]
async fn the_export_holds_own_reports_and_a_deletion_keeps_them_without_the_account(pool: PgPool) {
    let site = Site::start(pool).await;
    let reported = post("reported");
    let (ada, bob) = (account(10), account(11));
    site.publish(reported, account(1)).await;
    let (_, received) = site.report(ada, &illegal(reported)).await;
    site.report(bob, &guideline(reported)).await;

    let exported = export(&site, ada).await;
    assert_eq!(
        exported,
        [json!({"kind": "report", "data": {
            "report_id": received["report_id"], "received_at": received["received_at"],
            "post_id": reported.to_text(), "category": "hate", "ground": "illegal",
            "explanation": "Calls for violence against a group.",
            "name": "Rowan Reporter", "email": "rowan@example.org"}})]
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
    let linked: Vec<Option<Vec<u8>>> =
        sqlx::query_scalar("SELECT reporter FROM moderation.reports ORDER BY received_at, ground")
            .fetch_all(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(linked.iter().filter(|r| r.is_none()).count(), 1);
    // The case still holds both reports and the notice of the deleted reporter.
    let case_id = site.queue().await[0]["case_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let (_, case) = site
        .staff_get(&format!("/moderation/cases/{case_id}"), "staff moderate")
        .await;
    assert_eq!(case["reports"].as_array().map(Vec::len), Some(2));
    assert_eq!(case["reports"][0]["contact"]["email"], "rowan@example.org");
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
