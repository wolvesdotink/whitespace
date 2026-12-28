//! `/payments/support`, what becomes of it in the exports and after a
//! deletion, against the provider double.

#![allow(dead_code, reason = "these tests use part of the shared helpers")]

use crate::common;
use crate::site;

use std::sync::Arc;

use axum::body::Body;
use axum::http::Request;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use site::{Reply, Site, TestBlockCheck, TestStanding, account, hex};
use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use ws_core::payment_double::{Fault, InMemoryProvider};
use ws_core::{
    AccountHolder, AccountStatus, AccountSuspended, AppState, BalanceTransactionKind, BasisPoints,
    ChargeId, CheckoutId, CheckoutState, Currency, DisputeStatus, FixedRate, Money, PaymentCosts,
    PaymentProvider, Refund, RefundStatus, WebhookEvent,
};
use ws_payments::{
    LedgerTotals, PaymentService, Payments, SupportKind, SupportTerms, closing_step, refund_step,
    transfer_step,
};
use ws_protocol::{AccountId, UnixTime};

/// The giver, the recipient, and somebody else who can receive.
const ADA: AccountId = AccountId::from_bytes([1; 16]);
const BEN: AccountId = AccountId::from_bytes([2; 16]);
const CLEO: AccountId = AccountId::from_bytes([3; 16]);

/// The operator's text for supporters.
const TERMS: &str = "Your support is a gift.";
const DAY: i64 = 24 * 60 * 60;

fn version(terms: &str) -> String {
    hex(&Sha256::digest(terms))
}

struct Hub {
    site: Site,
    provider: Arc<InMemoryProvider>,
    service: PaymentService,
    /// The database's time at the start, which is the double's.
    now: i64,
}

/// Ada gives Ben 10.00 euros in the payment `id`.
fn gift(id: u8) -> Value {
    json!({
        "id": hex(&[id; 16]), "recipient": hex(BEN.as_bytes()), "amount": 1000,
        "visibility": "recipient", "adult": true, "words": 1, "terms": version(TERMS),
    })
}

/// Ada gives the platform 10.00 euros in the payment `id`.
fn to_platform(id: u8) -> Value {
    let unnamed = with(gift(id), "visibility", json!("unnamed"));
    with(
        with(unnamed, "recipient", Value::Null),
        "platform",
        json!(true),
    )
}

fn with(mut gift: Value, member: &str, value: Value) -> Value {
    gift[member] = value;
    gift
}

impl Hub {
    /// Three people, of whom Ben and Cleo can receive. A person can give
    /// 25.00 euros in a day and get 40.00.
    async fn start(pool: PgPool) -> Self {
        let provider = Arc::new(InMemoryProvider::new(b"secret"));
        let service = PaymentService {
            rates: Arc::new(FixedRate::new(BasisPoints::new(825).unwrap())),
            support_page: "https://app.example/given".to_owned(),
            giver_cap: 2500,
            recipient_cap: 4000,
            ..common::service(provider.clone())
        };
        let state = service.clone();
        let terms = SupportTerms::new([TERMS.to_owned()]);
        let state = |app: ws_core::AppState| app.with_extension(state).with_extension(terms);
        let site = Site::with_state(pool, Payments::new(), state).await;
        for seed in 1..=3 {
            site.person(seed).await;
        }
        let set_up = "INSERT INTO payments.payees (account, connected_account, state) \
             SELECT account, 'acct_' || get_byte(account, 0), 'enabled' \
             FROM test_identity.accounts WHERE get_byte(account, 0) > 1";
        site.run(&[set_up]).await;
        let now = site.count("SELECT floor(extract(epoch FROM now()))::bigint");
        let now = now.await;
        provider.set_time(now);
        provider.move_balance(BalanceTransactionKind::TopUp, 100_000, Currency::Eur);
        Self {
            site,
            provider,
            service,
            now,
        }
    }

    async fn give(&self, giver: AccountId, gift: &Value) -> Reply {
        let body = gift.clone();
        self.site.tell("POST", giver, "/support", body).await
    }

    /// The first page of a list, `support` or `received`.
    async fn listed(&self, who: AccountId, list: &str) -> Vec<Value> {
        let reply = self.site.ask("GET", who, &format!("/{list}")).await;
        let payments = reply.assert_status(OK)["payments"].as_array();
        payments.unwrap().clone()
    }

    /// `giver` gives and pays, and the hub hears of it.
    async fn paid(&self, giver: AccountId, gift: &Value) -> ChargeId {
        let page = session(&self.give(giver, gift).await);
        let charge = self.pay(&page);
        self.hear(&page).await;
        charge
    }

    /// Ada's gift, and the session she can pay it in.
    async fn open(&self, gift: &Value) -> CheckoutId {
        session(&self.give(ADA, gift).await)
    }

    async fn read(&self, who: AccountId, id: u8) -> Reply {
        let path = format!("/support/{}", hex(&[id; 16]));
        self.site.ask("GET", who, &path).await
    }

    /// What Ada learns before she gives something to `seed`.
    async fn terms(&self, seed: u8) -> Reply {
        let path = format!("/recipients/{}", hex(&[seed; 16]));
        self.site.ask("GET", ADA, &path).await
    }

    async fn state(&self, id: u8) -> Value {
        self.read(ADA, id).await.assert_status(OK)["state"].clone()
    }

    /// Takes a lock. Await what this answers together with `count` requests:
    /// it releases the lock once all of them wait.
    async fn hold(&self, lock: &'static str, count: i64) -> impl Future<Output = ()> {
        let mut tx = self.site.pool.begin().await.unwrap();
        sqlx::query(lock).execute(&mut *tx).await.unwrap();
        async move {
            self.site.until_waiting(count).await;
            tx.commit().await.unwrap();
        }
    }

    async fn tell(&self, event: WebhookEvent) -> u16 {
        let (payload, signature) = self.provider.webhook_payload(&event);
        let request = Request::post("/payments/webhook")
            .header("stripe-signature", signature)
            .body(Body::from(payload));
        self.site.send(request.unwrap()).await.status.as_u16()
    }

    /// The giver pays. The hub has not heard of it.
    fn pay(&self, session: &CheckoutId) -> ChargeId {
        let charge = self.provider.complete_checkout(session).unwrap();
        let fee = Money::new(50, Currency::Eur);
        self.provider.settle_charge(&charge, fee).unwrap();
        charge
    }

    async fn hear(&self, session: &CheckoutId) {
        let event = WebhookEvent::CheckoutChanged(session.clone());
        assert_eq!(self.tell(event).await, 204);
    }

    /// The part of [`Self::work`] that ends sessions and finds late charges.
    async fn close(&self, after: i64) -> UnixTime {
        let now = self.now + after;
        self.provider.set_time(now);
        let now = UnixTime::from_secs(now.unsigned_abs());
        let state = AppState::new(self.site.pool.clone());
        while !matches!(closing_step(&state, &self.service, now).await, Ok(false)) {}
        now
    }

    /// What the worker does `after` seconds after the start.
    async fn work(&self, after: i64) {
        let now = self.close(after).await;
        let pool = &self.site.pool;
        while !matches!(refund_step(pool, &self.service, now).await, Ok(false)) {}
    }

    async fn is_open(&self, session: &CheckoutId) -> bool {
        let read = self.provider.read_checkout(session).await.unwrap();
        matches!(read.state, CheckoutState::Open { .. })
    }

    async fn refunds(&self) -> Vec<Refund> {
        self.provider.list_refunds(0).await.unwrap()
    }

    /// How many payments the hub stored.
    async fn stored(&self) -> i64 {
        let count = "SELECT count(*) FROM payments.payments";
        self.site.count(count).await
    }
}

const OK: axum::http::StatusCode = axum::http::StatusCode::OK;

#[track_caller]
fn is(reply: &Reply, status: u16, code: &str) {
    assert_eq!(reply.status.as_u16(), status, "{:#}", reply.body);
    assert_eq!(reply.body["code"], code, "{:#}", reply.body);
}

#[track_caller]
fn session(reply: &Reply) -> CheckoutId {
    let url = reply.assert_status(OK)["url"].as_str().unwrap();
    let id = url.strip_prefix("https://checkout.example.com/").unwrap();
    CheckoutId::new(id.to_owned())
}

#[sqlx::test(migrations = false)]
async fn a_payment_has_one_page_to_pay_on_however_often_it_is_asked_for(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let gift_1 = gift(1);
    for fault in [Fault::AnswerLost, Fault::NotBegun, Fault::Refused] {
        hub.provider.fail_next(fault);
        let failed = hub.give(ADA, &gift_1).await;
        is(&failed, 503, "provider_unavailable");
    }
    // Two requests that both have a session before either is stored: this lock
    // lets a new end of the row pass and holds up a new session.
    let release = hub
        .hold("SELECT 1 FROM payments.support FOR KEY SHARE", 2)
        .await;
    let (one, two) = (hub.give(ADA, &gift_1), hub.give(ADA, &gift_1));
    let (one, two, ()) = tokio::join!(one, two, release);
    let page = session(&one);
    assert_eq!(one.header("cache-control"), Some("no-store"));
    let again = hub.give(ADA, &gift_1).await;
    assert_eq!((&two.body, &again.body), (&one.body, &one.body));
    assert!(one.body["expires_at"].as_i64().unwrap() >= hub.now + 30 * 60);

    for (giver, other) in [
        (ADA, with(gift(1), "amount", json!(1001))),
        (ADA, with(gift(1), "visibility", json!("public"))),
        (ADA, with(gift(1), "recipient", json!(hex(CLEO.as_bytes())))),
        (CLEO, gift(1)),
    ] {
        is(&hub.give(giver, &other).await, 409, "payment_id_taken");
    }
    // A block that comes later does not show in a repeat.
    TestBlockCheck::block(&hub.site.pool, BEN, ADA).await;
    assert_eq!(hub.give(ADA, &gift_1).await.body, one.body);
    hub.pay(&page);
    is(&hub.give(ADA, &gift_1).await, 409, "support_closed");
    assert_eq!(hub.stored().await, 1);
}

#[sqlx::test(migrations = false)]
async fn a_refusal_stores_nothing_and_does_not_say_what_is_with_the_recipient(pool: PgPool) {
    let hub = Hub::start(pool).await;
    for (member, value, status, code) in [
        ("adult", json!(false), 400, "malformed"),
        ("visibility", json!("friends"), 400, "malformed"),
        ("words", json!(2), 409, "words_outdated"),
        ("terms", json!(version("")), 409, "terms_not_current"),
        ("amount", json!(199), 422, "amount_too_small"),
        ("amount", json!(2501), 409, "support_limit_reached"),
    ] {
        let refused = hub.give(ADA, &with(gift(1), member, value)).await;
        is(&refused, status, code);
    }

    let to = |seed: u8| with(gift(1), "recipient", json!(hex(&[seed; 16])));
    // 4: no account. 5: deleted. 6: never set up. 7: under review. 8 and 9:
    // a block, from either side. 10: staff hold back the transfers.
    for seed in 5..=10 {
        hub.site.person(seed).await;
    }
    let states = "INSERT INTO payments.payees (account, state) \
         SELECT account, CASE get_byte(account, 0) WHEN 7 THEN 'in_review' ELSE 'enabled' END \
         FROM test_identity.accounts WHERE get_byte(account, 0) IN (1, 5, 7, 8, 9, 10)";
    let suspend = "UPDATE payments.payees SET suspended = get_byte(account, 0) = 10";
    hub.site.run(&[states, suspend]).await;
    TestStanding::delete(&hub.site.pool, account(5)).await;
    TestBlockCheck::block(&hub.site.pool, account(8), ADA).await;
    TestBlockCheck::block(&hub.site.pool, ADA, account(9)).await;
    // Cleo can receive, but not from herself.
    let own = hub.give(CLEO, &to(3)).await;
    is(&own, 409, "cannot_receive");
    let mut terms = json!({
        "can_receive": false, "minimum": 200, "maximum": 2500, "commission_basis_points": 825,
        "monthly": true, "supporters_shown": false,
    });
    assert_eq!(hub.terms(1).await.assert_status(OK), &terms, "herself");
    for seed in 4..=10 {
        assert_eq!(hub.give(ADA, &to(seed)).await, own, "account {seed}");
        assert_eq!(hub.terms(seed).await.body, terms, "account {seed}");
    }
    assert_eq!(hub.stored().await, 0);

    // Ben has open sessions over 35.00 of his 40.00 euros.
    for (id, giver, amount) in [(2, CLEO, 2500), (3, ADA, 1000)] {
        let given = with(gift(id), "amount", json!(amount));
        hub.give(giver, &given).await.assert_status(OK);
    }
    assert_eq!(hub.give(ADA, &gift(1)).await, own, "his cap");
    // This refusal tells of the cap only to somebody who gives.
    terms["can_receive"] = json!(true);
    assert_eq!(hub.terms(2).await.body, terms);
    assert_eq!(hub.stored().await, 2);
}

#[sqlx::test(migrations = false)]
async fn the_cap_of_a_day_counts_what_is_paid_and_what_can_still_be_paid(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let of = |id| with(gift(id), "amount", json!(1250));
    // Of three requests at once, two fit. The block check comes after the
    // sums, so all three would pass if they did not wait for each other.
    let (a, b, c) = (of(1), of(2), of(3));
    let (a, b, c) = (hub.give(ADA, &a), hub.give(ADA, &b), hub.give(ADA, &c));
    let release = hub.hold("LOCK TABLE test_social.blocks", 3).await;
    let (a, b, c, ()) = tokio::join!(a, b, c, release);
    let mut opened = Vec::new();
    for reply in [&a, &b, &c] {
        if reply.status == OK {
            opened.push(session(reply));
        } else {
            is(reply, 409, "support_limit_reached");
        }
    }
    let [ends, paid] = &opened[..] else {
        panic!("{opened:?}");
    };
    let full = hub.give(ADA, &of(4)).await;
    is(&full, 409, "support_limit_reached");

    hub.provider.expire_checkout(ends).await.unwrap();
    hub.hear(ends).await;
    hub.pay(paid);
    hub.hear(paid).await;
    // One place is free. A call without an answer takes it for a while.
    hub.provider.fail_next(Fault::NotBegun);
    let failed = hub.give(ADA, &of(5)).await;
    is(&failed, 503, "provider_unavailable");
    is(&hub.give(ADA, &of(6)).await, 409, "support_limit_reached");
    let pass = "UPDATE payments.support SET expires_at = expires_at - 36 * 60";
    hub.site.run(&[pass]).await;
    hub.open(&of(6)).await;
    is(&hub.give(ADA, &of(7)).await, 409, "support_limit_reached");
    // A day later the paid one counts no more.
    let pass = "UPDATE payments.support SET expires_at = expires_at - 86400 \
                WHERE payment IN (SELECT id FROM payments.payments WHERE charge_id IS NOT NULL)";
    hub.site.run(&[pass]).await;
    hub.open(&of(7)).await;
}

#[sqlx::test(migrations = false)]
async fn only_the_giver_reads_what_became_of_a_payment(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let (ends, page) = (hub.open(&gift(1)).await, hub.open(&gift(2)).await);
    hub.provider.expire_checkout(&ends).await.unwrap();
    hub.hear(&ends).await;
    assert_eq!(hub.state(1).await, "ended");

    let view = hub.read(ADA, 2).await;
    let view = view.assert_status(OK);
    let shown = ["state", "recipient", "visibility", "amount", "paid_at"].map(|name| &view[name]);
    let ben = hex(&[2; 16]);
    assert_eq!(
        json!(shown),
        json!(["open", ben, gift(2)["visibility"], 1000, null])
    );
    let unknown = hub.read(ADA, 9).await;
    is(&unknown, 404, "payment_not_found");

    let charge = hub.pay(&page);
    hub.hear(&page).await;
    let paid = hub.read(ADA, 2).await;
    assert_eq!(paid.body["state"], "paid");
    for other in [BEN, CLEO] {
        assert_eq!(hub.read(other, 2).await, unknown);
    }
    assert!(paid.body["paid_at"].as_i64() >= paid.body["opened_at"].as_i64());

    for (amount, end, state) in [
        (400, DisputeStatus::Won, "paid"),
        (400, DisputeStatus::Lost, "partly_given_back"),
    ] {
        let dispute = hub.provider.open_dispute(&charge, amount, 0).unwrap();
        let changed = WebhookEvent::DisputeChanged(dispute.clone());
        assert_eq!(hub.tell(changed.clone()).await, 204);
        assert_eq!(hub.state(2).await, "disputed");
        hub.provider.end_dispute(&dispute, end).unwrap();
        assert_eq!(hub.tell(changed).await, 204);
        assert_eq!(hub.state(2).await, state);
    }

    let page = hub.open(&with(gift(3), "amount", json!(500))).await;
    let charge = hub.pay(&page);
    hub.hear(&page).await;
    let refund = hub.provider.create_refund(&charge, "r").await.unwrap().id;
    let changed = WebhookEvent::RefundChanged(refund.clone());
    assert_eq!(hub.tell(changed.clone()).await, 204);
    assert_eq!(hub.state(3).await, "given_back");
    let failed = RefundStatus::Failed;
    hub.provider.move_refund(&refund, failed).unwrap();
    assert_eq!(hub.tell(changed).await, 204);
    assert_eq!(hub.state(3).await, "paid", "the money did not arrive");
}

#[sqlx::test(migrations = false)]
async fn a_list_names_a_giver_only_as_they_chose_and_the_export_says_the_same(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let given = |id, visibility: &str| with(gift(id), "visibility", json!(visibility));
    for (id, visibility) in (1..).zip(["recipient", "unnamed", "public"]) {
        let given = with(given(id, visibility), "amount", json!(500 + i32::from(id)));
        hub.paid(ADA, &given).await;
    }
    // Paid, but the provider has not named its fee, so the ledger lacks it.
    let given = with(given(4, "public"), "amount", json!(300));
    let page = hub.open(&given).await;
    hub.provider.complete_checkout(&page).unwrap();
    hub.tell(WebhookEvent::CheckoutChanged(page)).await;

    // 8.25 percent of the amount and the provider's 50 cents.
    let ada = hex(ADA.as_bytes());
    let received = hub.listed(BEN, "received").await;
    let shown = |members: &[&str], list: &[Value]| {
        let row = |row: &Value| members.iter().map(|name| row[name].clone()).collect();
        list.iter().map(row).collect::<Vec<Vec<Value>>>()
    };
    let members = ["amount", "giver", "fee", "commission", "share", "state"];
    let expected = json!([
        [503, ada, 50, 41, 412, "arriving"],
        [502, null, 50, 41, 411, "arriving"],
        [501, ada, 50, 41, 410, "arriving"],
    ]);
    assert_eq!(json!(shown(&members, &received)), expected);

    let list = hub.listed(ADA, "support").await;
    let members = ["amount", "recipient", "commission", "state"];
    let ben = hex(BEN.as_bytes());
    let expected = json!([
        [300, ben, null, "paid"],
        [503, ben, 41, "paid"],
        [502, ben, 41, "paid"],
        [501, ben, 41, "paid"],
    ]);
    assert_eq!(json!(shown(&members, &list)), expected);
    assert_eq!(hub.read(ADA, 4).await.body, list[0]);
    assert!(list.iter().all(|row| row["terms"] == version(TERMS)));

    for (who, route, whole) in [(ADA, "support", &list), (BEN, "received", &received)] {
        let route = format!("/{route}");
        let ids = hub.site.follow(who, &route, "payments", "id").await;
        let whole: Vec<_> = whole.iter().map(|row| row["id"].clone()).collect();
        assert_eq!(json!(ids), json!(whole), "{route}");
    }
    for (who, route) in [(BEN, "support"), (ADA, "received"), (CLEO, "received")] {
        assert_eq!(hub.listed(who, route).await, [json!(null); 0], "{route}");
    }

    let export = async |who, list: &[Value], kind| {
        let mut records = hub.site.export(who).await;
        records.retain(|record| record["kind"] != "received_year");
        assert!(records.iter().all(|record| record["kind"] == kind));
        let payments = records.iter().map(|record| &record["data"]["payment"]);
        assert_eq!(
            payments.collect::<Vec<_>>(),
            list.iter().collect::<Vec<_>>()
        );
    };
    export(ADA, &list, "support_given").await;
    export(BEN, &received, "support_received").await;
    // The event of the deletion has not arrived yet.
    TestStanding::delete(&hub.site.pool, ADA).await;
    let nobody = hub.listed(BEN, "received").await;
    assert!(nobody.iter().all(|row| row["giver"].is_null()));
    export(BEN, &nobody, "support_received").await;
}

#[sqlx::test(migrations = false)]
async fn a_recipient_reads_where_the_money_is_and_both_why_it_went_back(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let pool = &hub.site.pool;
    let provider = &hub.provider;
    let connected = provider
        .create_connected_account(AccountHolder::Person, "DE", "", "a")
        .await;
    let connected = connected.unwrap();
    let enabled = AccountStatus::Enabled;
    provider.set_account_status(&connected, enabled).unwrap();
    let connect = "UPDATE payments.payees SET connected_account = $1 WHERE account = $2";
    let connect = sqlx::query(connect).bind(connected.as_str());
    let connect = connect.bind(&BEN.as_bytes()[..]).execute(pool);
    connect.await.unwrap();
    let mut charges = Vec::new();
    for id in 1..=5 {
        let visibility = if id == 5 { "unnamed" } else { "public" };
        let given = with(gift(id), "visibility", json!(visibility));
        let given = with(given, "amount", json!(500));
        charges.push(hub.paid(ADA, &given).await);
    }
    let transfer = async |after: i64| {
        let now = hub.now + after;
        hub.provider.set_time(now);
        let now = UnixTime::from_secs(now.unsigned_abs());
        while transfer_step(pool, &hub.service, now).await.unwrap() {}
        hub.work(after).await;
    };
    // The state of the payment `id` for Ben, and why it went back for each.
    let shown = async |id: u8| {
        let id = json!(hex(&[id; 16]));
        let of = |list: Vec<Value>| list.into_iter().find(|row| row["id"] == id).unwrap();
        let got = of(hub.listed(BEN, "received").await);
        let gave = of(hub.listed(ADA, "support").await);
        assert_eq!(got["gone_back"], gave["gone_back"], "{id}");
        json!([got["state"], got["gone_back"]])
    };

    // Staff give the first one back, and the bank takes the second.
    let first = uuid::Uuid::from_bytes([1; 16]);
    common::act(pool, first, "refund").await;
    assert_eq!(shown(1).await, json!(["going_back", "operator"]));
    hub.work(0).await;
    assert_eq!(shown(1).await, json!(["given_back", "operator"]));
    let dispute = provider.open_dispute(&charges[1], 500, 0).unwrap();
    let changed = WebhookEvent::DisputeChanged(dispute.clone());
    hub.tell(changed.clone()).await;
    assert_eq!(shown(2).await, json!(["disputed", null]));
    provider.end_dispute(&dispute, DisputeStatus::Lost).unwrap();
    hub.tell(changed).await;
    assert_eq!(shown(2).await, json!(["given_back", "bank"]));

    let due = hub.listed(BEN, "received").await[0]["due_at"].as_i64();
    let due = due.unwrap() - hub.now;
    assert!((7 * DAY..7 * DAY + 600).contains(&due), "{due}");
    let later = "UPDATE payments.transfer_intents \
                SET due_at = due_at + 100 * 86400, next_try = next_try + 100 * 86400 \
                WHERE payment_id <> '03030303-0303-0303-0303-030303030303'";
    hub.site.run(&[later]).await;
    transfer(due).await;
    assert_eq!(shown(3).await, json!(["transferred", null]));

    for (set, state) in [
        ("suspended = true", "held"),
        ("suspended = false, state = 'in_review'", "cannot_receive"),
    ] {
        let set = format!("UPDATE payments.payees SET {set} WHERE get_byte(account, 0) = 2");
        sqlx::raw_sql(sqlx::AssertSqlSafe(set))
            .execute(pool)
            .await
            .unwrap();
        assert_eq!(shown(4).await, json!([state, null]));
        assert_eq!(shown(3).await, json!(["transferred", null]));
    }
    let disabled = AccountStatus::Disabled;
    provider.set_account_status(&connected, disabled).unwrap();
    transfer(107 * DAY + 60 * DAY + 600).await;
    assert_eq!(shown(4).await, json!(["given_back", "not_received"]));
    // A reason could tell of a giver who chose to stay unnamed.
    let unnamed = &hub.listed(BEN, "received").await[0];
    let unnamed = [&unnamed["state"], &unnamed["gone_back"]];
    assert_eq!(json!(unnamed), json!(["given_back", null]));
}

#[sqlx::test(migrations = false)]
async fn a_recipient_is_told_once_of_money_that_stays(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let page = hub.open(&gift(1)).await;
    let told = "SELECT count(*) FROM ws_core.events WHERE topic = 'payments.support_received'";
    assert_eq!(hub.site.count(told).await, 0);
    hub.pay(&page);
    hub.hear(&page).await;
    hub.hear(&page).await;
    assert_eq!(hub.site.count(told).await, 1);

    // Cleo's account is deleted while she pays, so the money goes back.
    let page = session(&hub.give(CLEO, &gift(2)).await);
    hub.site.erase(3).await;
    hub.pay(&page);
    hub.hear(&page).await;
    assert_eq!(hub.site.count(told).await, 1);
    let newest = &hub.listed(BEN, "received").await[0];
    let newest = [&newest["state"], &newest["gone_back"], &newest["giver"]];
    assert_eq!(
        json!(newest),
        json!(["going_back", "account_deleted", null])
    );
}

#[sqlx::test(migrations = false)]
async fn both_sides_are_told_once_that_money_went_back_and_nobody_why(pool: PgPool) {
    let hub = Hub::start(pool).await;
    // Whom the hub told of the payment `id`.
    let told = async |id: u8| -> Vec<Value> {
        let events = "SELECT payload FROM ws_core.events \
             WHERE topic = 'payments.support_went_back' AND payload ->> 'payment' = $1 \
             ORDER BY payload ->> 'account'";
        let events = sqlx::query_scalar(events).bind(hex(&[id; 16]));
        events.fetch_all(&hub.site.pool).await.unwrap()
    };
    let to = |id: u8, who: AccountId| {
        let payment = hex(&[id; 16]);
        json!({"payment": payment, "account": hex(who.as_bytes()), "is_giver": who == ADA})
    };
    hub.paid(ADA, &gift(1)).await;
    let refunded = uuid::Uuid::from_bytes([1; 16]);
    common::act(&hub.site.pool, refunded, "refund").await;
    assert_eq!(told(1).await, [] as [Value; 0], "nothing went back yet");
    hub.work(0).await;
    let refund = hub.refunds().await.remove(0);
    hub.tell(WebhookEvent::RefundChanged(refund.id)).await;
    assert_eq!(told(1).await, [to(1, ADA), to(1, BEN)]);

    let charge = hub.paid(ADA, &gift(2)).await;
    let dispute = hub.provider.open_dispute(&charge, 1000, 0).unwrap();
    let changed = WebhookEvent::DisputeChanged(dispute.clone());
    hub.tell(changed.clone()).await;
    assert_eq!(told(2).await, [] as [Value; 0], "the bank still decides");
    let lost = DisputeStatus::Lost;
    hub.provider.end_dispute(&dispute, lost).unwrap();
    hub.tell(changed).await;
    assert_eq!(told(2).await, [to(2, ADA), to(2, BEN)]);

    // Cleo's account is deleted while she pays.
    let page = session(&hub.give(CLEO, &gift(3)).await);
    hub.site.erase(3).await;
    hub.pay(&page);
    hub.hear(&page).await;
    hub.work(0).await;
    assert_eq!(told(3).await, [to(3, BEN)]);
}

#[sqlx::test(migrations = false)]
async fn a_repeat_keeps_the_terms_of_its_first_request(pool: PgPool) {
    let hub = Hub::start(pool.clone()).await;
    let first = hub.give(ADA, &gift(1)).await;
    let text: String = sqlx::query_scalar("SELECT body FROM payments.terms_texts")
        .fetch_one(&hub.site.pool)
        .await
        .unwrap();
    assert_eq!(text, TERMS);
    // The operator changes the text.
    let service = hub.service.clone();
    let terms = SupportTerms::new(["It is no purchase.".to_owned()]);
    let add = |app: ws_core::AppState| app.with_extension(service).with_extension(terms);
    let site = Site::with_state(pool, Payments::new(), add).await;
    let hub = Hub { site, ..hub };
    assert_eq!(hub.give(ADA, &gift(1)).await.body, first.body);
    is(&hub.give(ADA, &gift(2)).await, 409, "terms_not_current");
    let now = json!(version("It is no purchase."));
    let other = with(gift(1), "terms", now.clone());
    is(&hub.give(ADA, &other).await, 409, "payment_id_taken");
    hub.open(&with(gift(2), "terms", now)).await;
}

#[sqlx::test(migrations = false)]
async fn a_deletion_ends_the_open_sessions_and_a_late_charge_goes_back_once(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let to = |id: u8, seed: u8| with(gift(id), "recipient", json!(hex(&[seed; 16])));
    // The giver leaves, and the answer to the end of the session gets lost.
    let of_cleo = session(&hub.give(CLEO, &gift(1)).await);
    let of_ada = hub.open(&gift(2)).await;
    hub.site.erase(3).await;
    hub.provider.fail_next(Fault::AnswerLost);
    hub.work(0).await;
    assert!(!hub.is_open(&of_cleo).await);
    hub.work(5 * 60).await;
    assert!(hub.is_open(&of_ada).await, "nobody of this one left");

    // The recipient leaves, after one of two payments was made.
    let before = hub.open(&with(gift(3), "amount", json!(200))).await;
    hub.pay(&before);
    hub.hear(&before).await;
    // A third has no session, but a request could still store one.
    hub.provider.fail_next(Fault::NotBegun);
    let failed = hub.give(ADA, &with(gift(6), "amount", json!(200))).await;
    is(&failed, 503, "provider_unavailable");
    hub.site.erase(2).await;
    hub.hear(&before).await;
    hub.work(5 * 60).await;
    assert!(!hub.is_open(&of_ada).await);
    let ended = "SELECT count(*) FROM payments.support WHERE ended AND next_try IS NULL";
    assert_eq!(hub.site.count(ended).await, 2);
    assert_eq!(hub.refunds().await, []);

    // Ada pays although the recipient left. In one case the provider's event
    // comes first and the answer to the refund gets lost, until the provider
    // has forgotten the key. In the other the worker finds the charge.
    let set_up = "INSERT INTO payments.payees (account, state) \
         SELECT account, 'enabled' FROM test_identity.accounts WHERE get_byte(account, 0) > 3";
    hub.site.person(4).await;
    hub.site.person(5).await;
    hub.site.run(&[set_up]).await;
    let (heard, found) = (hub.open(&to(4, 4)).await, hub.open(&to(5, 5)).await);
    hub.site.erase(4).await;
    let mut charges = vec![hub.pay(&heard)];
    hub.hear(&heard).await;
    hub.provider.fail_next(Fault::ErrorAfterEffect);
    hub.work(5 * 60).await;
    let held = "SELECT count(*) FROM payments.transfer_intents WHERE state = 'held'";
    assert_eq!(hub.site.count(held).await, 1, "no transfer meanwhile");
    hub.site.erase(5).await;
    charges.push(hub.pay(&found));
    hub.close(25 * 60 * 60).await;
    // The provider refuses the other refund, so staff ask for it again.
    hub.provider.fail_next(Fault::Refused);
    hub.work(26 * 60 * 60).await;
    let staff = "SELECT count(*) FROM payments.payments WHERE staff IS NOT NULL";
    assert_eq!(hub.site.count(staff).await, 1);
    let again = uuid::Uuid::from_bytes([5; 16]);
    common::act(&hub.site.pool, again, "refund").await;
    hub.work(51 * 60 * 60).await;
    let refunds = hub.refunds().await;
    let refunded: Vec<_> = refunds.into_iter().map(|refund| refund.charge_id).collect();
    assert_eq!(refunded, charges);

    let entered = "SELECT count(*) FROM payments.entries WHERE kind = 'refund'";
    assert_eq!(hub.site.count(entered).await, 2);
    assert_eq!(hub.site.count(ended).await, 3);
    let left = "SELECT count(*) FROM payments.support WHERE next_try IS NOT NULL";
    assert_eq!(hub.site.count(left).await, 0);
    let named = "SELECT count(*) FROM payments.payees WHERE account IS NOT NULL";
    assert_eq!(hub.site.count(named).await, 1, "Ada");
    // Only the money that came before its recipient left waits for the owner.
    let intents = "SELECT count(*) FROM payments.transfer_intents WHERE state <> 'cancelled'";
    assert_eq!(hub.site.count(intents).await, 1);
}

#[sqlx::test(migrations = false)]
async fn a_closed_account_gets_no_money_until_the_closing_is_reversed(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let pool = &hub.site.pool;
    let small = |id: u8| with(gift(id), "amount", json!(200));
    let decided = async || {
        let account = hex(BEN.as_bytes());
        let (case_id, closed) = (account.clone(), true);
        let event = AccountSuspended {
            case_id,
            account,
            closed,
        };
        let mut tx = pool.begin().await.unwrap();
        ws_core::publish(&mut tx, &event).await.unwrap();
        tx.commit().await.unwrap();
        hub.site.run_outbox().await;
    };
    let paid = hub.open(&small(1)).await;
    hub.pay(&paid);
    hub.hear(&paid).await;
    let open = hub.open(&small(2)).await;
    // Of a payment without a session a request could still store one.
    hub.provider.fail_next(Fault::NotBegun);
    let failed = hub.give(ADA, &small(3)).await;
    is(&failed, 503, "provider_unavailable");
    // The event of a decision that was reversed since.
    decided().await;
    hub.work(0).await;
    assert!(hub.is_open(&open).await);

    TestStanding::close(pool, BEN).await;
    decided().await;
    for id in [2, 4] {
        is(&hub.give(ADA, &small(id)).await, 409, "cannot_receive");
    }
    hub.work(0).await;
    assert!(!hub.is_open(&open).await);
    hub.work(40 * 60).await;
    assert_eq!(hub.state(1).await, "paid");
    assert_eq!(hub.state(3).await, "ended");

    TestStanding::reopen(pool).await;
    hub.work(0).await;
    for id in [3, 4] {
        session(&hub.give(ADA, &small(id)).await);
        assert_eq!(hub.state(id).await, "open", "{id}");
    }

    // A repeat gets its session between a step's claim and its result, which
    // is then not about that session.
    hub.provider.fail_next(Fault::NotBegun);
    hub.give(ADA, &small(5)).await;
    sqlx::raw_sql(
        "UPDATE payments.support SET next_try = 0 WHERE checkout_id IS NULL;
         CREATE FUNCTION repeat() RETURNS trigger LANGUAGE plpgsql AS $$ BEGIN
             UPDATE payments.support SET next_try = NULL, checkout_id = 'new'
             WHERE payment = NEW.payment; RETURN NULL; END $$;
         CREATE TRIGGER repeat AFTER UPDATE ON payments.support FOR EACH ROW
             WHEN (OLD.next_try = 0) EXECUTE FUNCTION repeat()",
    )
    .execute(pool)
    .await
    .unwrap();
    hub.work(40 * 60).await;
    assert_eq!(hub.state(5).await, "open");
}

#[sqlx::test(migrations = false)]
async fn a_hub_without_a_provider_or_without_terms_takes_no_support(pool: PgPool) {
    let service = Hub::start(pool.clone()).await.service;
    let terms = SupportTerms::new([TERMS.to_owned()]);
    let only_terms = |app: ws_core::AppState| app.with_extension(terms);
    let only_provider = |app: ws_core::AppState| app.with_extension(service);
    let off = async |site: Site, method, path: &str| {
        let body = if method == "GET" {
            Value::Null
        } else {
            gift(1)
        };
        let reply = site.tell(method, ADA, path, body).await;
        is(&reply, 503, "payments_off");
    };
    let recipient = format!("/recipients/{}", hex(BEN.as_bytes()));
    let site = Site::with_state(pool.clone(), Payments::new(), only_provider).await;
    off(site.clone(), "POST", "/support").await;
    off(site, "GET", &recipient).await;
    let site = Site::with_state(pool, Payments::new(), only_terms).await;
    off(site.clone(), "POST", "/support").await;
    for path in [
        &recipient,
        "/support",
        "/received",
        &format!("/support/{}", hex(&[1; 16])),
    ] {
        off(site.clone(), "GET", path).await;
    }
}

#[sqlx::test(migrations = false)]
async fn a_gift_to_the_platform_stays_with_it_and_its_giver_reads_it(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let terms = hub.site.ask("GET", ADA, "/platform").await;
    let expected = json!({"minimum": 200, "maximum": 2500, "monthly": true});
    assert_eq!(terms.assert_status(OK), &expected);
    // It is unnamed, and for nobody else.
    for (member, value) in [
        ("visibility", json!("recipient")),
        ("visibility", json!("public")),
        ("goal", json!(hex(&[7; 16]))),
        ("recipient", json!(hex(BEN.as_bytes()))),
        ("project", json!(hex(&[7; 16]))),
    ] {
        let refused = hub.give(ADA, &with(to_platform(1), member, value)).await;
        is(&refused, 400, "malformed");
    }
    assert_eq!(hub.stored().await, 0);

    hub.paid(ADA, &to_platform(1)).await;
    let read = hub.read(ADA, 1).await;
    let read = read.assert_status(OK);
    let of = ["platform", "recipient", "commission", "state"].map(|member| read[member].clone());
    assert_eq!(of, [json!(true), Value::Null, json!(0), json!("paid")]);
    let intents = "SELECT count(*) FROM payments.transfer_intents";
    assert_eq!(hub.site.count(intents).await, 0);
    let more = with(to_platform(2), "amount", json!(1501));
    is(&hub.give(ADA, &more).await, 409, "support_limit_reached");
}

#[sqlx::test(migrations = false)]
async fn without_the_operators_word_nobody_gives_to_the_platform(pool: PgPool) {
    let mut service = Hub::start(pool.clone()).await.service;
    service.also.clear();
    let open = async |service| {
        let terms = SupportTerms::new([TERMS.to_owned()]);
        let state = |app: ws_core::AppState| app.with_extension(service).with_extension(terms);
        Site::with_state(pool.clone(), Payments::new(), state).await
    };
    let site = open(service.clone()).await;
    let given = site.tell("POST", ADA, "/support", to_platform(1)).await;
    is(&given, 503, "payments_off");
    is(
        &site.ask("GET", ADA, "/platform").await,
        503,
        "payments_off",
    );
    // Each month has a word of its own.
    service.also = vec![SupportKind::Platform];
    let site = open(service).await;
    let monthly = with(to_platform(1), "monthly", json!(true));
    is(
        &site.tell("POST", ADA, "/support", monthly).await,
        503,
        "payments_off",
    );
    let terms = site.ask("GET", ADA, "/platform").await;
    assert_eq!(terms.body["monthly"], false);
}

#[sqlx::test(migrations = false)]
async fn ten_gifts_of_one_person_to_the_platform_are_one_part_of_its_totals(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let today = OffsetDateTime::from_unix_timestamp(hub.now).unwrap().date();
    let (from, until) = (today - Duration::DAY, today + Duration::days(2));
    let totals = async || {
        let mut conn = hub.site.pool.acquire().await.unwrap();
        let totals = LedgerTotals.totals(&mut conn, Currency::Eur, from, until);
        let totals = totals.await.unwrap();
        (totals.support, totals.borne)
    };
    for id in 1..=10 {
        let small = with(to_platform(id), "amount", json!(200));
        hub.paid(ADA, &small).await;
    }
    assert_eq!(totals().await, (None, None), "one person");
    for seed in 2..=11 {
        if seed > 3 {
            hub.site.person(seed).await;
        }
        let other = with(to_platform(seed + 10), "amount", json!(300));
        hub.paid(account(seed), &other).await;
    }
    assert_eq!(totals().await, (Some(5000), Some(20 * 50)));
}
