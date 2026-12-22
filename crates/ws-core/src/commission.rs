//! The commission rate and the costs that money brings to the platform.

use crate::money::{BasisPoints, Currency, Money};
use std::any::Any;

/// The current commission rate. The costs module sets it once a quarter;
/// the payments module reads it at the time of a charge.
pub trait CommissionRate: Any + Send + Sync + 'static {
    /// The current rate in basis points.
    fn rate(&self) -> BasisPoints;
}

/// A fixed commission rate. Used in the first quarters at the ceiling.
#[derive(Debug, Clone, Copy)]
pub struct FixedRate(BasisPoints);
impl FixedRate {
    /// A rate of `rate` basis points.
    pub const fn new(rate: BasisPoints) -> Self {
        Self(rate)
    }
}
impl CommissionRate for FixedRate {
    fn rate(&self) -> BasisPoints {
        self.0
    }
}

/// The payment costs of one month in one currency, as the costs module
/// reads them from the payments module through [`PaymentCosts`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonthlyCosts {
    /// The month as `YYYY-MM`.
    pub month: String,
    /// The currency of every amount.
    pub currency: Currency,
    /// Commission earned.
    pub commission_earned: Money,
    /// Support given to the platform (gross, before fees).
    pub support_to_platform: Money,
    /// Commissionable volume: the sum of charges that carry a commission.
    pub commissionable_volume: Money,
    /// Costs the platform bore: fees on support to the platform, fees
    /// retained on refunds, dispute fees, chargeback losses.
    pub platform_borne_costs: Money,
}

/// What the costs module reads from the payments module. Without a
/// payments module these fields are absent, not zero.
pub trait PaymentCosts: Any + Send + Sync + 'static {
    /// The costs of each month with at least one payment event.
    fn monthly_costs(&self) -> Vec<MonthlyCosts>;
}

/// The stand-in for a hub without a payments module: no payment data.
#[derive(Debug, Clone, Copy)]
pub struct NoPayments;
impl PaymentCosts for NoPayments {
    fn monthly_costs(&self) -> Vec<MonthlyCosts> {
        Vec::new()
    }
}
