//! What becomes of the money of a part that waits, against the provider
//! double. Who pays and who reads is tested in
//! `bins/ws-api/tests/organisation_accounts.rs`.

use crate::common;

use common::{Paid, Site, act, eur};
use sqlx::PgPool;
use uuid::Uuid;
use ws_core::PartStage::{self, Back, Done, Live, Objected, Waits};
use ws_core::payment_double::Fault;
use ws_core::{
    AccountStatus, AppState, BalanceOwner, DisputeStatus, PartMoney, PaymentProvider, PayoutStatus,
    begin_write,
};
use ws_payments::{PartPayments, Seen, move_part, needs_staff, payout_step, reconcile_step};

const HOUR: u64 = 60 * 60;
const DAY: u64 = 24 * HOUR;

/// A payment for a part, with a commission of 5 percent in its terms where the
/// hub takes 10. The hub heard of the charge and asked the terms before the fee
/// was known.
async fn part(site: &Site) -> Paid {
    let payment = site.pay().await;
    let charge = site.provider.read_charge(&payment.charge).await.unwrap();
    site.see(Seen::Charge(charge), 0).await;
    store(site, payment.id).await;
    let connect = "UPDATE payments.payees SET connected_account = $1, bank = 'ba_1', bank_since = 0 \
                   WHERE account IS NOT NULL AND payee IN ( \
                       SELECT payee FROM payments.payments)";
    let connect = sqlx::query(connect).bind(site.connected.as_str());
    connect.execute(&site.pool).await.unwrap();
    site.settle(&payment).await;
    payment
}

async fn store(site: &Site, payment: Uuid) {
    let add = "WITH payer AS (INSERT INTO payments.payees (account) VALUES (uuid_send($1)) \
                   RETURNING payee) \
               INSERT INTO payments.parts \
                   (payment, giver, request, part, commission_rate, expires_at) \
               SELECT $1, payee, uuid_send($1), uuid_send($1) || uuid_send($1), 500, 0 FROM payer";
    let add = sqlx::query(add).bind(payment).execute(&site.pool);
    add.await.unwrap();
}

/// Has the part of the payment moved to `stage`, `after` seconds after the
/// start, as the collaborations module does.
async fn to(site: &Site, payment: &Paid, stage: PartStage, after: u64) -> bool {
    let request = *payment.id.as_bytes();
    let part = [request, request].concat().try_into().unwrap();
    let mut tx = begin_write(&site.pool).await.unwrap();
    let moved = move_part(&mut tx, (&request, &part), (stage, None), site.at(after)).await;
    tx.commit().await.unwrap();
    moved.unwrap()
}

/// Where the paid parts of the request are, as the collaborations module reads
/// them.
async fn read(site: &Site, payment: &Paid) -> Vec<PartStage> {
    let mut conn = site.pool.acquire().await.unwrap();
    let paid = PartPayments.paid(&mut conn, payment.id.as_bytes()).await;
    paid.unwrap().into_iter().map(|part| part.stage).collect()
}

/// Since how many seconds after the start the payer's bank asks for the money,
/// and how many days began while it asked before.
async fn asked(site: &Site, payment: &Paid) -> (Option<u64>, u32) {
    let mut conn = site.pool.acquire().await.unwrap();
    let paid = PartPayments.paid(&mut conn, payment.id.as_bytes()).await;
    let part = paid.unwrap()[0];
    let since = part.asks_since.map(|at| at.unsigned_abs());
    (since.map(|at| at - site.at(0).as_secs()), part.asked_days)
}

/// Whether the provider gave the money back.
async fn is_back(site: &Site, payment: &Paid) -> bool {
    let refunds = site.provider.list_refunds(0).await.unwrap();
    refunds.iter().any(|r| r.charge_id == payment.charge)
}

async fn staff(site: &Site, payment: &Paid, after: u64) -> Vec<String> {
    let conn = &mut *site.pool.acquire().await.unwrap();
    let cases = needs_staff(conn, Some(payment.id), site.at(after)).await;
    cases.unwrap().into_iter().map(|(_, why)| why).collect()
}

/// Pays out what is there, and answers how many payouts there are.
async fn pay_out(site: &Site, after: u64) -> usize {
    let now = site.at(after);
    while payout_step(&site.pool, &site.service, now).await.unwrap() {}
    let owner = BalanceOwner::Connected(site.connected.clone());
    site.provider.list_payouts(&owner, 0).await.unwrap().len()
}

async fn dispute(site: &Site, id: &ws_core::DisputeId, after: u64) {
    let dispute = site.provider.read_dispute(id).await.unwrap();
    site.see(Seen::Dispute(dispute), after).await;
}

#[sqlx::test(migrations = false)]
async fn a_part_waits_through_a_dispute_that_is_won_and_ends_with_one_that_is_lost(pool: PgPool) {
    let site = Site::start(pool).await;
    for end in [DisputeStatus::Won, DisputeStatus::Lost] {
        let payment = part(&site).await;
        let id = site.provider.open_dispute(&payment.charge, 1000, 1500);
        let id = id.unwrap();
        for day in 1..=2 {
            dispute(&site, &id, day * DAY).await;
            assert_eq!(asked(&site, &payment).await, (Some(DAY), 0));
        }
        assert!(!to(&site, &payment, Waits, 2 * DAY).await, "not there");
        site.provider.end_dispute(&id, end.clone()).unwrap();
        for day in 4..=5 {
            dispute(&site, &id, day * DAY).await;
            assert_eq!(asked(&site, &payment).await, (None, 3));
        }
        let is_there = to(&site, &payment, Waits, 5 * DAY).await;
        assert_eq!(is_there, end == DisputeStatus::Won);
        let now = if end == DisputeStatus::Won {
            Waits
        } else {
            Back
        };
        assert_eq!(read(&site, &payment).await, [now]);
        site.work(60 * DAY).await;
        assert_eq!(site.transfers(payment.id).await, [], "{end:?}");
        let waits = if end == DisputeStatus::Won {
            "held"
        } else {
            "cancelled"
        };
        assert_eq!(site.intents(payment.id).await.last().unwrap(), waits);
        assert_eq!(site.provider.list_refunds(0).await.unwrap(), []);
        let cases = staff(&site, &payment, 60 * DAY).await;
        assert_eq!(cases, [""; 0], "{end:?}: nobody has to act");
    }
}

#[sqlx::test(migrations = false)]
async fn staff_give_a_part_back_whole_once_and_the_signed_commission_with_it(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let payment = part(&site).await;
    let earned = async || {
        let earned = "SELECT coalesce(sum(CASE WHEN credit_account = 'commission_earned' \
                          THEN amount ELSE -amount END), 0)::bigint FROM payments.entries \
                      WHERE 'commission_earned' IN (credit_account, debit_account)";
        sqlx::query_scalar::<_, i64>(earned)
            .fetch_one(&pool)
            .await
            .unwrap()
    };
    assert_eq!(earned().await, 50);
    assert_eq!(act(&pool, payment.id, "send_transfer").await.0, 409);
    site.provider.fail_next(Fault::Refused);
    assert_eq!(act(&pool, payment.id, "refund").await.0, 200);
    site.work(0).await;
    // Whoever delivers does not get it either.
    assert_eq!(act(&pool, payment.id, "send_transfer").await.0, 409);
    for (status, after) in [(200, DAY), (409, 2 * DAY)] {
        assert_eq!(act(&pool, payment.id, "refund").await.0, status);
        site.work(after).await;
    }
    let refunds = site.provider.list_refunds(0).await.unwrap();
    assert_eq!(refunds.len(), 1);
    assert_eq!(refunds[0].amount, eur(1000));
    assert_eq!(earned().await, 0);
    assert_eq!(site.transfers(payment.id).await, []);
}

#[sqlx::test(migrations = false)]
async fn a_page_that_ran_out_unheard_ends_at_the_next_look(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let paid = site.pay().await;
    store(&site, paid.id).await;
    let session = site.checkout("an open page", eur(1000)).await;
    site.provider.expire_checkout(&session).await.unwrap();
    let link = "UPDATE payments.parts SET checkout_id = $1, expires_at = 0";
    let link = sqlx::query(link).bind(session.as_str());
    link.execute(&pool).await.unwrap();
    reconcile_step(&AppState::new(pool.clone()), &site.service, site.at(DAY))
        .await
        .unwrap();
    let ended = sqlx::query_scalar("SELECT ended FROM payments.parts");
    let ended: bool = ended.fetch_one(&pool).await.unwrap();
    assert!(ended);
}

#[sqlx::test(migrations = false)]
async fn what_is_done_on_the_last_day_leaves_for_the_bank_at_once(pool: PgPool) {
    let site = Site::start(pool.clone()).await;
    let payment = part(&site).await;
    assert!(!to(&site, &payment, Done, DAY).await, "nothing is public");
    let last = 83 * DAY - 1;
    for after in [last - 7 * DAY + 1, last] {
        assert!(to(&site, &payment, Live, after).await);
    }
    site.work(last).await;
    assert_eq!(site.transfers(payment.id).await, []);
    for _ in 0..2 {
        assert!(to(&site, &payment, Done, last).await);
    }
    assert!(!to(&site, &payment, Back, last).await, "it is on its way");
    site.work(last + HOUR).await;
    assert_eq!(site.transfers(payment.id).await.len(), 1);
    assert_eq!(pay_out(&site, last + HOUR).await, 1);
    assert_eq!(staff(&site, &payment, 90 * DAY).await, [""; 0]);

    // The bank returns it. Until then nobody was told that it is late.
    let owner = BalanceOwner::Connected(site.connected.clone());
    let payout = site
        .provider
        .list_payouts(&owner, 0)
        .await
        .unwrap()
        .remove(0);
    let returned = PayoutStatus::Failed;
    site.provider.move_payout(&payout.id, returned).unwrap();
    pay_out(&site, 85 * DAY).await;
    assert_eq!(staff(&site, &payment, 87 * DAY - 1).await, [""; 0]);
    assert_eq!(staff(&site, &payment, 87 * DAY).await, ["waits_for_payout"]);
    // Held back, it leaves on that day, so staff see it a week before.
    assert_eq!(act(&pool, payment.id, "suspend_transfers").await.0, 200);
    assert_eq!(staff(&site, &payment, 80 * DAY).await, ["waits_for_payout"]);
}

#[sqlx::test(migrations = false)]
async fn the_money_of_a_part_goes_back_once_its_time_is_over(pool: PgPool) {
    let site = Site::start(pool).await;
    let disabled = AccountStatus::Disabled;
    for (stage, stops, day) in [
        (Waits, "", 62),
        (Done, "the provider refuses the transfer", 83),
        (Done, "the recipient cannot receive", 83),
    ] {
        let payment = part(&site).await;
        for next in [Live, Done] {
            assert!(stage == Waits || to(&site, &payment, next, 10 * DAY).await);
        }
        match stops {
            "" => {}
            "the recipient cannot receive" => {
                let connected = &site.connected;
                site.provider
                    .set_account_status(connected, disabled)
                    .unwrap();
            }
            _ => site.provider.fail_next(Fault::Refused),
        }
        site.work(10 * DAY).await;
        site.work(day * DAY - 1).await;
        assert!(!is_back(&site, &payment).await, "{stage:?} {stops}");
        assert_eq!(read(&site, &payment).await, [stage]);
        let told = match stops {
            "the provider refuses the transfer" => vec!["transfer_refused"],
            _ => Vec::new(),
        };
        let last = day * DAY - 1;
        assert_eq!(staff(&site, &payment, last).await, told, "{stage:?}");
        site.work(day * DAY + HOUR).await;
        assert!(is_back(&site, &payment).await, "{stage:?} {stops}");
        assert_eq!(read(&site, &payment).await, [Back]);
        assert_eq!(site.transfers(payment.id).await, []);
        assert_eq!(staff(&site, &payment, 90 * DAY).await, [""; 0]);
    }
}

#[sqlx::test(migrations = false)]
async fn a_deleted_account_gets_the_money_of_a_part_that_was_live(pool: PgPool) {
    let site = Site::start(pool).await;
    let disabled = AccountStatus::Disabled;
    let mut paid = 0;
    for (stage, stops) in [
        (Waits, ""),
        (Objected, ""),
        (Live, ""),
        (Live, "the provider refuses the transfer"),
        (Live, "the account cannot receive"),
    ] {
        let payment = part(&site).await;
        if stage != Waits {
            assert!(to(&site, &payment, stage, DAY).await);
        }
        let delete = "UPDATE payments.payees SET account = NULL, deleted_at = $1 \
                      WHERE connected_account IS NOT NULL";
        let at = i64::try_from(common::START + 2 * DAY).unwrap();
        let delete = sqlx::query(delete).bind(at).execute(&site.pool);
        delete.await.unwrap();
        // Seven days after it went live nobody can object any more.
        site.work(8 * DAY - 1).await;
        let is_over = stage != Live;
        assert_eq!(is_back(&site, &payment).await, is_over);
        let now = if is_over { Back } else { Live };
        assert_eq!(read(&site, &payment).await, [now]);
        if stage == Live {
            match stops {
                "" => paid += 1,
                "the account cannot receive" => {
                    let connected = &site.connected;
                    site.provider
                        .set_account_status(connected, disabled)
                        .unwrap();
                }
                _ => site.provider.fail_next(Fault::Refused),
            }
            for hour in 1..=3 {
                site.work(8 * DAY + hour * HOUR).await;
            }
            assert_eq!(is_back(&site, &payment).await, !stops.is_empty(), "{stops}");
            assert_eq!(pay_out(&site, 80 * DAY).await, paid);
        }
        // The next one is of somebody else with the same account.
        let next = "UPDATE payments.payees SET connected_account = NULL";
        sqlx::query(next).execute(&site.pool).await.unwrap();
    }
}

#[sqlx::test(migrations = false)]
async fn a_month_is_live_at_its_end_unless_who_delivers_left_before(pool: PgPool) {
    let site = Site::start(pool).await;
    for (left, stage) in [(20 * DAY - 1, Back), (20 * DAY, Live)] {
        let payment = part(&site).await;
        let at = |after: u64| i64::try_from(common::START + after).unwrap();
        let ends = "UPDATE payments.parts SET ends_at = $1 WHERE payment = $2";
        let ends = sqlx::query(ends).bind(at(20 * DAY)).bind(payment.id);
        ends.execute(&site.pool).await.unwrap();
        site.work(20 * DAY - 1).await;
        assert_eq!(read(&site, &payment).await, [Waits]);
        let delete = "UPDATE payments.payees SET account = NULL, deleted_at = $1 \
                      WHERE connected_account IS NOT NULL";
        let delete = sqlx::query(delete).bind(at(left)).execute(&site.pool);
        delete.await.unwrap();
        // The worker looks late.
        site.work(21 * DAY).await;
        assert_eq!(read(&site, &payment).await, [stage]);
        assert_eq!(is_back(&site, &payment).await, stage == Back);
        // The next one is of somebody else with the same account.
        let next = "UPDATE payments.payees SET connected_account = NULL";
        sqlx::query(next).execute(&site.pool).await.unwrap();
    }
}

#[sqlx::test(migrations = false)]
async fn what_is_decided_about_a_part_holds_after_a_dispute(pool: PgPool) {
    let site = Site::start(pool).await;
    for (objects, stage) in [(false, Done), (false, Back), (true, Done)] {
        let goes_out = stage == Done;
        let payment = part(&site).await;
        assert!(to(&site, &payment, Live, DAY).await);
        let id = site.provider.open_dispute(&payment.charge, 1000, 1500);
        let id = id.unwrap();
        dispute(&site, &id, 7 * DAY).await;
        assert!(!to(&site, &payment, Live, 7 * DAY).await, "it is disputed");
        assert!(!objects || to(&site, &payment, Objected, 7 * DAY).await);
        assert_eq!(asked(&site, &payment).await.0, Some(7 * DAY));
        assert!(to(&site, &payment, stage, 8 * DAY).await);
        assert_eq!(asked(&site, &payment).await.0, None, "{stage:?}");
        site.work(9 * DAY).await;
        assert!(!is_back(&site, &payment).await);
        assert_eq!(site.transfers(payment.id).await, []);
        site.provider.end_dispute(&id, DisputeStatus::Won).unwrap();
        dispute(&site, &id, 10 * DAY).await;
        assert_eq!(asked(&site, &payment).await.1, 0, "no day waits any more");
        site.work(10 * DAY + HOUR).await;
        assert_eq!(
            site.transfers(payment.id).await.len(),
            usize::from(goes_out)
        );
        assert_eq!(is_back(&site, &payment).await, !goes_out);
        assert!(!to(&site, &payment, Live, 11 * DAY).await);
    }
}

#[sqlx::test(migrations = false)]
async fn the_money_waits_for_a_decision_about_an_objection_until_the_83rd_day(pool: PgPool) {
    let site = Site::start(pool).await;
    let last = 83 * DAY - 1;
    // One objects to a draft too, before anything is public.
    for (is_live, decided) in [
        (true, Some(Done)),
        (false, Some(Done)),
        (true, Some(Back)),
        (true, None),
    ] {
        let payment = part(&site).await;
        if is_live {
            assert!(to(&site, &payment, Live, DAY).await);
            assert!(!to(&site, &payment, Objected, 8 * DAY).await, "late");
        }
        for _ in 0..2 {
            assert!(to(&site, &payment, Objected, 8 * DAY - 1).await);
        }
        assert!(!to(&site, &payment, Live, 9 * DAY).await);
        for after in [8 * DAY, last] {
            site.work(after).await;
            assert_eq!(site.transfers(payment.id).await, []);
            assert!(!is_back(&site, &payment).await);
        }
        let mut conn = site.pool.acquire().await.unwrap();
        let paid = PartPayments.paid(&mut conn, payment.id.as_bytes()).await;
        let [paid] = paid.unwrap()[..] else {
            panic!("one part")
        };
        let payer = paid.payer.map(|payer| *payer.as_bytes());
        let until = i64::try_from(common::START + 83 * DAY).unwrap();
        assert_eq!((paid.stage, paid.until), (Objected, Some(until)));
        assert_eq!(payer, Some(*payment.id.as_bytes()));
        match decided {
            Some(stage) => assert!(to(&site, &payment, stage, last).await),
            None => assert!(!to(&site, &payment, Done, 83 * DAY).await, "late"),
        }
        site.work(83 * DAY).await;
        site.work(83 * DAY + HOUR).await;
        let goes_out = decided == Some(Done);
        let transfers = site.transfers(payment.id).await.len();
        assert_eq!(transfers, usize::from(goes_out), "{decided:?}");
        assert_eq!(is_back(&site, &payment).await, !goes_out, "{decided:?}");
        let end = if goes_out { Done } else { Back };
        assert_eq!(read(&site, &payment).await, [end]);
        assert_eq!(staff(&site, &payment, 84 * DAY).await, [""; 0]);
    }
}

#[sqlx::test(migrations = false)]
async fn a_payer_who_takes_a_disputed_part_back_gets_the_money_once(pool: PgPool) {
    let site = Site::start(pool).await;
    for (end, refunds) in [(DisputeStatus::Won, 1), (DisputeStatus::Lost, 0)] {
        let payment = part(&site).await;
        let id = site.provider.open_dispute(&payment.charge, 1000, 1500);
        let id = id.unwrap();
        dispute(&site, &id, DAY).await;
        for _ in 0..2 {
            assert!(to(&site, &payment, Back, 2 * DAY).await);
        }
        site.work(3 * DAY).await;
        assert_eq!(read(&site, &payment).await, [Back]);
        assert!(!is_back(&site, &payment).await, "the bank decides first");
        site.provider.end_dispute(&id, end.clone()).unwrap();
        dispute(&site, &id, 4 * DAY).await;
        for hour in 1..=3 {
            assert!(to(&site, &payment, Back, 4 * DAY + hour * HOUR).await);
            site.work(4 * DAY + hour * HOUR).await;
        }
        let given = site.provider.list_refunds(0).await.unwrap();
        let given = given.iter().filter(|r| r.charge_id == payment.charge);
        assert_eq!(given.count(), refunds, "{end:?}");
        assert_eq!(read(&site, &payment).await, [Back]);
        assert_eq!(site.transfers(payment.id).await, []);
        assert_eq!(staff(&site, &payment, 5 * DAY).await, [""; 0], "{end:?}");
    }
}

#[sqlx::test(migrations = false)]
async fn staff_hear_of_a_part_that_is_over_after_the_bank_took_some_of_its_money(pool: PgPool) {
    let site = Site::start(pool).await;
    let payment = part(&site).await;
    let id = site.provider.open_dispute(&payment.charge, 400, 1500);
    let id = id.unwrap();
    site.provider.end_dispute(&id, DisputeStatus::Lost).unwrap();
    dispute(&site, &id, DAY).await;
    site.work(2 * DAY).await;
    assert_eq!(staff(&site, &payment, 2 * DAY).await, [""; 0]);
    assert!(to(&site, &payment, Back, 3 * DAY).await);
    site.work(4 * DAY).await;
    assert_eq!(staff(&site, &payment, 4 * DAY).await, ["lost_dispute"]);
    assert!(
        !is_back(&site, &payment).await,
        "it refunds only a whole charge"
    );
    assert_eq!(site.transfers(payment.id).await, []);
}

#[sqlx::test(migrations = false)]
async fn a_live_part_goes_on_while_the_bank_leaves_some_of_its_money(pool: PgPool) {
    let site = Site::start(pool).await;
    let told = "SELECT count(*) FROM ws_core.events WHERE topic = 'collaborations.changed' \
                    AND payload ->> 'change' = 'part_returned'";
    // The recipient has 350 of 1000 after the fee and the commission.
    // Of the last one the payer objects, and staff give back what is left.
    for (taken, stages, transfers, heard) in [
        (100, [Live, Done], 1, 0),
        (400, [Back, Back], 0, 2),
        (100, [Live, Back], 0, 4),
    ] {
        let payment = part(&site).await;
        assert!(to(&site, &payment, Live, DAY).await);
        let id = site.provider.open_dispute(&payment.charge, taken, 1500);
        let id = id.unwrap();
        site.provider.end_dispute(&id, DisputeStatus::Lost).unwrap();
        dispute(&site, &id, 2 * DAY).await;
        for (after, stage) in [2 * DAY, 9 * DAY].into_iter().zip(stages) {
            site.work(after).await;
            assert_eq!(read(&site, &payment).await, [stage], "{taken}");
            if stages == [Live, Back] {
                assert!(stage == Back || to(&site, &payment, Objected, after).await);
                assert!(to(&site, &payment, Back, after).await);
            }
        }
        // The look that ends the part leaves its transfer for the next hour.
        site.work(9 * DAY + HOUR).await;
        assert_eq!(site.transfers(payment.id).await.len(), transfers);
        let told: i64 = sqlx::query_scalar(told)
            .fetch_one(&site.pool)
            .await
            .unwrap();
        assert_eq!(told, heard, "both sides, once");
    }
}
