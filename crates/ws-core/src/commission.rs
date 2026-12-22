//! The commission rate, and the payment totals the cost page reads.

use std::any::Any;

use sqlx::PgConnection;
use time::Date;

use crate::money::{BasisPoints, Currency};
use crate::records::LookupFuture;

/// The current commission rate. The costs module sets it once a quarter;
/// the payments module reads it at the time of a charge.
///
/// The method runs on the caller's connection, inside the caller's
/// transaction.
pub trait CommissionRate: Any + Send + Sync + 'static {
    /// The current rate.
    fn rate<'a>(&'a self, conn: &'a mut PgConnection) -> LookupFuture<'a, BasisPoints>;
}

/// A commission rate that does not change and reads nothing. For tests.
#[cfg(any(test, feature = "testing"))]
#[derive(Debug, Clone, Copy)]
pub struct FixedRate(BasisPoints);

#[cfg(any(test, feature = "testing"))]
impl FixedRate {
    /// A fixed rate of `rate`.
    pub const fn new(rate: BasisPoints) -> Self {
        Self(rate)
    }
}

#[cfg(any(test, feature = "testing"))]
impl CommissionRate for FixedRate {
    fn rate<'a>(&'a self, _conn: &'a mut PgConnection) -> LookupFuture<'a, BasisPoints> {
        Box::pin(async move { Ok(self.0) })
    }
}

/// The payments of a period, as the public cost page may show them, in minor
/// units.
///
/// An entry of the payments ledger counts on the day it was entered and never
/// changes, so what a later refund, dispute or win does counts in the period
/// it happens in, and the total of a period that is over stays. An amount
/// falls below zero when the period takes back more than it adds.
///
/// A total is `None` when a reader could work out from it what one person
/// gave or got. The implementer holds that rule, and no caller learns how many
/// people stand behind a total.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PaymentTotals {
    /// The charges that recipients got, and the commission on them.
    pub earned: Option<Earned>,
    /// Support given to the platform, before fees, less what went back.
    pub support: Option<i64>,
    /// What the platform bore itself: fees on support to it, fees kept on
    /// charges given back, dispute fees, fees of no payment, and losses. A
    /// cost is positive.
    pub borne: Option<i64>,
}

/// The charges of a period and what the platform earned on them.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Earned {
    /// The charges for anyone but the platform, whatever the rate was, less
    /// the charges given back by a refund or a lost dispute.
    pub volume: i64,
    /// Commission earned on them, less commission given back.
    pub commission: i64,
}

/// What the costs module reads from the payments module, which implements
/// it. A hub that takes no payments hands the costs module none, so its cost
/// page leaves these numbers out instead of showing zero.
///
/// The method runs on the caller's connection, inside the caller's
/// transaction.
pub trait PaymentCosts: Any + Send + Sync + 'static {
    /// The totals of the UTC days from `from` until the day before `until`.
    /// An entry in another currency than `currency` is an error.
    ///
    /// A caller that publishes a total never asks for a period that overlaps
    /// one it published that total for: the difference of the two could be
    /// one person's.
    fn totals<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        currency: Currency,
        from: Date,
        until: Date,
    ) -> LookupFuture<'a, PaymentTotals>;
}
