//! What the public cost page may know of the ledger.

use sqlx::PgConnection;
use time::Date;
use ws_core::{Currency, Earned, LookupError, LookupFuture, PaymentCosts, PaymentTotals};

/// The fewest parts a total may have. A part is what one recipient got, for
/// the charges, and for the other totals one payment, or all that one person
/// gave to the platform. With nine others in a total, a person who takes off
/// their own part still learns nobody else's.
const FEWEST_PARTS: i64 = 10;

/// The totals of the payments ledger.
///
/// A total is held back unless it has no part, or has at least ten of which
/// none makes up more than half: one large gift among small ones would
/// otherwise show as nearly the whole total. The volume and the commission
/// each have to pass, and wait together.
#[derive(Debug, Clone, Copy)]
pub struct LedgerTotals;

impl PaymentCosts for LedgerTotals {
    fn totals<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        currency: Currency,
        from: Date,
        until: Date,
    ) -> LookupFuture<'a, PaymentTotals> {
        Box::pin(async move {
            // A charge is given back when the platform takes over its fee, in
            // the transaction that returns its commission. The fee and not the
            // commission tells, because a rate of zero leaves no commission.
            let totals: Vec<(String, Option<i64>, i64, bool)> = sqlx::query_as(
                "WITH moved AS ( \
                     SELECT e.*, coalesce(p.payee, p.project) AS payee, p.amount AS charged, undone.kind AS undone, \
                            CASE WHEN p.payee IS NULL AND p.project IS NULL THEN s.giver END AS patron \
                     FROM payments.entries e \
                     LEFT JOIN payments.payments p ON p.id = e.payment_id \
                     LEFT JOIN payments.support s ON s.payment = p.id \
                     LEFT JOIN payments.entries undone \
                         ON e.kind = 'undo' AND undone.id = e.parent \
                     WHERE e.entered_at >= extract(epoch FROM $1::date)::bigint \
                         AND e.entered_at < extract(epoch FROM $2::date)::bigint \
                 ), parts AS ( \
                     SELECT total, sum(part.amount) AS amount, \
                            sum(part.commission) AS commission \
                     FROM moved, LATERAL (VALUES \
                         ('charges', payee::text, \
                          CASE WHEN kind = 'charge' OR undone = 'fee_retained' THEN charged \
                               WHEN kind = 'fee_retained' THEN -charged ELSE 0 END, \
                          moved.amount * ((credit_account = 'commission_earned')::int \
                                          - (debit_account = 'commission_earned')::int)), \
                         ('support', coalesce(patron, payment_id)::text, \
                          moved.amount * ((credit_account = 'support_platform')::int \
                                          - (debit_account = 'support_platform')::int), 0), \
                         ('borne', coalesce(patron::text, payment_id::text, object_id), \
                          moved.amount \
                              * ((debit_account IN ('fees_platform', 'losses'))::int \
                                 - (credit_account IN ('fees_platform', 'losses'))::int), 0) \
                     ) AS part (total, whose, amount, commission) \
                     WHERE whose IS NOT NULL GROUP BY total, whose \
                     HAVING sum(part.amount) <> 0 OR sum(part.commission) <> 0 \
                 ) \
                 SELECT total, \
                        CASE WHEN (sum(abs(amount)) = 0 \
                                   OR count(*) FILTER (WHERE amount <> 0) >= $4 \
                                      AND 2 * max(abs(amount)) <= sum(abs(amount))) \
                              AND (sum(abs(commission)) = 0 \
                                   OR count(*) FILTER (WHERE commission <> 0) >= $4 \
                                      AND 2 * max(abs(commission)) <= sum(abs(commission))) \
                             THEN sum(amount)::bigint END, \
                        sum(commission)::bigint, \
                        (SELECT bool_or(currency <> $3) FROM moved) \
                 FROM parts GROUP BY total",
            )
            .bind(from)
            .bind(until)
            .bind(currency.code())
            .bind(FEWEST_PARTS)
            .fetch_all(conn)
            .await?;
            // A total without a part has no row: nothing moved.
            let mut answer = PaymentTotals {
                earned: Some(Earned::default()),
                support: Some(0),
                borne: Some(0),
            };
            for (total, amount, commission, foreign) in totals {
                if foreign {
                    let why = "the payments ledger holds another currency than the cost ledger";
                    return Err(LookupError::Internal(why));
                }
                match total.as_str() {
                    "charges" => {
                        answer.earned = amount.map(|volume| Earned { volume, commission });
                    }
                    "support" => answer.support = amount,
                    _ => answer.borne = amount,
                }
            }
            Ok(answer)
        })
    }
}
