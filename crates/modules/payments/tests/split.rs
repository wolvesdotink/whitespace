//! The split of a project's money: who declares and accepts it, and whom the
//! money reaches. `tests/ledger.rs` runs every order of events against it.

#![allow(dead_code, reason = "these tests use part of the shared helpers")]

use crate::common;
use crate::site;

use axum::http::StatusCode;
use common::{START, eur, member};
use serde_json::{Value, json};
use site::{Reply, account};
use sqlx::PgPool;
use uuid::Uuid;
use ws_core::{
    AccountHolder, AccountStatus, BalanceOwner, ChargeId, ConnectedAccountId, DisputeStatus,
    PaymentProvider, ProjectMember, hex,
};
use ws_payments::{Payments, Recipient, Seen, needs_staff, payout_step};

const PROJECT: [u8; 16] = [9; 16];
const DAY: u64 = 24 * 60 * 60;

/// A project of the accounts 1, its owner, 2 and 3. Each can receive money,
/// and so can the account 4.
struct Hub {
    site: site::Site,
    money: common::Site,
    accounts: Vec<ConnectedAccountId>,
}

impl Hub {
    async fn start(pool: PgPool) -> Self {
        let money = common::Site::start(pool.clone()).await;
        let service = money.service.clone();
        let with = |state: ws_core::AppState| state.with_extension(service);
        let site = site::Site::with_state(pool, Payments::new(), with).await;
        let mut accounts = vec![money.connected.clone()];
        for key in ["b", "c", "d"] {
            let connected =
                money
                    .provider
                    .create_connected_account(AccountHolder::Person, "DE", "", key);
            accounts.push(connected.await.unwrap());
        }
        for (seed, connected) in (1..).zip(&accounts) {
            let enabled = AccountStatus::Enabled;
            let set = money.provider.set_account_status(connected, enabled);
            set.unwrap();
            let person = site.person(seed).await;
            let add = "INSERT INTO payments.payees \
                           (account, connected_account, bank, bank_since, state) \
                       VALUES ($1, $2, 'ba_1', 0, 'enabled')";
            let add = sqlx::query(add).bind(person.as_bytes().to_vec());
            let add = add.bind(connected.as_str()).execute(&site.pool);
            add.await.unwrap();
        }
        let hub = Self {
            site,
            money,
            accounts,
        };
        hub.belong(vec![member(1, 0), member(2, 0), member(3, 0)]);
        hub
    }

    fn belong(&self, members: Vec<ProjectMember>) {
        self.money.team.set(PROJECT, members);
    }

    /// The provider pays nothing more to the account `n`.
    fn disable(&self, n: usize) {
        self.set_status(n, AccountStatus::Disabled);
    }

    fn set_status(&self, n: usize, status: AccountStatus) {
        let provider = &self.money.provider;
        let set = provider.set_account_status(&self.accounts[n], status);
        set.unwrap();
    }

    async fn call(&self, method: &str, who: u8, path: &str, body: Value) -> Reply {
        let path = format!("/projects/{}/split{path}", hex(&PROJECT));
        self.site.tell(method, account(who), &path, body).await
    }

    async fn declare(&self, who: u8, fund: u32, shares: &[(u8, u32)]) -> Reply {
        let share = |(n, share): &(u8, u32)| json!({"member": hex(&[*n; 16]), "share": share});
        let shares: Vec<Value> = shares.iter().map(share).collect();
        let body = json!({"fund": fund, "shares": shares, "hidden": false});
        self.call("PUT", who, "", body).await
    }

    async fn accept(&self, who: u8, share: i64, of: i64) -> Reply {
        let body = json!({"share": share, "of": of});
        self.call("POST", who, "/acceptance", body).await
    }

    async fn read(&self, who: u8) -> Value {
        let path = format!("/projects/{}/split", hex(&PROJECT));
        let reply = self.site.ask("GET", account(who), &path).await;
        reply.assert_status(StatusCode::OK).clone()
    }

    /// Which members get their share, as `who` reads it.
    async fn accepted(&self, who: u8) -> Vec<u8> {
        let split = self.read(who).await;
        let shares = split["shares"].as_array().unwrap().iter();
        let accepted = shares.filter(|s| s["accepted"] == true);
        let member = accepted.map(|s| s["member"].as_str().unwrap()[..2].parse().unwrap());
        member.collect()
    }

    /// Lets the newest split hold from `after` seconds after the start, and
    /// those before it from the start.
    async fn newest_holds(&self, after: u64) {
        let since = "UPDATE payments.splits SET since = $1 + CASE WHEN version = \
                         (SELECT max(version) FROM payments.splits) THEN $2 ELSE 0 END";
        let [start, after] = [START, after].map(|time| i64::try_from(time).unwrap());
        let since = sqlx::query(since).bind(start).bind(after);
        since.execute(&self.site.pool).await.unwrap();
    }

    /// The split of the decision's first example: 30, 20 and 50 for the fund.
    async fn agree(&self) -> Reply {
        self.declare(1, 50, &[(2, 30), (3, 20)]).await;
        self.accept(2, 30, 100).await;
        let agreed = self.accept(3, 20, 100).await;
        self.newest_holds(0).await;
        agreed
    }

    /// Somebody pays 10.00 euros to the project at the start. The hub has not
    /// heard of it. The fee of 0.55 leaves 8.45.
    async fn pay(&self) -> (Uuid, Seen) {
        let paid = self.money.pay_to(Recipient::Project(PROJECT), eur(1000));
        let paid = paid.await;
        (paid.id, self.settle(&paid.charge).await)
    }

    async fn settle(&self, charge: &ChargeId) -> Seen {
        let provider = &self.money.provider;
        provider.settle_charge(charge, eur(55)).unwrap();
        Seen::Charge(provider.read_charge(charge).await.unwrap())
    }

    /// The hub hears that a dispute over `amount` of a charge was lost.
    async fn lose(&self, charge: &ChargeId, amount: u64, after: u64) {
        let provider = &self.money.provider;
        let dispute = provider.open_dispute(charge, amount, 2000).unwrap();
        provider.end_dispute(&dispute, DisputeStatus::Lost).unwrap();
        let dispute = provider.read_dispute(&dispute).await.unwrap();
        self.money.see(Seen::Dispute(dispute), after).await;
    }

    /// The same, and the hub hears of it.
    async fn paid(&self) -> Uuid {
        let (payment, charge) = self.pay().await;
        self.money.see(charge, 0).await;
        payment
    }

    /// What the worker does on `day`: transfers, reversals and payouts.
    async fn leave(&self, day: u64) {
        self.money.work(day * DAY).await;
        let (pool, service, now) = (
            &self.site.pool,
            &self.money.service,
            self.money.at(day * DAY),
        );
        for _ in 0..9 {
            payout_step(pool, service, now).await.unwrap();
        }
        self.money.work(day * DAY).await;
    }

    /// What left for the bank of each of the four, and on which day.
    async fn banks(&self) -> [Value; 4] {
        let mut banks = [1, 2, 3, 4].map(|_| Value::Null);
        for (seed, bank) in (1..).zip(&mut banks) {
            let list = self.site.ask("GET", account(seed), "/payouts").await;
            let list = list.assert_status(StatusCode::OK)["payouts"].clone();
            let left = list.as_array().unwrap().iter().map(|payout| {
                let day = (payout["made_at"].as_u64().unwrap() - START) / DAY;
                json!([payout["amount"], day])
            });
            *bank = left.collect();
        }
        banks
    }

    /// Whom the hub told that a payment came.
    async fn told(&self, payment: Uuid) -> Vec<String> {
        let told = "SELECT left(payload ->> 'recipient', 2) FROM ws_core.events \
                    WHERE topic = 'payments.support_received' AND payload ->> 'payment' = $1 \
                    ORDER BY 1";
        let told = sqlx::query_scalar(told).bind(hex(payment.as_bytes()));
        told.fetch_all(&self.site.pool).await.unwrap()
    }

    /// What the four accounts got of a payment.
    async fn got(&self, payment: Uuid) -> [u64; 4] {
        let transfers = self.money.transfers(payment).await;
        let of = |a: &ConnectedAccountId| {
            let theirs = transfers.iter().filter(|t| t.destination == *a);
            theirs.map(|t| t.amount.amount()).sum()
        };
        [0, 1, 2, 3].map(|n: usize| of(&self.accounts[n]))
    }
}

#[track_caller]
fn is(reply: &Reply, status: u16, code: &str) {
    reply.assert_refused(StatusCode::from_u16(status).unwrap(), code);
}

/// The two examples of the decision, and a change that comes after the money
/// and before the hub hears of it.
#[sqlx::test(migrations = false)]
async fn each_member_gets_their_accepted_share_and_the_owner_the_fund(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let undeclared = hub.paid().await;
    let agreed = hub.agree().await;
    let share = |n: u8, share| json!({"member": hex(&[n; 16]), "share": share, "accepted": true});
    let shares = [share(2, 30), share(3, 20)];
    let split = json!({"fund": 50, "of": 100, "shares": shares, "hidden": false, "held": false,
                       "supporters_shown": false, "purpose_missing": false,
                       "fund_record": {"purpose": "Paint and brushes.", "entries": []}});
    assert_eq!(*agreed.assert_status(StatusCode::OK), split);
    let (first, charge) = hub.pay().await;
    hub.declare(1, 40, &[(2, 30), (3, 30)]).await;
    hub.newest_holds(1).await;
    hub.money.see(charge, 2).await;
    hub.newest_holds(0).await;
    let second = hub.paid().await;

    hub.money.work(7 * DAY - 1).await;
    assert_eq!(hub.got(first).await, [0; 4]);
    hub.money.work(7 * DAY + 2).await;
    assert_eq!(hub.got(undeclared).await, [845, 0, 0, 0]);
    assert_eq!(hub.got(first).await, [423, 253, 169, 0]);
    assert_eq!(hub.got(second).await, [592, 253, 0, 0]);
}

#[sqlx::test(migrations = false)]
async fn a_share_counts_only_while_its_member_agrees_to_what_it_is(pool: PgPool) {
    let hub = Hub::start(pool).await;
    hub.declare(1, 50, &[(2, 30), (3, 20)]).await;
    for (share, of) in [(31, 100), (30, 99)] {
        is(&hub.accept(2, share, of).await, 409, "split_changed");
    }
    is(&hub.accept(1, 30, 100).await, 409, "split_changed");
    let unsaid = json!({"fund": 50, "shares": []});
    is(&hub.call("PUT", 1, "", unsaid).await, 400, "malformed");
    let disable = "UPDATE payments.payees SET state = 'disabled' WHERE account = $1";
    let disable = sqlx::query(disable).bind(vec![3u8; 16]);
    disable.execute(&hub.site.pool).await.unwrap();
    is(&hub.accept(3, 20, 100).await, 409, "cannot_receive");
    assert_eq!(hub.accepted(3).await, [0; 0]);
    for _ in 0..2 {
        hub.accept(2, 30, 100).await;
        assert_eq!(hub.accepted(3).await, [2]);
    }
    // The same part of the whole, then a smaller one.
    hub.declare(1, 10, &[(2, 6), (3, 4)]).await;
    assert_eq!(hub.accepted(1).await, [2]);
    hub.declare(1, 11, &[(2, 6), (3, 4)]).await;
    assert_eq!(hub.accepted(1).await, [0; 0]);

    // Who left and came back has to accept again. Meanwhile their share is
    // still a part of the sum.
    hub.accept(2, 6, 21).await;
    assert_eq!(hub.accepted(1).await, [2]);
    hub.belong(vec![member(1, 0), member(3, 0)]);
    let left = &hub.read(1).await["shares"][1];
    assert_eq!(
        *left,
        json!({"member": null, "share": 6, "accepted": false})
    );
    hub.belong(vec![member(1, 0), member(2, i64::MAX), member(3, 0)]);
    assert_eq!(hub.accepted(1).await, [0; 0]);
}

/// A row of the split that changes nothing for the person makes no record.
#[sqlx::test(migrations = false)]
async fn an_export_holds_each_share_the_person_had_and_when_they_accepted_it(pool: PgPool) {
    let hub = Hub::start(pool).await;
    hub.agree().await;
    hub.declare(1, 50, &[(2, 60), (3, 20)]).await;
    hub.declare(1, 80, &[(3, 20)]).await;
    let one_by_one = "UPDATE payments.splits SET since = $1 + version, shares = CASE \
             WHEN shares -> p.id -> 'accepted_at' > '0' \
             THEN jsonb_set(shares, ARRAY[p.id, 'accepted_at'], to_jsonb($1 + 2)) \
             ELSE shares END \
         FROM (SELECT payee::text AS id FROM payments.payees WHERE account = $2) p";
    let start = i64::try_from(START).unwrap();
    let one_by_one = sqlx::query(one_by_one).bind(start).bind(vec![2_u8; 16]);
    one_by_one.execute(&hub.site.pool).await.unwrap();
    let shares = async |who: u8| {
        let mut export = hub.site.export(account(who)).await;
        export.retain(|record| record["kind"] == "project_share");
        let data = export.into_iter().map(|record| record["data"].clone());
        data.collect::<Vec<_>>()
    };
    let had = |share: i64, of: i64, accepted: Option<i64>, [since, until]: [i64; 2]| {
        json!({
            "project": hex(&PROJECT), "share": share, "of": of,
            "accepted_at": accepted.map(|at| start + at),
            "since": start + since, "until": start + until,
        })
    };
    let expected = [
        had(30, 100, None, [1, 2]),
        had(30, 100, Some(2), [2, 4]),
        had(60, 130, None, [4, 5]),
    ];
    assert_eq!(shares(2).await, expected);
    let now = shares(3).await.pop().unwrap();
    assert_eq!(
        (&now["of"], &now["since"], &now["until"]),
        (&json!(100), &json!(start + 5), &Value::Null)
    );
    assert_eq!(shares(1).await, Vec::<Value>::new());
}

#[sqlx::test(migrations = false)]
async fn only_the_owner_declares_and_only_for_members(pool: PgPool) {
    let hub = Hub::start(pool).await;
    is(&hub.declare(2, 1, &[]).await, 403, "not_the_owner");
    // The projects module has not heard yet that 3 is deleted.
    hub.site.erase(3).await;
    for nobody in [3, 4] {
        let reply = hub.declare(1, 1, &[(nobody, 1)]).await;
        is(&reply, 409, "not_a_member");
    }
    for (fund, shares) in [
        (0, &[][..]),
        (1, &[(2, 0)]),
        (1, &[(2, 10_001)]),
        (10_001, &[]),
        (1, &[(2, 1), (2, 1)]),
    ] {
        is(&hub.declare(1, fund, shares).await, 400, "malformed");
    }
    let path = format!("/projects/{}/split", hex(&PROJECT));
    for reply in [
        hub.site.ask("GET", account(4), &path).await,
        hub.declare(4, 1, &[]).await,
        hub.accept(4, 1, 1).await,
    ] {
        is(&reply, 404, "project_not_found");
    }
    let stored = "SELECT count(*) FROM payments.splits";
    assert_eq!(hub.site.count(stored).await, 0);
}

/// After the charge one member leaves the project, one deletes their account,
/// and the owner, who cannot receive the fund, hands the project over. Once a
/// dispute took money of a payment, the deleted member's part of it waits.
#[sqlx::test(migrations = false)]
async fn the_part_of_who_is_gone_is_the_funds_and_the_fund_the_new_owners(pool: PgPool) {
    let hub = Hub::start(pool).await;
    hub.agree().await;
    let payment = hub.paid().await;
    let (disputed, seen) = hub.pay().await;
    let Seen::Charge(charge) = &seen else {
        panic!("a charge");
    };
    let provider = &hub.money.provider;
    let dispute = provider.open_dispute(&charge.id, 1000, 2000).unwrap();
    provider.end_dispute(&dispute, DisputeStatus::Won).unwrap();
    let dispute = provider.read_dispute(&dispute).await.unwrap();
    hub.money.see(seen, 0).await;
    hub.money.see(Seen::Dispute(dispute), 0).await;
    hub.site.erase(3).await;
    // The money was not due then.
    let left = "UPDATE payments.payees SET deleted_at = 0 WHERE deleted_at IS NOT NULL";
    hub.site.run(&[left]).await;
    hub.disable(0);
    hub.money.work(7 * DAY).await;
    assert_eq!(hub.got(payment).await, [0, 253, 0, 0]);
    let mut owner = member(4, 0);
    owner.owner = true;
    hub.belong(vec![owner]);
    hub.money.work(8 * DAY).await;
    assert_eq!(hub.got(payment).await, [0, 253, 0, 592]);
    assert_eq!(hub.got(disputed).await, [0, 253, 0, 423]);
}

#[sqlx::test(migrations = false)]
async fn what_nobody_can_receive_for_60_days_is_not_left_without_an_owner(pool: PgPool) {
    let hub = Hub::start(pool).await;
    hub.agree().await;
    let payment = hub.paid().await;
    hub.disable(1);
    let hold = "UPDATE payments.payees SET suspended = true WHERE account = $1";
    let hold = sqlx::query(hold)
        .bind(vec![3u8; 16])
        .execute(&hub.site.pool);
    hold.await.unwrap();
    hub.money.work(59 * DAY).await;
    assert_eq!(hub.got(payment).await, [423, 0, 0, 0]);
    hub.money.work(61 * DAY).await;
    assert_eq!(hub.got(payment).await, [845, 0, 0, 0]);
    // For the giver nothing changed.
    let back = "SELECT count(*) FROM payments.payments WHERE give_back OR back_reason IS NOT NULL";
    assert_eq!(hub.site.count(back).await, 0);

    // Nobody can receive the fund, and a member has their part already.
    let resume = "UPDATE payments.payees SET suspended = false";
    hub.site.run(&[resume]).await;
    let payment = hub.paid().await;
    hub.disable(0);
    hub.money.work(7 * DAY).await;
    hub.money.work(61 * DAY).await;
    assert_eq!(hub.got(payment).await, [0, 0, 169, 0]);
    let mut conn = hub.site.pool.acquire().await.unwrap();
    let told = needs_staff(&mut conn, Some(payment), hub.money.at(61 * DAY))
        .await
        .unwrap();
    assert_eq!(told, [(payment, "waits_for_payee".to_owned())]);
    assert!(hub.money.provider.list_refunds(0).await.unwrap().is_empty());
}

/// The owner hands the project over between two payments. The fund of the first
/// was paid to them, and that of the second waits for the new owner. An
/// organisation is not told of a third, which its editors would read.
#[sqlx::test(migrations = false)]
async fn who_had_a_part_or_was_to_get_one_is_told_that_it_went_back(pool: PgPool) {
    let hub = Hub::start(pool).await;
    hub.agree().await;
    let (paid, seen) = hub.pay().await;
    hub.money.see(seen.clone(), 0).await;
    hub.money.work(7 * DAY).await;
    let (waits, later) = hub.pay().await;
    hub.money.see(later.clone(), 7 * DAY).await;
    let (last, latest) = hub.pay().await;
    hub.money.see(latest.clone(), 7 * DAY).await;
    let mut owner = member(4, 0);
    owner.owner = true;
    for (seen, is_organisation) in [(seen, false), (later, false), (latest, true)] {
        owner.is_organisation = is_organisation;
        hub.belong(vec![owner]);
        let Seen::Charge(charge) = seen else {
            panic!("a charge");
        };
        hub.lose(&charge.id, 1000, 7 * DAY).await;
    }
    let told = async |payment: Uuid| -> Vec<String> {
        let accounts = "SELECT payload ->> 'account' FROM ws_core.events \
             WHERE topic = 'payments.support_went_back' AND payload ->> 'payment' = $1 \
             ORDER BY 1";
        let accounts = sqlx::query_scalar(accounts).bind(hex(payment.as_bytes()));
        accounts.fetch_all(&hub.site.pool).await.unwrap()
    };
    assert_eq!(told(paid).await, [1, 2, 3].map(|n: u8| hex(&[n; 16])));
    assert_eq!(told(waits).await, [2, 3, 4].map(|n: u8| hex(&[n; 16])));
    assert_eq!(told(last).await, [2, 3].map(|n: u8| hex(&[n; 16])));
}

/// Two payments to people and one to the project come in an hour before the end
/// of a year. Early in the next both people lose a dispute, and one of them has
/// moved the money on, so its transfer comes back only from their next payment.
#[sqlx::test(migrations = false)]
async fn a_year_says_what_came_in_was_kept_went_back_and_was_sent(pool: PgPool) {
    const LAST_DAY: u64 = 350 * DAY + 15 * 3600;
    let hub = Hub::start(pool).await;
    hub.agree().await;
    let give = async |to: Recipient, after: u64| {
        let paid = hub.money.pay_to(to, eur(1000)).await;
        hub.money.see(hub.settle(&paid.charge).await, after).await;
        paid.charge
    };
    let person = |seed: u8| Recipient::Account(account(seed));
    let lost = [
        give(person(2), LAST_DAY).await,
        give(person(4), LAST_DAY).await,
    ];
    give(Recipient::Project(PROJECT), LAST_DAY).await;
    hub.money.work(LAST_DAY + 7 * DAY).await;
    let bank = BalanceOwner::Connected(hub.accounts[3].clone());
    let provider = &hub.money.provider;
    let payout = provider
        .create_payout(&bank, Some("ba_1"), &eur(845), "payout")
        .await;
    payout.unwrap();
    for charge in &lost {
        hub.lose(charge, 1000, LAST_DAY + 8 * DAY).await;
    }
    hub.money.work(LAST_DAY + 8 * DAY).await;
    let years = async |seed: u8| {
        let read = hub.site.ask("GET", account(seed), "/received/years").await;
        read.assert_status(StatusCode::OK)["years"].clone()
    };
    let year = |year: i32, month: i32, [received, fees, commission, back, sent]: [i64; 5]| {
        let moved = json!({
            "received": received, "work": 0, "fees": fees, "commission": commission,
            "given_back": back, "transferred": sent,
        });
        let months = [json!({"month": month, "moved": moved})];
        json!({"year": year, "total": moved, "months": months})
    };
    // The part of the project has its fee and commission off.
    let came = year(2027, 12, [1000 + 253, 55, 100, 0, 0]);
    let back = year(2028, 1, [0, -55, -100, 1000, 253]);
    assert_eq!(years(2).await, json!([back, came]));
    let mut export = hub.site.export(account(2)).await;
    export.retain(|record| record["kind"] == "received_year");
    let data = export.iter().map(|record| &record["data"]);
    assert_eq!(data.collect::<Vec<_>>(), [&back, &came]);
    let fund = year(2028, 1, [423, 0, 0, 0, 423]);
    assert_eq!(years(1).await, json!([fund]));
    // The provider took nothing back from the account 4, so they keep it.
    let came = year(2027, 12, [1000, 55, 100, 0, 0]);
    let kept = year(2028, 1, [0, -55, -100, 155, 845]);
    assert_eq!(years(4).await, json!([kept, came]));

    give(person(4), LAST_DAY + 8 * DAY).await;
    hub.money.work(LAST_DAY + 15 * DAY).await;
    hub.money.work(LAST_DAY + 17 * DAY).await;
    let both = year(2028, 1, [1000, 0, 0, 1000, 845]);
    assert_eq!(years(4).await, json!([both, came]));

    // The other dispute is won after all, so its money is sent once more.
    let disputes = provider.list_disputes(0).await.unwrap();
    let won = disputes.iter().find(|dispute| dispute.charge_id == lost[0]);
    let won = &won.unwrap().id;
    provider.end_dispute(won, DisputeStatus::Won).unwrap();
    let won = Seen::Dispute(provider.read_dispute(won).await.unwrap());
    hub.money.see(won, LAST_DAY + 18 * DAY).await;
    hub.money.work(LAST_DAY + 18 * DAY).await;
    let came = year(2027, 12, [1000 + 253, 55, 100, 0, 0]);
    let again = year(2028, 1, [0, 0, 0, 0, 253 + 845]);
    assert_eq!(years(2).await, json!([again, came]));
}

/// The rounding gives the fund a cent it did not have before the loss. The
/// charge holds it only once the members gave back their parts.
#[sqlx::test(migrations = false)]
async fn a_part_that_grows_with_a_loss_waits_for_what_the_others_give_back(pool: PgPool) {
    let hub = Hub::start(pool).await;
    hub.declare(1, 0, &[(2, 1), (3, 4)]).await;
    hub.accept(2, 1, 5).await;
    hub.accept(3, 4, 5).await;
    hub.newest_holds(0).await;
    let (payment, seen) = hub.pay().await;
    let Seen::Charge(charge) = &seen else {
        panic!("a charge");
    };
    let id = charge.id.clone();
    hub.money.see(seen, 0).await;
    hub.money.work(7 * DAY).await;
    assert_eq!(hub.got(payment).await, [0, 169, 676, 0]);
    // The fund got nothing, so the owner hears of nothing.
    assert_eq!(hub.told(payment).await, ["02", "03"]);

    hub.lose(&id, 401, 8 * DAY).await;
    hub.money.work(8 * DAY).await;
    hub.money.work(9 * DAY).await;
    assert_eq!(hub.got(payment).await, [1, 169, 676, 0]);
    let back = hub.money.transfers(payment).await;
    let back = back.iter().flat_map(|t| &t.reversals);
    assert_eq!(back.map(|r| r.amount.amount()).sum::<u64>(), 81 + 321);

    // A share so small that it is not one cent.
    hub.declare(1, 10_000, &[(2, 1)]).await;
    hub.accept(2, 1, 10_001).await;
    hub.newest_holds(0).await;
    let payment = hub.paid().await;
    assert_eq!(hub.told(payment).await, ["01"]);
}

/// 10.00 less the 4.00 a dispute took still cover the 0.89 of the account 3
/// beside all that the others have.
#[sqlx::test(migrations = false)]
async fn who_cannot_give_a_part_back_does_not_keep_others_from_theirs(pool: PgPool) {
    let hub = Hub::start(pool).await;
    hub.agree().await;
    let paid = hub.money.pay_to(Recipient::Project(PROJECT), eur(1000));
    let paid = paid.await;
    hub.money.see(hub.settle(&paid.charge).await, 0).await;
    hub.disable(2);
    hub.money.work(7 * DAY).await;
    assert_eq!(hub.got(paid.id).await, [423, 253, 0, 0]);
    let bank = BalanceOwner::Connected(hub.accounts[1].clone());
    let provider = &hub.money.provider;
    let payout = provider
        .create_payout(&bank, Some("ba_1"), &eur(253), "payout")
        .await;
    payout.unwrap();
    hub.lose(&paid.charge, 400, 8 * DAY).await;
    hub.money.work(8 * DAY).await;
    hub.set_status(2, AccountStatus::Enabled);
    hub.money.work(9 * DAY).await;
    assert_eq!(hub.got(paid.id).await, [423, 253, 89, 0]);
}

/// The provider tells the fee later than the charge, and the owner removes a
/// member in between.
#[sqlx::test(migrations = false)]
async fn who_belongs_to_the_project_when_the_hub_hears_of_a_charge_keeps_their_part(pool: PgPool) {
    let hub = Hub::start(pool).await;
    hub.agree().await;
    let paid = hub.money.pay_to(Recipient::Project(PROJECT), eur(1000));
    let paid = paid.await;
    let charge = hub.money.provider.read_charge(&paid.charge).await.unwrap();
    hub.money.see(Seen::Charge(charge), 0).await;
    hub.belong(vec![member(1, 0), member(3, 0)]);
    hub.money.see(hub.settle(&paid.charge).await, 1).await;
    hub.money.work(8 * DAY).await;
    assert_eq!(hub.got(paid.id).await, [423, 253, 169, 0]);
}

/// A request that supports a person, and staff, lock the payee and then the
/// payment. A charge has the payment, so it must not wait for the payee.
#[sqlx::test(migrations = false)]
async fn a_charge_waits_for_nobody_who_holds_its_payee(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let paid = hub.money.pay().await;
    let charge = hub.settle(&paid.charge).await;
    let mut other = hub.site.pool.begin().await.unwrap();
    let hold = "SELECT FROM payments.payees FOR UPDATE";
    sqlx::query(hold).execute(&mut *other).await.unwrap();
    let see = hub.money.see(charge, 0);
    let seen = tokio::time::timeout(std::time::Duration::from_secs(20), see).await;
    seen.expect("the charge waits for the payee");
}

/// A dispute is open when the money would have to leave for the banks. The
/// part of the account 2 left before, with a gift to that person.
#[sqlx::test(migrations = false)]
async fn each_recipient_of_a_project_is_paid_out_from_their_own_account(pool: PgPool) {
    let hub = Hub::start(pool).await;
    hub.agree().await;
    let paid = hub.money.pay_to(Recipient::Project(PROJECT), eur(1000));
    let paid = paid.await;
    hub.money.see(hub.settle(&paid.charge).await, 0).await;
    let gift = hub.money.pay_to(Recipient::Account(account(2)), eur(3000));
    let gift = hub.settle(&gift.await.charge).await;
    hub.money.see(gift, 0).await;
    let left = [json!([]), json!([[2898, 7]]), json!([]), json!([])];
    hub.leave(7).await;
    assert_eq!(hub.banks().await, left);

    let provider = &hub.money.provider;
    let dispute = provider.open_dispute(&paid.charge, 1000, 2000).unwrap();
    let seen = provider.read_dispute(&dispute).await.unwrap();
    hub.money.see(Seen::Dispute(seen), 8 * DAY).await;
    for day in 74..=76 {
        hub.leave(day).await;
    }
    assert_eq!(hub.banks().await, left);
    assert_eq!(hub.got(paid.id).await, [423, 253, 169, 0]);
    let back = hub.money.transfers(paid.id).await;
    let back = back.iter().flat_map(|t| &t.reversals);
    assert_eq!(back.map(|r| r.amount.amount()).sum::<u64>(), 423 + 169);

    provider.end_dispute(&dispute, DisputeStatus::Won).unwrap();
    let seen = provider.read_dispute(&dispute).await.unwrap();
    hub.money.see(Seen::Dispute(seen), 80 * DAY).await;
    hub.leave(80).await;
    let paid = [json!([[423, 80]]), json!([[2898, 7]]), json!([[169, 80]])];
    assert_eq!(hub.banks().await[..3], paid);
    let losses = "SELECT count(*) FROM payments.entries WHERE 'losses' IN \
                  (debit_account, credit_account)";
    assert_eq!(hub.site.count(losses).await, 0);
}

/// Before the hold the account 2 could not receive its part of the first
/// payment, and after the second the account 3 is deleted.
#[sqlx::test(migrations = false)]
async fn a_hold_takes_no_part_from_a_member_and_gives_back_what_nobody_got_in_time(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let pool = &hub.site.pool;
    hub.agree().await;
    let shared = hub.paid().await;
    hub.disable(1);
    hub.money.work(7 * DAY).await;
    assert_eq!(hub.got(shared).await, [423, 0, 169, 0]);
    let whole = hub.paid().await;
    assert_eq!(common::act(pool, shared, "suspend_transfers").await.0, 200);
    hub.site.erase(3).await;
    // The money was not due then.
    let left = "UPDATE payments.payees SET deleted_at = 0 WHERE deleted_at IS NOT NULL";
    hub.site.run(&[left]).await;
    let back = "SELECT count(*) FROM payments.payments WHERE back_reason = 'not_received'";
    for (day, given_back) in [(59, 0), (61, 1)] {
        hub.money.work(day * DAY).await;
        assert_eq!(hub.got(shared).await, [423, 0, 169, 0], "day {day}");
        assert_eq!(hub.got(whole).await, [0; 4], "day {day}");
        assert_eq!(hub.site.count(back).await, given_back, "day {day}");
    }
    let refunds = hub.money.provider.list_refunds(0).await.unwrap();
    assert_eq!(refunds.len(), 1);
    let mut conn = pool.acquire().await.unwrap();
    let told = needs_staff(&mut conn, None, hub.money.at(61 * DAY)).await;
    assert_eq!(told.unwrap(), [(shared, "waits_for_payee".to_owned())]);

    // It ends when the account 2 can receive: the part is still theirs.
    hub.set_status(1, AccountStatus::Enabled);
    common::act(pool, shared, "resume_transfers").await;
    hub.money.work(62 * DAY).await;
    assert_eq!(hub.got(shared).await, [423, 253, 169, 0]);
}

#[sqlx::test(migrations = false)]
async fn of_two_who_hold_a_project_back_at_once_by_two_payments_one_does(pool: PgPool) {
    let hub = Hub::start(pool).await;
    let pool = &hub.site.pool;
    let [one, other] = [hub.paid().await, hub.paid().await];
    let mut before = pool.begin().await.unwrap();
    let hold = "SELECT FROM payments.payments WHERE id = $1 FOR UPDATE";
    let hold = sqlx::query(hold).bind(one).execute(&mut *before);
    hold.await.unwrap();
    let (first, second, ()) = tokio::join!(
        common::act(pool, one, "suspend_transfers"),
        async {
            site::lock_waiters(pool, 1).await;
            common::act(pool, other, "suspend_transfers").await
        },
        async {
            site::lock_waiters(pool, 2).await;
            before.commit().await.unwrap();
        }
    );
    assert_eq!((first.0, second.0), (200, 409));
    assert_eq!(first.1["to_project"], true);
}
