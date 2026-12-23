//! `/payments/support`, what becomes of it in the exports and after a
//! deletion, against the provider double.

#![allow(dead_code, reason = "these tests use part of the shared helpers")]

mod common;
#[path = "../../../ws-core/tests/support/site.rs"]
mod site;

use std::sync::Arc;

use axum::body::Body;
use axum::http::Request;
use serde_json::{Value, json};
use site::{Reply, Site, TestBlockCheck, TestStanding, account, hex};
use sqlx::PgPool;
use ws_core::payment_double::{Fault, InMemoryProvider};
use ws_core::{
    AccountSuspended, BalanceTransactionKind, BasisPoints, ChargeId, CheckoutId, CheckoutState,
    Currency, DisputeStatus, FixedRate, Money, PaymentProvider, Refund, RefundStatus, WebhookEvent,
};
use ws_payments::{PaymentService, Payments, closing_step, refund_step};
use ws_protocol::{AccountId, UnixTime};

/// The giver, the recipient, and somebody else who can receive.
const ADA: AccountId = AccountId::from_bytes([1; 16]);
const BEN: AccountId = AccountId::from_bytes([2; 16]);
const CLEO: AccountId = AccountId::from_bytes([3; 16]);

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
        "visibility": "recipient", "adult": true, "words": 1,
    })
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
            provider: provider.clone(),
            rates: Arc::new(FixedRate::new(BasisPoints::new(825).unwrap())),
            onboarding_page: String::new(),
            support_page: "https://app.example/given".to_owned(),
            giver_cap: 2500,
            recipient_cap: 4000,
            platform_reserve: 0,
        };
        let state = service.clone();
        let state = |app: ws_core::AppState| app.with_extension(state);
        let site = Site::with_state(pool, Payments::new(), state).await;
        for seed in 1..=3 {
            site.person(seed).await;
        }
        let set_up = "INSERT INTO payments.payees (account, connected_account, state) \
             SELECT account, 'acct_' || get_byte(account, 0), 'enabled' \
             FROM test_identity.accounts WHERE get_byte(account, 0) > 1";
        site.run(&[set_up]).await;
        let now = site.count("SELECT extract(epoch FROM now())::bigint");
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
        let pool = &self.site.pool;
        while !matches!(closing_step(pool, &self.service, now).await, Ok(false)) {}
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
async fn an_export_names_a_giver_only_as_they_chose(pool: PgPool) {
    let hub = Hub::start(pool).await;
    for (id, visibility) in (1..).zip(["recipient", "unnamed", "public", "public"]) {
        let given = with(gift(id), "visibility", json!(visibility));
        let given = with(given, "amount", json!(200 + i32::from(id)));
        let page = hub.open(&given).await;
        if id != 4 {
            hub.pay(&page);
            hub.hear(&page).await;
        }
    }
    let of_ada = hub.site.export(ADA).await;
    let mut given = Vec::new();
    for record in &of_ada {
        let data = &record["data"];
        assert_eq!(record["kind"], "support_given");
        assert_eq!(data["recipient"], hex(BEN.as_bytes()));
        let paid = !data["paid_at"].is_null();
        given.push(json!([
            data["amount"],
            data["visibility"],
            data["words"],
            paid
        ]));
    }
    let expected = [
        json!([201, "recipient", 1, true]),
        json!([202, "unnamed", 1, true]),
        json!([203, "public", 1, true]),
        json!([204, "public", 1, false]),
    ];
    assert_eq!(given, expected);

    // The whole record: nothing else in it may tell who gave.
    let ada = json!(hex(ADA.as_bytes()));
    let names = |names: [Value; 3]| {
        let records = names.into_iter().zip([201, 202, 203]).zip(&of_ada);
        let records = records.map(|((giver, amount), given)| {
            let data = json!({
                "giver": giver, "amount": amount, "currency": "EUR",
                "paid_at": given["data"]["paid_at"], "state": "paid",
            });
            json!({"type": "record", "section": "payments", "kind": "support_received", "data": data})
        });
        records.collect::<Vec<_>>()
    };
    let expected = names([ada.clone(), Value::Null, ada]);
    assert_eq!(hub.site.export(BEN).await, expected);
    // The event of the deletion has not arrived yet.
    TestStanding::delete(&hub.site.pool, ADA).await;
    let nobody = names([Value::Null, Value::Null, Value::Null]);
    assert_eq!(hub.site.export(BEN).await, nobody);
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
async fn a_hub_without_a_provider_says_so(pool: PgPool) {
    let site = Site::with(pool, Payments::new()).await;
    let ada = site.person(1).await;
    is(
        &site.tell("POST", ada, "/support", gift(1)).await,
        503,
        "payments_off",
    );
    let path = format!("/support/{}", hex(&[1; 16]));
    is(&site.ask("GET", ada, &path).await, 503, "payments_off");
}
