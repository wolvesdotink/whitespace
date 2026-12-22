//! The commission at cost: what the public may know of the payments of each
//! month, and the rate that follows from it once a quarter.
//!
//! [`settle_payments`] does what is due, one step at a time:
//!
//! 1. From the second day after a month it stores the month's payments in
//!    `month_payments`. The day in between lets in what was being entered as
//!    the month ended.
//! 2. From the 15th day after a quarter, once each of its months has a cost
//!    in the ledger, it stores the rate in `rates`. The rate applies from the
//!    first day of the next month, so a month's charges have one rate.
//!
//! A step holds the lock of a take-in (`ledger::store`). So of two processes
//! the second finds the step done, and no cost arrives between two reads of
//! the ledger. Neither table ever changes a row, and a read of the rate waits
//! for nothing: it sees the rate before until the new one is committed.
//!
//! The rate counts only what `month_payments` holds. So whoever sees both
//! tables can repeat the calculation, and nobody can take their numbers from
//! each other to find a total that waits.

use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use sqlx::{PgConnection, PgPool};
use time::Date;
use ws_core::{BasisPoints, CommissionRate, LookupError, LookupFuture, PaymentCosts};

use crate::error::Failure;
use crate::ledger::Month;
use crate::ledger::store::begin_take_in;

/// The highest rate, in basis points, and the rate until the first is set.
const CEILING: i16 = 1000;

/// How many months of costs the reserve is to hold.
const RESERVE_MONTHS: i16 = 6;

/// A rate asks for this part of what the reserve lacks: one fourth.
const TOP_UP_PART: i64 = 4;

/// The commission rate the costs module set last before this month, or the
/// ceiling before the first.
#[derive(Debug, Clone, Copy)]
pub struct StoredRate;

impl CommissionRate for StoredRate {
    fn rate<'a>(&'a self, conn: &'a mut PgConnection) -> LookupFuture<'a, BasisPoints> {
        Box::pin(async move {
            let query = "SELECT rate FROM costs.rates \
                         WHERE set_on < date_trunc('month', costs.ledger_today()::timestamp) \
                         ORDER BY quarter DESC LIMIT 1";
            let rate: Option<i16> = sqlx::query_scalar(query).fetch_optional(conn).await?;
            let rate = u16::try_from(rate.unwrap_or(CEILING)).ok();
            rate.and_then(BasisPoints::new)
                .ok_or(LookupError::Internal("a stored rate is no rate"))
        })
    }
}

/// What [`settle_payments`] stored.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settled {
    /// The payments of this month.
    Month(Month),
    /// The rate from the quarter that begins with this month, in basis
    /// points.
    Rate(Month, i16),
}

/// A rate with every number that produced it: a row of `rates`, whose
/// columns the migration describes.
///
/// The inputs are read without what [`Calculation::calculate`] fills in.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Calculation {
    quarter: String,
    set_on: String,
    rate: i16,
    ceiling: i16,
    reserve_months: i16,
    costs: i64,
    late_costs: i64,
    borne: i64,
    commission: i64,
    support: i64,
    volume: i64,
    reserve_before: i64,
    founders: i64,
    reserve: i64,
    reserve_target: i64,
    top_up: i64,
    needed: i64,
    ledger_total: i64,
}

impl Calculation {
    /// Fills in what follows from the inputs, by the plan's formula: the
    /// quarter's costs, plus a top-up of the reserve, less the support, over
    /// the volume.
    fn calculate(self) -> Self {
        let costs = self.costs + self.borne;
        let income = self.reserve_before + self.commission + self.support;
        let left = income - costs - self.late_costs;
        // The founders paid what neither the income nor the reserve did.
        let reserve = left.max(0);
        // Rounded down to a whole minor unit.
        let reserve_target = costs.max(0) * i64::from(RESERVE_MONTHS) / 3;
        let missing = reserve_target - reserve;
        // What it lacks is spread, rounded up so that it fills. What it holds
        // beyond the target lowers the rate at once.
        let top_up = if missing > 0 {
            (missing + TOP_UP_PART - 1) / TOP_UP_PART
        } else {
            missing
        };
        let needed = costs + top_up - self.support;
        Self {
            rate: rate(needed, self.volume),
            ceiling: CEILING,
            reserve_months: RESERVE_MONTHS,
            founders: reserve - left,
            reserve,
            reserve_target,
            top_up,
            needed,
            ..self
        }
    }
}

/// `needed` over `volume` in basis points, from zero to the ceiling. It is
/// rounded down, so the rate never asks for more than is needed. Without a
/// volume any need is above the ceiling.
fn rate(needed: i64, volume: i64) -> i16 {
    if needed <= 0 {
        return 0;
    }
    let share = (i128::from(needed) * 10_000).checked_div(i128::from(volume.max(0)));
    let share = share.and_then(|share| i16::try_from(share).ok());
    share.map_or(CEILING, |share| share.min(CEILING))
}

/// Does the next thing that is due of the payments of a hub, and answers
/// `None` when nothing is. Call it until then: a hub that was off catches up
/// month by month and quarter by quarter. The hub calls it every minute.
///
/// # Errors
///
/// The database error, or that `payments` could not answer.
pub async fn settle_payments(
    pool: &PgPool,
    payments: &dyn PaymentCosts,
) -> Result<Option<Settled>, sqlx::Error> {
    Ok(settle(pool, payments).await?)
}

async fn settle(pool: &PgPool, payments: &dyn PaymentCosts) -> Result<Option<Settled>, Failure> {
    // The first look saves the lock, and the second one, under it, decides.
    if due(&mut *pool.acquire().await?).await?.is_none() {
        return Ok(None);
    }
    let mut tx = begin_take_in(pool).await?;
    let settled = match due(&mut tx).await? {
        None => None,
        Some(Due::Month(currency, month, until)) => {
            close(&mut tx, payments, currency, month, until).await?;
            Some(Settled::Month(Month::of(month)))
        }
        Some(Due::Quarter(quarter)) => {
            let rate = set_rate(&mut tx, quarter).await?;
            Some(Settled::Rate(Month::of(quarter), rate))
        }
    };
    tx.commit().await?;
    Ok(settled)
}

/// What to store next.
enum Due {
    /// The payments of the month that begins with the first day and is over
    /// on the second.
    Month(ws_core::Currency, Date, Date),
    /// The rate from the quarter that begins with this day.
    Quarter(Date),
}

/// The month after the last one stored, or at first the month before today's;
/// else the quarter after the last one, or at first the earliest with a cost
/// in each month since the one of the first month stored. A hub that starts
/// in the middle of a quarter never has all costs of that one. Without a cost there is no currency, and so nothing to store.
async fn due(conn: &mut PgConnection) -> Result<Option<Due>, Failure> {
    let month: Option<(String, Date, Date)> = sqlx::query_as(
        "SELECT currency, month, until \
         FROM costs.ledger_currency, costs.ledger_today() AS today, \
              LATERAL (SELECT coalesce( \
                  (SELECT max(month) + interval '1 month' FROM costs.month_payments), \
                  date_trunc('month', today::timestamp) - interval '1 month')::date) AS m (month), \
              LATERAL (SELECT (month + interval '1 month')::date) AS u (until) \
         WHERE today > until",
    )
    .fetch_optional(&mut *conn)
    .await?;
    if let Some((code, month, until)) = month {
        let currency = ws_core::Currency::from_code(&code);
        let currency = currency.ok_or(Failure::Internal("a currency payments cannot have"))?;
        return Ok(Some(Due::Month(currency, month, until)));
    }
    let quarter: Option<Date> = sqlx::query_scalar(
        "SELECT date_trunc('quarter', month::timestamp)::date AS quarter \
         FROM costs.ledger_entries \
         WHERE CASE WHEN EXISTS (SELECT 1 FROM costs.rates) \
                    THEN date_trunc('quarter', month::timestamp) \
                         = (SELECT max(quarter) + interval '3 months' FROM costs.rates) \
                    ELSE month >= (SELECT date_trunc('quarter', min(month)::timestamp) \
                                   FROM costs.month_payments) END \
         GROUP BY 1 HAVING count(DISTINCT month) = 3 \
             AND costs.ledger_today() \
                 >= date_trunc('quarter', min(month)::timestamp) + interval '3 months 14 days' \
         ORDER BY 1 LIMIT 1",
    )
    .fetch_optional(conn)
    .await?;
    Ok(quarter.map(Due::Quarter))
}

/// Stores the payments of `month`, each total with the months before for
/// which it waited.
async fn close(
    conn: &mut PgConnection,
    payments: &dyn PaymentCosts,
    currency: ws_core::Currency,
    month: Date,
    until: Date,
) -> Result<(), Failure> {
    let (earned, support, borne): (Date, Date, Date) = sqlx::query_as(
        "SELECT coalesce(max(month) FILTER (WHERE volume IS NOT NULL) \
                         + interval '1 month', 'epoch')::date, \
                coalesce(max(month) FILTER (WHERE support IS NOT NULL) \
                         + interval '1 month', 'epoch')::date, \
                coalesce(max(month) FILTER (WHERE borne IS NOT NULL) \
                         + interval '1 month', 'epoch')::date \
         FROM costs.month_payments",
    )
    .fetch_one(&mut *conn)
    .await?;
    let earned = payments.totals(conn, currency, earned, until).await?.earned;
    let support = payments
        .totals(conn, currency, support, until)
        .await?
        .support;
    let borne = payments.totals(conn, currency, borne, until).await?.borne;
    sqlx::query(
        "INSERT INTO costs.month_payments (month, volume, commission, support, borne) \
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(month)
    .bind(earned.map(|earned| earned.volume))
    .bind(earned.map(|earned| earned.commission))
    .bind(support)
    .bind(borne)
    .execute(conn)
    .await?;
    Ok(())
}

/// Calculates and stores the rate from `quarter`.
async fn set_rate(conn: &mut PgConnection, quarter: Date) -> Result<i16, Failure> {
    // An entry of an earlier quarter that the rate before did not see is late.
    // Before the first rate none is: what the payments since the first month
    // stored left after the costs of their months begins the reserve, and the
    // founders paid the rest.
    let Json(inputs): Json<Calculation> = sqlx::query_scalar(
        "WITH before AS ( \
             SELECT reserve, ledger_total FROM costs.rates ORDER BY quarter DESC LIMIT 1 \
         ), ledger AS ( \
             SELECT coalesce(sum(amount) FILTER (WHERE month >= $1), 0) AS costs, \
                    coalesce(sum(amount) FILTER (WHERE month < $1), 0) AS earlier, \
                    coalesce(sum(amount) FILTER (WHERE month < $1 AND month >= \
                        (SELECT min(month) FROM costs.month_payments)), 0) AS started \
             FROM costs.ledger_entries WHERE month < $1 + interval '3 months' \
         ), paid AS ( \
             SELECT coalesce(sum(volume), 0) AS volume, \
                    coalesce(sum(commission), 0) AS commission, \
                    coalesce(sum(support), 0) AS support, coalesce(sum(borne), 0) AS borne \
             FROM costs.month_payments \
             WHERE month >= $1 AND month < $1 + interval '3 months' \
         ), start AS ( \
             SELECT coalesce(sum(coalesce(commission, 0) + coalesce(support, 0) \
                                 - coalesce(borne, 0)), 0) AS income \
             FROM costs.month_payments WHERE month < $1 \
         ) \
         SELECT to_jsonb(inputs) FROM ( \
             SELECT $1 AS quarter, costs.ledger_today() AS set_on, paid.*, costs, \
                    costs + earlier AS ledger_total, \
                    coalesce(earlier - before.ledger_total, 0) AS late_costs, \
                    coalesce(before.reserve, greatest(income - started, 0)) \
                        AS reserve_before \
             FROM ledger CROSS JOIN paid CROSS JOIN start LEFT JOIN before ON true) AS inputs",
    )
    .bind(quarter)
    .fetch_one(&mut *conn)
    .await?;
    let stored = inputs.calculate();
    sqlx::query(
        "INSERT INTO costs.rates SELECT * FROM jsonb_populate_record(NULL::costs.rates, $1)",
    )
    .bind(Json(&stored))
    .execute(conn)
    .await?;
    Ok(stored.rate)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the plan's formula makes of a quarter's numbers.
    #[test]
    fn the_rate_covers_the_costs_the_reserve_and_no_more() {
        /// Costs, late costs, borne, commission, support, volume, reserve.
        type Inputs = [i64; 7];
        /// Founders, reserve, reserve target, needed, rate.
        type Expected = (i64, i64, i64, i64, i16);
        let cases: [(&str, Inputs, Expected); 9] = [
            // The founders pay the gap, and the support still lowers the need.
            (
                "a first quarter",
                [900, 0, 0, 100, 50, 1000, 0],
                (750, 0, 1800, 1300, 1000),
            ),
            (
                "no volume",
                [900, 0, 0, 0, 0, 0, 0],
                (900, 0, 1800, 1350, 1000),
            ),
            (
                "a negative volume",
                [900, 0, 0, 0, 0, -5, 0],
                (900, 0, 1800, 1350, 1000),
            ),
            ("nothing at all", [0; 7], (0, 0, 0, 0, 0)),
            // 300 of 7000 is 4.285... percent.
            (
                "a full reserve, rounded down",
                [300, 0, 0, 300, 0, 7000, 600],
                (0, 600, 600, 300, 428),
            ),
            (
                "borne costs",
                [200, 0, 100, 300, 0, 7000, 600],
                (0, 600, 600, 300, 428),
            ),
            (
                "a surplus above the reserve lowers the rate",
                [300, 0, 0, 400, 0, 10_000, 600],
                (0, 700, 600, 200, 200),
            ),
            (
                "support above the costs and the reserve",
                [300, 0, 0, 0, 900, 10_000, 600],
                (0, 1200, 600, -1200, 0),
            ),
            // They come out of the reserve. The rate asks for a fourth of the
            // 50 it lacks, rounded up.
            (
                "late costs",
                [300, 50, 0, 300, 0, 10_000, 600],
                (0, 550, 600, 313, 313),
            ),
        ];
        for (name, inputs, expected) in cases {
            let [costs, late_costs, borne, commission, support, ..] = inputs;
            let [.., volume, reserve_before] = inputs;
            let inputs = Calculation {
                costs,
                late_costs,
                borne,
                commission,
                support,
                volume,
                reserve_before,
                ..Calculation::default()
            };
            let c = inputs.calculate();
            let found = (c.founders, c.reserve, c.reserve_target, c.needed, c.rate);
            assert_eq!(found, expected, "{name}");
        }
    }
}
