//! The messaging module: MLS key packages, the order of what each group
//! receives, and the queue of each device.
//!
//! A device publishes key packages, and the hub hands one per device of an
//! account to a fetcher. A device creates a group and changes it by commits.
//! The hub checks each, orders them, and puts them into the queues of the
//! devices, which read and acknowledge them. These are build step 3 and a
//! part of build step 5 of the messaging protocol (section 19 of
//! `docs/protocol/messaging.md`). The README lists the routes, the codes,
//! the lock order and the decisions.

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
mod group_routes;
mod groups;
mod queues;
mod routes;
mod store;

use utoipa_axum::router::OpenApiRouter;
use ws_core::{AccountDeleted, AppState, Delivery, Migration, Module, Subscription};

pub use error::Code;
pub use store::{
    MAX_DEVICES_PER_ACCOUNT, MAX_KEY_PACKAGE_SIZE, MAX_PACKAGES_PER_DEVICE,
    MAX_PACKAGES_PER_REQUEST,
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
        vec![
            Migration::new(
                1,
                "key packages",
                include_str!("../migrations/0001_key_packages.sql"),
            ),
            Migration::new(
                2,
                "groups and queues",
                include_str!("../migrations/0002_groups_and_queues.sql"),
            ),
        ]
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
