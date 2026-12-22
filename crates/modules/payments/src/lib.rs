//! The payments module: the record of money, in the Postgres schema
//! `payments`.
//!
//! [`open_payment`] stores a payment before the supporter pays, [`apply`]
//! brings it to what the provider says of one of its objects, and two more
//! functions enter what moves the platform's balance beside the payments.
//! `POST /payments/webhook` hears from the provider what changed, and a task
//! of the worker sends the transfers. See the README.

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
mod transfers;
mod webhook;
mod words;

use std::sync::Arc;

use utoipa_axum::router::OpenApiRouter;
use ws_core::{AppState, CommissionRate, Migration, Module, PaymentProvider, ProviderError, Task};

pub use book::INTENT_METADATA;
pub use store::{
    Error, Outcome, Recipient, Seen, apply, apply_balance_transaction, apply_platform_payout,
    connect_account, needs_staff, open_payment,
};
pub use transfers::transfer_step;

/// What a hub needs to take payments. The binary puts it into the
/// [`AppState`] with [`AppState::with_extension`]. Without one the hub takes
/// none: the webhook answers `payments_off` and the worker sends nothing.
///
/// No other module can name this type, so none can reach the provider.
#[derive(Clone)]
pub struct PaymentService {
    /// The payment provider.
    pub provider: Arc<dyn PaymentProvider>,
    /// What says which commission a charge carries.
    pub rates: Arc<dyn CommissionRate>,
}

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
        let transfers = include_str!("../migrations/0002_transfers.sql");
        vec![
            Migration::new(1, "ledger", include_str!("../migrations/0001_ledger.sql")),
            Migration::new(2, "transfers", transfers),
        ]
    }

    fn routes(&self) -> OpenApiRouter<AppState> {
        webhook::router()
    }

    fn tasks(&self) -> Vec<Task> {
        vec![transfers::task()]
    }
}

/// What the log says of a provider's error: its kind. The provider's text
/// can name a connected account or an amount.
pub(crate) const fn log_word(error: &ProviderError) -> &'static str {
    match error {
        ProviderError::Transient(_) => "no certain answer",
        ProviderError::Refused(_) => "refused",
        ProviderError::IdempotencyConflict => "the key stands for another call",
        ProviderError::NotFound => "not found",
    }
}
