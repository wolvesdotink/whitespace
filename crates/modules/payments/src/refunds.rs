//! The refunds the hub asks for: `give_back` of a payment says that one is
//! due, whatever the reason.
//!
//! A step claims a payment for [`LEASE`] seconds and calls the provider
//! without a lock. The first refund the hub sees after that ends the request,
//! in the transaction that enters it, so a step that died, or got no certain
//! answer, is made again and finds the refund in the provider's list.

use sqlx::PgPool;
use uuid::Uuid;
use ws_core::{ChargeId, ProviderError, day_of, format_day};
use ws_protocol::UnixTime;

use crate::PaymentService;
use crate::onboarding::CLOCK_MARGIN;
use crate::store::{Error, Seen, apply, book, change, seconds};
use crate::transfers::{DAY, LEASE, ask};
use crate::words::Stage;

/// Refunds the payment that has waited longest. Answers `false` if none has
/// to be. `now` is the database's time when the step begins.
pub async fn refund_step(
    pool: &PgPool,
    service: &PaymentService,
    now: UnixTime,
) -> Result<bool, Error> {
    let claimed: Option<(Uuid, String, i64)> = sqlx::query_as(
        "UPDATE payments.payments SET refund_try = $1 + $2 WHERE id = ( \
             SELECT id FROM payments.payments p WHERE give_back AND refund_try <= $1 \
             AND EXISTS (SELECT 1 FROM payments.entries \
                 WHERE payment_id = p.id AND kind = 'charge') \
             ORDER BY refund_try LIMIT 1 FOR UPDATE SKIP LOCKED) \
         RETURNING id, charge_id, opened_at",
    )
    .bind(seconds(now))
    .bind(LEASE)
    .fetch_optional(pool)
    .await?;
    let Some((id, charge, opened_at)) = claimed else {
        return Ok(false);
    };
    let (provider, charge) = (&*service.provider, ChargeId::new(charge));
    let known = book(&mut *pool.acquire().await?, id).await?.claims;
    // The provider forgets a key after a day, so look first. It refuses a
    // second refund of a charge, unless the first one failed.
    let since = opened_at.saturating_sub(CLOCK_MARGIN);
    let mut listed = ask(provider.list_refunds(since)).await?.into_iter();
    let new = listed.find(|r| r.charge_id == charge && !known.contains_key(r.id.as_str()));
    let refund = match new {
        Some(refund) => refund,
        None => {
            // One that failed keeps its answer under its key.
            let failed = known.values().filter(|s| **s == Stage::Failed).count();
            let key = format!("refund-{id}-{failed}-{}", format_day(day_of(now)));
            match ask(provider.create_refund(&charge, &key)).await {
                Err(ProviderError::Refused(_)) => {
                    change(pool, id, now, |book, now| book.refund_refused(now)).await?;
                    let wait = "UPDATE payments.payments SET refund_try = $2 WHERE id = $1";
                    let next = seconds(now).saturating_add(DAY);
                    let wait = sqlx::query(wait).bind(id).bind(next);
                    wait.execute(pool).await?;
                    return Ok(true);
                }
                refund => refund?,
            }
        }
    };
    apply(pool, &*service.rates, None, &Seen::Refund(refund), now).await?;
    Ok(true)
}
