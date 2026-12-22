//! Money types for the payment traits: amounts in minor units with an ISO
//! 4217 currency, a commission rate in basis points, and opaque provider
//! object ids.

use std::fmt;

/// An ISO 4217 currency code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Currency {
    /// Euro, 2 minor digits.
    Eur,
    /// US dollar, 2 minor digits.
    Usd,
    /// British pound, 2 minor digits.
    Gbp,
    /// Swiss franc, 2 minor digits.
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

    /// The number of minor digits (cents). All four have 2.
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
/// The amount is never negative.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Money {
    /// The amount in minor units.
    amount: u64,
    /// The currency.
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

    /// Zero in `currency`.
    pub const fn zero(currency: Currency) -> Self {
        Self {
            amount: 0,
            currency,
        }
    }

    /// Adds two amounts in the same currency.
    /// Returns `None` on overflow or currency mismatch.
    pub const fn checked_add(self, other: Self) -> Option<Self> {
        if self.currency as u8 != other.currency as u8 {
            return None;
        }
        match self.amount.checked_add(other.amount) {
            Some(sum) => Some(Self {
                amount: sum,
                currency: self.currency,
            }),
            None => None,
        }
    }

    /// Subtracts `other` from `self`.
    /// Returns `None` on underflow or currency mismatch.
    pub const fn checked_sub(self, other: Self) -> Option<Self> {
        if self.currency as u8 != other.currency as u8 {
            return None;
        }
        match self.amount.checked_sub(other.amount) {
            Some(diff) => Some(Self {
                amount: diff,
                currency: self.currency,
            }),
            None => None,
        }
    }
}

impl fmt::Display for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.amount, self.currency)
    }
}

/// A commission rate in basis points (hundredths of a percent).
/// 0 means no commission, 10 000 means 100%. Values above 10 000 are
/// refused at construction.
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

    /// Splits `amount` into commission and remainder.
    ///
    /// Commission is `floor(amount * rate / 10 000)`. The remainder is
    /// `amount - commission`. The two always sum to `amount`.
    #[cfg_attr(
        not(test),
        expect(
            clippy::arithmetic_side_effects,
            clippy::cast_possible_truncation,
            reason = "u64 * u16 fits u128; quotient <= dividend; remainder >= 0"
        )
    )]
    pub const fn split(self, amount: u64) -> (u64, u64) {
        let commission = (amount as u128 * self.0 as u128 / 10_000) as u64;
        (commission, amount - commission)
    }
}

impl fmt::Display for BasisPoints {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} bp", self.0)
    }
}

macro_rules! provider_id {
    ($($(#[$doc:meta])* $name:ident,)*) => {
        $(
            $(#[$doc])*
            #[derive(Debug, Clone, PartialEq, Eq, Hash)]
            pub struct $name(String);

            impl $name {
                /// Wraps a provider id.
                pub fn new(id: String) -> Self {
                    Self(id)
                }

                /// The id as a string.
                pub fn as_str(&self) -> &str {
                    &self.0
                }
            }

            impl fmt::Display for $name {
                fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                    f.write_str(&self.0)
                }
            }
        )*
    };
}

provider_id! {
    /// A connected account at the payment provider.
    ConnectedAccountId,
    /// A Checkout session.
    CheckoutId,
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
    /// A payout from the platform's balance.
    PayoutId,
}

/// Why a call to the payment provider failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProviderError {
    /// A retry may succeed: a network timeout, a rate limit or a
    /// server error at the provider.
    Transient(String),
    /// The provider refused permanently: the account cannot receive,
    /// the amount exceeds the balance, or the operation is not allowed.
    Refused(String),
    /// The idempotency key was used with different parameters.
    IdempotencyConflict,
    /// The object was not found at the provider.
    NotFound,
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Transient(msg) => write!(f, "transient: {msg}"),
            Self::Refused(msg) => write!(f, "refused: {msg}"),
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
        for currency in [Currency::Eur, Currency::Usd, Currency::Gbp, Currency::Chf] {
            assert_eq!(Currency::from_code(currency.code()), Some(currency));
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
    fn commission_split_sums_to_the_amount() {
        let cases: &[(u16, u64, u64, u64)] = &[
            // (rate_bp, amount, expected_commission, expected_remainder)
            (1000, 1000, 100, 900),  // 10% of 10.00
            (1000, 1, 0, 1),         // 10% of 0.01: rounds down to 0
            (1000, 0, 0, 0),         // 10% of 0
            (1000, 999, 99, 900),    // 10% of 9.99: floor(999*1000/10000) = 99
            (0, 1000, 0, 1000),      // 0% rate
            (10_000, 1000, 1000, 0), // 100% rate
            (10_000, 1, 1, 0),       // 100% of 0.01
            (1000, u64::MAX, u64::MAX / 10, u64::MAX - u64::MAX / 10),
            (1, 10_000, 1, 9999), // 0.01% of 100.00
            (5000, 7, 3, 4),      // 50% of 0.07: floor(3.5) = 3
        ];
        for &(rate_bp, amount, expected_comm, expected_rem) in cases {
            let rate = BasisPoints::new(rate_bp).unwrap();
            let (commission, remainder) = rate.split(amount);
            assert_eq!(
                (commission, remainder),
                (expected_comm, expected_rem),
                "rate={rate_bp} bp, amount={amount}"
            );
            assert_eq!(
                commission + remainder,
                amount,
                "parts must sum to amount: rate={rate_bp} bp, amount={amount}"
            );
        }
    }

    #[test]
    fn money_checked_arithmetic() {
        let a = Money::new(100, Currency::Eur);
        let b = Money::new(50, Currency::Eur);
        let c = Money::new(50, Currency::Usd);

        assert_eq!(a.checked_add(b), Some(Money::new(150, Currency::Eur)));
        assert_eq!(a.checked_sub(b), Some(Money::new(50, Currency::Eur)));
        assert_eq!(b.checked_sub(a), None); // underflow
        assert_eq!(a.checked_add(c), None); // currency mismatch
        assert_eq!(a.checked_sub(c), None);
    }
}
