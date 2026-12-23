//! What a deletion leaves to do at the provider: the open sessions of the
//! account's payments end, and a charge that lands all the same goes back.
//! Section 9 of `docs/decisions/0006-money.md`, "Deletion". When a moderator
//! closes an account, the sessions in which it would receive end too, and a
//! charge that lands all the same stays.
//!
//! Both set `next_try` on each payment that is neither paid nor ended. A step
//! claims one of them for [`LEASE`] seconds and calls the provider without a
//! lock. It decides only from what is stored and what the provider says, so
//! one that died or failed is made again.

use serde::Deserialize;
use sqlx::PgPool;
use sqlx::types::Json;
use uuid::Uuid;
use ws_core::{
    AccountSuspended, AppState, ChargeId, CheckoutId, CheckoutState, Delivery, Event,
    ProviderError, Subscription, begin_write, day_of, format_day,
};
use ws_protocol::UnixTime;

use crate::PaymentService;
use crate::error::Failure;
use crate::onboarding::{CLOCK_MARGIN, standing};
use crate::store::{Error, Seen, apply, change, seconds};
use crate::transfers::{DAY, LEASE, ask};

/// The handler of `moderation.account_suspended`: hands the open payments to a
/// closed account to the worker.
pub(crate) fn end_on_closing() -> Subscription {
    let handler = |state: AppState, delivery: Delivery<AccountSuspended>| async move {
        let end = end_open(&state, &delivery.event).await;
        end.map_err(Failure::into_handler_error)
    };
    Subscription::new("end_support_of_closed", handler)
}

async fn end_open(state: &AppState, event: &AccountSuspended) -> Result<(), Failure> {
    let [account] = event.accounts()[..] else {
        return Err(Failure::Internal("the event names nobody"));
    };
    let mut tx = begin_write(state.pool()).await?;
    // Who stores a payment locks this row before asking whether the account
    // is closed. So they learn it, or the next statement sees the payment.
    let payee = "SELECT payee FROM payments.payees WHERE account = $1 FOR UPDATE";
    let payee = sqlx::query_scalar::<_, Uuid>(payee).bind(&account.as_bytes()[..]);
    let payee = payee.fetch_optional(&mut *tx).await?;
    // The decision suspended the account for a time, or was reversed since.
    if standing(state)?
        .hidden(&mut tx, &[account])
        .await?
        .is_empty()
    {
        return Ok(());
    }
    // Locked in the same order as by a deletion, so the two cannot deadlock.
    let end = "WITH open AS (SELECT payment FROM payments.support s \
                   JOIN payments.payments p ON p.id = payment \
                   WHERE payee = $1 AND charge_id IS NULL AND NOT ended \
                   ORDER BY payment FOR UPDATE OF s) \
               UPDATE payments.support s SET next_try = 0 FROM open \
               WHERE s.payment = open.payment";
    sqlx::query(end).bind(payee).execute(&mut *tx).await?;
    tx.commit().await?;
    Ok(())
}

/// A payment the worker has claimed.
#[derive(Deserialize)]
struct Due {
    id: Uuid,
    opened_at: i64,
    expires_at: i64,
    checkout_id: Option<String>,
    charge_id: Option<String>,
    /// Whether the charge is in the ledger.
    entered: bool,
    give_back: bool,
    /// Whether the hub knows a refund of the charge.
    refunded: bool,
}

/// Does what one payment of a deleted or closed account needs now. Answers
/// `false` if none needs anything. `now` is the database's time when the step
/// begins.
pub async fn closing_step(
    pool: &PgPool,
    service: &PaymentService,
    now: UnixTime,
) -> Result<bool, Error> {
    let due: Option<Json<Due>> = sqlx::query_scalar(
        "UPDATE payments.support s SET next_try = $1 + $2 FROM payments.payments p \
         WHERE p.id = s.payment AND s.payment = ( \
             SELECT payment FROM payments.support WHERE next_try <= $1 \
             ORDER BY next_try LIMIT 1 FOR UPDATE SKIP LOCKED) \
         RETURNING to_jsonb(s) || to_jsonb(p) || jsonb_build_object( \
             'entered', EXISTS (SELECT 1 FROM payments.entries \
                 WHERE payment_id = p.id AND kind = 'charge'), \
             'refunded', EXISTS (SELECT 1 FROM payments.claims \
                 WHERE payment_id = p.id AND stage IN ('pending', 'taken', 'failed')))",
    )
    .bind(seconds(now))
    .bind(LEASE)
    .fetch_optional(pool)
    .await?;
    let Some(Json(due)) = due else {
        return Ok(false);
    };
    let wait = close(pool, service, &due, now).await?;
    // A request may have started the payment anew since the claim, or stored
    // its session. Then what this step found is not about that session.
    let store = "UPDATE payments.support SET ended = $2, next_try = $3 \
                 WHERE payment = $1 AND next_try = $4 AND checkout_id IS NOT DISTINCT FROM $5";
    let store = sqlx::query(store).bind(due.id);
    let store = store.bind(wait.is_none() && due.charge_id.is_none());
    let next = wait.map(|wait| seconds(now).saturating_add(wait));
    let store = store.bind(next).bind(seconds(now).saturating_add(LEASE));
    store.bind(due.checkout_id).execute(pool).await?;
    Ok(true)
}

/// Answers in how many seconds the payment needs the next step, or `None` if
/// it is done: nobody can pay it any more, or its charge stays or went back.
async fn close(
    pool: &PgPool,
    service: &PaymentService,
    due: &Due,
    now: UnixTime,
) -> Result<Option<i64>, Error> {
    let provider = &*service.provider;
    let charge = match (&due.charge_id, &due.checkout_id) {
        (Some(charge), _) => ChargeId::new(charge.clone()),
        (None, Some(checkout)) => {
            let id = CheckoutId::new(checkout.clone());
            let checkout = match ask(provider.expire_checkout(&id)).await {
                Err(ProviderError::Refused(_)) => ask(provider.read_checkout(&id)).await?,
                expired => expired?,
            };
            match checkout.state {
                CheckoutState::Expired => return Ok(None),
                CheckoutState::Paid { charge_id } => charge_id,
                CheckoutState::Open { .. } | CheckoutState::Unpaid => return Ok(Some(LEASE)),
            }
        }
        // A request may still wait for the provider and store its session.
        (None, None) => {
            let left = due.expires_at.saturating_sub(seconds(now));
            return Ok(Some(left.min(LEASE)).filter(|left| *left > 0));
        }
    };
    if !due.entered {
        // The ledger takes it once its fee is known.
        let seen = Seen::Charge(ask(provider.read_charge(&charge)).await?);
        apply(pool, &*service.rates, None, &seen, now).await?;
        return Ok(Some(LEASE));
    }
    if !due.give_back || due.refunded {
        return Ok(None);
    }
    // The provider forgets a key after a day, so look first. It refuses a
    // second refund of a charge.
    let since = due.opened_at.saturating_sub(CLOCK_MARGIN);
    let mut listed = ask(provider.list_refunds(since)).await?.into_iter();
    let refund = match listed.find(|refund| refund.charge_id == charge) {
        Some(refund) => refund,
        None => {
            let key = format!("refund-{}-{}", due.id, format_day(day_of(now)));
            match ask(provider.create_refund(&charge, &key)).await {
                Err(ProviderError::Refused(_)) => {
                    let why = "the provider refused to refund a charge after a deletion";
                    change(pool, due.id, now, |book, _| book.tell(why)).await?;
                    return Ok(Some(DAY));
                }
                refund => refund?,
            }
        }
    };
    apply(pool, &*service.rates, None, &Seen::Refund(refund), now).await?;
    Ok(None)
}
