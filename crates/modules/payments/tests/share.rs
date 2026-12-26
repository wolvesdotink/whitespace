//! The monthly payout of the platform's share, against the provider double.
//! The clock starts on 15 January 2027.

use crate::common;

use common::{Paid, Site, act, eur};
use sqlx::PgPool;
use ws_core::payment_double::Fault;
use ws_core::{
    BalanceOwner, BalanceTransactionKind, Currency, DisputeStatus, PaymentProvider, Payout,
    PayoutStatus,
};
use ws_payments::{Recipient, Seen, apply_platform_payout, refund_step, share_step};
use ws_protocol::AccountId;

const DAY: u64 = 24 * 60 * 60;
const FEBRUARY: u64 = 17 * DAY;
const MARCH: u64 = 45 * DAY;
const PERSON: Recipient = Recipient::Account(common::PAYEE);

/// A site whose balance at the provider is empty.
async fn start(pool: PgPool, reserve: u32) -> Site {
    let mut site = Site::start(pool).await;
    site.service.platform_reserve = reserve;
    move_balance(&site, -100_000);
    site
}

fn move_balance(site: &Site, amount: i64) {
    let kind = BalanceTransactionKind::NegativeBalance;
    site.provider.move_balance(kind, amount, Currency::Eur);
}

/// A charge the hub has entered, whose payee can receive.
async fn charged(site: &Site, to: Recipient, amount: u64, fee: u64) -> Paid {
    let payment = site.pay_to(to, eur(amount)).await;
    let connect = "UPDATE payments.payees SET connected_account = $1 WHERE account = $2";
    let connect = sqlx::query(connect).bind(site.connected.as_str());
    let connect = connect.bind(&common::PAYEE.as_bytes()[..]);
    connect.execute(&site.pool).await.unwrap();
    let settled = site.provider.settle_charge(&payment.charge, eur(fee));
    settled.unwrap();
    let charge = site.provider.read_charge(&payment.charge).await.unwrap();
    site.see(Seen::Charge(charge), 0).await;
    payment
}

async fn refunded(site: &Site, payment: &Paid, after: u64) {
    let key = payment.id.to_string();
    let refund = site.provider.create_refund(&payment.charge, &key).await;
    site.see(Seen::Refund(refund.unwrap()), after).await;
}

/// What the worker does with the share at `after`. A lost answer is an error.
async fn pay(site: &Site, after: u64) {
    let _ = share_step(&site.pool, &site.service, site.at(after)).await;
}

async fn payouts(site: &Site) -> Vec<Payout> {
    let payouts = site.provider.list_payouts(&BalanceOwner::Platform, 0);
    payouts.await.unwrap()
}

async fn amounts(site: &Site) -> Vec<u64> {
    let payouts = payouts(site).await.into_iter();
    payouts.map(|payout| payout.amount.amount()).collect()
}

/// What the operator has to know.
async fn told(site: &Site) -> Vec<String> {
    let lines = sqlx::query_scalar("SELECT line FROM payments.faults");
    lines.fetch_all(&site.pool).await.unwrap()
}

async fn balance(site: &Site, owner: &BalanceOwner) -> i64 {
    let balance = site.provider.read_available_balance(owner, Currency::Eur);
    balance.await.unwrap()
}

/// 190.00 euros come in. The report of this change says where they went.
#[sqlx::test(migrations = false)]
async fn a_month_ends_with_every_cent_in_its_place(pool: PgPool) {
    let site = start(pool, 1000).await;
    charged(&site, PERSON, 10_000, 175).await;
    charged(&site, Recipient::Platform, 5000, 100).await;
    let given_back = charged(&site, PERSON, 1000, 40).await;
    refunded(&site, &given_back, DAY).await;
    let disputed = charged(&site, PERSON, 2000, 55).await;
    let dispute = site.provider.open_dispute(&disputed.charge, 2000, 2000);
    let dispute = dispute.unwrap();
    let lost = site.provider.end_dispute(&dispute, DisputeStatus::Lost);
    lost.unwrap();
    let dispute = site.provider.read_dispute(&dispute).await.unwrap();
    site.see(Seen::Dispute(dispute), 2 * DAY).await;
    site.work(8 * DAY).await;
    // The last charge is not transferred yet.
    charged(&site, PERSON, 1000, 40).await;

    let payee = BalanceOwner::Connected(site.connected.clone());
    for (after, paid, left, of_payee) in [
        (FEBRUARY, 2905, 860 + 1000, 8825),
        // Once a month, and the reserve stays.
        (FEBRUARY + DAY, 2905, 860 + 1000, 8825),
        (MARCH, 2905, 1000, 8825 + 860),
    ] {
        if after == MARCH {
            site.work(after).await;
        }
        pay(&site, after).await;
        assert_eq!(amounts(&site).await, [paid], "at {after}");
        assert_eq!(balance(&site, &BalanceOwner::Platform).await, left);
        assert_eq!(balance(&site, &payee).await, of_payee);
    }
}

/// The available balance can be lower than the ledger's: a part is pending,
/// or a dispute the hub has not heard of took it.
#[sqlx::test(migrations = false)]
async fn what_others_are_owed_stays_on_the_balance(pool: PgPool) {
    let site = start(pool, 0).await;
    charged(&site, Recipient::Platform, 3000, 0).await;
    // The payee has this one, and it was refunded: 9.00 are missing.
    let other = Recipient::Account(AccountId::from_bytes([2; 16]));
    let sent = charged(&site, PERSON, 1000, 0).await;
    site.work(8 * DAY).await;
    refunded(&site, &sent, 9 * DAY).await;
    // 9.00 are owed to a payee, and 5.00 to a supporter whose refund failed.
    charged(&site, other, 1000, 0).await;
    let failed = charged(&site, Recipient::Platform, 500, 0).await;
    refunded(&site, &failed, 9 * DAY).await;
    let refund = site.provider.list_refunds(0).await.unwrap().pop().unwrap();
    let status = ws_core::RefundStatus::Failed;
    site.provider.move_refund(&refund.id, status).unwrap();
    let refund = site.provider.read_refund(&refund.id).await.unwrap();
    site.see(Seen::Refund(refund), 9 * DAY).await;
    // Nobody is owed what a dispute has of a project's money.
    let project = [9; 16];
    site.team.set(project, vec![common::member(1, 0)]);
    let disputed = charged(&site, Recipient::Project(project), 1000, 0).await;
    let dispute = site.provider.open_dispute(&disputed.charge, 1000, 0);
    let dispute = site.provider.read_dispute(&dispute.unwrap()).await.unwrap();
    site.see(Seen::Dispute(dispute), 9 * DAY).await;

    // The ledger's share is 30.00 and two commissions of 1.00.
    assert_eq!(balance(&site, &BalanceOwner::Platform).await, 3600);
    pay(&site, FEBRUARY).await;
    assert_eq!(amounts(&site).await, [3600 - 900 - 500]);
    pay(&site, MARCH).await;
    assert_eq!(amounts(&site).await.len(), 1, "nothing is free");
    // More on the balance than the ledger knows of is not the platform's.
    move_balance(&site, 50_000);
    pay(&site, MARCH + 31 * DAY).await;
    assert_eq!(amounts(&site).await, [2200, 3200 - 2200]);
}

/// 50.00 for the platform are to go back. Only a commission of 1.00 is free.
#[sqlx::test(migrations = false)]
async fn money_whose_refund_is_asked_for_is_not_paid_out(pool: PgPool) {
    let site = start(pool, 0).await;
    charged(&site, PERSON, 1000, 0).await;
    let support = charged(&site, Recipient::Platform, 5000, 0).await;
    let ask = async || assert_eq!(act(&site.pool, support.id, "refund").await.0, 200);
    let month = 31 * DAY;

    ask().await;
    pay(&site, month).await;
    assert_eq!(amounts(&site).await, [100], "asked for");

    site.provider.fail_next(Fault::Refused);
    while refund_step(&site.pool, &site.service, site.at(month))
        .await
        .unwrap()
    {}
    pay(&site, 2 * month).await;
    assert_eq!(amounts(&site).await, [100], "refused");

    // The balance does not cover it until the money is back.
    ask().await;
    move_balance(&site, -5000);
    while refund_step(&site.pool, &site.service, site.at(2 * month))
        .await
        .unwrap()
    {}
    move_balance(&site, 5000);
    pay(&site, 3 * month).await;
    assert_eq!(amounts(&site).await, [100], "pending");

    let refund = site.provider.list_refunds(0).await.unwrap().pop().unwrap();
    let failed = ws_core::RefundStatus::Failed;
    site.provider.move_refund(&refund.id, failed).unwrap();
    let refund = site.provider.read_refund(&refund.id).await.unwrap();
    site.see(Seen::Refund(refund), 3 * month).await;
    pay(&site, 4 * month).await;
    assert_eq!(amounts(&site).await, [100], "failed");
}

#[sqlx::test(migrations = false)]
async fn a_month_has_one_payout_whatever_becomes_of_the_call(pool: PgPool) {
    let site = start(pool, 0).await;
    let faults = [
        None,
        Some(Fault::NotBegun),
        Some(Fault::AnswerLost),
        Some(Fault::ErrorWithoutEffect),
        Some(Fault::Refused),
    ];
    for (month, fault) in (1u64..).zip(faults) {
        charged(&site, Recipient::Platform, 500, 0).await;
        let first = month * 31 * DAY;
        if let Some(fault) = fault {
            site.provider.fail_next(fault);
        }
        tokio::join!(pay(&site, first), pay(&site, first));
        // Another gift arrives before the worker looks again.
        charged(&site, Recipient::Platform, 200, 0).await;
        for minutes in [5, 10, 24 * 60 + 5, 2 * 24 * 60 + 10] {
            pay(&site, first + minutes * 60).await;
        }
        let paid = amounts(&site).await;
        assert_eq!(paid.len() as u64, month, "{fault:?}: {paid:?}");
    }

    // The hub hears of a payout whose answer got lost before it looks again.
    let first = 6 * 31 * DAY;
    charged(&site, Recipient::Platform, 500, 0).await;
    site.provider.fail_next(Fault::AnswerLost);
    pay(&site, first).await;
    let lost = payouts(&site).await.pop().unwrap();
    let heard = apply_platform_payout(&site.pool, None, &lost, site.at(first + 60));
    heard.await.unwrap();
    charged(&site, Recipient::Platform, 200, 0).await;
    pay(&site, first + DAY).await;
    assert_eq!(amounts(&site).await.len(), 6);

    // The bank returns it: it goes out again with the next month's.
    let failed = PayoutStatus::Failed;
    site.provider.move_payout(&lost.id, failed).unwrap();
    let read = site.provider.read_payout(&BalanceOwner::Platform, &lost.id);
    let read = read.await.unwrap();
    let heard = apply_platform_payout(&site.pool, None, &read, site.at(first + 2 * DAY));
    heard.await.unwrap();
    let returned = format!(
        "payments: the bank returned the payout {} of 5.00 EUR of the platform's share: it goes \
         out again next month",
        lost.id
    );
    for (after, count, alert) in [
        (first + 2 * DAY, 6, Some(returned)),
        (first + 31 * DAY, 7, None),
    ] {
        pay(&site, after).await;
        assert_eq!(payouts(&site).await.len(), count);
        assert_eq!(told(&site).await, Vec::from_iter(alert));
    }
    let last = payouts(&site).await.pop().unwrap();
    assert_eq!(last.amount, eur(lost.amount.amount() + 200));

    // The step that finds a return pays again at once.
    site.provider.move_payout(&last.id, failed).unwrap();
    pay(&site, first + 62 * DAY).await;
    assert_eq!(payouts(&site).await.len(), 8);
    assert_eq!(told(&site).await, [""; 0]);
    // The hub first hears of this one when it is back.
    let mut back = last;
    back.id = ws_core::PayoutId::new("po_back".to_owned());
    back.status = failed;
    let heard = apply_platform_payout(&site.pool, None, &back, site.at(first + 63 * DAY));
    heard.await.unwrap();
    assert_eq!(told(&site).await.len(), 1);
}

/// A step that sleeps for a day would call when the provider has forgotten
/// the month's key.
#[sqlx::test(migrations = false)]
async fn a_step_that_lost_its_turn_pays_nothing(pool: PgPool) {
    let site = start(pool, 0).await;
    charged(&site, Recipient::Platform, 500, 0).await;
    let mut asleep = site.pool.begin().await.unwrap();
    let lock = "LOCK TABLE payments.entries";
    sqlx::query(lock).execute(&mut *asleep).await.unwrap();
    let other = async {
        let take = "UPDATE payments.platform_share SET next_try = next_try + 1 WHERE next_try > 0";
        let take = || sqlx::query(take).execute(&site.pool);
        while take().await.unwrap().rows_affected() == 0 {}
        asleep.commit().await.unwrap();
    };
    tokio::join!(pay(&site, FEBRUARY), other);
    assert_eq!(amounts(&site).await, [0; 0]);
}
