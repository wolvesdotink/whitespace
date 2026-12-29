//! What staff do about a payment, against the provider double: what leaves
//! the hub is what the worker sends after each action.

use crate::common;

use common::{Paid, Site, act, ask, eur};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::payment_double::Fault;
use ws_core::{
    BalanceOwner, BalanceTransactionKind, Currency, DisputeId, DisputeStatus, PaymentProvider,
    PayoutStatus, Refund, RefundStatus, hex,
};
use ws_payments::{Seen, needs_staff};

const DAY: u64 = 24 * 60 * 60;
/// When the first transfer is due.
const DUE: u64 = 7 * DAY;

async fn read(site: &Site, payment: &Paid) -> Value {
    let path = format!("/{}", hex(payment.id.as_bytes()));
    let (status, case) = ask(&site.pool, 2, &path, None).await;
    assert_eq!(status, 200, "{case:#}");
    case
}

async fn refunds(site: &Site, payment: &Paid) -> Vec<Refund> {
    let mut refunds = site.provider.list_refunds(0).await.unwrap();
    refunds.retain(|refund| refund.charge_id == payment.charge);
    refunds
}

#[sqlx::test(migrations = false)]
async fn of_two_refunds_at_once_one_reaches_the_provider(pool: PgPool) {
    let site = Site::start(pool).await;
    for transferred in [false, true] {
        let payment = site.charged().await;
        if transferred {
            site.work(DUE).await;
        }
        let refund = || act(&site.pool, payment.id, "refund");
        let (one, two) = tokio::join!(refund(), refund());
        let refused = if one.0 == 200 { two } else { one };
        assert_eq!(refused.1["code"], "action_not_possible");
        for after in [DUE + DAY, DUE + 2 * DAY] {
            site.work(after).await;
        }
        assert_eq!(refunds(&site, &payment).await.len(), 1);
        let transfers = site.transfers(payment.id).await;
        let back: Vec<usize> = transfers.iter().map(|t| t.reversals.len()).collect();
        assert_eq!(back, vec![1; usize::from(transferred)]);
    }
}

#[sqlx::test(migrations = false)]
async fn an_action_counts_once_and_only_with_its_entry_in_the_log(pool: PgPool) {
    let site = Site::start(pool).await;
    let payment = site.charged().await;
    let id = hex(payment.id.as_bytes());
    let path = format!("/{id}/actions");
    let input = |member: &str, value: Value| {
        let mut input = json!({"id": id, "action": "refund", "reason": "A stolen card."});
        input[member] = value;
        Some(input)
    };
    let good = || input("action", json!("refund"));
    let before = read(&site, &payment).await;
    // Somebody without the permission, and somebody who lost it meanwhile.
    for path in ["", &format!("/{id}")] {
        assert_eq!(ask(&site.pool, 3, path, None).await.0, 403);
    }
    assert_eq!(ask(&site.pool, 3, &path, good()).await.0, 403);
    assert_eq!(ask(&site.pool, 8, &path, good()).await.0, 401);
    for reason in [" ".to_owned(), "x".repeat(501)] {
        let blank = ask(&site.pool, 1, &path, input("reason", json!(reason))).await;
        assert_eq!(blank.1["code"], "malformed");
    }
    let nobody = format!("/{}/actions", "0".repeat(32));
    let unknown = ask(&site.pool, 1, &nobody, good()).await;
    assert_eq!(unknown.1["code"], "payment_not_found");
    assert_eq!(read(&site, &payment).await, before);

    let done = ask(&site.pool, 1, &path, good()).await;
    assert_eq!(done.0, 200, "{:#}", done.1);
    assert_eq!(done.1["actions"][0]["reason"], "A stolen card.");
    assert_eq!(ask(&site.pool, 1, &path, good()).await, done);
    for (member, other) in [(1, input("reason", json!("Another."))), (2, good())] {
        let taken = ask(&site.pool, member, &path, other).await;
        assert_eq!(taken.1["code"], "action_id_taken");
    }
    let log = sqlx::query_scalar("SELECT entry FROM log").fetch_all(&site.pool);
    let log: Vec<String> = log.await.unwrap();
    assert_eq!(log, [format!("1 payment_refund {id}")]);
}

#[sqlx::test(migrations = false)]
async fn a_failed_refund_is_made_good_in_one_way(pool: PgPool) {
    let site = Site::start(pool).await;
    for (way, other, calls) in [
        ("refund", "settle_refund", 2),
        ("settle_refund", "refund", 1),
    ] {
        let payment = site.charged().await;
        act(&site.pool, payment.id, "refund").await;
        site.work(DAY).await;
        let refund = refunds(&site, &payment).await.remove(0).id;
        let failed = RefundStatus::Failed;
        site.provider.move_refund(&refund, failed).unwrap();
        let refund = site.provider.read_refund(&refund).await.unwrap();
        site.see(Seen::Refund(refund), DAY).await;
        let case = read(&site, &payment).await;
        assert_eq!(case["reasons"], json!(["refund_owed"]));
        assert_eq!(case["refund_owed"], 1000);
        assert_eq!(case["supporter"], "paid");
        let closed = act(&site.pool, payment.id, "close_case").await;
        assert_eq!(closed.0, 409, "the supporter is still owed");

        for (action, status) in [(way, 200), (other, 409)] {
            let done = act(&site.pool, payment.id, action).await;
            assert_eq!(done.0, status, "{action} after {way}");
        }
        site.work(2 * DAY).await;
        assert_eq!(refunds(&site, &payment).await.len(), calls, "{way}");
        assert_eq!(act(&site.pool, payment.id, other).await.0, 409, "{way}");
        // Whoever looks now finds nothing that asks them to pay again.
        let case = read(&site, &payment).await;
        assert_eq!(case["reasons"], json!([]), "{way}");
        assert_eq!(case["refund_owed"], 0, "{way}");
        // A note is no payment, and nobody may take it for one.
        let supporter = if way == "refund" {
            "given_back"
        } else {
            "paid"
        };
        assert_eq!(case["supporter"], supporter, "{way}");
    }
}

/// The provider's balance did not cover the first refund.
#[sqlx::test(migrations = false)]
async fn a_refund_that_took_no_money_asks_for_staff_until_the_next_one_did(pool: PgPool) {
    let site = Site::start(pool).await;
    let payment = site.charged().await;
    let top_up = BalanceTransactionKind::TopUp;
    site.provider
        .move_balance(top_up.clone(), -200_000, Currency::Eur);
    act(&site.pool, payment.id, "refund").await;
    site.work(DAY).await;
    let refund = refunds(&site, &payment).await.remove(0).id;
    let failed = RefundStatus::Failed;
    site.provider.move_refund(&refund, failed).unwrap();
    let refund = site.provider.read_refund(&refund).await.unwrap();
    site.see(Seen::Refund(refund), DAY).await;
    site.provider.move_balance(top_up, 200_000, Currency::Eur);
    let asked = act(&site.pool, payment.id, "refund").await.1;
    assert_eq!(asked["reasons"], json!(["refund_failed"]));
    site.work(2 * DAY).await;
    assert_eq!(read(&site, &payment).await["reasons"], json!([]));
}

/// `apps/admin/e2e/setup.e2e.ts` answers these for a hub with a provider.
#[sqlx::test(migrations = false)]
async fn a_refused_refund_asks_for_nobody_once_staff_refund_again(pool: PgPool) {
    let site = Site::start(pool).await;
    let payment = site.charged().await;
    act(&site.pool, payment.id, "refund").await;
    site.provider.fail_next(Fault::Refused);
    site.work(DAY).await;
    let waits = read(&site, &payment).await;
    let again = act(&site.pool, payment.id, "refund").await.1;
    let can = json!(["refund", "send_transfer", "suspend_transfers"]);
    for (case, reasons, possible) in [
        (waits, json!(["refund_refused"]), can),
        (again, json!([]), json!(["suspend_transfers"])),
    ] {
        assert_eq!((&case["reasons"], &case["possible"]), (&reasons, &possible));
        assert_eq!(case["transfer"], "held");
    }
    site.work(3 * DAY).await;
    assert_eq!(refunds(&site, &payment).await.len(), 1);
}

#[sqlx::test(migrations = false)]
async fn a_refused_transfer_goes_again_once_staff_let_it(pool: PgPool) {
    let site = Site::start(pool).await;
    let payment = site.charged().await;
    site.provider.fail_next(Fault::Refused);
    site.work(DUE).await;
    let cases = ask(&site.pool, 1, "", None).await.1;
    let case = json!({"payment": hex(payment.id.as_bytes()), "reason": "transfer_refused"});
    assert_eq!(cases["cases"], json!([case]));
    for (day, action, sent) in [
        (1, "suspend_transfers", 0),
        (2, "send_transfer", 0),
        (3, "resume_transfers", 1),
    ] {
        let done = act(&site.pool, payment.id, action).await;
        assert_eq!(done.0, 200, "{action}: {:#}", done.1);
        assert_eq!(done.1["suspended"], day < 3);
        assert_eq!(done.1["to_project"], false);
        site.work(DUE + day * DAY).await;
        let transfers = site.transfers(payment.id).await;
        assert_eq!(transfers.len(), sent, "{action}");
    }
    let case = read(&site, &payment).await;
    assert_eq!(
        (&case["transfer"], &case["reasons"]),
        (&json!("confirmed"), &json!([]))
    );
}

/// The payee's bank has the money, and returns it after the hub gave up.
#[sqlx::test(migrations = false)]
async fn a_reversal_the_hub_gave_up_is_asked_for_again_or_let_go(pool: PgPool) {
    let site = Site::start(pool).await;
    let payee = BalanceOwner::Connected(site.connected.clone());
    for (action, goes_back) in [("reverse_transfer", 1), ("close_case", 0)] {
        let payment = site.charged().await;
        site.work(DUE).await;
        let payout = site
            .provider
            .create_payout(&payee, Some("ba_1"), &eur(300), action)
            .await;
        act(&site.pool, payment.id, "refund").await;
        site.work(DUE + DAY).await;
        site.work(DUE + 2 * DAY).await;
        let long_ago = "UPDATE payments.transfer_intents SET reverse_from = 0 \
                        WHERE reverse_from IS NOT NULL";
        sqlx::query(long_ago).execute(&site.pool).await.unwrap();
        let case = read(&site, &payment).await;
        assert_eq!(case["reasons"], json!(["reversal_refused"]));
        assert_eq!(case["recipient_deleted"], false);
        let failed = PayoutStatus::Failed;
        site.provider
            .move_payout(&payout.unwrap().id, failed)
            .unwrap();

        let case = act(&site.pool, payment.id, action).await.1;
        assert_eq!(case["reasons"], json!([]), "{action}");
        // Whatever happens to the payment next.
        act(&site.pool, payment.id, "suspend_transfers").await;
        site.work(DUE + 4 * DAY).await;
        act(&site.pool, payment.id, "resume_transfers").await;
        let transfers = site.transfers(payment.id).await;
        assert_eq!(transfers[0].reversals.len(), goes_back, "{action}");
    }
}

#[sqlx::test(migrations = false)]
async fn what_staff_let_go_is_asked_for_again_after_a_win_and_another_loss(pool: PgPool) {
    let site = Site::start(pool).await;
    let payee = BalanceOwner::Connected(site.connected.clone());
    let payment = site.charged().await;
    site.work(DUE).await;
    let payout = site
        .provider
        .create_payout(&payee, Some("ba_1"), &eur(300), "p")
        .await;
    let ends = async |id: &DisputeId, end, day| {
        site.provider.end_dispute(id, end).unwrap();
        let read = site.provider.read_dispute(id).await.unwrap();
        site.see(Seen::Dispute(read), day * DAY).await;
        site.work(day * DAY).await;
        has(&site, &payment).await
    };
    let dispute = || site.provider.open_dispute(&payment.charge, 1000, 0);
    let (first, lost, won) = (dispute().unwrap(), DisputeStatus::Lost, DisputeStatus::Won);
    assert_eq!(ends(&first, lost.clone(), 8).await, 300, "refused");
    let long_ago = "UPDATE payments.transfer_intents SET reverse_from = 0";
    sqlx::query(long_ago).execute(&site.pool).await.unwrap();
    assert_eq!(act(&site.pool, payment.id, "close_case").await.0, 200);
    let returned = PayoutStatus::Failed;
    let returned = site.provider.move_payout(&payout.unwrap().id, returned);
    returned.unwrap();
    assert_eq!(ends(&first, won, 10).await, 300);
    assert_eq!(ends(&dispute().unwrap(), lost, 12).await, 0);
}

/// A dispute of 2.00 ends on `day`. Answers what the payee has after it.
async fn dispute_ends(site: &Site, payment: &Paid, end: DisputeStatus, day: u64) -> u64 {
    let listed = site.provider.list_disputes(0).await.unwrap();
    let dispute = match listed.last() {
        Some(dispute) => dispute.id.clone(),
        None => site.provider.open_dispute(&payment.charge, 200, 0).unwrap(),
    };
    site.provider.end_dispute(&dispute, end).unwrap();
    let read = site.provider.read_dispute(&dispute).await.unwrap();
    site.see(Seen::Dispute(read), day * DAY).await;
    site.work(day * DAY).await;
    has(site, payment).await
}

async fn has(site: &Site, payment: &Paid) -> u64 {
    let transfers = site.transfers(payment.id).await;
    let back = transfers.iter().flat_map(|t| &t.reversals);
    let back: u64 = back.map(|r| r.amount.amount()).sum();
    transfers.iter().map(|t| t.amount.amount()).sum::<u64>() - back
}

#[sqlx::test(migrations = false)]
async fn a_payee_who_has_a_part_keeps_it_while_the_rest_waits_for_them(pool: PgPool) {
    let site = Site::start(pool).await;
    let payment = site.charged().await;
    site.work(DUE).await;
    let lost = dispute_ends(&site, &payment, DisputeStatus::Lost, 8).await;
    act(&site.pool, payment.id, "suspend_transfers").await;
    let won = dispute_ends(&site, &payment, DisputeStatus::Won, 70).await;
    assert_eq!((lost, won), (100, 100));
    assert_eq!(refunds(&site, &payment).await, []);
    let mut conn = site.pool.acquire().await.unwrap();
    let told = needs_staff(&mut conn, None, site.at(70 * DAY)).await;
    assert_eq!(told.unwrap(), [(payment.id, "waits_for_payee".to_owned())]);
    act(&site.pool, payment.id, "resume_transfers").await;
    site.work(71 * DAY).await;
    assert_eq!(has(&site, &payment).await, 300);
}

/// The payee left before the money was due, and a dispute has a part of the
/// charge, so the provider can never refund it.
#[sqlx::test(migrations = false)]
async fn staff_can_pay_the_payee_when_the_provider_refuses_the_refund(pool: PgPool) {
    let site = Site::start(pool).await;
    let payment = site.charged().await;
    let left = "UPDATE payments.payees SET account = NULL, deleted_at = 0";
    sqlx::query(left).execute(&site.pool).await.unwrap();
    dispute_ends(&site, &payment, DisputeStatus::Lost, 6).await;
    for day in [7, 8, 9] {
        site.work(day * DAY).await;
        let case = read(&site, &payment).await;
        assert_eq!(case["reasons"], json!(["refund_refused"]), "day {day}");
        assert_eq!(case["recipient_deleted"], true);
        assert_eq!(case["transfer"], "held", "day {day}");
    }
    assert_eq!(act(&site.pool, payment.id, "close_case").await.0, 409);
    let sent = act(&site.pool, payment.id, "send_transfer").await.1;
    assert_eq!(sent["reasons"], json!([]));
    site.work(10 * DAY).await;
    assert_eq!(has(&site, &payment).await, 100);
    assert_eq!(read(&site, &payment).await["reasons"], json!([]));
}
