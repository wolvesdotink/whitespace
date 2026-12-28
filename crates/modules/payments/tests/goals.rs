//! What everybody reads of the money somebody got: `/payments/goal` and
//! `/payments/supporters`, against the provider double.

#![allow(dead_code, reason = "these tests use part of the shared helpers")]

use crate::common;
use crate::site;

use std::sync::Arc;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::eur;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use site::{Reply, Site, TestBlockCheck, TestStanding, account, hex};
use sqlx::PgPool;
use ws_core::payment_double::InMemoryProvider;
use ws_core::{
    AccountStatus, BalanceTransactionKind, Charge, CheckoutId, Currency, DisputeStatus,
    PaymentProvider, ReadableByAll,
};
use ws_payments::{
    PaymentService, Payments, Seen, SupportKind, SupportTerms, apply, transfer_step,
};
use ws_protocol::{AccountId, UnixTime};

/// Who gives, and who sets a goal.
const ADA: AccountId = AccountId::from_bytes([1; 16]);
const BEN: AccountId = AccountId::from_bytes([2; 16]);
/// Somebody else who gives.
const CLEO: AccountId = AccountId::from_bytes([3; 16]);
const TERMS: &str = "Your support is a gift.";
const DAY: i64 = 24 * 60 * 60;
const OK: StatusCode = StatusCode::OK;

struct Hub {
    site: Site,
    provider: Arc<InMemoryProvider>,
    service: PaymentService,
    /// The database's time at the start.
    now: i64,
}

/// The goal `n` over 100.00 euros.
fn goal(n: u8, words: &str) -> Value {
    json!({"id": hex(&[n; 16]), "amount": 10_000, "words": words, "public": true})
}

/// 10.00 euros for Ben in the payment `id`.
fn gift(id: u8, visibility: &str) -> Value {
    json!({
        "id": hex(&[id; 16]), "recipient": hex(BEN.as_bytes()), "amount": 1000,
        "visibility": visibility, "adult": true, "words": 1,
        "terms": hex(&Sha256::digest(TERMS)),
    })
}

fn list_of(who: AccountId) -> String {
    format!("/supporters/{}", hex(who.as_bytes()))
}

#[track_caller]
fn is(reply: &Reply, status: u16, code: &str) {
    assert_eq!(
        (reply.status.as_u16(), &reply.body["code"]),
        (status, &json!(code))
    );
}

fn with(mut goal: Value, member: &str, to: Value) -> Value {
    goal[member] = to;
    goal
}

async fn site_of(pool: PgPool, service: &PaymentService) -> Site {
    let service = service.clone();
    let terms = SupportTerms::new([TERMS.to_owned()]);
    let state = |app: ws_core::AppState| {
        let app = app.with_reading_access(ReadableByAll);
        app.with_extension(service).with_extension(terms)
    };
    Site::with_state(pool, Payments::new(), state).await
}

impl Hub {
    async fn start(pool: PgPool) -> Self {
        let provider = Arc::new(InMemoryProvider::new(b"secret"));
        let service = common::service(provider.clone());
        let site = site_of(pool, &service).await;
        for seed in 1..=2 {
            site.person(seed).await;
        }
        let connected = provider
            .create_connected_account(ws_core::AccountHolder::Person, "DE", "", "b")
            .await;
        let connected = connected.unwrap();
        let enabled = AccountStatus::Enabled;
        provider.set_account_status(&connected, enabled).unwrap();
        let set_up = "INSERT INTO payments.payees \
                          (account, stated_at, words, country, connected_account, state) \
                      VALUES ($1, 1, 1, 'DE', $2, 'enabled')";
        let set_up = sqlx::query(set_up).bind(&BEN.as_bytes()[..]);
        let set_up = set_up.bind(connected.as_str()).execute(&site.pool);
        set_up.await.unwrap();
        let now = site.count("SELECT floor(extract(epoch FROM now()))::bigint");
        let now = now.await;
        provider.set_time(now);
        provider.move_balance(BalanceTransactionKind::TopUp, 1_000_000, Currency::Eur);
        Self {
            site,
            provider,
            service,
            now,
        }
    }

    async fn put(&self, who: AccountId, goal: Value, total_public: bool) -> Reply {
        let body = json!({"goal": goal, "total_public": total_public});
        self.site.tell("PUT", who, "/goal", body).await
    }

    /// What everybody reads of Ben, without a signature.
    async fn shown(&self) -> Reply {
        let path = format!("/payments/goals/{}", hex(BEN.as_bytes()));
        let request = Request::get(path).body(Body::empty());
        self.site.send(request.unwrap()).await
    }

    /// The percent of the bar and the total that everybody reads.
    async fn bar(&self) -> (i64, i64) {
        let shown = self.shown().await;
        let shown = shown.assert_status(OK);
        let number = |value: &Value| value.as_i64().unwrap();
        (
            number(&shown["goal"]["percent"]),
            number(&shown["total_at_least"]),
        )
    }

    /// Ada gives Ben `amount` in the payment `id`, towards `goal`.
    async fn give(&self, id: u8, amount: u32, goal: Option<u8>) -> Reply {
        let goal = goal.map(|n| hex(&[n; 16]));
        let gift = with(gift(id, "unnamed"), "amount", json!(amount));
        let gift = with(gift, "goal", json!(goal));
        self.site.tell("POST", ADA, "/support", gift).await
    }

    /// As [`Self::give`], and the hub enters the charge `after` seconds from
    /// the start.
    async fn paid(&self, id: u8, amount: u32, goal: Option<u8>, after: i64) -> Charge {
        let page = self.give(id, amount, goal).await;
        self.pays(&page, after).await
    }

    /// The giver pays on `page`, and the hub enters the charge.
    async fn pays(&self, page: &Reply, after: i64) -> Charge {
        let url = page.assert_status(OK)["url"].as_str().unwrap();
        let session = url.strip_prefix("https://checkout.example.com/").unwrap();
        let session = CheckoutId::new(session.to_owned());
        let charge = self.provider.complete_checkout(&session).unwrap();
        self.provider.settle_charge(&charge, eur(50)).unwrap();
        let charge = self.provider.read_charge(&charge).await.unwrap();
        self.see(Seen::Charge(charge.clone()), after).await;
        charge
    }

    /// What everybody reads of who supports Ben, without a signature.
    async fn supporters(&self, query: &str) -> Reply {
        let path = format!("/payments{}{query}", list_of(BEN));
        let request = Request::get(path).body(Body::empty());
        self.site.send(request.unwrap()).await
    }

    /// Whether Ada and Cleo are on the list.
    async fn listed(&self) -> [bool; 2] {
        let list = self.supporters("").await;
        let list = list.assert_status(OK)["accounts"].as_array().unwrap();
        [ADA, CLEO].map(|who| list.contains(&json!(hex(who.as_bytes()))))
    }

    async fn show(&self, who: AccountId, of: AccountId, shown: bool) -> Reply {
        let body = json!({ "shown": shown });
        self.site.tell("PUT", who, &list_of(of), body).await
    }

    fn at(&self, after: i64) -> UnixTime {
        UnixTime::from_secs((self.now + after).unsigned_abs())
    }

    async fn see(&self, seen: Seen, after: i64) {
        let (pool, now) = (&self.site.pool, self.at(after));
        let applied = apply(pool, &self.service, None, &seen, now).await;
        applied.unwrap();
    }

    /// Sends what is due `after` seconds from the start.
    async fn transfer(&self, after: i64) {
        let (pool, now) = (&self.site.pool, self.at(after));
        while transfer_step(pool, &self.service, now).await.unwrap() {}
    }
}

#[sqlx::test(migrations = false)]
async fn the_bar_shows_in_steps_what_arrived_and_did_not_go_back(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let set = hub.put(BEN, goal(9, "A new saddle."), true).await;
    set.assert_status(OK);
    hub.paid(1, 2500, Some(9), -10 * DAY).await;
    hub.paid(2, 1200, None, -10 * DAY).await;
    assert_eq!(hub.bar().await, (0, 0), "nothing arrived yet");
    hub.transfer(-2 * DAY).await;
    // Nobody learns more than this: no exact sum, and not how many gave.
    let shown = hub.shown().await;
    assert_eq!(
        shown.assert_status(OK),
        &json!({
            "goal": {"id": hex(&[9; 16]), "amount": 10_000, "words": "A new saddle.",
                     "percent": 20},
            "total_at_least": 2000,
        })
    );

    // What arrives today shows tomorrow. Its owner sees it at once.
    let large = hub.paid(3, 8000, Some(9), -8 * DAY).await;
    hub.transfer(DAY).await;
    assert_eq!(hub.shown().await.body, shown.body);
    let own = hub.site.ask("GET", BEN, "/goal").await;
    let own = own.assert_status(OK);
    assert_eq!(
        (&own["goal"]["raised"], &own["total"], &own["shown"]),
        (&json!(10_500), &json!(11_700), &shown.body)
    );
    let got = hub.site.ask("GET", BEN, "/received").await;
    let of = |at: usize| got.body["payments"][at]["goal"].clone();
    let mut goals = [of(0), of(1), of(2)].map(|goal| goal == "open");
    goals.sort_unstable();
    assert_eq!(goals, [false, true, true]);
    let stranger = hub.site.ask("GET", ADA, "/goal").await;
    assert_eq!(stranger.body["code"], "not_started");

    // More than the goal is the whole bar. Money that a bank takes leaves it,
    // and comes back with a win. A refund takes the rest.
    let fourth = hub.paid(4, 9000, Some(9), -10 * DAY).await;
    hub.transfer(-2 * DAY).await;
    assert_eq!(hub.bar().await, (100, 10_000));
    let dispute = hub.provider.open_dispute(&fourth.id, 9000, 2000).unwrap();
    let read = async || Seen::Dispute(hub.provider.read_dispute(&dispute).await.unwrap());
    hub.see(read().await, -DAY).await;
    assert_eq!(hub.bar().await, (20, 2000));
    let end = hub.provider.end_dispute(&dispute, DisputeStatus::Won);
    end.unwrap();
    hub.see(read().await, -DAY).await;
    assert_eq!(hub.bar().await, (100, 10_000));
    let refund = hub.provider.create_refund(&large.id, "refund").await;
    hub.see(Seen::Refund(refund.unwrap()), DAY).await;
    let own = hub.site.ask("GET", BEN, "/goal").await;
    assert_eq!(own.body["goal"]["raised"], 11_500);
}

#[sqlx::test(migrations = false)]
async fn a_person_sets_one_goal_at_a_time_and_decides_what_others_see(pool: PgPool) {
    let hub = Hub::start(pool).await;
    // Nobody sees a total before its owner says so.
    let nothing = hub.shown().await;
    assert_eq!(
        (nothing.status.as_u16(), &nothing.body["code"]),
        (404, &json!("nothing_shown"))
    );
    let saddle = goal(9, "A new saddle.");
    let small = with(saddle.clone(), "amount", json!(9999));
    let silent = with(saddle.clone(), "words", Value::Null);
    let no_goal = json!({"total_public": true});
    let no_goal = hub.site.tell("PUT", BEN, "/goal", no_goal).await;
    for (refused, code) in [
        (hub.put(ADA, saddle.clone(), true).await, "not_started"),
        // The double of the words keeps those of a goal that is refused later.
        (hub.put(BEN, silent, true).await, "goal_words_invalid"),
        (hub.put(BEN, small, true).await, "amount_too_small"),
        (
            hub.put(BEN, goal(9, "Removed."), true).await,
            "goal_words_removed",
        ),
        // It would end the open goal.
        (no_goal, "malformed"),
    ] {
        assert_eq!(refused.body["code"], code);
    }
    let set = hub.put(BEN, saddle.clone(), false).await;
    assert_eq!(
        set.assert_status(OK)["shown"]["total_at_least"],
        Value::Null
    );
    assert_eq!(hub.put(BEN, saddle.clone(), false).await.body, set.body);
    let words = with(saddle.clone(), "words", json!("A bridle."));
    let changed = hub.put(BEN, words, false).await;
    assert_eq!(changed.body["shown"]["goal"]["words"], "A bridle.");
    let larger = with(saddle.clone(), "amount", json!(20_000));
    for other in [goal(8, "A horse."), larger] {
        assert_eq!(hub.put(BEN, other, true).await.body["code"], "goal_open");
    }
    let hide = with(saddle.clone(), "public", json!(false));
    hub.put(BEN, hide.clone(), false).await.assert_status(OK);
    assert_eq!(hub.shown().await, nothing);
    let total = hub.put(BEN, hide, true).await;
    let total = &total.assert_status(OK)["shown"];
    assert_eq!(total, &json!({"goal": null, "total_at_least": 0}));

    // Who gave reads whether the goal is still open, and a repeat of what
    // they asked for stays the same after it ended.
    hub.put(BEN, saddle.clone(), true).await.assert_status(OK);
    let page = hub.give(1, 1000, Some(9)).await;
    let mine = format!("/support/{}", hex(&[1; 16]));
    let state = async || hub.site.ask("GET", ADA, &mine).await.body["goal"].clone();
    assert_eq!(state().await, "open");
    let read = hub.site.ask("GET", ADA, &mine).await;
    assert_eq!(read.body["goal_id"], hex(&[9; 16]));
    let taken = hub.give(1, 1000, None).await;
    assert_eq!(taken.body["code"], "payment_id_taken");
    let ended = hub.put(BEN, Value::Null, true).await;
    assert_eq!(ended.assert_status(OK)["goal"], Value::Null);
    assert_eq!(state().await, "ended");
    assert_eq!(hub.give(1, 1000, Some(9)).await.body, page.body);
    let late = hub.give(2, 1000, Some(9)).await;
    assert_eq!(late.body["code"], "goal_ended");
    let again = hub.put(BEN, saddle, true).await;
    assert_eq!(again.body["code"], "goal_ended");
    hub.put(BEN, goal(8, "A horse."), true)
        .await
        .assert_status(OK);

    // Nobody sees the goal of somebody who can receive nothing now or is gone.
    // Such a person can still end it, and sets no new one.
    let disable = "UPDATE payments.payees SET state = 'disabled' WHERE stated_at = 1";
    hub.site.run(&[disable]).await;
    assert_eq!(hub.shown().await, nothing);
    let kept = hub.put(BEN, goal(8, "A mare."), true).await;
    assert_eq!(kept.assert_status(OK)["goal"]["words"], "A mare.");
    hub.put(BEN, Value::Null, true).await.assert_status(OK);
    let new = hub.put(BEN, goal(7, "Hay."), true).await;
    assert_eq!(new.body["code"], "cannot_receive");
    let enable = "UPDATE payments.payees SET state = 'enabled' WHERE stated_at = 1";
    hub.site.run(&[enable]).await;
    hub.put(BEN, goal(7, "Hay."), true).await.assert_status(OK);
    let export = hub.site.export(BEN).await;
    let own = export.iter().find(|record| record["kind"] == "recipient");
    let own = &own.unwrap()["data"];
    assert_eq!(own["total_public"], true);
    assert_eq!(own["goals"].as_array().unwrap().len(), 3);
    hub.site.erase(2).await;
    assert_eq!(hub.shown().await, nothing);
    let open = "SELECT count(*) FROM payments.goals WHERE ended_at IS NULL";
    assert_eq!(hub.site.count(open).await, 0);
}

#[sqlx::test(migrations = false)]
async fn without_the_operators_word_nobody_sets_a_goal_and_no_page_shows_one(pool: PgPool) {
    let mut hub = Hub::start(pool.clone()).await;
    let saddle = goal(9, "A new saddle.");
    hub.put(BEN, saddle.clone(), true).await.assert_status(OK);
    hub.paid(1, 2500, Some(9), -10 * DAY).await;
    hub.transfer(-2 * DAY).await;

    // The operator took the word back.
    hub.service.also.clear();
    hub.site = site_of(pool, &hub.service).await;
    let shown = hub.shown().await;
    let shown = shown.assert_status(OK);
    assert_eq!(shown, &json!({"goal": null, "total_at_least": 2000}));
    let own = hub.site.ask("GET", BEN, "/goal").await;
    let own = own.assert_status(OK);
    assert_eq!(
        (&own["goals_open"], &own["goal"]["raised"]),
        (&json!(false), &json!(2500))
    );
    let towards = hub.give(2, 1000, Some(9)).await;
    assert_eq!(towards.body["code"], "goal_ended");
    // The open one can still be hidden and ended, and no other one set.
    let hide = with(saddle, "public", json!(false));
    hub.put(BEN, hide, true).await.assert_status(OK);
    hub.put(BEN, Value::Null, true).await.assert_status(OK);
    let new = hub.put(BEN, goal(8, "A horse."), true).await;
    assert_eq!(new.body["code"], "payments_off");
}

#[sqlx::test(migrations = false)]
async fn a_supporter_is_listed_from_the_next_month_while_both_sides_want_it(pool: PgPool) {
    let hub = Hub::start(pool).await;
    for seed in 3..=6 {
        hub.site.person(seed).await;
    }
    let month = "SELECT extract(epoch FROM date_trunc('month', now(), 'UTC'))::bigint";
    let month = hub.site.count(month).await - hub.now;
    let mut charges = Vec::new();
    for (giver, id, visibility, after) in [
        (ADA, 1, "public", -50 * DAY),
        (ADA, 2, "public", -50 * DAY),
        (CLEO, 3, "public", -50 * DAY),
        (account(4), 4, "recipient", -50 * DAY),
        // It arrives as this month begins.
        (account(5), 5, "public", month - 8 * DAY),
        // They delete their account.
        (account(6), 6, "public", -50 * DAY),
    ] {
        let page = hub
            .site
            .tell("POST", giver, "/support", gift(id, visibility));
        charges.push(hub.pays(&page.await, after).await);
    }
    hub.transfer(-40 * DAY).await;
    hub.transfer(month).await;
    hub.site.erase(6).await;

    is(&hub.supporters("").await, 404, "nothing_shown");
    is(&hub.show(ADA, BEN, true).await, 403, "not_the_owner");
    is(&hub.show(ADA, ADA, true).await, 409, "not_started");
    hub.show(BEN, BEN, true).await.assert_status(OK);
    let (ada, cleo) = (hex(ADA.as_bytes()), hex(CLEO.as_bytes()));
    let all = hub.supporters("").await;
    let expected = json!({"accounts": [ada, cleo], "next_cursor": null});
    assert_eq!(all.assert_status(OK), &expected);
    let first = hub.supporters("?limit=1").await;
    assert_eq!(first.assert_status(OK)["accounts"], json!([ada]));
    let next = first.body["next_cursor"].as_str().unwrap();
    let next = hub.supporters(&format!("?limit=1&cursor={next}")).await;
    assert_eq!(next.body, json!({"accounts": [cleo], "next_cursor": null}));

    // Who is blocked or closed is not on it meanwhile.
    let pool = &hub.site.pool;
    TestBlockCheck::block(pool, CLEO, BEN).await;
    assert_eq!(hub.listed().await, [true, false]);
    TestBlockCheck::unblock(pool).await;
    TestStanding::close(pool, ADA).await;
    assert_eq!(hub.listed().await, [false, true]);
    TestStanding::reopen(pool).await;
    assert_eq!(hub.listed().await, [true, true]);

    let left = hub.site.ask("DELETE", ADA, &list_of(BEN)).await;
    assert_eq!(left.status, StatusCode::NO_CONTENT);
    // The worker copies the choice of the first month while she leaves.
    let copied = "WITH month AS (INSERT INTO payments.monthly \
                      (id, terms, commission_basis_points) \
                      SELECT payment, terms, 0 FROM payments.support ORDER BY payment LIMIT 1 \
                      RETURNING id) \
                  UPDATE payments.support SET visibility = 'public', monthly = id \
                  FROM month WHERE payment = '02020202-0202-0202-0202-020202020202'";
    hub.site.run(&[copied]).await;
    assert_eq!(hub.listed().await, [false, true]);
    let refund = hub.provider.create_refund(&charges[2].id, "refund").await;
    hub.see(Seen::Refund(refund.unwrap()), 0).await;
    assert_eq!(hub.listed().await, [false, false]);

    let disable = "UPDATE payments.payees SET state = 'disabled' WHERE stated_at = 1";
    hub.site.run(&[disable]).await;
    is(&hub.supporters("").await, 404, "nothing_shown");
    let enable = "UPDATE payments.payees SET state = 'enabled' WHERE stated_at = 1";
    hub.site.run(&[enable]).await;
    hub.show(BEN, BEN, false).await.assert_status(OK);
    is(&hub.supporters("").await, 404, "nothing_shown");
    hub.show(BEN, BEN, true).await.assert_status(OK);
    hub.site.erase(2).await;
    let lists = "SELECT count(*) FROM payments.supporter_lists";
    assert_eq!(hub.site.count(lists).await, 0);
}

#[sqlx::test(migrations = false)]
async fn a_hub_that_is_not_open_for_lists_offers_none_and_still_ends_one(pool: PgPool) {
    let mut hub = Hub::start(pool.clone()).await;
    let onboarding = async |hub: &Hub| {
        let read = hub.site.ask("GET", BEN, "/onboarding").await;
        read.body["supporters_shown"].clone()
    };
    let terms = async |hub: &Hub| {
        let path = format!("/recipients/{}", hex(BEN.as_bytes()));
        hub.site.ask("GET", ADA, &path).await.body["supporters_shown"].clone()
    };
    assert_eq!(
        (onboarding(&hub).await, terms(&hub).await),
        (json!(false), json!(false))
    );
    hub.show(BEN, BEN, true).await.assert_status(OK);
    assert_eq!(
        (onboarding(&hub).await, terms(&hub).await),
        (json!(true), json!(true))
    );
    let given = hub
        .site
        .tell("POST", ADA, "/support", gift(1, "public"))
        .await;
    given.assert_status(OK);

    hub.service
        .also
        .retain(|kind| *kind != SupportKind::Supporters);
    hub.site = site_of(pool, &hub.service).await;
    assert_eq!(
        (onboarding(&hub).await, terms(&hub).await),
        (Value::Null, json!(false))
    );
    is(&hub.supporters("").await, 503, "payments_off");
    is(&hub.show(BEN, BEN, true).await, 503, "payments_off");
    let given = hub
        .site
        .tell("POST", ADA, "/support", gift(2, "public"))
        .await;
    is(&given, 503, "payments_off");
    hub.show(BEN, BEN, false).await.assert_status(OK);
    let left = hub.site.ask("DELETE", ADA, &list_of(BEN)).await;
    assert_eq!(left.status, StatusCode::NO_CONTENT);
    let gave = hub.site.ask("GET", ADA, "/support").await;
    assert_eq!(gave.body["payments"][0]["visibility"], "recipient");
}
