//! Money types: amounts in minor units with an ISO 4217 currency,
//! a commission rate in basis points, and opaque provider object ids.

use std::fmt;

/// An ISO 4217 currency code. All four have 2 minor digits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(
    any(test, feature = "testing"),
    derive(serde::Serialize, serde::Deserialize)
)]
pub enum Currency {
    /// Euro.
    Eur,
    /// US dollar.
    Usd,
    /// British pound.
    Gbp,
    /// Swiss franc.
    Chf,
}

impl Currency {
    /// The three-letter ISO 4217 code.
    pub const fn code(self) -> &'static str {
        match self {
            Self::Eur => "EUR",
            Self::Usd => "USD",
            Self::Gbp => "GBP",
            Self::Chf => "CHF",
        }
    }
    /// The number of minor digits. All four have 2.
    pub const fn minor_digits(self) -> u8 {
        2
    }
    /// The currency with this ISO 4217 code, or `None`.
    pub fn from_code(code: &str) -> Option<Self> {
        match code {
            "EUR" => Some(Self::Eur),
            "USD" => Some(Self::Usd),
            "GBP" => Some(Self::Gbp),
            "CHF" => Some(Self::Chf),
            _ => None,
        }
    }
}

impl fmt::Display for Currency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

/// An amount of money in whole minor units (cents) with its currency.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(
    any(test, feature = "testing"),
    derive(serde::Serialize, serde::Deserialize)
)]
pub struct Money {
    amount: u64,
    currency: Currency,
}

impl Money {
    /// Creates an amount in `currency`.
    pub const fn new(amount: u64, currency: Currency) -> Self {
        Self { amount, currency }
    }
    /// The amount in minor units.
    pub const fn amount(self) -> u64 {
        self.amount
    }
    /// The currency.
    pub const fn currency(self) -> Currency {
        self.currency
    }
    /// Adds two amounts. Returns `None` on overflow or currency mismatch.
    pub fn checked_add(self, other: Self) -> Option<Self> {
        let amount = self.amount.checked_add(other.amount)?;
        (self.currency == other.currency).then_some(Self { amount, ..self })
    }
    /// Subtracts. Returns `None` on underflow or currency mismatch.
    pub fn checked_sub(self, other: Self) -> Option<Self> {
        let amount = self.amount.checked_sub(other.amount)?;
        (self.currency == other.currency).then_some(Self { amount, ..self })
    }
}

impl fmt::Display for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.amount, self.currency)
    }
}

/// A commission rate in basis points (hundredths of a percent).
/// 0 = no commission, 10 000 = 100%. Values above 10 000 are refused.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct BasisPoints(u16);

impl BasisPoints {
    /// Zero: no commission.
    pub const ZERO: Self = Self(0);
    /// 10 000 basis points: 100%.
    pub const FULL: Self = Self(10_000);
    /// Creates a rate. Returns `None` when `value` exceeds 10 000.
    pub const fn new(value: u16) -> Option<Self> {
        if value > 10_000 {
            None
        } else {
            Some(Self(value))
        }
    }
    /// The number of basis points.
    pub const fn value(self) -> u16 {
        self.0
    }
    /// Splits `amount` into (commission, remainder). Commission is
    /// `floor(amount * rate / 10 000)`. The two always sum to `amount`.
    pub fn split(self, amount: u64) -> (u64, u64) {
        // u64 * u16 fits u128 (at most u64::MAX * 10 000); dividing by
        // 10 000 gives at most u64::MAX; and commission <= amount.
        let product = (amount as u128).wrapping_mul(self.0 as u128);
        let quotient = product / 10_000;
        let c = u64::try_from(quotient).unwrap_or(amount);
        (c, amount.wrapping_sub(c))
    }
}

impl fmt::Display for BasisPoints {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} bp", self.0)
    }
}

macro_rules! provider_id {
    ($($(#[$doc:meta])* $name:ident,)*) => { $(
        $(#[$doc])* #[derive(Debug, Clone, PartialEq, Eq, Hash)]
        #[cfg_attr(any(test, feature = "testing"), derive(serde::Serialize, serde::Deserialize))]
        pub struct $name(String);
        impl $name {
            /// Wraps a provider id.
            pub fn new(id: String) -> Self { Self(id) }
            /// The id as a string.
            pub fn as_str(&self) -> &str { &self.0 }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { self.0.fmt(f) }
        }
    )* };
}

provider_id! {
    /// A connected account at the payment provider.
    ConnectedAccountId,
    /// A Checkout session.
    CheckoutId,
    /// What a person pays again each month.
    SubscriptionId,
    /// A charge.
    ChargeId,
    /// A balance transaction.
    BalanceTransactionId,
    /// A transfer to a connected account.
    TransferId,
    /// A reversal of a transfer.
    TransferReversalId,
    /// A refund of a charge.
    RefundId,
    /// A dispute on a charge.
    DisputeId,
    /// A payout from a balance to its owner's bank.
    PayoutId,
    /// A webhook event from the provider.
    WebhookEventId,
}

/// Why a call to the payment provider failed.
///
/// The strings are for the hub's logs only and are never shown to a person.
/// `Display` prints them, so its text is for logs too.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderError {
    /// The call may or may not have taken effect. A repeat under the same
    /// idempotency key is safe, but the provider can keep this error under
    /// the key and answer it again: then look for the object, and use a new
    /// key once it is certain that nothing was made.
    Transient(String),
    /// The provider refused the call, which had no effect. A retry helps only
    /// once the cause is gone, and under a new idempotency key: the old one
    /// answers the refusal again.
    Refused(String),
    /// The idempotency key was used with different parameters.
    IdempotencyConflict,
    /// The object was not found at the provider.
    NotFound,
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transient(m) => write!(f, "transient: {m}"),
            Self::Refused(m) => write!(f, "refused: {m}"),
            Self::IdempotencyConflict => f.write_str("idempotency conflict"),
            Self::NotFound => f.write_str("not found"),
        }
    }
}

impl std::error::Error for ProviderError {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn currency_round_trips_through_its_code() {
        for c in [Currency::Eur, Currency::Usd, Currency::Gbp, Currency::Chf] {
            assert_eq!(Currency::from_code(c.code()), Some(c));
        }
        assert_eq!(Currency::from_code("JPY"), None);
    }

    #[test]
    fn basis_points_refuses_above_ten_thousand() {
        assert!(BasisPoints::new(10_000).is_some());
        assert!(BasisPoints::new(10_001).is_none());
        assert_eq!(BasisPoints::ZERO.value(), 0);
        assert_eq!(BasisPoints::FULL.value(), 10_000);
    }

    #[test]
    fn the_commission_is_rounded_down_and_the_rest_goes_to_the_recipient() {
        for rate in [0, 1, 1000, 3333, 5000, 9999, 10_000] {
            for amount in [0, 1, 7, 9, 10, 999, 1000, 10_000, u64::MAX] {
                let label = format!("{amount} at {rate} bp");
                let (commission, rest) = BasisPoints::new(rate).unwrap().split(amount);
                assert_eq!(commission.checked_add(rest), Some(amount), "{label}");
                let exact = u128::from(amount) * u128::from(rate);
                let charged = u128::from(commission) * 10_000;
                assert!(charged <= exact, "{label}: more than the rate");
                assert!(exact < charged + 10_000, "{label}: a unit too few");
            }
        }
    }

    #[test]
    fn money_checked_arithmetic() {
        let a = Money::new(100, Currency::Eur);
        let b = Money::new(50, Currency::Eur);
        let c = Money::new(50, Currency::Usd);
        assert_eq!(a.checked_add(b), Some(Money::new(150, Currency::Eur)));
        assert_eq!(a.checked_sub(b), Some(Money::new(50, Currency::Eur)));
        assert_eq!(b.checked_sub(a), None);
        assert_eq!(a.checked_add(c), None);
        assert_eq!(a.checked_sub(c), None);
    }
}
