//! The reconciliation: "Reconciliation" in section 2 of
//! `docs/decisions/0006-money.md`.
//!
//! A step writes down what the provider says moved the platform's balance.
//! The view `payments.differences` holds that against the ledger. The step
//! then reads each object at which the two differ, and each whose story is
//! open, as the webhook does. What differs after that stays, and the step
//! stores the lines of the view `payments.faults` for the operator. Nothing
//! else is repaired, and a step that died is made again.

use sqlx::PgPool;
use tracing::warn;
use ws_core::{
    AppState, BalanceOwner, BalanceTransaction, BalanceTransactionKind, ChargeId, CheckoutId,
    DisputeId, PayoutId, ProviderError, RefundId, WebhookEvent,
};
use ws_protocol::UnixTime;

use crate::PaymentService;
use crate::share::{CURRENCY, shares};
use crate::store::{Error, Seen, apply_balance_transaction, enter, seconds};
use crate::transfers::{DAY, LEASE, ask};
use crate::webhook::hear;

/// How many seconds pass between two looks. The view `payments.faults` gives
/// a movement as long to find its other half.
const EVERY: i64 = 60 * 60;

/// To how many minor units a shortage is rounded up, so the operator does not
/// hear of each small change.
const ROUND: i64 = 100 * 100;

/// Compares the ledger with the provider if it is time to. Answers `false`
/// if it is not. `now` is the database's time when the step begins.
pub async fn reconcile_step(
    state: &AppState,
    service: &PaymentService,
    now: UnixTime,
) -> Result<bool, Error> {
    let pool = state.pool();
    let claimed: Option<Option<i64>> = sqlx::query_scalar(
        "UPDATE payments.reconciled SET next_try = $1 + $2 WHERE next_try <= $1 RETURNING read_at",
    )
    .bind(seconds(now))
    .bind(LEASE)
    .fetch_optional(pool)
    .await?;
    let Some(read_at) = claimed else {
        return Ok(false);
    };
    // The first look reads everything. Later ones overlap by a day, for the
    // provider's clock and for what it lists late.
    let since = read_at.map_or(0, |at| at.saturating_sub(DAY));
    let provider = &*service.provider;
    for moved in ask(provider.list_balance_transactions(since)).await? {
        write_down(pool, &moved, now).await?;
        apply_balance_transaction(pool, &moved, now).await?;
    }
    read_again(state, service, now).await?;
    // What moved no money yet is in no movement.
    let refunds = ask(provider.list_refunds(since)).await?.into_iter();
    let disputes = ask(provider.list_disputes(since)).await?.into_iter();
    for seen in refunds.map(Seen::Refund).chain(disputes.map(Seen::Dispute)) {
        if let Err(error) = enter(pool, Some(state), service, None, &seen, now, true).await {
            warn!(error = %error.loggable(), "payments: cannot enter an object");
        }
    }

    let shares = shares(pool, now).await?;
    let available = provider.read_available_balance(&BalanceOwner::Platform, CURRENCY);
    let available = ask(available).await?;
    // A new charge is owed at once and available days later. So only what is
    // owed for longer counts against the available balance, and everything
    // against the whole one. A transfer or a refund whose answer got lost is
    // off the balance and still owed, so only what two looks in a row see
    // counts.
    let short = shares.due.saturating_sub(available);
    let short = short.max(shares.owed.saturating_sub(shares.whole));
    sqlx::query(
        "UPDATE payments.reconciled SET read_at = $1, lacked = $2, \
             short = CASE WHEN $2 <= 0 THEN 0 WHEN least($2, lacked) <= short THEN short \
                 ELSE (least($2, lacked) + $3 - 1) / $3 * $3 END",
    )
    .bind(seconds(now))
    .bind(short)
    .bind(ROUND)
    .execute(pool)
    .await?;
    sqlx::query(
        "UPDATE payments.reconciled SET next_try = $1, \
             alerts = ARRAY(SELECT line FROM payments.faults)",
    )
    .bind(seconds(now).saturating_add(EVERY))
    .execute(pool)
    .await?;
    Ok(true)
}

/// Stores a line of the provider's statement.
async fn write_down(
    pool: &PgPool,
    moved: &BalanceTransaction,
    now: UnixTime,
) -> Result<(), sqlx::Error> {
    use BalanceTransactionKind as Of;
    let kind = match &moved.kind {
        Of::Charge => "charge",
        Of::Refund => "refund",
        Of::Transfer => "transfer",
        Of::TransferReversal => "transfer_reversal",
        Of::Dispute => "dispute",
        Of::Payout => "payout",
        Of::Fee => "fee",
        Of::TopUp => "top_up",
        Of::NegativeBalance => "negative_balance",
        Of::Other(_) => "other",
        // Still the platform's, and the ledger holds every part of the balance.
        Of::ConnectedReserve => return Ok(()),
    };
    sqlx::query(
        "INSERT INTO payments.movements (id, kind, object, change, currency, seen_at) \
         VALUES ($1, $2, coalesce($3, $1), $4, $5, $6) ON CONFLICT DO NOTHING",
    )
    .bind(moved.id.as_str())
    .bind(kind)
    .bind(&moved.source)
    .bind(moved.amount.saturating_sub(moved.fee))
    .bind(moved.currency.code())
    .bind(seconds(now))
    .execute(pool)
    .await?;
    Ok(())
}

/// Reads what differs and what is open from the provider and applies it. The
/// transfer worker looks for the transfer of a `sent` intent itself.
async fn read_again(
    state: &AppState,
    service: &PaymentService,
    now: UnixTime,
) -> Result<(), Error> {
    // Charges come first: the rest of a payment waits for its charge. The
    // order of the others is random, so one without an answer does not keep
    // the same ones from being read each time.
    let objects: Vec<(String, String)> = sqlx::query_as(
        "SELECT * FROM (SELECT kind, object FROM payments.differences \
             WHERE kind IN ('charge', 'dispute', 'payout', 'refund') \
         UNION SELECT CASE stage WHEN 'pending' THEN 'refund' ELSE 'dispute' END, id \
             FROM payments.claims WHERE stage IN ('pending', 'inquiry', 'open') \
         UNION SELECT 'checkout', checkout_id \
             FROM (SELECT payment, checkout_id, ended, expires_at FROM payments.support \
                 UNION ALL SELECT payment, checkout_id, ended, expires_at FROM payments.parts) s \
                 JOIN payments.payments ON id = payment \
             WHERE checkout_id IS NOT NULL AND charge_id IS NULL AND NOT ended AND expires_at <= $1) \
         ORDER BY kind <> 'charge', random()",
    )
    .bind(seconds(now))
    .fetch_all(state.pool())
    .await?;
    for (kind, id) in objects {
        // One that cannot be read keeps nobody from the others. A provider
        // that does not answer would keep the transfers waiting.
        if let Err(error) = read(state, service, &kind, id, now).await {
            warn!(kind, error = %error.loggable(), "payments: cannot read an object again");
            if let Error::Provider(ProviderError::Transient(_)) = error {
                break;
            }
        }
    }
    Ok(())
}

async fn read(
    state: &AppState,
    service: &PaymentService,
    kind: &str,
    id: String,
    now: UnixTime,
) -> Result<(), Error> {
    let changed = match kind {
        "charge" => {
            // No event names a charge.
            let charge = ask(service.provider.read_charge(&ChargeId::new(id))).await?;
            let seen = Seen::Charge(charge);
            return enter(state.pool(), Some(state), service, None, &seen, now, true)
                .await
                .map(|_| ());
        }
        "checkout" => WebhookEvent::CheckoutChanged(CheckoutId::new(id)),
        "dispute" => WebhookEvent::DisputeChanged(DisputeId::new(id)),
        "payout" => WebhookEvent::PayoutChanged {
            owner: BalanceOwner::Platform,
            payout_id: PayoutId::new(id),
        },
        _ => WebhookEvent::RefundChanged(RefundId::new(id)),
    };
    hear(state, service, None, &changed, now).await.map(|_| ())
}
