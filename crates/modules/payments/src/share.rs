//! The payout of the platform's own share to its bank, once a month: section
//! 8 of `docs/decisions/0006-money.md`. The README says why it takes nothing
//! that belongs to somebody else.
//!
//! The ledger says whether the month has its payout. A step claims the turn
//! for [`LEASE`] seconds. One that dies, or gets no certain answer, leaves it
//! to the next, which looks for a payout the ledger lacks before it makes one
//! under the month's key.

use serde::Deserialize;
use sqlx::PgPool;
use sqlx::types::Json;
use tracing::warn;
use ws_core::{BalanceOwner, Currency, Money, ProviderError};
use ws_protocol::UnixTime;

use crate::book::TRANSFER_DELAY;
use crate::store::{Error, apply_platform_payout, seconds};
use crate::transfers::{DAY, LEASE, ask};
use crate::{PaymentService, log_word};

/// The currency of every payment so far.
pub(crate) const CURRENCY: Currency = Currency::Eur;

/// For how many seconds back a step looks for payouts the ledger lacks:
/// longer than the worker can plausibly stand still.
const LOOK_BACK: i64 = 35 * DAY;

/// Pays the platform's share if this month's turn has come. Answers `false`
/// if it has not. `now` is the database's time when the step begins.
pub async fn share_step(
    pool: &PgPool,
    service: &PaymentService,
    now: UnixTime,
) -> Result<bool, Error> {
    let claimed: Option<(String, i64, i64)> = sqlx::query_as(
        "UPDATE payments.platform_share SET next_try = $1::bigint + $2 WHERE next_try <= $1 \
         RETURNING to_char(to_timestamp($1) AT TIME ZONE 'UTC', 'YYYY-MM'), \
             extract(epoch FROM date_trunc('month', to_timestamp($1), 'UTC'))::bigint, \
             extract(epoch FROM date_trunc('month', to_timestamp($1), 'UTC') \
                 AT TIME ZONE 'UTC' + interval '1 month')::bigint",
    )
    .bind(seconds(now))
    .bind(LEASE)
    .fetch_optional(pool)
    .await?;
    let Some((month, start, next_month)) = claimed else {
        return Ok(false);
    };
    let (provider, owner) = (&*service.provider, &BalanceOwner::Platform);
    let since = seconds(now).saturating_sub(LOOK_BACK);
    for payout in ask(provider.list_payouts(owner, since)).await? {
        apply_platform_payout(pool, None, &payout, now).await?;
    }

    let shares = shares(pool, now).await?;
    // The balance is read after the ledger. The other way round, a transfer
    // in between would be neither owed any more nor off the balance yet.
    let available = ask(provider.read_available_balance(owner, CURRENCY)).await?;
    let share = shares.own.min(available.saturating_sub(shares.owed));
    let share = share.saturating_sub(service.platform_reserve.into());
    // Read last. A process can sleep after its look until the provider has
    // forgotten the month's key. If another step took the turn meanwhile, that
    // one pays.
    let (is_ours, is_paid): (bool, bool) = sqlx::query_as(
        "SELECT next_try = $1, EXISTS (SELECT 1 FROM payments.entries \
             WHERE kind = 'platform_payout' AND entered_at >= $2) \
         FROM payments.platform_share",
    )
    .bind(seconds(now).saturating_add(LEASE))
    .bind(start)
    .fetch_one(pool)
    .await?;
    if !is_ours {
        return Ok(true);
    }
    let mut next_try = next_month;
    if let Ok(share @ 1..) = u64::try_from(share)
        && !is_paid
    {
        let key = format!("platform-payout-{month}");
        let amount = Money::new(share, CURRENCY);
        match ask(provider.create_payout(owner, None, &amount, &key)).await {
            Ok(payout) => {
                apply_platform_payout(pool, None, &payout, now).await?;
            }
            // The key keeps its answer for a day, from a call within the lease.
            Err(error @ (ProviderError::Refused(_) | ProviderError::IdempotencyConflict)) => {
                let error = log_word(&error);
                warn!(error, "payments: the provider made no platform payout");
                next_try = seconds(now).saturating_add(DAY + LEASE);
            }
            Err(error) => return Err(error.into()),
        }
    }
    sqlx::query("UPDATE payments.platform_share SET next_try = $1")
        .bind(next_try)
        .execute(pool)
        .await?;
    Ok(true)
}

/// What the ledger says of the balance at the provider.
#[derive(Deserialize)]
pub(crate) struct Shares {
    /// What is the platform's. Below zero, others lack it.
    pub(crate) own: i64,
    /// What the platform owes others.
    pub(crate) owed: i64,
    /// The part of `owed` whose charge had the time to become available.
    pub(crate) due: i64,
    /// All of it, pending and reserved money included.
    pub(crate) whole: i64,
}

/// Adds the ledger up.
///
/// Every account that is not the platform's own counts as owed, also one that
/// is added later. So does what the platform has of a payment whose refund is
/// asked for, was refused, is under way or failed with nothing given back. The
/// platform's fees stay its own. What one payment has too little of takes
/// nothing off what another is owed. What a dispute took of a project's payment
/// stands in its `split` account, and its recipients are owed that much less.
pub(crate) async fn shares(pool: &PgPool, now: UnixTime) -> Result<Shares, sqlx::Error> {
    let shares: Json<Shares> = sqlx::query_scalar(
        "WITH refunding AS ( \
             SELECT id FROM payments.payments p WHERE give_back OR no_refund = 'refused' \
                 OR (SELECT bool_or(stage = 'pending') \
                         OR bool_or(stage = 'failed') AND NOT bool_or(stage = 'taken') \
                     FROM payments.claims WHERE payment_id = p.id)), \
         accounts AS ( \
             SELECT payment_id, account, account IN ('commission_earned', 'support_platform', 'fees_platform', \
                                'losses', 'platform_bank') \
                 AND NOT (sum(change) > 0 \
                     AND EXISTS (SELECT FROM refunding WHERE id = payment_id)) AS own, \
                 sum(change) AS amount, min(entered_at) <= $2 AS due \
             FROM payments.entries, LATERAL (VALUES \
                 (credit_account, amount), (debit_account, -amount)) AS side (account, change) \
             WHERE currency = $1 AND account <> 'provider_balance' \
             GROUP BY account, payment_id), \
         held AS ( \
             SELECT own, due, sum(amount) AS amount, \
                 sum(CASE WHEN account LIKE 'split:%' THEN amount \
                     ELSE greatest(amount, 0) END) AS owed \
             FROM accounts GROUP BY payment_id, own, due) \
         SELECT jsonb_build_object('own', coalesce(sum(amount) FILTER (WHERE own), 0), \
             'owed', coalesce(sum(greatest(owed, 0)) FILTER (WHERE NOT own), 0), \
             'due', coalesce(sum(greatest(owed, 0)) FILTER (WHERE NOT own AND due), 0), \
             'whole', coalesce(sum(amount), 0)) \
         FROM held",
    )
    .bind(CURRENCY.code())
    .bind(seconds(now).saturating_sub(TRANSFER_DELAY))
    .fetch_one(pool)
    .await?;
    Ok(shares.0)
}
