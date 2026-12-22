//! The commission rate and the costs that money brings to the platform.
//!
//! [`CommissionRate`] carries the current rate; the costs module sets it
//! once a quarter. [`FixedRate`] holds it at a fixed number of basis
//! points, used in the first quarters at the 10 percent ceiling.
//!
//! [`PaymentCosts`] is what the costs module reads from the payments
//! module: commission earned, support to the platform, commissionable
//! volume and platform-borne costs per month and currency. Without a
//! payments module, the costs module leaves these fields out.

use std::any::Any;

use crate::money::{BasisPoints, Currency, Money};

/// The current commission rate, as a trait so the costs module can set
/// it once a quarter and the payments module can read it at the time of
/// a charge.
pub trait CommissionRate: Any + Send + Sync + 'static {
    /// The current rate in basis points. The ceiling is 10 000 (100%);
    /// the plan's ceiling is 1 000 (10%).
    fn rate(&self) -> BasisPoints;
}

/// A fixed commission rate. Used in the first quarters, where the rate
/// sits at the ceiling.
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
    /// Commission earned: the sum of `commission` ledger entries.
    pub commission_earned: Money,
    /// Support given to the platform (gross, before fees): the sum of
    /// `charge` entries credited to `support_platform`.
    pub support_to_platform: Money,
    /// Commissionable volume: the sum of charges that carry a commission.
    pub commissionable_volume: Money,
    /// Costs the platform bore: provider fees on support to the platform,
    /// fees retained on refunds, dispute fees, chargeback losses.
    pub platform_borne_costs: Money,
}

/// What the costs module reads from the payments module. Without a
/// payments module these fields do not exist: they are not zero, they
/// are absent (the costs README says "The fields are left out, not
/// served as null or zero").
pub trait PaymentCosts: Any + Send + Sync + 'static {
    /// The costs of each month that has at least one payment event, in
    /// no particular order.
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
