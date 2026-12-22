//! The transfer worker on Postgres, against the provider double.
//!
//! The provider's fee is so high that a charge has room for a second
//! transfer: the double's own refusal hides no mistake of the worker.

mod common;

use std::pin::pin;
use std::time::{Duration, Instant};

use common::{Paid, START, Site, eur};
use sqlx::PgPool;
use ws_core::payment_double::Fault;
use ws_core::{AccountStatus, BalanceOwner, DisputeStatus, PaymentProvider, PayoutStatus};
use ws_payments::{Seen, apply, needs_staff, transfer_step};

const MINUTE: u64 = 60;
const DAY: u64 = 24 * 60 * MINUTE;
/// When the first transfer is due.
const DUE: u64 = 7 * DAY;

/// A payment whose charge the hub has entered, to a payee who can receive.
async fn charged(site: &Site) -> Paid {
    let payment = site.pay().await;
    let connect = "UPDATE payments.payees SET connected_account = $1";
    let connect = sqlx::query(connect).bind(site.connected.as_str());
    connect.execute(&site.pool).await.unwrap();
    let settled = site.provider.settle_charge(&payment.charge, eur(600));
    settled.unwrap();
    let charge = site.provider.read_charge(&payment.charge).await.unwrap();
    see(site, Seen::Charge(charge), 0).await;
    payment
}

async fn see(site: &Site, seen: Seen, after: u64) {
    let rates = &*site.service.rates;
    let applied = apply(&site.pool, rates, None, &seen, site.at(after));
    applied.await.unwrap();
}

/// What a worker does at `after`, until nothing is due.
async fn work(site: &Site, after: u64) {
    let now = site.at(after);
    while transfer_step(&site.pool, &site.service, now).await.unwrap() {}
}

/// The state of the payment's one intent, and how many attempts it took.
async fn intent(site: &Site, payment: &Paid) -> (String, i32) {
    let query = "SELECT state, attempt FROM payments.transfer_intents WHERE payment_id = $1";
    let intent = sqlx::query_as(query).bind(payment.id);
    intent.fetch_one(&site.pool).await.unwrap()
}

/// The charge is refunded and the hub hears of it.
async fn refund(site: &Site, payment: &Paid, after: u64) {
    let key = format!("refund-{}", payment.id);
    let refund = site.provider.create_refund(&payment.charge, &key).await;
    see(site, Seen::Refund(refund.unwrap()), after).await;
}

/// Whether the provider holds a transfer of the payment that went back.
async fn is_reversed(site: &Site, payment: &Paid) -> bool {
    site.transfers(payment.id).await[0].reversal.is_some()
}

/// Why staff must look at the payment.
async fn staff(site: &Site, payment: &Paid, after: u64) -> Vec<String> {
    let mut conn = site.pool.acquire().await.unwrap();
    let cases = needs_staff(&mut conn, site.at(after)).await.unwrap();
    let of_payment = cases.into_iter().filter(|(id, _)| *id == payment.id);
    of_payment.map(|(_, why)| why).collect()
}

/// The end of every story in which the payee is paid.
async fn paid_once(site: &Site, payment: &Paid, story: &str) {
    assert_eq!(site.intents(payment.id).await, ["confirmed"], "{story}");
    let transfers = site.transfers(payment.id).await;
    assert_eq!(transfers.len(), 1, "{story}");
    assert_eq!(transfers[0].amount, eur(300), "{story}");
}

/// Polls `work` until it has waited `waits` times, then drops it. Answers
/// whether it came to its end before.
async fn dies_after(waits: usize, work: impl Future<Output = ()>) -> bool {
    let mut work = pin!(work);
    let mut waited = 0;
    std::future::poll_fn(|context| match work.as_mut().poll(context) {
        std::task::Poll::Ready(()) => std::task::Poll::Ready(true),
        std::task::Poll::Pending if waited == waits => std::task::Poll::Ready(false),
        std::task::Poll::Pending => {
            waited += 1;
            std::task::Poll::Pending
        }
    })
    .await
}

#[sqlx::test(migrations = false)]
async fn a_worker_that_dies_anywhere_leaves_exactly_one_transfer(pool: PgPool) {
    let site = Site::start(pool).await;
    // What became of the first call, and when how many workers look.
    let stories = [
        (None, 1, 5 * MINUTE),
        (Some(Fault::NotBegun), 2, 5 * MINUTE),
        (Some(Fault::AnswerLost), 2, 5 * MINUTE),
        (Some(Fault::ErrorWithoutEffect), 5, 40 * MINUTE),
    ];
    for (fault, rounds, pace) in stories {
        for waits in 0.. {
            let payment = charged(&site).await;
            if let Some(fault) = fault {
                site.provider.fail_next(fault);
            }
            let workers = async |from: u64| {
                for round in from..from + rounds {
                    work(&site, DUE + round * pace).await;
                }
            };
            let ended = dies_after(waits, workers(0)).await;
            // A dead worker's connection can hold its lock a moment longer.
            let deadline = Instant::now() + Duration::from_secs(20);
            let mut from = rounds;
            while site.intents(payment.id).await != ["confirmed"] && Instant::now() < deadline {
                workers(from).await;
                from += rounds;
            }
            let story = format!("{fault:?}, dead after {waits} waits");
            paid_once(&site, &payment, &story).await;
            if ended {
                break;
            }
        }
    }
}

#[sqlx::test(migrations = false)]
async fn two_workers_at_once_begin_one_attempt(pool: PgPool) {
    let site = Site::start(pool).await;
    for round in 0..20 {
        let payment = charged(&site).await;
        let step = |after| transfer_step(&site.pool, &site.service, site.at(after));
        // For the second, the claim of the first has run out.
        let (first, second) = tokio::join!(step(DUE), step(DUE + 5 * MINUTE));
        assert!(first.unwrap() || second.unwrap());
        work(&site, DUE + 10 * MINUTE).await;
        paid_once(&site, &payment, &format!("round {round}")).await;
        assert_eq!(intent(&site, &payment).await.1, 1, "round {round}");
    }
}

#[sqlx::test(migrations = false)]
async fn an_unknown_outcome_waits_before_each_new_call(pool: PgPool) {
    let site = Site::start(pool).await;
    // The minute after the first call at which a worker looks, and the
    // intent after it.
    let kept = [
        (0, "sent", 1),
        (29, "sent", 1),
        (85, "sent", 1),
        (90, "scheduled", 1),
        (95, "confirmed", 2),
    ];
    let late = [
        (0, "sent", 1),
        (30, "sent", 1),
        (90, "scheduled", 1),
        (95, "confirmed", 2),
    ];
    let soon = [(0, "sent", 1), (4, "sent", 1), (5, "confirmed", 1)];
    // Too late for the key to hold back a second transfer.
    let found = [(0, "sent", 1), (90, "confirmed", 1)];
    for (fault, looks) in [
        (Fault::ErrorWithoutEffect, &kept[..]),
        // Too late to call again under the same key.
        (Fault::NotBegun, &late[..]),
        (Fault::NotBegun, &soon[..]),
        (Fault::AnswerLost, &soon[..]),
        (Fault::AnswerLost, &found[..]),
    ] {
        let payment = charged(&site).await;
        site.provider.fail_next(fault);
        for (minute, state, attempt) in looks {
            work(&site, DUE + minute * MINUTE).await;
            let found = intent(&site, &payment).await;
            let expected = ((*state).to_owned(), *attempt);
            assert_eq!(found, expected, "{fault:?} at {minute}");
        }
        paid_once(&site, &payment, &format!("{fault:?}")).await;
    }
}

#[sqlx::test(migrations = false)]
async fn a_refund_or_a_dispute_stops_an_intent_whose_outcome_is_unknown(pool: PgPool) {
    let site = Site::start(pool).await;
    let later = DUE + MINUTE;
    // The transfer was not made: nobody calls again.
    let (refunded, disputed) = (charged(&site).await, charged(&site).await);
    for payment in [&refunded, &disputed] {
        site.provider.fail_next(Fault::NotBegun);
        transfer_step(&site.pool, &site.service, site.at(DUE))
            .await
            .unwrap();
        assert_eq!(intent(&site, payment).await.0, "sent");
    }
    refund(&site, &refunded, later).await;
    let dispute = site.provider.open_dispute(&disputed.charge, 1000, 2000);
    let dispute = dispute.unwrap();
    let read = async || Seen::Dispute(site.provider.read_dispute(&dispute).await.unwrap());
    see(&site, read().await, later).await;
    for (minute, states) in [(5, ["sent", "sent"]), (90, ["cancelled", "held"])] {
        work(&site, DUE + minute * MINUTE).await;
        for (payment, state) in [&refunded, &disputed].into_iter().zip(states) {
            assert_eq!(intent(&site, payment).await.0, state, "at {minute}");
            assert_eq!(site.transfers(payment.id).await, []);
        }
    }
    let won = site.provider.end_dispute(&dispute, DisputeStatus::Won);
    won.unwrap();
    see(&site, read().await, DUE + DAY).await;
    work(&site, DUE + DAY).await;
    paid_once(&site, &disputed, "a dispute won").await;

    // The transfer was made: it is found, and goes back.
    let payment = charged(&site).await;
    site.provider.fail_next(Fault::AnswerLost);
    work(&site, DUE).await;
    refund(&site, &payment, later).await;
    work(&site, DUE + 5 * MINUTE).await;
    work(&site, DUE + 10 * MINUTE).await;
    assert!(is_reversed(&site, &payment).await);
}

/// A step that did not wait for the payment's lock would end, and send what
/// the holder of the lock is about to stop.
#[sqlx::test(migrations = false)]
async fn a_worker_waits_for_whoever_changes_the_payment(pool: PgPool) {
    let site = Site::start(pool).await;
    let payment = charged(&site).await;
    let mut tx = site.pool.begin().await.unwrap();
    let lock = "SELECT 1 FROM payments.payments WHERE id = $1 FOR UPDATE";
    let lock = sqlx::query(lock).bind(payment.id).execute(&mut *tx);
    lock.await.unwrap();
    let stop = async {
        let waiting = "SELECT count(*) FROM pg_stat_activity \
                       WHERE datname = current_database() AND wait_event_type = 'Lock'";
        let deadline = Instant::now() + Duration::from_secs(20);
        loop {
            let count = sqlx::query_scalar(waiting).fetch_one(&site.pool);
            let count: i64 = count.await.unwrap();
            if count > 0 {
                break;
            }
            assert!(Instant::now() < deadline, "the worker waits for no lock");
        }
        let held = "UPDATE payments.transfer_intents SET state = 'held' WHERE payment_id = $1";
        let held = sqlx::query(held).bind(payment.id).execute(&mut *tx);
        held.await.unwrap();
        tx.commit().await.unwrap();
    };
    tokio::join!(work(&site, DUE), stop);
    assert_eq!(intent(&site, &payment).await, ("held".to_owned(), 0));
    assert_eq!(site.transfers(payment.id).await, []);
}

#[sqlx::test(migrations = false)]
async fn a_refused_transfer_is_for_staff_and_a_payee_who_cannot_receive_waits(pool: PgPool) {
    let site = Site::start(pool).await;
    let refused = charged(&site).await;
    site.provider.fail_next(Fault::Refused);
    for after in [DUE - 1, DUE, DUE + DAY] {
        work(&site, after).await;
        let due = after >= DUE;
        let expected = if due { ("failed", 1) } else { ("scheduled", 0) };
        let (state, attempt) = intent(&site, &refused).await;
        assert_eq!((state.as_str(), attempt), expected);
        assert_eq!(staff(&site, &refused, after).await.len(), usize::from(due));
    }

    let waits = charged(&site).await;
    let set = |status| {
        let set = site.provider.set_account_status(&site.connected, status);
        set.unwrap();
    };
    set(AccountStatus::Disabled);
    work(&site, DUE + 50 * DAY).await;
    assert_eq!(intent(&site, &waits).await, ("scheduled".to_owned(), 0));
    set(AccountStatus::Enabled);
    work(&site, DUE + 50 * DAY + 60 * MINUTE).await;
    paid_once(&site, &waits, "enabled again").await;
}

/// The owner still decides what becomes of money that was not due.
#[sqlx::test(migrations = false)]
async fn a_deleted_payee_gets_only_what_was_due(pool: PgPool) {
    let site = Site::start(pool).await;
    let payment = charged(&site).await;
    for (deleted, after, state) in [
        (DUE - 1, DUE, "scheduled"),
        (DUE, DUE + 60 * MINUTE, "confirmed"),
    ] {
        let delete = "UPDATE payments.payees SET account = NULL, deleted_at = $1";
        let deleted = i64::try_from(START + deleted).unwrap();
        let delete = sqlx::query(delete).bind(deleted).execute(&site.pool);
        delete.await.unwrap();
        work(&site, after).await;
        assert_eq!(intent(&site, &payment).await.0, state);
    }

    // A dispute lost, and won after all: the money was due all along.
    let dispute = site.provider.open_dispute(&payment.charge, 1000, 2000);
    let dispute = dispute.unwrap();
    for (day, end) in [(8, DisputeStatus::Lost), (40, DisputeStatus::Won)] {
        site.provider.end_dispute(&dispute, end).unwrap();
        let read = site.provider.read_dispute(&dispute).await.unwrap();
        see(&site, Seen::Dispute(read), day * DAY).await;
        work(&site, day * DAY).await;
    }
    let states = site.intents(payment.id).await;
    assert_eq!(states, ["confirmed", "confirmed"]);
}

#[sqlx::test(migrations = false)]
async fn a_refused_reversal_is_tried_each_day_for_90_days(pool: PgPool) {
    let site = Site::start(pool).await;
    let payee = BalanceOwner::Connected(site.connected.clone());
    // The day the payee's bank returns the money, and whether the transfer
    // goes back.
    for (returned, goes_back) in [(3, true), (90, false)] {
        let payment = charged(&site).await;
        work(&site, DUE).await;
        let key = format!("payout-{}", payment.id);
        let payout = site.provider.create_payout(&payee, &eur(300), &key).await;
        refund(&site, &payment, DUE).await;
        for day in 0..=returned {
            if day == returned {
                let failed = PayoutStatus::Failed;
                let id = &payout.as_ref().unwrap().id;
                site.provider.move_payout(id, failed).unwrap();
                // What is lost is only the answer. The next day's key is
                // another, so the worker has to look first.
                site.provider.fail_next(Fault::AnswerLost);
            }
            work(&site, DUE + 5 * MINUTE + day * DAY).await;
            work(&site, DUE + (day + 1) * DAY).await;
            let reversed = is_reversed(&site, &payment).await;
            assert_eq!(reversed, day == returned && goes_back, "day {day}");
        }
        let kinds = site.kinds(payment.id).await;
        let entered = |kind: &str| kinds.iter().filter(|k| *k == kind).count();
        assert_eq!(entered("reversal_failed"), 1);
        assert_eq!(entered("transfer_reversal"), usize::from(goes_back));
        let staff = staff(&site, &payment, DUE + 91 * DAY).await;
        assert_eq!(staff.is_empty(), goes_back, "{staff:?}");
    }
}
