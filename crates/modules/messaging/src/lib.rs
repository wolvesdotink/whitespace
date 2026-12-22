//! The messaging module: MLS key packages on the hub.
//!
//! The hub stores MLS key packages a device publishes, hands one per
//! device of a target account to a fetcher, and deletes them when the
//! device or its account asks. This is build step 3 of the messaging
//! protocol (section 19 of `docs/protocol/messaging.md`).
//!
//! The module depends on [`ws_mls`] for key package verification. It
//! depends on no other module crate and reads no other module's tables.
//! It asks whether an account was deleted through [`AccountStanding`] of
//! ws-core, whether a block stands through [`BlockCheck`], and reads the
//! device key record through [`KeyDirectory`].
//!
//! [`AccountStanding`]: ws_core::AccountStanding
//! [`BlockCheck`]: ws_core::BlockCheck
//! [`KeyDirectory`]: ws_core::KeyDirectory
//!
//! # Routes
//!
//! Every route is signed. Every answer carries `Cache-Control: no-store`.
//!
//! | Route | What it does |
//! |---|---|
//! | `POST /messaging/key-packages` | Publish a batch of key packages for the calling device |
//! | `GET /messaging/key-packages/{account}` | Fetch one key package per device of the target |
//! | `GET /messaging/key-packages` | The caller's stock: how many packages each device has |
//! | `DELETE /messaging/key-packages` | Delete the calling device's packages |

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

mod error;
mod routes;
/// Key package storage. Public for integration tests.
pub mod store;

use utoipa_axum::router::OpenApiRouter;
use ws_core::{AccountDeleted, AppState, Delivery, Migration, Module, Subscription};

pub use error::Code;
pub use store::{
    MAX_DEVICES_PER_ACCOUNT, MAX_KEY_PACKAGE_SIZE, MAX_PACKAGES_PER_DEVICE,
    MAX_PACKAGES_PER_REQUEST, remove_expired,
};

/// The messaging module.
#[derive(Default)]
pub struct Messaging;

impl Messaging {
    /// The module.
    pub fn new() -> Self {
        Self
    }
}

impl Module for Messaging {
    fn name(&self) -> &'static str {
        "messaging"
    }

    fn migrations(&self) -> Vec<Migration> {
        vec![Migration::new(
            1,
            "key packages",
            include_str!("../migrations/0001_key_packages.sql"),
        )]
    }

    fn routes(&self) -> OpenApiRouter<AppState> {
        routes::router()
    }

    fn subscriptions(&self) -> Vec<Subscription> {
        vec![erase_on_deletion()]
    }
}

/// Removes the deleted account's key packages.
fn erase_on_deletion() -> Subscription {
    Subscription::new(
        "erase_messaging_key_packages",
        |state: AppState, delivery: Delivery<AccountDeleted>| async move {
            let account = delivery
                .event
                .account_id()
                .ok_or("the deletion event names no account")?;
            let mut conn = state.pool().acquire().await?;
            store::erase_account(&mut conn, &account).await?;
            Ok(())
        },
    )
}
