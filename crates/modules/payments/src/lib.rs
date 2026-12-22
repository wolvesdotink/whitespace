//! The payments module: the record of money, in the Postgres schema
//! `payments`.
//!
//! [`open_payment`] stores a payment before the supporter pays, [`apply`]
//! brings it to what the provider says of one of its objects, and two more
//! functions enter what moves the platform's balance beside the payments.
//! Nothing calls the provider yet and there is no route: see the README.

// Bytes from strangers reach this crate. In code outside tests, no index,
// slice, arithmetic, cast or call in the lists of clippy.toml may panic or
// wrap: use get, checked_*, try_from and iterators. See docs/engineering.md,
// "Types that refuse wrong states".
#![cfg_attr(
    not(test),
    warn(
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::string_slice,
        clippy::disallowed_methods,
        clippy::disallowed_macros
    )
)]

mod book;
mod store;
mod words;

use ws_core::{Migration, Module};

pub use book::INTENT_METADATA;
pub use store::{
    Error, Outcome, Recipient, Seen, apply, apply_balance_transaction, apply_platform_payout,
    open_payment,
};

/// The payments module.
#[derive(Default)]
pub struct Payments;

impl Payments {
    /// The module.
    pub fn new() -> Self {
        Self
    }
}

impl Module for Payments {
    fn name(&self) -> &'static str {
        "payments"
    }

    fn migrations(&self) -> Vec<Migration> {
        vec![Migration::new(
            1,
            "ledger",
            include_str!("../migrations/0001_ledger.sql"),
        )]
    }
}
