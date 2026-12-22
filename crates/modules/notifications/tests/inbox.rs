//! The notifications of an account on a real database: the events of a
//! removal of a post or a comment and of a decided report through the outbox, the account's read, the bound, and the deletion.
//!
//! This crate may not depend on the identity or moderation module, so a
//! request signed `test <account>` is that account's, and the deleted
//! accounts are the rows of `test_identity.deleted`. The tests in
//! `bins/ws-api` run the module with the real collaborators.

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use tower::ServiceExt;
use ws_core::{
    AccountDeleted, AccountStanding, AppState, Caller, CommentRemoved, ComplaintDecided,
    Dispatcher, DispatcherConfig, Event, LookupFuture, ModuleRegistry, PostRemoved, Problem,
    ProfileRemoved, ReportDecided, RequestVerifier, Standing, StoryRemoved, UnverifiedRequest,
    VerifyFuture,
};
use ws_notifications::Notifications;
use ws_protocol::{AccountId, KeyId};

struct Accounts;

impl RequestVerifier for Accounts {
    fn verify<'a>(&'a self, _pool: &'a PgPool, request: UnverifiedRequest<'a>) -> VerifyFuture<'a> {
        let seed = request
            .headers
            .get("whitespace-signature")
            .and_then(|value| value.to_str().ok()?.strip_prefix("test ")?.parse().ok());
        Box::pin(async move {
            let seed: u8 = seed.ok_or_else(|| Problem::new(StatusCode::UNAUTHORIZED))?;
            Ok(Caller::new(account(seed), KeyId::from_bytes([1; 32])))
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
            let deleted = self.deleted(conn, accounts).await?;
            Ok(accounts
                .iter()
                .map(|a| match deleted.contains(a) {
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

/// A payload under the removal's topic that is not a removal.
#[derive(Serialize, Deserialize)]
struct Junk {
    case_id: u8,
}

impl Event for Junk {
    const TOPIC: &'static str = PostRemoved::TOPIC;

    fn accounts(&self) -> Vec<AccountId> {
        Vec::new()
    }
}

fn account(seed: u8) -> AccountId {
    AccountId::from_bytes([seed; 16])
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The removal in the case `[n; 16]`, as 4 bytes big endian at the end, of
/// a post of the account `seed`.
fn removal(seed: u8, n: u32) -> PostRemoved {
    let mut case = [0; 16];
    case[12..].copy_from_slice(&n.to_be_bytes());
    PostRemoved {
        case_id: hex(&case),
        post_id: "00".repeat(33),
        account: Some(hex(account(seed).as_bytes())),
        delist_media: false,
    }
}

/// The decision of the case of the report `[n; 16]`, as `removal` builds
/// a case id, of the account `seed`.
fn decided(seed: u8, n: u32) -> ReportDecided {
    let removal = removal(seed, n);
    ReportDecided {
        report_id: removal.case_id,
        reporter: hex(account(seed).as_bytes()),
    }
}

/// The removal of a comment of the account `seed` in the case that
/// `removal` builds for `n`.
fn comment_removal(seed: u8, n: u32) -> CommentRemoved {
    let removal = removal(seed, n);
    CommentRemoved {
        case_id: removal.case_id,
        writer: hex(account(seed).as_bytes()),
    }
}

/// The removal of a story of the account `seed` in the case that
/// `removal` builds for `n`.
fn story_removal(seed: u8, n: u32) -> StoryRemoved {
    let removal = removal(seed, n);
    StoryRemoved {
        case_id: removal.case_id,
        account: removal.account,
        delist_media: false,
    }
}

/// The removal of the profile of the account `seed` in the case that
/// `removal` builds for `n`.
fn profile_removal(seed: u8, n: u32) -> ProfileRemoved {
    ProfileRemoved {
        case_id: removal(seed, n).case_id,
        account: hex(account(seed).as_bytes()),
    }
}

/// The decision of the complaint `[n; 16]`, as `removal` builds ids, of
/// the account `seed`.
fn complaint(seed: u8, n: u32) -> ComplaintDecided {
    let removal = removal(seed, n);
    ComplaintDecided {
        complaint_id: removal.case_id,
        complainant: hex(account(seed).as_bytes()),
    }
}

struct Site {
    router: Router,
    pool: PgPool,
    dispatcher: Dispatcher,
}

impl Site {
    async fn start(pool: PgPool) -> Self {
        let mut registry = ModuleRegistry::new();
        registry
            .register(Notifications::new())
            .unwrap_or_else(|err| panic!("{err}"));
        registry
            .migrate(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        sqlx::raw_sql("CREATE SCHEMA test_identity; CREATE TABLE test_identity.deleted (account bytea PRIMARY KEY);")
            .execute(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let state = AppState::new(pool.clone())
            .with_request_verifier(Accounts)
            .with_account_standing(Standings);
        let dispatcher = Dispatcher::new(state.clone(), &registry, DispatcherConfig::default())
            .unwrap_or_else(|err| panic!("{err}"));
        let (router, _) = registry.router().split_for_parts();
        Self {
            router: router.with_state(state),
            pool,
            dispatcher,
        }
    }

    /// Publishes each event and delivers every pending one.
    async fn deliver<E: Event>(&self, events: impl IntoIterator<Item = E>) {
        self.publish(events).await;
        self.run().await;
    }

    async fn publish<E: Event>(&self, events: impl IntoIterator<Item = E>) {
        let mut tx = self
            .pool
            .begin()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        for event in events {
            ws_core::publish(&mut tx, &event)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
        }
        tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    }

    async fn run(&self) {
        self.dispatcher
            .run_until_idle()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    async fn read(&self, seed: u8, query: &str) -> (StatusCode, Value) {
        let request = Request::builder()
            .uri(format!("/notifications/mine{query}"))
            .header("whitespace-signature", format!("test {seed}"))
            .body(Body::empty())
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

    /// The ids of every notification of `seed` newer than `newer_than`,
    /// page by page.
    async fn ids(&self, seed: u8, newer_than: i64) -> Vec<i64> {
        let (mut ids, mut query) = (Vec::new(), format!("?newer_than={newer_than}"));
        loop {
            let (status, page) = self.read(seed, &query).await;
            assert_eq!(status, StatusCode::OK, "{page}");
            let list = page["notifications"]
                .as_array()
                .cloned()
                .unwrap_or_default();
            ids.extend(list.iter().map(|n| n["id"].as_i64().unwrap_or_default()));
            match page["next_cursor"].as_str() {
                Some(cursor) => query = format!("?newer_than={newer_than}&cursor={cursor}"),
                None => return ids,
            }
        }
    }

    async fn rows(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM notifications.notifications")
            .fetch_one(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }
}

#[sqlx::test(migrations = false)]
async fn a_removal_and_a_decided_report_notify_their_account_once_and_nobody_else(pool: PgPool) {
    let site = Site::start(pool).await;
    // The removal of a post of account 1, and the decision of its case with
    // the reports of accounts 4 and 5; the removal of a comment of account 6;
    // the removals of a story of account 7 and of the profile of account 8;
    // decided complaints of accounts 1 (author), 4 (reporter) and 6 (writer).
    site.publish([removal(1, 7)]).await;
    site.publish([comment_removal(6, 10)]).await;
    site.publish([story_removal(7, 11)]).await;
    site.publish([profile_removal(8, 12)]).await;
    site.deliver([decided(4, 8), decided(5, 9)]).await;
    site.deliver([complaint(1, 20), complaint(4, 21), complaint(6, 22)])
        .await;
    let (status, page) = site.read(1, "").await;
    assert_eq!(status, StatusCode::OK, "{page}");
    let notifications = page["notifications"].as_array().expect("notifications");
    assert_eq!(notifications.len(), 2, "{page}");
    let about: Vec<Value> = notifications.iter().map(|n| n["about"].clone()).collect();
    assert_eq!(
        about,
        vec![
            json!({"kind": "complaint_decided", "complaint_id": complaint(1, 20).complaint_id}),
            json!({"kind": "post_removed", "case_id": format!("{}07", "00".repeat(15))}),
        ],
        "account 1"
    );
    // The same event delivered again finds its row.
    sqlx::query(
        "UPDATE ws_core.deliveries SET status = 'pending', attempts = 0, next_attempt_at = now()",
    )
    .execute(&site.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    site.run().await;
    let ran: Vec<i32> = sqlx::query_scalar("SELECT attempts FROM ws_core.deliveries")
        .fetch_all(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(ran, [1; 9], "the events were delivered again");
    let (_, page) = site.read(1, "").await;
    let after = page["notifications"].as_array().expect("after redelivery");
    assert_eq!(after.len(), 2, "redelivery adds no duplicate");
    assert!(
        after[0]["made_at"].as_i64().unwrap_or_default() > 0,
        "made_at is above zero"
    );
    for (label, seed, expected) in [
        (
            "reporter 4: complaint_decided then report_decided",
            4,
            json!([
                {"kind": "complaint_decided", "complaint_id": complaint(4, 21).complaint_id},
                {"kind": "report_decided", "report_id": decided(4, 8).report_id},
            ]),
        ),
        (
            "reporter 5: report_decided only",
            5,
            json!([
                {"kind": "report_decided", "report_id": decided(5, 9).report_id},
            ]),
        ),
        (
            "writer 6: complaint_decided then comment_removed",
            6,
            json!([
                {"kind": "complaint_decided", "complaint_id": complaint(6, 22).complaint_id},
                {"kind": "comment_removed", "case_id": removal(6, 10).case_id},
            ]),
        ),
        (
            "author 7: story_removed",
            7,
            json!([{"kind": "story_removed", "case_id": removal(7, 11).case_id}]),
        ),
        (
            "owner 8: profile_removed",
            8,
            json!([{"kind": "profile_removed", "case_id": removal(8, 12).case_id}]),
        ),
    ] {
        let (_, page) = site.read(seed, "").await;
        let got: Vec<Value> = page["notifications"]
            .as_array()
            .cloned()
            .unwrap_or_default()
            .iter()
            .map(|n| n["about"].clone())
            .collect();
        assert_eq!(Value::from(got), expected, "{label}");
    }
    assert_eq!(
        site.read(2, "").await,
        (
            StatusCode::OK,
            json!({"notifications": [], "next_cursor": null})
        )
    );
    for (label, query, status, code) in [
        (
            "two cursors",
            "?cursor=1&cursor=2",
            StatusCode::BAD_REQUEST,
            "malformed",
        ),
        (
            "a cursor that is no id",
            "?cursor=-1",
            StatusCode::BAD_REQUEST,
            "invalid_cursor",
        ),
        (
            "newer_than too long",
            "?newer_than=9999999999999999999",
            StatusCode::BAD_REQUEST,
            "invalid_cursor",
        ),
    ] {
        let (got, body) = site.read(1, query).await;
        assert_eq!((got, &body["code"]), (status, &json!(code)), "{label}");
    }
}

#[sqlx::test(migrations = false)]
async fn an_event_for_a_gone_account_or_that_does_not_parse_ends_without_one(pool: PgPool) {
    let site = Site::start(pool).await;
    sqlx::query("INSERT INTO test_identity.deleted VALUES ($1)")
        .bind(account(3).as_bytes().as_slice())
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let mut bad_case = removal(1, 1);
    bad_case.case_id = "zz".repeat(16);
    let mut bad_report = decided(4, 2);
    bad_report.report_id = "zz".repeat(16);
    // The removal of a post whose author was deleted before the decision.
    let mut nobody = removal(1, 1);
    nobody.account = None;
    site.deliver([removal(3, 1), bad_case, nobody]).await;
    site.deliver([decided(3, 1), bad_report, decided(4, 1)])
        .await;
    site.deliver([Junk { case_id: 1 }]).await;
    site.deliver([complaint(3, 1), complaint(4, 2)]).await;
    let attempts: Vec<(String, i32)> =
        sqlx::query_as("SELECT status, attempts FROM ws_core.deliveries")
            .fetch_all(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(attempts, vec![("done".to_owned(), 1); 9]);
    // The reporter and complainant whose account stands; the deleted one gets nothing.
    assert_eq!((site.rows().await, site.ids(4, 0).await), (2, vec![2, 1]));
}

#[sqlx::test(migrations = false)]
async fn the_list_keeps_the_newest_in_pages_and_gives_what_is_newer(pool: PgPool) {
    let site = Site::start(pool).await;
    let made = u32::try_from(ws_notifications::KEPT).unwrap_or_default() + 1;
    site.deliver((1..=made).map(|n| removal(1, n))).await;
    let newest = i64::from(made);
    let kept: Vec<i64> = (2..=newest).rev().collect();
    assert_eq!(site.ids(1, 0).await, kept);
    assert_eq!(site.ids(1, newest - 3).await, kept[..3]);
    assert_eq!(site.ids(1, newest).await, Vec::<i64>::new());
}

#[sqlx::test(migrations = false)]
async fn an_account_deletion_erases_its_notifications(pool: PgPool) {
    let site = Site::start(pool).await;
    site.deliver([removal(1, 1), removal(2, 1)]).await;
    site.deliver([AccountDeleted::new(&account(1))]).await;
    assert_eq!(site.ids(1, 0).await, Vec::<i64>::new());
    assert_eq!(site.ids(2, 0).await, vec![1]);
}
