//! The commission rate, and the payment costs the cost page reads.

use std::any::Any;

use sqlx::PgConnection;

use crate::money::{BasisPoints, Currency};
use crate::records::LookupFuture;

/// A calendar month from 0001-01 to 9999-12.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct CalendarMonth {
    year: u16,
    month: u8,
}

impl CalendarMonth {
    /// The month, or `None` for a year outside 1 to 9999 or a month outside
    /// 1 to 12.
    pub fn new(year: u16, month: u8) -> Option<Self> {
        ((1..=9999).contains(&year) && (1..=12).contains(&month)).then_some(Self { year, month })
    }
    /// The year.
    pub const fn year(self) -> u16 {
        self.year
    }
    /// The month of the year, 1 to 12.
    pub const fn month(self) -> u8 {
        self.month
    }
}

/// The current commission rate. The costs module sets it once a quarter;
/// the payments module reads it at the time of a charge.
///
/// The method runs on the caller's connection, inside the caller's
/// transaction.
pub trait CommissionRate: Any + Send + Sync + 'static {
    /// The current rate.
    fn rate<'a>(&'a self, conn: &'a mut PgConnection) -> LookupFuture<'a, BasisPoints>;
}

/// A commission rate that does not change and reads nothing, for the first
/// quarters at the ceiling.
#[derive(Debug, Clone, Copy)]
pub struct FixedRate(BasisPoints);

impl FixedRate {
    /// A fixed rate of `rate`.
    pub const fn new(rate: BasisPoints) -> Self {
        Self(rate)
    }
}

impl CommissionRate for FixedRate {
    fn rate<'a>(&'a self, _conn: &'a mut PgConnection) -> LookupFuture<'a, BasisPoints> {
        Box::pin(async move { Ok(self.0) })
    }
}

/// The payments of one month in one currency, as the cost page needs them.
///
/// Every amount is in minor units of `currency`. An amount falls below zero
/// when the month takes back more of earlier months' payments than it adds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonthlyCosts {
    /// The month.
    pub month: CalendarMonth,
    /// The currency of the four amounts.
    pub currency: Currency,
    /// Commission earned, less commission given back.
    pub commission_earned: i64,
    /// Support given to the platform, before fees, less refunds.
    pub support_to_platform: i64,
    /// Charges that carry a commission, less what was refunded or lost.
    pub commissionable_volume: i64,
    /// Fees on support to the platform, fees kept on refunds, dispute fees
    /// and losses. A cost is positive.
    pub platform_borne_costs: i64,
}

/// What the costs module reads from the payments module, which implements
/// it. A hub without a payments module has no implementation, so its cost
/// page leaves these numbers out instead of showing zero.
///
/// The method runs on the caller's connection, inside the caller's
/// transaction.
pub trait PaymentCosts: Any + Send + Sync + 'static {
    /// The months from `first` to `last`, both included, in no particular
    /// order. A month without a payment event has no row. The implementer
    /// guarantees at most one row per month and currency.
    fn monthly_costs<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        first: CalendarMonth,
        last: CalendarMonth,
    ) -> LookupFuture<'a, Vec<MonthlyCosts>>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_month_outside_the_calendar_is_refused() {
        for (year, month, valid) in [
            (1, 1, true),
            (9999, 12, true),
            (0, 1, false),
            (10_000, 1, false),
            (2026, 0, false),
            (2026, 13, false),
        ] {
            let made = CalendarMonth::new(year, month);
            assert_eq!(made.is_some(), valid, "{year}-{month}");
        }
    }
}
