//! The notifications of an account on a real database: the events of a
//! removal of a post or a comment and of a decided report through the outbox, the account's read, the bound, and the deletion. And the wake-ups of its
//! devices, by a push service of the test.
//!
//! This crate may not depend on the identity or moderation module, so a
//! request signed `test <account> <device>` is that device's, the device 9 is
//! signed out, and the deleted accounts are the rows of
//! `test_identity.deleted`. The tests in
//! `bins/ws-api` run the module with the real collaborators.

use std::cell::Cell;
use std::sync::{Arc, Mutex};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sqlx::{PgConnection, PgPool};
use tokio::sync::Mutex as Gate;
use tokio::task::JoinSet;
use tower::ServiceExt;
use ws_core::{
    AccountDeleted, AccountKeysChanged, AccountStanding, AppState, BlockCheck, Caller,
    CancellationToken, CommentRemoved, ComplaintDecided, DeviceKeyRecord, DeviceRevoked,
    Dispatcher, DispatcherConfig, Event, ExportSink, KeyDirectory, LookupFuture, MessagePushes,
    Module, ModuleRegistry, OrganisationKeyChanged, OrganisationRemoved, PostRemoved, Problem,
    ProfileRemoved, PushError, PushKind, PushProvider, PushText, ReportDecided, RequestVerifier,
    Standing, StoryRemoved, TaskExit, UnverifiedRequest, VerifyFuture, Wake, WakeFuture,
};
use ws_notifications::{MessageTargets, Notifications, wake_due};
use ws_protocol::{AccountId, KeyId, UnixTime};

struct Accounts;

impl RequestVerifier for Accounts {
    fn verify<'a>(&'a self, _pool: &'a PgPool, request: UnverifiedRequest<'a>) -> VerifyFuture<'a> {
        let header = request.headers.get("whitespace-signature");
        let seeds = header.and_then(|value| {
            let (account, device) = value
                .to_str()
                .ok()?
                .strip_prefix("test ")?
                .split_once(' ')?;
            Some((account.parse().ok()?, device.parse().ok()?))
        });
        Box::pin(async move {
            let (a, d) = seeds.ok_or_else(|| Problem::new(StatusCode::UNAUTHORIZED))?;
            Ok(Caller::new(account(a), device(d)))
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

impl KeyDirectory for Accounts {
    fn lock_device_key<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        key_id: &'a KeyId,
    ) -> LookupFuture<'a, Option<DeviceKeyRecord>> {
        Box::pin(async move {
            Ok(Some(DeviceKeyRecord {
                account: account(1),
                key: Vec::new(),
                revoked_at: (*key_id == device(9)).then(|| UnixTime::from_secs(1)),
            }))
        })
    }

    fn device_keys<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _key_ids: &'a [KeyId],
    ) -> LookupFuture<'a, Vec<(KeyId, DeviceKeyRecord)>> {
        not_needed()
    }

    fn hub_clock<'a>(&'a self, _conn: &'a mut PgConnection) -> LookupFuture<'a, UnixTime> {
        not_needed()
    }

    fn peek_hub_clock<'a>(&'a self, _conn: &'a mut PgConnection) -> LookupFuture<'a, UnixTime> {
        not_needed()
    }

    fn hub_clock_at_least<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _floor: UnixTime,
    ) -> LookupFuture<'a, UnixTime> {
        not_needed()
    }
}

fn not_needed<'a, T>() -> LookupFuture<'a, T> {
    Box::pin(async { Err(ws_core::LookupError::Internal("no push needs this lookup")) })
}

/// A push service that keeps whom it was asked to wake, with `news` before
/// those that show the text of an account with news, and answers with
/// `answer`. A push waits for `gate`, and one to the host `silent` for ever.
#[derive(Clone)]
struct Service {
    kind: PushKind,
    woken: Arc<Mutex<Vec<String>>>,
    answer: Arc<Mutex<Result<Wake, PushError>>>,
    gate: Arc<Gate<()>>,
}

impl PushProvider for Service {
    fn kind(&self) -> PushKind {
        self.kind
    }

    fn public_key(&self) -> Option<&str> {
        (self.kind == PushKind::Web).then_some("the-key")
    }

    fn accepts(&self, address: &str) -> bool {
        address.starts_with("https://push.example/") == (self.kind == PushKind::Web)
    }

    fn wake<'a>(&'a self, address: &'a str, text: PushText) -> WakeFuture<'a> {
        Box::pin(async move {
            let name = address.trim_start_matches("https://push.example/");
            let woken = match text {
                PushText::SignIn => name.to_owned(),
                PushText::News => format!("news {name}"),
            };
            self.woken.lock().expect("no panic").push(woken);
            if address.starts_with("https://silent/") {
                return std::future::pending().await;
            }
            let _open = self.gate.lock().await;
            self.answer.lock().expect("no panic").clone()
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

fn device(seed: u8) -> KeyId {
    KeyId::from_bytes([seed; 32])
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

/// The removal of an organisation that the account `seed` owns in the case
/// that `removal` builds for `n`.
fn organisation_removal(seed: u8, n: u32) -> OrganisationRemoved {
    OrganisationRemoved {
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

fn sign_in(new: u8) -> AccountKeysChanged {
    AccountKeysChanged::new(&account(1), &device(new))
}

fn web(name: &str) -> Value {
    json!({"kind": "web", "endpoint": format!("https://push.example/{name}")})
}

/// The account 3 blocks the account 2, and nobody else blocks anybody.
struct Blocks;

impl BlockCheck for Blocks {
    fn blocked_among<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        account: &'a AccountId,
        others: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        let between = [2, 3].map(|seed| AccountId::from_bytes([seed; 16]));
        let blocked = |other: &&AccountId| {
            *other != account && between.contains(other) && between.contains(account)
        };
        let blocked = others.iter().filter(blocked).copied().collect();
        Box::pin(async { Ok(blocked) })
    }

    fn lock_blocked_between<'a>(
        &'a self,
        _conn: &'a mut PgConnection,
        _a: &'a AccountId,
        _b: &'a AccountId,
    ) -> LookupFuture<'a, [bool; 2]> {
        not_needed()
    }
}

struct Site {
    router: Router,
    pool: PgPool,
    dispatcher: Dispatcher,
    state: AppState,
    service: Service,
}

impl Site {
    async fn start(pool: PgPool) -> Self {
        Self::start_with(pool, &[PushKind::Web]).await
    }

    async fn start_with(pool: PgPool, kinds: &[PushKind]) -> Self {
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
        let service = Service {
            kind: PushKind::Web,
            woken: Arc::default(),
            answer: Arc::new(Mutex::new(Ok(Wake::Taken))),
            gate: Arc::default(),
        };
        let mut state = AppState::new(pool.clone())
            .with_request_verifier(Accounts)
            .with_key_directory(Accounts)
            .with_account_standing(Standings);
        for &kind in kinds {
            let service = service.clone();
            state = state.with_push_provider(Service { kind, ..service });
        }
        let dispatcher = Dispatcher::new(state.clone(), &registry, DispatcherConfig::default())
            .unwrap_or_else(|err| panic!("{err}"));
        let (router, _) = registry.router().split_for_parts();
        Self {
            router: router.with_state(state.clone()),
            pool,
            dispatcher,
            state,
            service,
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
        let path = format!("mine{query}");
        self.call("GET", &path, (seed, 1), Body::empty()).await
    }

    async fn call(
        &self,
        method: &str,
        path: &str,
        signer: (u8, u8),
        body: Body,
    ) -> (StatusCode, Value) {
        let request = Request::builder()
            .method(method)
            .uri(format!("/notifications/{path}"))
            .header(
                "whitespace-signature",
                format!("test {} {}", signer.0, signer.1),
            )
            .body(body)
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

    async fn register(&self, signer: (u8, u8), target: Value) -> (StatusCode, Value) {
        self.call("PUT", "push", signer, Body::from(target.to_string()))
            .await
    }

    /// Registers the devices by their number as the name of the address.
    async fn devices(&self, signers: &[(u8, u8)]) {
        for signer in signers {
            let (status, body) = self.register(*signer, web(&signer.1.to_string())).await;
            assert_eq!(status, StatusCode::NO_CONTENT, "{body}");
        }
    }

    async fn choose(&self, signer: (u8, u8), choice: Value) -> (StatusCode, Value) {
        self.call("PUT", "push/news", signer, Body::from(choice.to_string()))
            .await
    }

    /// Chooses with the device `signer` whether messages wake its account.
    async fn choose_messages(&self, signer: (u8, u8), on: bool) {
        let choice = json!({"on": on});
        let answer = self
            .call(
                "PUT",
                "push/messages",
                signer,
                Body::from(choice.to_string()),
            )
            .await;
        assert_eq!(answer, (StatusCode::OK, choice));
    }

    /// A message of the account `sender` for `devices`, and the round after the
    /// seconds in which a read of the queue still drops its push.
    async fn message(&self, sender: u8, devices: &[u8]) -> Vec<String> {
        self.arrived(sender, devices).await;
        assert_eq!(self.round().await, [""; 0]);
        self.pauses_end().await;
        self.round().await
    }

    async fn arrived(&self, sender: u8, devices: &[u8]) {
        let devices: Vec<KeyId> = devices.iter().map(|d| device(*d)).collect();
        let mut conn = self.pool.acquire().await.expect("a connection");
        let targets = MessageTargets(Box::new(Blocks), Box::new(Standings));
        let sender = account(sender);
        let arrived = targets.arrived(&mut conn, &sender, &devices);
        arrived.await.expect("marks");
    }

    /// The device reads its queue.
    async fn reads_queue(&self, name: u8) {
        let mut conn = self.pool.acquire().await.expect("a connection");
        let targets = MessageTargets(Box::new(Blocks), Box::new(Standings));
        targets
            .read(&mut conn, &device(name))
            .await
            .expect("a read");
    }

    /// Sets when the next push for news may go out, in minutes from now.
    async fn next_news(&self, minutes: i32) {
        sqlx::query(
            "UPDATE notifications.push_choices SET next_at = now() + make_interval(mins => $1)",
        )
        .bind(minutes)
        .execute(&self.pool)
        .await
        .expect("updates");
    }

    /// The quiet hours that begin and end so many hours from this one.
    async fn quiet(&self, from: i32, to: i32) -> Value {
        let hours: (i32, i32) = sqlx::query_as(
            "SELECT (hour + $1) % 24, (hour + $2) % 24
             FROM (SELECT 24 + extract(hour FROM now() AT TIME ZONE 'UTC')::integer AS hour) h",
        )
        .bind(from)
        .bind(to)
        .fetch_one(&self.pool)
        .await
        .expect("an hour");
        json!({"when": "daily", "from": hours.0, "to": hours.1})
    }

    /// Chooses quiet hours with the device 1 of the account 1.
    async fn choose_quiet(&self, choice: Value) {
        let body = Body::from(choice.to_string());
        let answer = self.call("PUT", "push/quiet-hours", (1, 1), body).await;
        assert_eq!(answer, (StatusCode::OK, choice));
    }

    /// The quiet hours of the one account that has them end: what waits for
    /// that very time goes, and nothing else does.
    async fn quiet_hours_end(&self) {
        for statement in [
            "UPDATE notifications.push_choices c SET next_at = now() FROM notifications.quiet_hours q
             WHERE c.next_at = notifications.quiet_end(q.from_hour, q.to_hour, now())",
            "UPDATE notifications.push_targets t SET not_before = now(),
                 news_until = t.news_until - (t.not_before - now()),
                 message_next = t.message_next - (t.not_before - now())
             FROM notifications.quiet_hours q
             WHERE t.not_before = notifications.quiet_end(q.from_hour, q.to_hour, now())",
            "UPDATE notifications.quiet_hours
             SET from_hour = (to_hour + 1) % 24, to_hour = (to_hour + 2) % 24",
        ] {
            sqlx::query(statement)
                .execute(&self.pool)
                .await
                .expect("updates");
        }
    }

    async fn has_target(&self, signer: (u8, u8)) -> bool {
        let (status, body) = self.call("GET", "push", signer, Body::empty()).await;
        assert_eq!(status, StatusCode::OK, "{body}");
        !body["registered"].is_null()
    }

    /// Runs one round, and returns the addresses it sent to.
    async fn round(&self) -> Vec<String> {
        wake_due(&self.state, &PushKind::ALL)
            .await
            .expect("a round");
        let mut woken = std::mem::take(&mut *self.service.woken.lock().expect("no panic"));
        woken.sort();
        woken
    }

    /// A round whose `sends` pushes are all under way while `meanwhile` runs.
    async fn round_with(&self, sends: usize, meanwhile: impl Future<Output = ()>) -> Vec<String> {
        let closed = self.service.gate.lock().await;
        let over = Cell::new(false);
        let round = async {
            let woken = self.round().await;
            over.set(true);
            woken
        };
        let (round, ()) = tokio::join!(round, async {
            while !over.get() && self.service.woken.lock().expect("no panic").len() < sends {
                tokio::task::yield_now().await;
            }
            meanwhile.await;
            drop(closed);
        });
        round
    }

    /// The hour in which the pushes that wait are tried again passes.
    async fn tries_end(&self) {
        sqlx::query(
            "UPDATE notifications.push_targets
             SET not_before = now(), news_until = news_until - interval '61 minutes'",
        )
        .execute(&self.pool)
        .await
        .expect("updates");
    }

    /// Lets every pause end.
    async fn pauses_end(&self) {
        sqlx::query("UPDATE notifications.push_targets SET not_before = now()")
            .execute(&self.pool)
            .await
            .expect("updates");
    }

    fn answers(&self, answer: Result<Wake, PushError>) {
        *self.service.answer.lock().expect("no panic") = answer;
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
    // the removals of a story of account 7, of the profile of account 8 and
    // of an organisation of account 9;
    // decided complaints of accounts 1 (author), 4 (reporter) and 6 (writer).
    site.publish([removal(1, 7)]).await;
    site.publish([comment_removal(6, 10)]).await;
    site.publish([story_removal(7, 11)]).await;
    site.publish([profile_removal(8, 12)]).await;
    site.publish([organisation_removal(9, 13)]).await;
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
    assert_eq!(ran, [1; 10], "the events were delivered again");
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
        (
            "owner 9: organisation_removed",
            9,
            json!([{"kind": "organisation_removed", "case_id": removal(9, 13).case_id}]),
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
    // All but one of the rows the list keeps, written directly.
    let before = i64::from(made - 2);
    sqlx::query(
        "INSERT INTO notifications.notifications (account, seq, kind, subject, made_at)
         SELECT $1, n, 'post_removed', decode(lpad(to_hex(n), 32, '0'), 'hex'), 0
         FROM generate_series(1, $2) AS n",
    )
    .bind(&account(1).as_bytes()[..])
    .bind(before)
    .execute(&site.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("INSERT INTO notifications.last_ids VALUES ($1, $2)")
        .bind(&account(1).as_bytes()[..])
        .bind(before)
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    site.deliver([removal(1, made - 1), removal(1, made)]).await;
    let newest = i64::from(made);
    let kept: Vec<i64> = (2..=newest).rev().collect();
    assert_eq!(site.ids(1, 0).await, kept);
    assert_eq!(site.ids(1, newest - 3).await, kept[..3]);
    assert_eq!(site.ids(1, newest).await, Vec::<i64>::new());
}

#[sqlx::test(migrations = false)]
async fn an_account_deletion_erases_its_notifications(pool: PgPool) {
    let site = Site::start(pool).await;
    site.choose((1, 1), json!({"when": "as_it_happens"})).await;
    site.choose_quiet(json!({"when": "daily", "from": 22, "to": 7}))
        .await;
    site.deliver([removal(1, 1), removal(2, 1)]).await;
    site.deliver([AccountDeleted::new(&account(1))]).await;
    assert_eq!(site.ids(1, 0).await, Vec::<i64>::new());
    let (_, settings) = site.call("GET", "push", (1, 1), Body::empty()).await;
    assert_eq!(settings["news"], json!({"when": "off"}));
    assert_eq!(settings["quiet_hours"], json!({"when": "off"}));
    assert_eq!(site.ids(2, 0).await, vec![1]);
}

#[sqlx::test(migrations = false)]
async fn a_sign_in_wakes_every_other_device_and_those_within_an_hour_share_a_push(pool: PgPool) {
    let site = Site::start(pool).await;
    site.devices(&[(1, 1), (1, 2), (2, 4)]).await;
    site.publish([sign_in(3)]).await;
    // The new device registers before the event is delivered.
    site.devices(&[(1, 3)]).await;
    site.run().await;
    assert_eq!(site.round().await, ["1", "2"]);
    site.deliver([sign_in(3), sign_in(3)]).await;
    // To register again does not end the hour.
    site.devices(&[(1, 1)]).await;
    assert_eq!(site.round().await, [""; 0]);
    site.pauses_end().await;
    assert_eq!(site.round().await, ["1", "2"]);
    site.pauses_end().await;
    assert_eq!(site.round().await, [""; 0]);
}

/// The device that changed the key can be the thief's, so none is left out.
#[sqlx::test(migrations = false)]
async fn another_root_key_of_an_organisation_wakes_every_device_of_its_owner(pool: PgPool) {
    let site = Site::start(pool).await;
    site.devices(&[(1, 1), (1, 2), (2, 4)]).await;
    let changed = OrganisationKeyChanged {
        organisation: "0e".repeat(16),
        account: hex(account(1).as_bytes()),
        replaced: false,
    };
    site.deliver([changed]).await;
    assert_eq!(site.round().await, ["1", "2"]);
}

#[sqlx::test(migrations = false)]
async fn a_slow_push_holds_up_no_event_and_does_not_count_for_a_later_one(pool: PgPool) {
    let site = Site::start(pool).await;
    site.devices(&[(1, 1), (1, 2)]).await;
    site.deliver([sign_in(3)]).await;
    let round = site.round_with(2, async {
        site.deliver([sign_in(4)]).await;
        site.deliver([DeviceRevoked::new(&account(1), &device(2))])
            .await;
    });
    assert_eq!(round.await, ["1", "2"]);
    // A sign-in during the last push does not keep the revoked device.
    let round = site.round_with(1, site.deliver([sign_in(5)]));
    assert_eq!(round.await, ["2"]);
    assert!(!site.has_target((1, 2)).await);
    site.pauses_end().await;
    assert_eq!(site.round().await, ["1"]);
}

#[sqlx::test(migrations = false)]
async fn a_revoked_device_gets_one_last_push_and_leaves_the_export(pool: PgPool) {
    let site = Site::start(pool).await;
    site.devices(&[(1, 1), (1, 2), (2, 4)]).await;
    site.deliver([sign_in(3)]).await;
    assert_eq!(site.round().await, ["1", "2"]);
    // No push waits, and the hour after the last one has begun.
    let revoked = DeviceRevoked::new(&account(1), &device(1));
    site.deliver([revoked.clone()]).await;
    site.answers(Err(PushError("busy".to_owned())));
    assert_eq!(site.round().await, ["1"]);
    // The event again, and a later sign-in, neither renew nor keep it.
    site.deliver([revoked]).await;
    site.deliver([sign_in(5)]).await;
    assert_eq!(site.round().await, [""; 0]);
    let daily = json!({"when": "daily", "hour": 17});
    site.choose((1, 2), daily.clone()).await;
    site.choose_messages((1, 2), true).await;
    let quiet = json!({"when": "daily", "from": 22, "to": 7});
    site.choose_quiet(quiet.clone()).await;

    let (mut sink, mut chunks) = ExportSink::channel(8, 1 << 16);
    let header = ws_core::BundleHeader {
        account: String::new(),
        hub: String::new(),
        exported_at: 0,
    };
    let mut conn = site.pool.acquire().await.expect("a connection");
    let exports = [Notifications::new().account_export().expect("a section")];
    ws_core::write_bundle(
        &mut conn,
        &Standings,
        None,
        &exports,
        &account(1),
        &header,
        &mut sink,
    )
    .await
    .expect("exports");
    let bundle = chunks.recv().await.expect("a chunk").bytes;
    let lines: Vec<Value> = bundle
        .split(|b| *b == b'\n')
        .filter_map(|line| serde_json::from_slice(line).ok())
        .filter(|line: &Value| line["type"] == "record")
        .collect();
    let target = json!({"device_key_id": "02".repeat(32), "kind": "web"});
    let choice = json!({"news": daily, "told_up_to": 0});
    let records = [
        ("push_target", target),
        ("push_choice", choice),
        ("message_push_choice", json!({"on": true})),
        ("quiet_hours", quiet),
    ]
    .map(|(kind, data)| {
        json!({"type": "record", "section": "notifications", "kind": kind, "data": data})
    });
    assert_eq!(lines, records);
    site.choose((1, 2), json!({"when": "off"})).await;
    site.choose_messages((1, 2), false).await;

    site.answers(Ok(Wake::Taken));
    site.pauses_end().await;
    assert_eq!(site.round().await, ["1", "2"]);
    assert!(!site.has_target((1, 1)).await);
}

#[sqlx::test(migrations = false)]
async fn a_device_has_one_target_and_an_address_one_device(pool: PgPool) {
    let site = Site::start(pool).await;
    site.devices(&[(1, 1), (1, 2)]).await;
    // At once: two devices swap their addresses, and both take a third.
    for _ in 0..20 {
        for (one, two) in [("x", "y"), ("y", "x"), ("z", "z")] {
            let ((one, _), (two, _)) = tokio::join!(
                site.register((1, 1), web(one)),
                site.register((1, 2), web(two))
            );
            assert_eq!((one, two), (StatusCode::NO_CONTENT, StatusCode::NO_CONTENT));
        }
    }
    site.devices(&[(1, 1), (1, 2)]).await;
    site.register((1, 1), web("new")).await;
    site.deliver([sign_in(3)]).await;
    assert_eq!(site.round().await, ["2", "new"]);
    // Another account signs in on the installation of device 1.
    site.register((2, 4), web("new")).await;
    assert!(!site.has_target((1, 1)).await);
    assert!(site.has_target((2, 4)).await);
}

#[sqlx::test(migrations = false)]
async fn a_target_ends_with_its_device_its_account_and_its_address(pool: PgPool) {
    let site = Site::start(pool).await;
    site.devices(&[(1, 1), (1, 2), (1, 3), (2, 4)]).await;
    site.deliver([sign_in(5)]).await;
    let (status, _) = site.call("DELETE", "push", (1, 1), Body::empty()).await;
    assert_eq!(status, StatusCode::NO_CONTENT);
    let signed_out = DeviceRevoked {
        signed_out: true,
        ..DeviceRevoked::new(&account(1), &device(2))
    };
    site.deliver([signed_out]).await;
    site.answers(Ok(Wake::Gone));
    assert_eq!(site.round().await, ["3"]);
    for device in [1, 2, 3] {
        assert!(!site.has_target((1, device)).await, "{device}");
    }
    // Nor is there a last push of a kind the hub has no key for any more.
    site.devices(&[(1, 1)]).await;
    sqlx::query("UPDATE notifications.push_targets SET kind = 'apple' WHERE address LIKE '%/1'")
        .execute(&site.pool)
        .await
        .expect("updates");
    site.deliver([DeviceRevoked::new(&account(1), &device(1))])
        .await;
    assert!(!site.has_target((1, 1)).await);
    let (status, body) = site.register((1, 9), web("9")).await;
    assert_eq!(
        (status, &body["code"]),
        (StatusCode::CONFLICT, &json!("revoked"))
    );
    site.choose_messages((2, 4), true).await;
    // The deletion of the account wins over the last push.
    site.deliver([DeviceRevoked::new(&account(2), &device(4))])
        .await;
    site.deliver([AccountDeleted::new(&account(2))]).await;
    assert_eq!(site.round().await, [""; 0]);
    let (_, settings) = site.call("GET", "push", (2, 4), Body::empty()).await;
    assert_eq!(settings["registered"], Value::Null);
    assert_eq!(settings["messages"], json!(false));
}

#[sqlx::test(migrations = false)]
async fn a_failed_push_is_tried_again_after_a_pause_and_not_for_ever(pool: PgPool) {
    let site = Site::start(pool).await;
    site.devices(&[(1, 1), (1, 2)]).await;
    site.deliver([sign_in(3)]).await;
    site.deliver([DeviceRevoked::new(&account(1), &device(2))])
        .await;
    site.answers(Err(PushError("busy".to_owned())));
    assert_eq!(site.round().await, ["1", "2"]);
    // To register again ends the pause and the count.
    site.devices(&[(1, 1)]).await;
    assert_eq!(site.round().await, ["1"]);
    for tries in 2..=30 {
        site.pauses_end().await;
        assert_eq!(site.round().await, ["1", "2"], "try {tries}");
        assert_eq!(site.round().await, [""; 0], "no pause after try {tries}");
    }
    assert!(!site.has_target((1, 2)).await);
    // The target of the other device stays, and the next sign-in is told of
    // at once.
    site.answers(Ok(Wake::Taken));
    site.deliver([sign_in(3)]).await;
    assert_eq!(site.round().await, ["1"]);
}

#[sqlx::test(migrations = false)]
async fn a_target_the_hub_cannot_wake_is_refused(pool: PgPool) {
    let site = Site::start(pool).await;
    let (_, settings) = site.call("GET", "push", (1, 1), Body::empty()).await;
    assert_eq!(
        settings,
        json!({"kinds": ["web"], "application_server_key": "the-key", "registered": null, "news": {"when": "off"}, "messages": false, "quiet_hours": {"when": "off"}})
    );
    let elsewhere = json!({"kind": "web", "endpoint": "https://a.example/"});
    let iphone = json!({"kind": "apple", "token": "00fc"});
    let android = json!({"kind": "google", "installation_id": "dQw4"});
    for (target, status, code) in [
        (json!({"kind": "web"}), 400, "malformed"),
        (elsewhere, 422, "push_address_refused"),
        (web(&"a".repeat(2048)), 422, "push_address_refused"),
        (iphone, 422, "push_kind_unavailable"),
        (android, 422, "push_kind_unavailable"),
    ] {
        let (got, body) = site.register((1, 1), target).await;
        assert_eq!((got.as_u16(), &body["code"]), (status, &json!(code)));
    }
    for method in ["GET", "PUT", "DELETE"] {
        let body = Body::from(web("1").to_string());
        let (_, body) = site.call(method, "push?a=b", (1, 1), body).await;
        assert_eq!(body["code"], "malformed", "{method}");
    }
    assert!(!site.has_target((1, 1)).await);
}

#[sqlx::test(migrations = false)]
async fn a_phone_is_woken_through_the_service_of_its_kind(pool: PgPool) {
    let site = Site::start_with(pool, &PushKind::ALL).await;
    site.devices(&[(1, 1)]).await;
    let iphone = json!({"kind": "apple", "token": "00fc"});
    let android = json!({"kind": "google", "installation_id": "dQw4"});
    let distributor = json!({"kind": "unified_push", "endpoint": "up"});
    for (device, kind, target) in [
        (2, "apple", iphone),
        (3, "google", android),
        (5, "unified_push", distributor),
    ] {
        let (status, _) = site.register((1, device), target).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
        let (_, settings) = site.call("GET", "push", (1, device), Body::empty()).await;
        assert_eq!(
            settings["kinds"],
            json!(["web", "apple", "google", "unified_push"])
        );
        assert_eq!(settings["registered"], kind);
    }
    site.deliver([sign_in(4)]).await;
    assert_eq!(site.round().await, ["00fc", "1", "dQw4", "up"]);
}

/// It runs the tasks as the worker does, so it waits the seconds between two
/// looks at the table.
#[sqlx::test(migrations = false)]
async fn a_distributor_that_does_not_answer_holds_up_nobody(pool: PgPool) {
    let site = Site::start_with(pool, &PushKind::ALL).await;
    let stop = CancellationToken::new();
    let mut tasks = JoinSet::new();
    for task in Notifications::new().tasks() {
        tasks.spawn(task.run(site.state.clone(), stop.clone()));
    }
    let woken = async |address: &str| {
        let found = async {
            while !site
                .service
                .woken
                .lock()
                .expect("no panic")
                .iter()
                .any(|to| to.starts_with(address))
            {
                tokio::task::yield_now().await;
            }
        };
        let most = std::time::Duration::from_secs(20);
        assert!(
            tokio::time::timeout(most, found).await.is_ok(),
            "no push to {address}"
        );
    };
    let up = |endpoint: String| json!({"kind": "unified_push", "endpoint": endpoint});
    let silent = (10..50).map(|phone| ((1, phone), up(format!("https://silent/{phone}"))));
    let others = [
        ((2, 2), up("https://quick/2".to_owned())),
        ((2, 3), web("3")),
    ];
    for (signer, target) in silent.chain(others) {
        let (status, _) = site.register(signer, target).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
    }
    site.deliver([sign_in(8)]).await;
    woken("https://silent/").await;
    site.deliver([AccountKeysChanged::new(&account(2), &device(8))])
        .await;
    woken("https://quick/").await;
    woken("3").await;
    stop.cancel();
    while let Some(ended) = tasks.join_next().await {
        assert!(matches!(ended, Ok(TaskExit::ShutDown)), "{ended:?}");
    }
}

#[sqlx::test(migrations = false)]
async fn news_wakes_an_account_that_chose_it_once_an_hour_until_a_device_showed_it(pool: PgPool) {
    let site = Site::start(pool).await;
    site.devices(&[(1, 1), (1, 2), (2, 4)]).await;
    site.deliver([removal(1, 1)]).await;
    let choice = json!({"when": "as_it_happens"});
    let answer = site.choose((1, 1), choice.clone()).await;
    assert_eq!(answer, (StatusCode::OK, choice.clone()));
    let (_, settings) = site.call("GET", "push", (1, 2), Body::empty()).await;
    assert_eq!(settings["news"], choice);
    assert_eq!(site.round().await, [""; 0], "what was there before");

    site.deliver([removal(1, 2), removal(2, 2)]).await;
    let (one, two) = tokio::join!(
        wake_due(&site.state, &PushKind::ALL),
        wake_due(&site.state, &PushKind::ALL)
    );
    assert!(one.is_ok() && two.is_ok());
    assert_eq!(site.round().await, ["news 1", "news 2"]);
    site.deliver([removal(1, 3)]).await;
    // The same choice again does not end the hour.
    site.choose((1, 1), choice).await;
    assert_eq!(site.round().await, [""; 0]);
    // Asking for the mark is not looking at the list.
    site.read(1, "?newer_than=2").await;
    site.next_news(0).await;
    assert_eq!(site.round().await, ["news 1", "news 2"]);

    site.deliver([removal(1, 4)]).await;
    site.read(1, "").await;
    site.deliver([removal(1, 4)]).await;
    site.next_news(0).await;
    assert_eq!(site.round().await, [""; 0], "a device showed it");

    site.choose((1, 1), json!({"when": "off"})).await;
    site.deliver([removal(1, 5)]).await;
    assert_eq!(site.round().await, [""; 0]);
    site.deliver([sign_in(3)]).await;
    assert_eq!(site.round().await, ["1", "2"]);
}

#[sqlx::test(migrations = false)]
async fn a_daily_push_comes_at_its_hour_and_a_late_one_the_next_day(pool: PgPool) {
    let site = Site::start(pool).await;
    site.devices(&[(1, 1)]).await;
    for (device, choice, status, code) in [
        (1, json!({"when": "daily", "hour": 24}), 400, "malformed"),
        (1, json!({"when": "daily"}), 400, "malformed"),
        (9, json!({"when": "daily", "hour": 17}), 409, "revoked"),
    ] {
        let (got, body) = site.choose((1, device), choice).await;
        assert_eq!((got.as_u16(), &body["code"]), (status, &json!(code)));
    }
    let waits = || async {
        assert_eq!(site.round().await, [""; 0]);
        let next: bool = sqlx::query_scalar(
            "SELECT extract(hour FROM next_at AT TIME ZONE 'UTC') = 17
                 AND date_trunc('hour', next_at) = next_at
                 AND next_at > now() AND next_at <= now() + interval '24 hours'
             FROM notifications.push_choices",
        )
        .fetch_one(&site.pool)
        .await
        .expect("a choice");
        assert!(next, "the next 17:00");
    };
    site.choose((1, 1), json!({"when": "daily", "hour": 17}))
        .await;
    site.next_news(-30).await;
    site.deliver([removal(1, 1), removal(1, 2)]).await;
    waits().await;
    site.next_news(-59).await;
    assert_eq!(site.round().await, ["news 1"]);
    site.deliver([removal(1, 3)]).await;
    waits().await;
    // The hub was down at the hour.
    site.next_news(-61).await;
    waits().await;
    site.next_news(0).await;
    assert_eq!(site.round().await, ["news 1"]);
}

#[sqlx::test(migrations = false)]
async fn a_sign_in_never_waits_for_news(pool: PgPool) {
    let site = Site::start(pool).await;
    site.devices(&[(1, 1)]).await;
    site.choose((1, 1), json!({"when": "as_it_happens"})).await;
    let news = async |n| {
        site.pauses_end().await;
        site.deliver([removal(1, n)]).await;
        site.next_news(0).await;
    };
    // Not in the hour after news.
    news(1).await;
    assert_eq!(site.round().await, ["news 1"]);
    site.deliver([sign_in(3)]).await;
    assert_eq!(site.round().await, ["news 1"]);
    // Not while a push for news is under way.
    news(2).await;
    let round = site.round_with(1, site.deliver([sign_in(3)]));
    assert_eq!(round.await, ["news 1"]);
    assert_eq!(site.round().await, ["news 1"]);
    // Not for the next try of one.
    news(3).await;
    site.answers(Err(PushError("busy".to_owned())));
    assert_eq!(site.round().await, ["news 1"]);
    assert_eq!(site.round().await, [""; 0]);
    site.answers(Ok(Wake::Taken));
    site.deliver([sign_in(3)]).await;
    assert_eq!(site.round().await, ["news 1"]);
    // News itself waits for the hour after a sign-in, and is not sent once
    // its own hour is over.
    site.deliver([removal(1, 4)]).await;
    site.next_news(0).await;
    assert_eq!(site.round().await, [""; 0]);
    sqlx::query("UPDATE notifications.push_targets SET not_before = now(), news_until = now()")
        .execute(&site.pool)
        .await
        .expect("updates");
    assert_eq!(site.round().await, [""; 0]);
    site.deliver([sign_in(3)]).await;
    assert_eq!(site.round().await, ["news 1"]);
}

#[sqlx::test(migrations = false)]
async fn a_message_wakes_a_device_once_until_it_read_its_queue_or_an_hour_passed(pool: PgPool) {
    let site = Site::start(pool).await;
    site.devices(&[(1, 1), (1, 2), (2, 4), (3, 5), (4, 6)])
        .await;
    for signer in [(1, 1), (2, 4), (3, 5)] {
        site.choose_messages(signer, true).await;
    }
    let (_, settings) = site.call("GET", "push", (1, 2), Body::empty()).await;
    assert_eq!(settings["messages"], json!(true));
    // Not the sender's own device 4, nor 5, whose account blocks the sender,
    // nor 6, whose account chose nothing.
    let woken = site.message(2, &[1, 2, 4, 5, 6]).await;
    assert_eq!(woken, ["news 1", "news 2"]);
    assert_eq!(site.message(2, &[1, 2]).await, [""; 0]);
    site.reads_queue(1).await;
    assert_eq!(site.message(2, &[1, 2]).await, ["news 1"]);
    sqlx::query("UPDATE notifications.push_targets SET message_next = now()")
        .execute(&site.pool)
        .await
        .expect("updates");
    assert_eq!(site.message(2, &[1, 2]).await, ["news 1", "news 2"]);

    // A device that reads at once, as one that shows the conversation, gets
    // none, nor does one whose account turned it off meanwhile.
    site.reads_queue(1).await;
    site.reads_queue(2).await;
    site.arrived(2, &[1, 2]).await;
    site.reads_queue(1).await;
    site.pauses_end().await;
    assert_eq!(site.round().await, ["news 2"]);
    site.arrived(2, &[1]).await;
    site.choose_messages((1, 2), false).await;
    site.pauses_end().await;
    assert_eq!(site.round().await, [""; 0]);
    assert_eq!(site.message(2, &[1, 2]).await, [""; 0]);
}

#[sqlx::test(migrations = false)]
async fn reading_messages_drops_no_push_for_a_sign_in_or_for_news(pool: PgPool) {
    let site = Site::start(pool).await;
    site.devices(&[(1, 1)]).await;
    site.choose_messages((1, 1), true).await;
    site.arrived(2, &[1]).await;
    site.deliver([sign_in(3)]).await;
    site.reads_queue(1).await;
    site.pauses_end().await;
    assert_eq!(site.round().await, ["news 1"]);

    site.pauses_end().await;
    site.choose((1, 1), json!({"when": "as_it_happens"})).await;
    site.arrived(2, &[1]).await;
    site.deliver([removal(1, 1)]).await;
    site.next_news(0).await;
    // Marks the device for the news, and sends nothing yet.
    assert_eq!(site.round().await, [""; 0]);
    site.reads_queue(1).await;
    site.pauses_end().await;
    assert_eq!(site.round().await, ["news 1"]);
}

/// Of whole days, so that the test does not depend on when it runs.
#[sqlx::test(migrations = false)]
async fn quiet_hours_hold_from_their_first_minute_to_their_last_also_across_midnight(pool: PgPool) {
    let site = Site::start(pool).await;
    for (from, to, at, end) in [
        (22_i16, 7_i16, "01 21:59:59", None),
        (22, 7, "01 22:00:00", Some("02 07:00:00")),
        (22, 7, "02 00:00:00", Some("02 07:00:00")),
        (22, 7, "02 06:59:59", Some("02 07:00:00")),
        (22, 7, "02 07:00:00", None),
        (9, 12, "01 08:59:59", None),
        (9, 12, "01 09:00:00", Some("01 12:00:00")),
        (9, 12, "01 12:00:00", None),
        (23, 0, "01 23:30:00", Some("02 00:00:00")),
        (1, 0, "01 00:30:00", None),
    ] {
        let day = |time: &str| format!("2027-06-{time}+00");
        let ends: bool = sqlx::query_scalar(
            "SELECT notifications.quiet_end($1, $2, $3::timestamptz)
                 IS NOT DISTINCT FROM $4::timestamptz",
        )
        .bind(from)
        .bind(to)
        .bind(day(at))
        .bind(end.map(day))
        .fetch_one(&site.pool)
        .await
        .expect("an end");
        assert!(ends, "{from} to {to} at {at}");
    }
}

#[sqlx::test(migrations = false)]
async fn quiet_hours_that_are_none_are_refused(pool: PgPool) {
    let site = Site::start(pool).await;
    let hours = |from, to| json!({"when": "daily", "from": from, "to": to});
    for (device, choice, status, code) in [
        (1, hours(7, 7), 400, "malformed"),
        (1, hours(24, 7), 400, "malformed"),
        (1, hours(22, 24), 400, "malformed"),
        (1, json!({"when": "daily", "from": 22}), 400, "malformed"),
        (1, json!({}), 400, "malformed"),
        (9, hours(22, 7), 409, "revoked"),
    ] {
        let body = Body::from(choice.to_string());
        let (got, answer) = site
            .call("PUT", "push/quiet-hours", (1, device), body)
            .await;
        let got = (got.as_u16(), &answer["code"]);
        assert_eq!(got, (status, &json!(code)), "{choice}");
    }
    let (_, settings) = site.call("GET", "push", (1, 1), Body::empty()).await;
    assert_eq!(settings["quiet_hours"], json!({"when": "off"}));
    site.choose_quiet(hours(22, 7)).await;
    let (_, settings) = site.call("GET", "push", (1, 2), Body::empty()).await;
    assert_eq!(settings["quiet_hours"], hours(22, 7));
}

#[sqlx::test(migrations = false)]
async fn messages_in_quiet_hours_wake_a_device_once_when_they_end_unless_it_read_them(
    pool: PgPool,
) {
    let site = Site::start(pool).await;
    site.devices(&[(1, 1), (1, 2), (3, 5)]).await;
    site.choose_messages((1, 1), true).await;
    site.choose_messages((3, 5), true).await;
    site.choose_quiet(site.quiet(-1, 2).await).await;
    assert_eq!(site.message(4, &[1, 2, 5]).await, ["news 5"]);
    assert_eq!(site.message(4, &[1, 2]).await, [""; 0]);
    site.reads_queue(2).await;
    site.quiet_hours_end().await;
    // Also one that the push service takes when the hour for its tries is over.
    let push = site.round_with(1, site.tries_end());
    assert_eq!(push.await, ["news 1"]);
    // The hour until the next one counts from this push.
    assert_eq!(site.message(4, &[1]).await, [""; 0]);
    // One whose hour was over before the quiet hours does not come after them.
    site.arrived(4, &[2]).await;
    site.tries_end().await;
    site.choose_quiet(site.quiet(-1, 2).await).await;
    assert_eq!(site.round().await, [""; 0]);
    site.quiet_hours_end().await;
    assert_eq!(site.round().await, [""; 0]);
}

#[sqlx::test(migrations = false)]
async fn news_in_quiet_hours_wakes_once_when_they_end_unless_a_device_showed_it(pool: PgPool) {
    let site = Site::start(pool).await;
    site.devices(&[(1, 1), (1, 2)]).await;
    let quiet = site.quiet(-1, 2).await;
    let daily = json!({"when": "daily", "hour": quiet["from"]});
    for (n, choice) in [(1, json!({"when": "as_it_happens"})), (4, daily)] {
        site.choose((1, 1), choice.clone()).await;
        for showed in [false, true] {
            site.choose_quiet(quiet.clone()).await;
            let n = if showed { n + 2 } else { n };
            site.deliver([removal(1, n), removal(1, n + 1)]).await;
            site.next_news(0).await;
            assert_eq!(site.round().await, [""; 0], "{choice}");
            if showed {
                site.read(1, "").await;
            }
            site.quiet_hours_end().await;
            let told: &[&str] = if showed { &[] } else { &["news 1", "news 2"] };
            assert_eq!(site.round().await, told, "{choice}, showed: {showed}");
            assert_eq!(site.round().await, [""; 0], "{choice}, once");
        }
    }
}

#[sqlx::test(migrations = false)]
async fn a_sign_in_and_a_revocation_wake_at_once_in_quiet_hours(pool: PgPool) {
    let site = Site::start(pool).await;
    site.devices(&[(1, 1), (1, 2)]).await;
    site.choose_messages((1, 1), true).await;
    site.choose_quiet(site.quiet(-1, 2).await).await;
    // Also in place of a message that waits for the end.
    assert_eq!(site.message(2, &[1]).await, [""; 0]);
    site.deliver([sign_in(3)]).await;
    assert_eq!(site.round().await, ["news 1", "news 2"]);
    // The person looks. The pause after that push ends in the quiet hours.
    site.reads_queue(1).await;
    assert_eq!(site.message(2, &[1]).await, [""; 0]);
    site.deliver([DeviceRevoked::new(&account(1), &device(2))])
        .await;
    assert_eq!(site.round().await, ["news 2"]);
    site.quiet_hours_end().await;
    assert_eq!(site.round().await, ["news 1"]);
}

#[sqlx::test(migrations = false)]
async fn what_waits_for_the_end_of_quiet_hours_follows_a_new_choice(pool: PgPool) {
    let site = Site::start(pool).await;
    site.devices(&[(1, 1), (1, 2)]).await;
    site.choose_messages((1, 1), true).await;
    let (quiet, longer) = (site.quiet(-1, 2).await, site.quiet(-1, 4).await);
    let later = site.quiet(3, 5).await;
    let off = json!({"when": "off"});
    let as_it_happens = json!({"when": "as_it_happens"});
    for (n, choice, goes) in [(1, &longer, false), (2, &later, true), (3, &off, true)] {
        // The message alone, then the news alone.
        site.choose_quiet(quiet.clone()).await;
        assert_eq!(site.message(2, &[1]).await, [""; 0]);
        site.choose_quiet(choice.clone()).await;
        let told: &[&str] = if goes { &["news 1"] } else { &[] };
        assert_eq!(site.round().await, told, "a message, {choice}");
        site.quiet_hours_end().await;
        let told: &[&str] = if goes { &[] } else { &["news 1"] };
        assert_eq!(site.round().await, told, "a message, later, {choice}");
        site.reads_queue(1).await;

        site.choose((1, 1), as_it_happens.clone()).await;
        site.choose_quiet(quiet.clone()).await;
        site.deliver([removal(1, n)]).await;
        assert_eq!(site.round().await, [""; 0]);
        site.choose_quiet(choice.clone()).await;
        let told: &[&str] = if goes { &["news 1", "news 2"] } else { &[] };
        assert_eq!(site.round().await, told, "news, {choice}");
        site.choose((1, 1), off.clone()).await;
    }
    // What goes now is tried for an hour from now, and not until the hours end.
    site.choose_quiet(quiet.clone()).await;
    assert_eq!(site.message(2, &[1]).await, [""; 0]);
    site.choose_quiet(off.clone()).await;
    site.tries_end().await;
    assert_eq!(site.round().await, [""; 0]);
    // A daily push at the hour at which they end waits for its own hour.
    site.choose((1, 1), json!({"when": "daily", "hour": quiet["to"]}))
        .await;
    site.choose_quiet(quiet.clone()).await;
    site.deliver([removal(1, 9)]).await;
    site.choose_quiet(off).await;
    assert_eq!(site.round().await, [""; 0]);
}
