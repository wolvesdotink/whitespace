//! The payouts from a recipient's account at the provider to their bank, as
//! the recipient reads them, against the provider double. The clock starts on
//! 15 January 2027 and a day here ends when the worker did all it can.

#![allow(dead_code, reason = "these tests use part of the shared helpers")]

use crate::common;
use crate::site;

use std::collections::BTreeSet;

use axum::body::Body;
use axum::http::Request;
use common::{PAYEE, Paid, START, act, eur};
use serde_json::{Value, json};
use site::{Site, account, hex};
use sqlx::PgPool;
use ws_core::payment_double::Fault;
use ws_core::{
    AccountStatus, BalanceOwner, Currency, DisputeStatus, PaymentProvider, Payout, PayoutStatus,
    WebhookEvent,
};
use ws_payments::{Payments, Recipient, Seen, needs_staff, payout_step};

const DAY: u64 = 24 * 60 * 60;
/// When February begins, between the days 16 and 17.
const FEBRUARY: u64 = START + 16 * DAY + 16 * 60 * 60;

struct Hub {
    site: Site,
    money: common::Site,
}

impl Hub {
    async fn start(pool: PgPool) -> Self {
        let money = common::Site::start(pool.clone()).await;
        let service = money.service.clone();
        let site = Site::with_state(pool, Payments::new(), |app| app.with_extension(service));
        let site = site.await;
        site.person(1).await;
        site.person(2).await;
        Self { site, money }
    }

    /// A gift on `day`, of which the recipient gets nine tenths less 1.00
    /// euro, seven days later.
    async fn gift(&self, amount: u64, day: u64) -> Paid {
        let (money, to) = (&self.money, Recipient::Account(PAYEE));
        let payment = money.pay_at(to, eur(amount), day * DAY).await;
        // The hub has known the bank for long, unless a test says otherwise.
        let connect = "UPDATE payments.payees SET connected_account = $1, \
                           bank = coalesce(bank, 'ba_1'), bank_since = coalesce(bank_since, 0)";
        let connect = sqlx::query(connect).bind(money.connected.as_str());
        connect.execute(&money.pool).await.unwrap();
        let settled = money.provider.settle_charge(&payment.charge, eur(100));
        settled.unwrap();
        let charge = money.provider.read_charge(&payment.charge).await.unwrap();
        money.see(Seen::Charge(charge), day * DAY).await;
        payment
    }

    /// Two workers look at every account that is due at `after`.
    async fn pay_out(&self, after: u64) {
        let (pool, service, now) = (&self.money.pool, &self.money.service, self.money.at(after));
        // A worker that finds no end fails the test instead of holding it.
        let look = || async {
            for _ in 0..9 {
                let _ = payout_step(pool, service, now).await;
            }
        };
        tokio::join!(look(), look());
    }

    async fn work(&self, days: impl IntoIterator<Item = u64>) {
        for day in days {
            self.money.work(day * DAY).await;
            self.pay_out(day * DAY).await;
        }
    }

    /// The giver's bank opens a dispute, or it ends.
    async fn dispute(&self, payment: &Paid, end: Option<DisputeStatus>, after: u64) {
        let provider = &self.money.provider;
        self.money.at(after);
        let id = match end {
            None => {
                let charge = provider.read_charge(&payment.charge).await.unwrap();
                let whole = charge.amount.amount();
                provider.open_dispute(&payment.charge, whole, 2000).unwrap()
            }
            Some(end) => {
                let disputes = provider.list_disputes(0).await.unwrap().into_iter();
                let mut of_payment = disputes.filter(|d| d.charge_id == payment.charge);
                let id = of_payment.next().unwrap().id;
                provider.end_dispute(&id, end).unwrap();
                id
            }
        };
        let dispute = provider.read_dispute(&id).await.unwrap();
        self.money.see(Seen::Dispute(dispute), after).await;
    }

    async fn read(&self) -> Value {
        let reply = self.site.ask("GET", PAYEE, "/payouts").await;
        reply.assert_status(axum::http::StatusCode::OK).clone()
    }

    /// Why the money waits, and the day after the start on which it leaves.
    async fn next(&self) -> Value {
        let next = self.read().await["next"].clone();
        let day = next["at"].as_u64().map(|at| (at - START) / DAY);
        if next.is_null() {
            next
        } else {
            json!([next["wait"], day])
        }
    }

    /// The payouts as the recipient reads them, the oldest first, each with
    /// its amount, its day and its status.
    async fn payouts(&self) -> Value {
        let list = self.read().await["payouts"].as_array().unwrap().clone();
        let shown = list.iter().rev().map(|payout| {
            let day = (payout["made_at"].as_u64().unwrap() - START) / DAY;
            json!([payout["amount"], day, payout["status"]])
        });
        shown.collect()
    }

    fn owner(&self) -> BalanceOwner {
        BalanceOwner::Connected(self.money.connected.clone())
    }

    async fn at_provider(&self) -> Vec<Payout> {
        let owner = self.owner();
        let payouts = self.money.provider.list_payouts(&owner, 0);
        payouts.await.unwrap()
    }

    async fn balance(&self) -> i64 {
        let owner = self.owner();
        let balance = self
            .money
            .provider
            .read_available_balance(&owner, Currency::Eur);
        balance.await.unwrap()
    }

    async fn hear(&self, event: WebhookEvent) {
        let (payload, signature) = self.money.provider.webhook_payload(&event);
        let request = Request::post("/payments/webhook");
        let request = request.header("stripe-signature", signature);
        let reply = self.site.send(request.body(Body::from(payload)).unwrap());
        assert_eq!(reply.await.status, 204);
    }

    /// The day before which nothing goes to each new bank, as the person is
    /// told.
    async fn told_of_banks(&self) -> Vec<u64> {
        let told = "SELECT payload ->> 'recipient', (payload ->> 'since')::bigint, \
                        (payload ->> 'opens_at')::bigint \
                    FROM ws_core.events WHERE topic = 'payments.payout_bank_changed' ORDER BY 2";
        let told = sqlx::query_as::<_, (String, i64, i64)>(told);
        let told = told.fetch_all(&self.money.pool).await.unwrap();
        let told = told.into_iter().map(|(recipient, since, opens_at)| {
            assert_eq!(recipient, hex(PAYEE.as_bytes()));
            assert_eq!((opens_at - since).unsigned_abs(), 14 * DAY);
            (opens_at.unsigned_abs() - START) / DAY
        });
        told.collect()
    }

    /// Why staff see `payment` on `day`.
    async fn staff(&self, payment: &Paid, day: u64) -> Vec<String> {
        let mut conn = self.money.pool.acquire().await.unwrap();
        let told = needs_staff(&mut conn, Some(payment.id), self.money.at(day * DAY));
        told.await
            .unwrap()
            .into_iter()
            .map(|(_, why)| why)
            .collect()
    }
}

#[sqlx::test(migrations = false)]
async fn money_leaves_in_the_month_it_is_enough_and_else_before_the_90_days_end(pool: PgPool) {
    let hub = Hub::start(pool).await;
    hub.gift(3000, 0).await;
    hub.gift(3000, 1).await;
    hub.gift(1000, 20).await;
    hub.work([0, 6]).await;
    assert_eq!(hub.payouts().await, json!([]));
    hub.work(7..=7).await;
    let mut paid = vec![json!([2600, 7, "in_transit"])];
    assert_eq!(hub.payouts().await, json!(paid));
    assert_eq!(hub.next().await, json!(null));
    hub.work([8, 16]).await;
    let next = hub.read().await["next"].clone();
    assert_eq!(next, json!({"wait": "month", "at": FEBRUARY}));
    hub.work([17, 18, 27]).await;
    paid.push(json!([2600, 17, "in_transit"]));
    assert_eq!(hub.next().await, json!(["sum", 95]));
    hub.work([28, 94]).await;
    assert_eq!(hub.payouts().await, json!(paid));
    hub.work(95..=95).await;
    paid.push(json!([800, 95, "in_transit"]));
    assert_eq!(hub.payouts().await, json!(paid));
    // The worker stands still for ten days when the next one is due.
    hub.gift(1000, 100).await;
    hub.work(107..=107).await;
    hub.work(185..=185).await;
    paid.push(json!([800, 185, "in_transit"]));
    assert_eq!(hub.payouts().await, json!(paid));
    // The worker looked an hour later the day before.
    hub.gift(1000, 200).await;
    hub.work(207..=207).await;
    hub.pay_out(274 * DAY + 3600).await;
    hub.pay_out(275 * DAY).await;
    paid.push(json!([800, 275, "in_transit"]));
    assert_eq!(hub.payouts().await, json!(paid));

    let records = hub.site.export(PAYEE).await;
    let mut exported = records.iter().filter(|record| record["kind"] == "payout");
    let list = hub.read().await["payouts"].clone();
    assert!(
        list.as_array()
            .unwrap()
            .iter()
            .all(|p| exported.next().unwrap()["data"] == *p)
    );
    let other = hub.site.ask("GET", account(2), "/payouts").await;
    let nothing = json!({"next": null, "enough": 2500, "bank": null, "payouts": []});
    assert_eq!(other.body, nothing);
}

/// Two gifts are disputed after they arrived, and a third is not.
#[sqlx::test(migrations = false)]
async fn disputed_money_neither_leaves_for_the_bank_nor_stays_past_its_time(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let (won, lost) = (hub.gift(2000, 0).await, hub.gift(2000, 0).await);
    hub.gift(2000, 1).await;
    hub.money.work(7 * DAY).await;
    hub.dispute(&won, None, 7 * DAY).await;
    hub.dispute(&lost, None, 7 * DAY).await;
    hub.pay_out(7 * DAY).await;
    assert_eq!(hub.next().await, json!(["disputed", null]));
    hub.work(8..=9).await;
    hub.work(73..=74).await;
    assert_eq!(hub.next().await, json!(["sum", 76]));
    assert_eq!(hub.balance().await, 3 * 1700);
    // What is still disputed goes back to the platform, not to the bank, also
    // when the provider refuses that at first.
    hub.work(75..=75).await;
    hub.money.provider.fail_next(Fault::Refused);
    hub.work(76..=77).await;
    assert_eq!(hub.payouts().await, json!([[1700, 76, "in_transit"]]));
    assert_eq!(hub.balance().await, 0);
    hub.dispute(&won, Some(DisputeStatus::Won), 80 * DAY).await;
    hub.dispute(&lost, Some(DisputeStatus::Lost), 80 * DAY)
        .await;
    hub.work(80..=82).await;
    let expected = json!([[1700, 76, "in_transit"], [1700, 80, "in_transit"]]);
    assert_eq!(hub.payouts().await, expected);
    assert_eq!(hub.balance().await, 0);
    let losses = "SELECT coalesce(sum(CASE debit_account WHEN 'losses' THEN amount \
                  ELSE -amount END), 0)::bigint FROM payments.entries \
                  WHERE 'losses' IN (debit_account, credit_account)";
    assert_eq!(hub.site.count(losses).await, 0);
}

/// It is won before and after its 75th day, and meanwhile a later gift left.
#[sqlx::test(migrations = false)]
async fn a_gift_won_late_leaves_at_its_own_time(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let mut paid = Vec::new();
    for (begin, won, left) in [(0, 50, 75), (200, 280, 280)] {
        let gift = hub.gift(2000, begin).await;
        hub.money.work((begin + 7) * DAY).await;
        hub.dispute(&gift, None, (begin + 7) * DAY).await;
        hub.gift(3000, begin + 30).await;
        // Only the days around a deadline can change anything.
        let around = [8, 36, 37, 38, 74, 75, 76, 77].map(|day| begin + day);
        let before: BTreeSet<u64> = around
            .into_iter()
            .chain([won - 1])
            .filter(|day| *day < won)
            .collect();
        hub.work(before).await;
        hub.dispute(&gift, Some(DisputeStatus::Won), won * DAY)
            .await;
        let after: BTreeSet<u64> = [won, won + 1, left - 1, left]
            .into_iter()
            .filter(|day| (won..=left).contains(day))
            .collect();
        hub.work(after).await;
        paid.push(json!([2600, begin + 37, "in_transit"]));
        paid.push(json!([1700, left, "in_transit"]));
        assert_eq!(hub.payouts().await, json!(paid));
    }
}

/// The disputed gift is at the person's bank already.
#[sqlx::test(migrations = false)]
async fn what_came_after_a_disputed_gift_waits_for_it_until_its_75th_day(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let gift = hub.gift(5000, 0).await;
    hub.work(7..=10).await;
    hub.dispute(&gift, None, 10 * DAY).await;
    hub.gift(3000, 60).await;
    hub.work(67..=74).await;
    assert_eq!(hub.next().await, json!(["disputed", null]));
    hub.work(75..=75).await;
    let paid = json!([[4400, 7, "in_transit"], [2600, 75, "in_transit"]]);
    assert_eq!(hub.payouts().await, paid);
}

#[sqlx::test(migrations = false)]
async fn what_has_to_go_back_finds_something_to_take_it_from(pool: PgPool) {
    let hub = Hub::start(pool).await;
    // Staff ask for a refund, and the worker has not made it yet.
    let refunded = hub.gift(3000, 0).await;
    hub.money.work(7 * DAY).await;
    act(&hub.money.pool, refunded.id, "refund").await;
    hub.pay_out(7 * DAY).await;
    assert_eq!(hub.next().await, json!(["disputed", null]));
    hub.work(8..=9).await;
    assert_eq!((hub.payouts().await, hub.balance().await), (json!([]), 0));

    // The bank takes a gift back that has left already. In the next month
    // there is money again.
    let lost = hub.gift(3000, 10).await;
    hub.gift(3000, 39).await;
    hub.work(17..=45).await;
    let noon = 45 * DAY + DAY / 2;
    hub.dispute(&lost, None, noon).await;
    hub.dispute(&lost, Some(DisputeStatus::Lost), noon).await;
    hub.money.work(noon).await;
    hub.work(46..=46).await;
    assert_eq!(hub.next().await, json!(["disputed", null]));
    hub.work(47..=48).await;
    assert_eq!(hub.payouts().await, json!([[2600, 17, "in_transit"]]));
    assert_eq!(hub.balance().await, 0);
}

#[sqlx::test(migrations = false)]
async fn a_returned_payout_is_told_once_and_waits_for_other_bank_details(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let gift = hub.gift(3000, 0).await;
    hub.work(7..=7).await;
    let payout_id = hub.at_provider().await.remove(0).id;
    for status in [PayoutStatus::Paid, PayoutStatus::Failed] {
        hub.money.provider.move_payout(&payout_id, status).unwrap();
        let owner = hub.owner();
        let payout_id = payout_id.clone();
        hub.hear(WebhookEvent::PayoutChanged { owner, payout_id })
            .await;
        hub.pay_out(8 * DAY).await;
    }
    hub.work([9, 10, 78, 79]).await;
    assert_eq!(hub.payouts().await, json!([[2600, 7, "failed"]]));
    assert_eq!(hub.next().await, json!(["bank", null]));
    let told = "SELECT payload ->> 'recipient' FROM ws_core.events \
                WHERE topic = 'payments.payout_failed'";
    let told: Vec<String> = sqlx::query_scalar(told)
        .fetch_all(&hub.money.pool)
        .await
        .unwrap();
    assert_eq!(told, [hex(PAYEE.as_bytes())]);
    assert_eq!(hub.staff(&gift, 79).await, [""; 0]);
    assert_eq!(hub.staff(&gift, 80).await, ["waits_for_payout"]);
    hub.work([81, 82, 119, 120]).await;
    assert_eq!(hub.staff(&gift, 120).await, ["waits_for_payout"]);

    // The second bank returns it too.
    let mut expected = vec![json!([2600, 7, "failed"])];
    for (day, bank) in [(120, "ba_2"), (134, "ba_3")] {
        for payout in hub.at_provider().await {
            let _ = hub
                .money
                .provider
                .move_payout(&payout.id, PayoutStatus::Failed);
        }
        let connected = hub.money.connected.clone();
        hub.money.provider.change_bank(&connected, bank).unwrap();
        hub.hear(WebhookEvent::AccountChanged(connected)).await;
        hub.pay_out(day * DAY + 1).await;
        assert_eq!(hub.next().await, json!(["new_bank", day + 14]));
        hub.pay_out((day + 14) * DAY + 1).await;
        expected.push(json!([2600, day + 14, "in_transit"]));
        assert_eq!(hub.payouts().await, json!(expected));
        expected[1] = json!([2600, day + 14, "failed"]);
    }
    assert_eq!(hub.staff(&gift, 149).await, [""; 0]);
}

/// Whoever got into the login at the provider names their own bank there.
#[sqlx::test(migrations = false)]
async fn no_money_goes_to_a_new_bank_in_its_first_14_days(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let change = |bank| {
        let connected = &hub.money.connected;
        hub.money.provider.change_bank(connected, bank).unwrap();
    };
    // The first bank is new too.
    hub.gift(3000, 0).await;
    let forget = "UPDATE payments.payees SET bank = NULL, bank_since = NULL";
    let forget = sqlx::query(forget).execute(&hub.money.pool);
    forget.await.unwrap();
    hub.work(7..=8).await;
    assert_eq!(hub.next().await, json!(["new_bank", 21]));
    let since = START + 7 * DAY;
    let bank = json!({"since": since, "opens_at": since + 14 * DAY});
    assert_eq!(hub.read().await["bank"], bank);
    hub.pay_out(21 * DAY - 1).await;
    assert_eq!(hub.payouts().await, json!([]));
    hub.work(21..=21).await;
    let mut paid = vec![json!([2600, 21, "in_transit"])];
    assert_eq!(hub.payouts().await, json!(paid));

    // The hub never hears of the change, and finds it before the next payout.
    // The bank from before waits again too.
    hub.gift(3000, 35).await;
    change("ba_2");
    hub.work(42..=43).await;
    assert_eq!(hub.next().await, json!(["new_bank", 56]));
    change("ba_1");
    hub.work([50, 56, 63]).await;
    assert_eq!(hub.payouts().await, json!(paid));
    hub.work(64..=64).await;
    paid.push(json!([2600, 64, "in_transit"]));
    assert_eq!(hub.payouts().await, json!(paid));

    // It is longer than the 75 days after which money leaves.
    hub.gift(1000, 100).await;
    hub.work(107..=108).await;
    assert_eq!(hub.next().await, json!(["sum", 175]));
    change("ba_3");
    hub.work([170, 175, 183]).await;
    assert_eq!(hub.next().await, json!(["new_bank", 184]));
    hub.work(184..=184).await;
    paid.push(json!([800, 184, "in_transit"]));
    assert_eq!(hub.payouts().await, json!(paid));

    // The account ends within the 14 days, and its bank changes once more.
    hub.gift(3000, 200).await;
    change("ba_4");
    hub.work(207..=207).await;
    assert_eq!(hub.told_of_banks().await, [21, 56, 64, 184, 221]);
    hub.site.erase(1).await;
    hub.work(208..=209).await;
    change("ba_5");
    hub.work([210, 221, 223]).await;
    assert_eq!(hub.balance().await, 2600);
    hub.work(224..=224).await;
    assert_eq!((hub.at_provider().await.len(), hub.balance().await), (4, 0));
    // The events of the account went with it, and nobody is left to tell.
    assert_eq!(hub.told_of_banks().await, [0; 0]);
}

/// A thief sets their bank and deletes the account, and its owner writes to
/// the staff, who can hold the payout at the hub until the 87th day and at the
/// provider for longer.
#[sqlx::test(migrations = false)]
async fn staff_hold_the_payout_of_a_deleted_account_past_the_wait(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let gift = hub.gift(3000, 0).await;
    let connected = &hub.money.connected;
    hub.money.provider.change_bank(connected, "ba_2").unwrap();
    hub.work(7..=7).await;
    hub.site.erase(1).await;
    let (status, _) = act(&hub.money.pool, gift.id, "suspend_transfers").await;
    assert_eq!(status, 200);
    hub.work([21, 22, 75, 86]).await;
    assert_eq!(hub.balance().await, 2600);
    // They have seven days to decide.
    assert_eq!(hub.staff(&gift, 79).await, [""; 0]);
    assert_eq!(hub.staff(&gift, 80).await, ["waits_for_payout"]);
    let pause = |status| hub.money.provider.set_account_status(connected, status);
    pause(AccountStatus::InReview).unwrap();
    hub.work([87, 95]).await;
    assert_eq!(hub.balance().await, 2600);
    pause(AccountStatus::Enabled).unwrap();
    hub.work(96..=96).await;
    assert_eq!(hub.balance().await, 0);
}

/// Whatever the provider answers to the call, or if it does not.
#[sqlx::test(migrations = false)]
async fn no_answer_of_the_provider_leads_to_two_payouts_or_to_none(pool: PgPool) {
    let hub = Hub::start(pool).await;
    for (round, fault) in [
        Fault::Refused,
        Fault::AnswerLost,
        Fault::ErrorAfterEffect,
        Fault::ErrorWithoutEffect,
        Fault::NotBegun,
    ]
    .into_iter()
    .enumerate()
    {
        let begin = 35 * u64::try_from(round).unwrap();
        hub.gift(3000, begin).await;
        hub.money.work((begin + 7) * DAY).await;
        hub.money.provider.fail_next(fault);
        for minutes in [0, 6, 12] {
            hub.pay_out((begin + 7) * DAY + minutes * 60).await;
        }
        hub.work(begin + 8..=begin + 10).await;
        assert_eq!(hub.at_provider().await.len(), round + 1, "{fault:?}");
        let listed = hub.payouts().await.as_array().unwrap().len();
        assert_eq!((listed, hub.balance().await), (round + 1, 0), "{fault:?}");
    }

    // Money of a transfer whose answer got lost is no payment's yet.
    hub.gift(1000, 275).await;
    hub.money.provider.fail_next(Fault::AnswerLost);
    hub.money.work(282 * DAY).await;
    let connected = hub.money.connected.clone();
    hub.hear(WebhookEvent::AccountChanged(connected)).await;
    hub.pay_out(282 * DAY).await;
    assert_eq!(
        (hub.at_provider().await.len(), hub.balance().await),
        (5, 800)
    );
    hub.work(283..=283).await;
    assert_eq!(hub.next().await, json!(["sum", 350]));
}

#[sqlx::test(migrations = false)]
async fn no_account_keeps_money_past_its_time_unless_the_provider_pays_nothing(pool: PgPool) {
    let hub = Hub::start(pool).await;
    // Less than the provider pays out waits for the next gift.
    let small = hub.gift(200, 0).await;
    hub.work(7..=8).await;
    hub.work(78..=80).await;
    assert_eq!(hub.next().await, json!(["small", null]));
    assert_eq!(hub.staff(&small, 80).await, ["waits_for_payout"]);
    hub.gift(200, 81).await;
    hub.work(88..=88).await;
    let mut paid = vec![json!([160, 88, "in_transit"])];
    assert_eq!(hub.payouts().await, json!(paid));

    // Staff hold a person back, and the provider their account.
    let held = hub.gift(3000, 100).await;
    hub.money.work(107 * DAY).await;
    act(&hub.money.pool, held.id, "suspend_transfers").await;
    hub.pay_out(107 * DAY).await;
    assert_eq!(hub.next().await, json!(["held", 187]));
    let connected = &hub.money.connected;
    let set = |status| hub.money.provider.set_account_status(connected, status);
    set(AccountStatus::InReview).unwrap();
    hub.work(108..=109).await;
    hub.work(174..=175).await;
    assert_eq!(hub.next().await, json!(["account", null]));
    // Nor does it pay while no bank stands there.
    set(AccountStatus::Enabled).unwrap();
    hub.money.provider.change_bank(connected, None).unwrap();
    hub.work(176..=176).await;
    assert_eq!(hub.next().await, json!(["account", null]));
    hub.money.provider.change_bank(connected, "ba_1").unwrap();
    // Money that staff hold and nobody decides about is not stranded.
    hub.work([177, 186]).await;
    assert_eq!(hub.next().await, json!(["held", 187]));
    assert_eq!(hub.payouts().await, json!(paid));
    // Taking the bank out and putting the same one back tells nobody.
    assert_eq!(hub.told_of_banks().await, [0; 0]);
    hub.work(188..=188).await;
    paid.push(json!([2600, 188, "in_transit"]));
    assert_eq!(hub.payouts().await, json!(paid));

    // An account that is gone from the hub has one at the provider still.
    act(&hub.money.pool, held.id, "resume_transfers").await;
    hub.gift(1000, 200).await;
    hub.work(207..=207).await;
    hub.site.erase(1).await;
    hub.work(208..=209).await;
    hub.work(274..=275).await;
    assert_eq!((hub.at_provider().await.len(), hub.balance().await), (3, 0));
    assert_eq!(hub.site.ask("GET", PAYEE, "/payouts").await.status, 410);
}
