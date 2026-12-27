//! The reconciliation against the provider double, with no webhook at all.

use crate::common;

use common::{Paid, Site, act, eur};
use sqlx::PgPool;
use ws_core::{
    AppState, BalanceOwner, BalanceTransactionKind, Currency, DisputeStatus, PaymentProvider,
    Payout, PayoutId, PayoutStatus, RefundStatus,
};
use ws_payments::{Recipient, Seen, apply_platform_payout, needs_staff, reconcile_step};
use ws_protocol::UnixTime;

const HOUR: u64 = 60 * 60;
const DAY: u64 = 24 * HOUR;
const PERSON: Recipient = Recipient::Account(common::PAYEE);

/// What the worker does at `after`, and what the operator reads then.
async fn look(site: &Site, after: u64) -> Vec<String> {
    let now = site.at(after);
    while reconcile_step(&AppState::new(site.pool.clone()), &site.service, now)
        .await
        .unwrap()
    {}
    let lines = sqlx::query_scalar("SELECT unnest(alerts) FROM payments.reconciled");
    lines.fetch_all(&site.pool).await.unwrap()
}

fn move_balance(site: &Site, kind: BalanceTransactionKind, amount: i64) {
    site.provider.move_balance(kind, amount, Currency::Eur);
}

/// A settled charge of which the hub has not heard.
async fn settled(site: &Site, amount: u64) -> Paid {
    let payment = site.pay_to(PERSON, eur(amount)).await;
    let charge = site.provider.settle_charge(&payment.charge, eur(50));
    charge.unwrap();
    payment
}

/// What the ledger and the provider say is on the balance.
async fn balances(site: &Site) -> (i64, i64) {
    let ledger = "SELECT coalesce(sum(CASE WHEN debit_account = 'provider_balance' THEN amount \
                      WHEN credit_account = 'provider_balance' THEN -amount END), 0)::bigint \
                  FROM payments.entries";
    let ledger = sqlx::query_scalar(ledger).fetch_one(&site.pool).await;
    let platform = &BalanceOwner::Platform;
    let provider = site
        .provider
        .read_available_balance(platform, Currency::Eur);
    (ledger.unwrap(), provider.await.unwrap())
}

async fn stages(site: &Site) -> Vec<String> {
    let stages = "SELECT stage FROM payments.claims WHERE id <> 'gone' ORDER BY id";
    let stages = sqlx::query_scalar(stages).fetch_all(&site.pool).await;
    stages.unwrap()
}

#[sqlx::test(migrations = false)]
async fn what_no_webhook_told_is_entered(pool: PgPool) {
    let site = Site::start(pool).await;
    let provider = &site.provider;
    let refunded = settled(&site, 1000).await;
    let refund = provider.create_refund(&refunded.charge, "r").await.unwrap();
    let disputed = settled(&site, 2000).await;
    let dispute = provider.open_dispute(&disputed.charge, 2000, 1500).unwrap();
    // One object that the provider does not know keeps nobody from the rest.
    let gone = "INSERT INTO payments.claims VALUES ('gone', $1, 'open')";
    let gone = sqlx::query(gone).bind(refunded.id).execute(&site.pool);
    gone.await.unwrap();
    // A session that ended unpaid.
    let unpaid = site.pay().await;
    let session = site.checkout("", eur(1000)).await;
    let support = "WITH terms AS (INSERT INTO payments.terms_texts VALUES ('v', '') \
                       RETURNING version) \
                   INSERT INTO payments.support \
                       (payment, giver, visibility, words, checkout_id, expires_at, terms) \
                   SELECT id, payee, 'recipient', 1, $2, opened_at + 3600, version \
                   FROM payments.payments, terms WHERE id = $1";
    let support = sqlx::query(support).bind(unpaid.id).bind(session.as_str());
    support.execute(&site.pool).await.unwrap();
    move_balance(&site, BalanceTransactionKind::Fee, -300);
    // Two that moved no money: an inquiry, and a refund that waits for it.
    let asked = settled(&site, 1000).await;
    provider.open_inquiry(&asked.charge, 1000).unwrap();
    let waits = settled(&site, 1000).await;
    let (_, balance) = balances(&site).await;
    move_balance(&site, BalanceTransactionKind::Fee, -balance);
    let pending = provider.create_refund(&waits.charge, "w").await;
    assert_eq!(pending.unwrap().status, RefundStatus::Pending);
    move_balance(&site, BalanceTransactionKind::Fee, balance);

    assert_eq!(look(&site, DAY).await, [""; 0]);
    let (ledger, balance) = balances(&site).await;
    assert_eq!(ledger, balance);
    assert_eq!(balance, 100_000 - 50 + 2000 - 50 - 2000 - 1500 - 300 + 1900);
    assert_eq!(stages(&site).await, ["open", "inquiry", "pending", "taken"]);
    let ended = "SELECT bool_and(ended) FROM payments.support";
    let ended: Option<bool> = sqlx::query_scalar(ended)
        .fetch_one(&site.pool)
        .await
        .unwrap();
    assert_eq!(ended, Some(true));

    // The end of a dispute moves no money, a refund can fail after weeks, and
    // the provider lists a movement late.
    site.at(DAY - HOUR);
    move_balance(&site, BalanceTransactionKind::NegativeBalance, -200);
    provider.end_dispute(&dispute, DisputeStatus::Lost).unwrap();
    let failed = RefundStatus::Failed;
    look(&site, DAY + HOUR).await;
    site.at(75 * DAY);
    provider.move_refund(&refund.id, failed).unwrap();
    assert_eq!(look(&site, 75 * DAY).await, [""; 0]);
    assert_eq!(
        stages(&site).await,
        ["lost", "inquiry", "pending", "failed"]
    );
    let (ledger, balance) = balances(&site).await;
    assert_eq!(ledger, balance);
    assert_eq!(balance, 100_000 - 50 + 1000 - 50 - 1500 - 300 - 200 + 1900);
}

#[sqlx::test(migrations = false)]
async fn what_has_no_other_half_is_told_after_an_hour(pool: PgPool) {
    let site = Site::start(pool).await;
    let unknown = || BalanceTransactionKind::Other("adjustment".to_owned());
    move_balance(&site, unknown(), -1234);
    let payout = Payout {
        created_at: 0,
        id: PayoutId::new("po_lost".to_owned()),
        amount: eur(500),
        status: PayoutStatus::Paid,
    };
    let entered = apply_platform_payout(&site.pool, None, &payout, site.at(0));
    entered.await.unwrap();

    assert_eq!(look(&site, 60).await, [""; 0], "it can be on its way");
    let differ = "payments: the provider and the ledger differ by";
    let expected = [
        format!("{differ} 12.34 EUR at txn_3: the provider has -12.34 EUR, the ledger 0.00 EUR"),
        format!("{differ} 5.00 EUR at po_lost: the provider has 0.00 EUR, the ledger -5.00 EUR"),
    ];
    for after in [60 + HOUR, 3 * DAY] {
        let mut told = look(&site, after).await;
        told.sort();
        assert_eq!(told, expected, "at {after}");
    }
    let (ledger, balance) = balances(&site).await;
    assert_eq!(balance - ledger, 500 - 1234, "nothing is made up for it");

    for _ in 0..19 {
        move_balance(&site, unknown(), 1);
    }
    look(&site, 3 * DAY + HOUR).await;
    let told = look(&site, 3 * DAY + 2 * HOUR).await;
    assert_eq!(told.len(), 21);
    let more = "payments: the provider and the ledger differ at more than 20 objects";
    assert_eq!(told.last().unwrap(), more);
}

#[sqlx::test(migrations = false)]
async fn a_balance_below_what_others_are_owed_is_told_until_it_is_topped_up(pool: PgPool) {
    let site = Site::start(pool).await;
    move_balance(&site, BalanceTransactionKind::NegativeBalance, -100_000);
    let missing = |amount| {
        [format!(
            "payments: up to {amount} EUR are missing at the provider to pay what is owed to \
             others: top the balance up"
        )]
    };
    let (small, large) = (site.pay().await, site.pay_to(PERSON, eur(20_000)).await);
    let sent = site.charged().await;
    site.work(8 * DAY).await;

    // The provider holds the money of the next charge back.
    let settled = site.provider.settle_charge(&small.charge, eur(50));
    settled.unwrap();
    move_balance(&site, BalanceTransactionKind::ConnectedReserve, -950);
    assert_eq!(look(&site, 9 * DAY).await, [""; 0], "it can be pending");
    assert_eq!(look(&site, 16 * DAY).await, [""; 0], "it can pass");
    assert_eq!(look(&site, 16 * DAY + HOUR).await, missing("100.00"));
    move_balance(&site, BalanceTransactionKind::ConnectedReserve, 950);
    assert_eq!(look(&site, 17 * DAY).await, [""; 0]);

    // A dispute takes more than the platform has: told whatever is
    // available, and in the same words while the amount changes a little.
    let settled = site.provider.settle_charge(&large.charge, eur(50));
    settled.unwrap();
    let dispute = site.provider.open_dispute(&sent.charge, 1000, 12_000);
    dispute.unwrap();
    assert_eq!(look(&site, 18 * DAY).await, [""; 0], "it can pass");
    assert_eq!(look(&site, 18 * DAY + HOUR).await, missing("200.00"));
    move_balance(&site, BalanceTransactionKind::Fee, -100);
    assert_eq!(look(&site, 19 * DAY).await, missing("200.00"));
    move_balance(&site, BalanceTransactionKind::Fee, -10_000);
    assert_eq!(
        look(&site, 20 * DAY).await,
        missing("200.00"),
        "it can pass"
    );
    assert_eq!(look(&site, 20 * DAY + HOUR).await, missing("300.00"));
    move_balance(&site, BalanceTransactionKind::TopUp, 15_000);
    assert_eq!(look(&site, 21 * DAY).await, missing("300.00"), "not over");
    move_balance(&site, BalanceTransactionKind::TopUp, 35_000);
    assert_eq!(look(&site, 22 * DAY).await, [""; 0]);
}

#[sqlx::test(migrations = false)]
async fn a_look_reopens_no_case_that_staff_closed(pool: PgPool) {
    let site = Site::start(pool).await;
    let reasons = async || {
        let mut conn = site.pool.acquire().await.unwrap();
        let told = needs_staff(&mut conn, None, UnixTime::from_secs(common::START))
            .await
            .unwrap();
        told.into_iter().map(|(_, why)| why).collect::<Vec<_>>()
    };
    let payment = site.charged().await;
    let dispute = site.provider.open_dispute(&payment.charge, 1000, 0);
    let dispute = dispute.unwrap();
    let read = site.provider.read_dispute(&dispute).await.unwrap();
    site.see(Seen::Dispute(read), HOUR).await;
    let unknown = DisputeStatus::Unknown("prevented".to_owned());
    site.provider.end_dispute(&dispute, unknown).unwrap();
    look(&site, DAY).await;
    assert_eq!(reasons().await, ["dispute_status"], "no webhook told");
    act(&site.pool, payment.id, "close_case").await;
    look(&site, 2 * DAY).await;
    assert_eq!(reasons().await, [""; 0]);
    // What changes is told again.
    site.provider.open_dispute(&payment.charge, 600, 0).unwrap();
    look(&site, 3 * DAY).await;
    assert_eq!(reasons().await, ["refund_beside_dispute"]);
}

/// Two disputes over the whole of one charge, open at the same time, however
/// each ends: the payee pays for a loss once, and what the banks took beside
/// that is the platform's loss.
#[sqlx::test(migrations = false)]
async fn two_disputes_open_at_once_cost_the_payee_one_payment(pool: PgPool) {
    use DisputeStatus::{Lost, Won};
    let site = Site::start(pool).await;
    let ends = [[Lost, Lost], [Lost, Won], [Won, Lost], [Won, Won]];
    let mut payments = Vec::new();
    for ends in ends {
        payments.push((site.charged().await, ends));
    }
    for (week, (payment, ends)) in (1..).zip(payments) {
        let day = 7 * week * DAY;
        let kept = if ends.contains(&Lost) { 0 } else { 300 };
        site.work(day).await;
        let open = || site.provider.open_dispute(&payment.charge, 1000, 2000);
        let disputes = [open().unwrap(), open().unwrap()];
        for dispute in &disputes {
            let read = site.provider.read_dispute(dispute).await.unwrap();
            site.see(Seen::Dispute(read), day + HOUR).await;
        }
        for (dispute, (end, after)) in disputes.iter().zip(ends.iter().zip([DAY, 2 * DAY])) {
            site.provider.end_dispute(dispute, end.clone()).unwrap();
            let read = site.provider.read_dispute(dispute).await.unwrap();
            site.see(Seen::Dispute(read), day + after).await;
            site.work(day + after).await;
        }
        let transfers = site.transfers(payment.id).await;
        let back = transfers.iter().flat_map(|t| &t.reversals);
        let back: u64 = back.map(|r| r.amount.amount()).sum();
        let sent: u64 = transfers.iter().map(|t| t.amount.amount()).sum();
        assert_eq!(sent - back, kept, "{ends:?}");
        look(&site, day + 3 * DAY).await;
        assert_eq!(look(&site, day + 4 * DAY).await, [""; 0], "{ends:?}");
        let (ledger, provider) = balances(&site).await;
        assert_eq!(ledger, provider, "{ends:?}");
    }
}
