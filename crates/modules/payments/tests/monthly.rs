//! Support that repeats each month, against the provider double: who is
//! charged when, and what ends it.

#![allow(dead_code, reason = "these tests use part of the shared helpers")]

use crate::common;
use crate::site;

use std::sync::Arc;

use common::eur;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use site::{Reply, Site, TestBlockCheck, TestStanding, account, hex};
use sqlx::PgPool;
use uuid::Uuid;
use ws_core::payment_double::{Fault, InMemoryProvider};
use ws_core::{
    AccountHolder, BalanceTransactionKind, BasisPoints, ChargeId, CheckoutId, CheckoutState,
    Currency, DisputeStatus, FixedRate, PaymentProvider, SubscriptionId, SubscriptionState,
    WebhookEvent,
};
use ws_payments::{
    PaymentService, Payments, Seen, SupportKind, SupportTerms, apply, monthly_step, reconcile_step,
    refund_step, transfer_step,
};
use ws_protocol::UnixTime;

const HOUR: i64 = 60 * 60;
const DAY: i64 = 24 * HOUR;
/// How long the double's month is.
const MONTH: i64 = 30 * DAY;
const TOP_UP: i64 = 1_000_000;
/// The operator's text for supporters.
const TERMS: &str = r#"{"text":"A gift."}"#;
/// The text it serves later.
const NEW_TERMS: &str = r#"{"text":"A gift, each month."}"#;

fn version(terms: &str) -> String {
    hex(&Sha256::digest(terms))
}

struct Hub {
    site: Site,
    provider: Arc<InMemoryProvider>,
    service: PaymentService,
    /// What the worker takes for the text of now. The routes take both.
    terms: Option<&'static str>,
    /// The database's time at the start.
    now: i64,
}

/// The payment `n`, by which the account 1 gives the account 2 10.00 euros
/// each month.
fn gift(n: u8) -> Value {
    json!({
        "id": hex(&[n; 16]), "recipient": hex(&[2; 16]), "amount": 1000,
        "visibility": "unnamed", "adult": true, "words": 1, "terms": version(TERMS),
        "monthly": true,
    })
}

impl Hub {
    /// Accounts 1 to 9, of whom each can receive.
    async fn start(pool: PgPool) -> Self {
        let provider = Arc::new(InMemoryProvider::new(b"secret"));
        let service = common::service(provider.clone());
        let state = service.clone();
        let terms = SupportTerms::new([TERMS, NEW_TERMS].map(str::to_owned));
        let state = |app: ws_core::AppState| app.with_extension(state).with_extension(terms);
        let site = Site::with_state(pool, Payments::new(), state).await;
        for seed in 1..10 {
            site.person(seed).await;
            let key = seed.to_string();
            let connected =
                provider.create_connected_account(AccountHolder::Person, "DE", "", &key);
            let connected = connected.await.unwrap();
            let enabled = ws_core::AccountStatus::Enabled;
            provider.set_account_status(&connected, enabled).unwrap();
            let add = "INSERT INTO payments.payees (account, connected_account, state) \
                       VALUES ($1, $2, 'enabled')";
            let add = sqlx::query(add).bind(vec![seed; 16]);
            let add = add.bind(connected.as_str()).execute(&site.pool);
            add.await.unwrap();
        }
        let now = "SELECT floor(extract(epoch FROM now()))::bigint";
        let now = site.count(now).await;
        provider.set_time(now);
        provider.move_balance(BalanceTransactionKind::TopUp, TOP_UP, Currency::Eur);
        Self {
            site,
            provider,
            service,
            terms: Some(TERMS),
            now,
        }
    }

    fn at(&self, after: i64) -> UnixTime {
        self.provider.set_time(self.now + after);
        UnixTime::from_secs((self.now + after).unsigned_abs())
    }

    async fn give(&self, who: u8, gift: &Value) -> Reply {
        let give = self
            .site
            .tell("POST", account(who), "/support", gift.clone());
        give.await
    }

    /// Who `who` supports with `gift`, which they paid at `paid`, seconds after
    /// the start.
    async fn begin(&self, who: u8, gift: &Value, paid: i64) -> SubscriptionId {
        self.at(0);
        let session = session(&self.give(who, gift).await);
        self.at(paid);
        let charge = self.provider.complete_checkout(&session).unwrap();
        self.provider.settle_charge(&charge, eur(55)).unwrap();
        self.hear(&WebhookEvent::CheckoutChanged(session.clone()))
            .await;
        let read = self.provider.read_checkout(&session).await.unwrap();
        let CheckoutState::Paid { subscription, .. } = read.state else {
            panic!("{read:?}");
        };
        self.work(paid).await;
        subscription.unwrap()
    }

    async fn hear(&self, event: &WebhookEvent) {
        let (payload, signature) = self.provider.webhook_payload(event);
        let request = axum::http::Request::post("/payments/webhook")
            .header("stripe-signature", signature)
            .body(axum::body::Body::from(payload));
        let reply = self.site.send(request.unwrap()).await;
        assert_eq!(reply.status.as_u16(), 204);
    }

    /// What the worker does `after` seconds after the start.
    async fn work(&self, after: i64) {
        let (pool, service, now) = (&self.site.pool, &self.service, self.at(after));
        let mut state = ws_core::AppState::new(pool.clone())
            .with_account_standing(TestStanding)
            .with_block_check(TestBlockCheck);
        if let Some(terms) = self.terms {
            state = state.with_extension(SupportTerms::new([terms.to_owned()]));
        }
        while !matches!(monthly_step(&state, service, now).await, Ok(false)) {}
        while !matches!(refund_step(pool, service, now).await, Ok(false)) {}
        while !matches!(transfer_step(pool, service, now).await, Ok(false)) {}
    }

    /// The provider charges the month that is due.
    fn charge(&self, id: &SubscriptionId) -> ChargeId {
        let charge = self.provider.charge_month(id, true).unwrap().unwrap();
        self.provider.settle_charge(&charge, eur(55)).unwrap();
        charge
    }

    async fn stop(&self, who: u8, n: u8) -> Reply {
        let path = format!("/monthly/{}", hex(&[n; 16]));
        self.site.ask("DELETE", account(who), &path).await
    }

    /// What `who` reads of the support they began last.
    async fn view(&self, who: u8) -> Value {
        let list = self.site.ask("GET", account(who), "/monthly").await;
        list.assert_status(OK)["supports"][0].clone()
    }

    /// What `who` was told of the supports they give each month.
    async fn told(&self, who: u8) -> Vec<String> {
        let told = "SELECT payload ->> 'change' FROM ws_core.events \
                    WHERE topic = 'payments.monthly_support_changed' \
                        AND payload ->> 'giver' = $1 ORDER BY id";
        let told = sqlx::query_scalar(told).bind(hex(&[who; 16]));
        told.fetch_all(&self.site.pool).await.unwrap()
    }

    async fn state(&self, id: &SubscriptionId) -> SubscriptionState {
        self.provider.read_subscription(id).await.unwrap().state
    }

    async fn refunded(&self) -> Vec<ChargeId> {
        let refunds = self.provider.list_refunds(0).await.unwrap();
        refunds.into_iter().map(|r| r.charge_id).collect()
    }
}

const OK: axum::http::StatusCode = axum::http::StatusCode::OK;

#[track_caller]
fn session(reply: &Reply) -> CheckoutId {
    let url = reply.assert_status(OK)["url"].as_str().unwrap();
    let id = url.strip_prefix("https://checkout.example.com/").unwrap();
    CheckoutId::new(id.to_owned())
}

#[sqlx::test(migrations = false)]
async fn each_month_is_a_payment_like_the_first(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let goal = "INSERT INTO payments.goals (id, payee, amount, set_at) \
                SELECT '09090909-0909-0909-0909-090909090909', payee, 10000, 1 \
                FROM payments.payees WHERE account = decode(repeat('02', 16), 'hex')";
    hub.site.run(&[goal]).await;
    let mut towards = gift(1);
    towards["goal"] = json!(hex(&[9; 16]));
    let id = hub.begin(1, &towards, 0).await;
    let view = hub.view(1).await;
    assert_eq!(
        (&view["state"], &view["next_charge_at"], &view["amount"]),
        (&json!("active"), &json!(hub.now + MONTH), &json!(1000))
    );
    assert_eq!(view["last_payment"], hex(&[1; 16]));

    // The hub asks for the month in its last days and only once.
    hub.work(MONTH - DAY).await;
    hub.work(MONTH - HOUR).await;
    hub.at(MONTH);
    let charge = hub.provider.charge_month(&id, true).unwrap().unwrap();
    // The fee comes later than the provider's event.
    hub.hear(&WebhookEvent::SubscriptionChanged(id.clone()))
        .await;
    hub.work(MONTH + 60).await;
    let given = hub.site.ask("GET", account(1), "/support").await;
    let charged_at = &given.assert_status(OK)["payments"][0]["opened_at"];
    assert_eq!(*charged_at, json!(hub.now + MONTH));
    hub.provider.settle_charge(&charge, eur(55)).unwrap();
    hub.work(MONTH + HOUR).await;
    let view = hub.view(1).await;
    assert_eq!(view["next_charge_at"], json!(hub.now + 2 * MONTH));
    assert_ne!(view["last_payment"], hex(&[1; 16]));

    // Seven days after each charge its recipient has the money. They read two
    // payments of somebody, and nothing that says that these repeat.
    hub.work(MONTH + 7 * DAY + HOUR).await;
    let got = "SELECT count(*) FROM payments.entries WHERE kind = 'transfer' AND amount = 845";
    assert_eq!(hub.site.count(got).await, 2);
    let received = hub.site.export(account(2)).await;
    let received = received.iter().filter(|r| r["kind"] == "support_received");
    let received: Vec<&Value> = received.map(|r| &r["data"]).collect();
    assert_eq!(received.len(), 2);
    for record in received {
        assert_eq!(record["payment"]["giver"], Value::Null);
        assert!(!record.to_string().contains("monthly"), "{record}");
    }
    let given = hub.site.export(account(1)).await;
    let monthly = given.iter().find(|r| r["kind"] == "support_monthly");
    assert_eq!(monthly.unwrap()["data"], hub.view(1).await);

    // The support outlasts the goal, and its later months are for no goal.
    assert_eq!(view["goal"], "open");
    hub.site
        .run(&["UPDATE payments.goals SET ended_at = 1"])
        .await;
    hub.work(2 * MONTH - DAY).await;
    hub.at(2 * MONTH);
    hub.charge(&id);
    hub.hear(&WebhookEvent::SubscriptionChanged(id)).await;
    hub.work(2 * MONTH).await;
    let view = hub.view(1).await;
    assert_eq!(
        (&view["state"], &view["goal"]),
        (&json!("active"), &json!("ended"))
    );
    let payments = async |sql| hub.site.count(sql).await;
    let all = payments("SELECT count(*) FROM payments.support").await;
    let to_goal = payments("SELECT count(goal) FROM payments.support").await;
    assert_eq!((all, to_goal), (3, 2));
}

#[sqlx::test(migrations = false)]
async fn stopping_holds_at_once_whether_or_not_the_provider_answers(pool: PgPool) {
    let hub = Hub::start(pool).await;
    // Before the first month is paid. The page ends too.
    let page = session(&hub.give(1, &gift(1)).await);
    assert_eq!(hub.stop(1, 1).await.assert_status(OK)["state"], "ending");
    hub.provider.expire_checkout(&page).await.unwrap();
    hub.work(HOUR).await;
    assert_eq!(hub.stop(1, 1).await.assert_status(OK)["state"], "ended");
    let once = json!(false);
    let mut single = gift(1);
    single["monthly"] = once;
    let taken = hub.give(1, &single).await;
    assert_eq!(taken.body["code"], "payment_id_taken");

    // A month was charged just before, and the hub had not heard of it.
    let id = hub.begin(1, &gift(2), -MONTH - 1).await;
    hub.work(-HOUR).await;
    hub.at(-1);
    let given = hub.charge(&id);
    assert_eq!(hub.stop(3, 2).await.body["code"], "payment_not_found");
    let stopped = hub.stop(1, 2).await;
    let stopped = stopped.assert_status(OK);
    assert_eq!(
        (&stopped["state"], &stopped["end_reason"]),
        (&json!("ended"), &json!("giver"))
    );
    assert_ne!(stopped["last_payment"], hex(&[2; 16]));
    assert_eq!(hub.state(&id).await, SubscriptionState::Ended);
    assert_eq!(hub.stop(1, 2).await.body, *stopped);

    // The provider is away, and charges the month that the hub had asked for.
    let id = hub.begin(1, &gift(3), DAY - MONTH).await;
    hub.work(0).await;
    hub.provider.fail_next(Fault::NotBegun);
    assert_eq!(hub.stop(1, 3).await.assert_status(OK)["state"], "ending");
    hub.at(DAY);
    let late = hub.charge(&id);
    hub.work(DAY).await;
    hub.work(9 * DAY).await;
    let ended = hub.stop(1, 3).await;
    assert_eq!(ended.assert_status(OK)["state"], "ended");
    // The page says of the last payment that it stays given.
    assert_eq!(ended.body["last_payment"], hex(&[3; 16]));
    assert_eq!(hub.state(&id).await, SubscriptionState::Ended);
    assert_eq!(hub.refunded().await, [late]);
    assert_ne!(hub.refunded().await, [given]);
    assert_eq!(hub.told(1).await, [""; 0]);
}

#[sqlx::test(migrations = false)]
async fn a_change_is_told_and_new_terms_need_the_givers_agreement(pool: PgPool) {
    let mut hub = Hub::start(pool).await;
    let ids = [
        hub.begin(1, &gift(1), 0).await,
        hub.begin(3, &gift(3), 0).await,
        hub.begin(4, &gift(4), -5 * DAY).await,
    ];
    hub.service.rates = Arc::new(FixedRate::new(BasisPoints::new(825).unwrap()));
    // A worker without the texts takes them for no change.
    hub.terms = None;
    hub.work(DAY).await;
    assert_eq!(hub.told(1).await, [""; 0]);
    hub.terms = Some(NEW_TERMS);
    // Long before the next charge, and once.
    hub.work(DAY + HOUR).await;
    hub.work(2 * DAY).await;
    for who in [1, 3] {
        assert_eq!(hub.told(who).await, ["commission", "terms"]);
    }
    let view = hub.view(1).await;
    assert_eq!(view["terms_changed_at"], json!(hub.now + DAY + HOUR));
    assert_eq!(view["commission_basis_points"], 825);

    let path = format!("/monthly/{}/terms", hex(&[1; 16]));
    let agree = async |who, terms| {
        let body = json!({ "terms": version(terms) });
        hub.site.tell("PUT", account(who), &path, body).await
    };
    let refused = agree(1, "Older terms.").await;
    assert_eq!(refused.body["code"], "terms_not_current");
    let of_another = agree(3, NEW_TERMS).await;
    assert_eq!(of_another.body["code"], "payment_not_found");
    assert_eq!(hub.view(1).await, view);
    let read = hub.site.ask("GET", account(3), &path).await;
    assert_eq!(read.body["code"], "payment_not_found");
    let read = hub.site.ask("GET", account(1), &path).await;
    assert_eq!(read.assert_status(OK).to_string(), TERMS);
    let agreed = agree(1, NEW_TERMS).await;
    assert_eq!(agreed.assert_status(OK)["terms_changed_at"], Value::Null);

    // Nobody asked for the month of the last one, although no worker ran
    // between its last days and the charge.
    hub.work(MONTH - 6 * DAY).await;
    hub.at(MONTH - 5 * DAY);
    assert_eq!(hub.state(&ids[2]).await, SubscriptionState::Ended);
    hub.work(MONTH - DAY).await;
    assert_eq!(hub.view(3).await["state"], "active");
    hub.work(MONTH - HOUR / 12).await;
    assert_eq!(hub.view(3).await["end_reason"], "terms_changed");
    assert_eq!(hub.told(3).await, ["commission", "terms", "ended"]);
    assert_eq!(hub.state(&ids[1]).await, SubscriptionState::Ended);
    hub.at(MONTH);
    hub.charge(&ids[0]);
    hub.work(MONTH).await;
    let given = hub.site.ask("GET", account(1), "/support").await;
    let given = &given.assert_status(OK)["payments"];
    for (payment, terms) in [(&given[0], NEW_TERMS), (&given[1], TERMS)] {
        assert_eq!(payment["terms"], version(terms));
        assert_eq!(payment["monthly"], hex(&[1; 16]));
    }
    assert_eq!(hub.told(1).await, ["commission", "terms"]);
}

/// It carries no commission, so another rate is no news, and it is the
/// operator's to close.
#[sqlx::test(migrations = false)]
async fn a_month_for_the_platform_stays_with_it_until_the_hub_closes(pool: PgPool) {
    let mut hub = Hub::start(pool).await;
    let mut to_platform = gift(1);
    to_platform["recipient"] = Value::Null;
    to_platform["platform"] = json!(true);
    let id = hub.begin(1, &to_platform, 0).await;
    let of = async |hub: &Hub| {
        let view = hub.view(1).await;
        [
            "platform",
            "recipient",
            "commission_basis_points",
            "end_reason",
        ]
        .map(|m| view[m].clone())
    };
    let runs = [json!(true), Value::Null, json!(0), Value::Null];
    assert_eq!(of(&hub).await, runs);

    hub.service.rates = Arc::new(FixedRate::new(BasisPoints::new(825).unwrap()));
    hub.work(MONTH - DAY).await;
    hub.at(MONTH);
    hub.charge(&id);
    hub.work(MONTH + 8 * DAY).await;
    let given = hub.site.ask("GET", account(1), "/support").await;
    let given = given.assert_status(OK)["payments"].as_array().unwrap();
    assert_eq!(given.len(), 2);
    for month in given {
        let of = ["platform", "commission", "state"].map(|member| month[member].clone());
        assert_eq!(of, [json!(true), json!(0), json!("paid")]);
    }
    let stays = "SELECT sum(amount)::bigint FROM payments.entries \
                 WHERE credit_account = 'support_platform'";
    assert_eq!(hub.site.count(stays).await, 2000);
    let intents = "SELECT count(*) FROM payments.transfer_intents";
    assert_eq!(hub.site.count(intents).await, 0);
    assert_eq!((of(&hub).await, hub.told(1).await), (runs, Vec::new()));

    hub.service
        .also
        .retain(|kind| *kind != SupportKind::Platform);
    hub.work(2 * MONTH - DAY).await;
    assert_eq!(of(&hub).await[3], "not_renewed");
    assert_eq!(hub.told(1).await, ["ended"]);
    assert_eq!(hub.state(&id).await, SubscriptionState::Ended);
}

/// Each giver supports the account after them, but for the first two.
#[sqlx::test(migrations = false)]
async fn nobody_is_charged_for_whom_the_money_cannot_reach(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let mut ids = Vec::new();
    for who in 1..9 {
        let mut gift = gift(who);
        gift["recipient"] = json!(hex(&[who + 1; 16]));
        ids.push(hub.begin(who, &gift, 0).await);
    }
    let pool = &hub.site.pool;
    // A recipient who can receive again in time loses nothing.
    let disable = "UPDATE payments.payees SET state = 'disabled' \
                   WHERE get_byte(account, 0) IN (3, 5)";
    hub.site.run(&[disable]).await;
    hub.work(20 * DAY).await;
    let enable = "UPDATE payments.payees SET state = 'enabled' WHERE get_byte(account, 0) = 3";
    let hold = "UPDATE payments.payees SET suspended = true WHERE get_byte(account, 0) = 6";
    hub.site.run(&[enable, hold]).await;
    TestBlockCheck::block(pool, account(4), account(3)).await;
    TestStanding::close(pool, account(8)).await;
    let first = "SELECT charge_id FROM payments.payments WHERE id = $1";
    let first = sqlx::query_scalar(first).bind(Uuid::from_bytes([6; 16]));
    let first: String = first.fetch_one(pool).await.unwrap();
    let dispute = hub
        .provider
        .open_dispute(&ChargeId::new(first), 1000, 2000)
        .unwrap();
    hub.hear(&WebhookEvent::DisputeChanged(dispute)).await;

    hub.work(MONTH - DAY).await;
    // The first one is blocked after the hub asked for the month.
    TestBlockCheck::block(pool, account(1), account(2)).await;
    hub.work(MONTH - HOUR / 2).await;
    let mut ended = Vec::new();
    for who in 1..8 {
        ended.push(hub.view(who).await["end_reason"].clone());
    }
    let cannot = json!("cannot_receive");
    let money_back = json!("money_back");
    let reasons = [
        cannot.clone(),
        Value::Null,
        cannot.clone(),
        cannot.clone(),
        cannot.clone(),
        money_back,
        cannot,
    ];
    assert_eq!(ended, reasons);
    assert_eq!(hub.told(1).await, ["ended"]);
    assert_eq!(hub.told(2).await, [""; 0]);
    TestStanding::reopen(pool).await;
    assert_eq!(hub.view(8).await["end_reason"], "not_renewed");
    for (who, id) in (1..).zip(&ids) {
        let goes_on = hub.state(id).await == SubscriptionState::Active;
        assert_eq!(goes_on, who == 2, "the support of {who}");
    }

    // A deletion ends it at once, on either side.
    let mut to_9 = gift(20);
    to_9["recipient"] = json!(hex(&[9; 16]));
    let (gives, gets) = (
        hub.begin(7, &gift(21), 0).await,
        hub.begin(4, &to_9, 0).await,
    );
    hub.site.erase(7).await;
    // The giver reads no deleted recipient, also before the module heard of it.
    TestStanding::delete(&hub.site.pool, account(9)).await;
    assert_eq!(hub.view(4).await["recipient"], Value::Null);
    hub.site.run_outbox().await;
    hub.work(HOUR).await;
    for id in [&gives, &gets] {
        assert_eq!(hub.state(id).await, SubscriptionState::Ended);
    }
}

/// The hub asked for the next month already, which the provider charges all the same.
#[sqlx::test(migrations = false)]
async fn what_a_closed_account_gives_each_month_ends_with_the_closing(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let pool = &hub.site.pool;
    let given = hub.begin(1, &gift(1), 0).await;
    let others = hub.begin(3, &gift(3), 0).await;
    hub.at(0);
    let page = session(&hub.give(1, &gift(2)).await);
    hub.work(MONTH - DAY).await;
    let decided = async || {
        let account = hex(&[1; 16]);
        let (case_id, closed) = (account.clone(), true);
        let mut tx = pool.begin().await.unwrap();
        let event = ws_core::AccountSuspended {
            case_id,
            account,
            closed,
        };
        ws_core::publish(&mut tx, &event).await.unwrap();
        tx.commit().await.unwrap();
        hub.site.run_outbox().await;
    };
    // A decision that is over by the time the hub hears of it ends nothing.
    decided().await;
    assert_eq!(hub.told(1).await, [""; 0]);

    TestStanding::close(pool, account(1)).await;
    decided().await;
    hub.at(MONTH);
    let late = hub.charge(&given);
    hub.work(MONTH).await;
    hub.work(MONTH + 9 * DAY).await;
    assert_eq!(hub.state(&given).await, SubscriptionState::Ended);
    assert_eq!(hub.refunded().await, [late]);
    let read = hub.provider.read_checkout(&page).await.unwrap();
    assert_eq!(read.state, CheckoutState::Expired);
    // Of the page that nobody paid on there is nothing to tell.
    assert_eq!(hub.told(1).await, ["ended"]);
    assert_eq!(hub.state(&others).await, SubscriptionState::Active);

    TestStanding::reopen(pool).await;
    hub.work(MONTH + 10 * DAY).await;
    let now = hub.view(1).await;
    assert_eq!(
        (&now["state"], &now["end_reason"]),
        (&json!("ended"), &json!("not_renewed"))
    );
    assert_eq!(hub.state(&given).await, SubscriptionState::Ended);
}

#[sqlx::test(migrations = false)]
async fn a_month_that_fails_is_told_to_its_giver_alone(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let (id, away) = (
        hub.begin(1, &gift(1), 0).await,
        hub.begin(3, &gift(3), -5 * DAY).await,
    );
    // Once both payments are transferred, nothing else changes for their recipient.
    hub.work(10 * DAY).await;
    let of_ben = hub.site.export(account(2)).await;
    let renew = async |after| {
        hub.work(after - DAY).await;
        hub.at(after);
        assert_eq!(hub.provider.charge_month(&id, false).unwrap(), None);
        hub.work(after).await;
        hub.work(after + 2 * HOUR).await;
        let view = hub.view(1).await;
        assert_eq!(
            (&view["state"], &view["next_charge_at"]),
            (&json!("charge_failed"), &Value::Null)
        );
    };
    renew(MONTH).await;
    assert_eq!(hub.site.export(account(2)).await, of_ben);
    hub.at(MONTH + 3 * DAY);
    hub.charge(&id);
    hub.work(MONTH + 3 * DAY).await;
    let view = hub.view(1).await;
    assert_eq!(
        (&view["state"], &view["next_charge_at"]),
        (&json!("active"), &json!(hub.now + 2 * MONTH))
    );
    // The provider gives up on the next one.
    renew(2 * MONTH).await;
    hub.provider.cancel_subscription(&id).await.unwrap();
    hub.work(2 * MONTH + 14 * DAY).await;
    let view = hub.view(1).await;
    assert_eq!(
        (&view["state"], &view["end_reason"]),
        (&json!("ended"), &json!("charge_failed"))
    );
    // Once for each month that failed, however often the worker looked.
    let told = ["charge_failed", "charge_failed", "ended"];
    assert_eq!(hub.told(1).await, told);

    // One that no worker renewed in time is not charged.
    let renewed = hub.view(3).await["end_reason"].clone();
    assert_eq!(renewed, "not_renewed");
    assert_eq!(hub.state(&away).await, SubscriptionState::Ended);
}

/// A generator of repeatable choices, as in `tests/ledger.rs`.
struct Dice(u64);

impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005);
        self.0 = self.0.wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(self.0 >> 33).unwrap() % n
    }
}

/// One support of the walk, with every charge the provider made for it and
/// when.
struct Walked {
    n: u8,
    id: SubscriptionId,
    charges: Vec<(ChargeId, i64)>,
}

impl Hub {
    /// Since when the support `n` is over.
    async fn ended(&self, n: u8) -> Option<i64> {
        let ended = "SELECT ended_at FROM payments.monthly WHERE id = $1";
        let ended = sqlx::query_scalar(ended).bind(Uuid::from_bytes([n; 16]));
        ended.fetch_one(&self.site.pool).await.unwrap()
    }

    /// Stores what the route stores when givers stop, at the time of the walk.
    async fn stopped(&self, supports: &[u8], now: i64) {
        let ids: Vec<Uuid> = supports
            .iter()
            .map(|n| Uuid::from_bytes([*n; 16]))
            .collect();
        let stop = "UPDATE payments.monthly SET ended_at = $2, end_reason = 'giver', \
                        next_try = 0 WHERE id = ANY($1) AND ended_at IS NULL";
        let stop = sqlx::query(stop).bind(ids).bind(self.now + now);
        stop.execute(&self.site.pool).await.unwrap();
    }

    /// Something that happens to `one` at `now`, seconds after the start.
    async fn happens(&self, one: &mut Walked, now: i64, dice: &mut Dice, back: &mut Vec<ChargeId>) {
        let provider = &self.provider;
        let is_failing = self.state(&one.id).await == SubscriptionState::Failing;
        if is_failing && dice.below(3) == 0 {
            // The provider gives up, or the fault of an earlier call is due.
            let _ = provider.cancel_subscription(&one.id).await;
        } else if let Ok(charge) = provider.charge_month(&one.id, dice.below(4) > 0) {
            one.charges
                .extend(charge.map(|charge| (charge, self.now + now)));
            if dice.below(8) == 0 {
                // The giver stopped right before, and no worker ran since.
                self.stopped(&[one.n], now - 1).await;
            }
            if dice.below(2) == 0 {
                let changed = WebhookEvent::SubscriptionChanged(one.id.clone());
                self.hear(&changed).await;
            }
        }
        let (newest, charged) = one.charges.last().unwrap().clone();
        // The fee can come days after the charge.
        let is_settled = provider.settle_charge(&newest, eur(55)).is_err();
        let roll = dice.below(300);
        // Only a dispute asks whether the month was given.
        let is_given = is_settled
            && (2..5).contains(&roll)
            && self.ended(one.n).await.is_none_or(|at| charged <= at);
        match roll {
            0 | 1 => self.stopped(&[one.n], now).await,
            2..5 if is_given && !back.contains(&newest) => {
                let end = [DisputeStatus::Won, DisputeStatus::Lost][dice.below(2)].clone();
                let dispute = provider.open_dispute(&newest, 1000, 2000).unwrap();
                provider.end_dispute(&dispute, end).unwrap();
                // The webhook would take the database's time.
                let seen = Seen::Dispute(provider.read_dispute(&dispute).await.unwrap());
                let applied = apply(&self.site.pool, &self.service, None, &seen, self.at(now));
                applied.await.unwrap();
                back.push(newest);
            }
            5 => {
                let recipient = account(5 + one.n % 5);
                let giver = account(1 + one.n % 4);
                TestBlockCheck::block(&self.site.pool, recipient, giver).await;
            }
            6..30 => {
                let faults = [Fault::NotBegun, Fault::AnswerLost];
                provider.fail_next(faults[dice.below(2)]);
            }
            // The provider gives up on a month that failed.
            _ => {}
        }
    }
}

/// Forty supports over five months: months that fail, are tried again, whose
/// fee or event comes late or never, and that end in the middle, while the
/// worker is away now and then and calls fail.
#[sqlx::test(migrations = false)]
async fn every_month_is_a_payment_once_and_goes_back_if_it_came_after_the_end(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let mut dice = Dice(7);
    let (mut all, mut back) = (Vec::new(), Vec::new());
    for n in 0..40u8 {
        let mut gift = gift(n + 1);
        gift["recipient"] = json!(hex(&[5 + (n + 1) % 5; 16]));
        let paid = (i64::from(n) - 40) * DAY / 2;
        let id = hub.begin(1 + (n + 1) % 4, &gift, paid).await;
        let first = hub.provider.read_subscription(&id).await.unwrap().charge_id;
        let charges = vec![(first, hub.now + paid)];
        all.push(Walked {
            n: n + 1,
            id,
            charges,
        });
    }
    let (mut now, mut away) = (0, 0);
    while now < 5 * MONTH {
        now += HOUR * i64::try_from(6 + dice.below(36)).unwrap();
        hub.at(now);
        for one in &mut all {
            hub.happens(one, now, &mut dice, &mut back).await;
        }
        if dice.below(20) == 0 {
            away = now + 4 * DAY;
        }
        if now >= away {
            hub.work(now).await;
        }
    }
    // Everybody stops, and what is open comes to its end.
    let every: Vec<u8> = all.iter().map(|one| one.n).collect();
    hub.stopped(&every, now).await;
    for one in &all {
        for (charge, _) in &one.charges {
            let _ = hub.provider.settle_charge(charge, eur(55));
        }
    }
    for after in 0..12 {
        hub.work(now + after * DAY).await;
    }

    let refunded = hub.refunded().await;
    let mut late = 0;
    for one in &all {
        assert_eq!(hub.state(&one.id).await, SubscriptionState::Ended);
        let ended = hub.ended(one.n).await.unwrap();
        for (charge, at) in &one.charges {
            let entered = "SELECT count(*) FROM payments.payments p \
                           JOIN payments.support s ON s.payment = p.id \
                           JOIN payments.entries e ON e.payment_id = p.id AND e.kind = 'charge' \
                           WHERE p.charge_id = $1 AND s.monthly = $2";
            let entered = sqlx::query_scalar(entered).bind(charge.as_str());
            let entered = entered.bind(Uuid::from_bytes([one.n; 16]));
            let entered: i64 = entered.fetch_one(&hub.site.pool).await.unwrap();
            assert_eq!(entered, 1, "{charge:?} of {}", one.n);
            let goes_back = *at > ended;
            assert_eq!(
                refunded.contains(charge),
                goes_back,
                "{charge:?} of {}",
                one.n
            );
            late += u8::from(goes_back);
        }
    }
    // The provider agrees with the ledger, and nobody is owed anything.
    let look = async |after| {
        let now = hub.at(now + 12 * DAY + after);
        while reconcile_step(
            &ws_core::AppState::new(hub.site.pool.clone()),
            &hub.service,
            now,
        )
        .await
        .unwrap()
        {}
    };
    look(0).await;
    look(2 * HOUR).await;
    let faults = sqlx::query_scalar("SELECT line FROM payments.faults");
    let faults: Vec<String> = faults.fetch_all(&hub.site.pool).await.unwrap();
    assert_eq!(faults, [""; 0]);
    let owed = "SELECT count(*) FROM (SELECT FROM payments.entries, LATERAL (VALUES \
                    (credit_account, amount), (debit_account, -amount)) AS side (account, change) \
                WHERE account ~ '^(payable:|refunds_owed)' GROUP BY account, payment_id \
                HAVING sum(change) <> 0) AS owed";
    assert_eq!(hub.site.count(owed).await, 0);
    // The walk only shows something while it meets each end.
    let ends = "SELECT count(DISTINCT end_reason) FROM payments.monthly";
    assert_eq!(hub.site.count(ends).await, 5);
    assert!(late > 0 && !back.is_empty());
}
