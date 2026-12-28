//! The messaging module: MLS key packages, the order of what each group
//! receives, and the queue of each device.
//!
//! A device publishes key packages, and the hub hands one per device of an
//! account to a fetcher. A device creates a group and changes it by commits.
//! The hub checks each, orders them with the messages that devices send, and
//! puts them into the queues of the devices, which read and acknowledge them.
//! These are build steps 3 and 5 of the messaging protocol (section 19 of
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
mod export;
mod founder;
mod group_routes;
mod groups;
mod lost;
mod messages;
mod queues;
mod replacements;
mod routes;
mod store;
mod threads;

use std::sync::Arc;
use std::time::Duration;

use utoipa_axum::router::OpenApiRouter;
use ws_core::{
    AccountDeleted, AccountExport, AccountSuspended, AppState, CancellationToken, Delivery,
    DeviceRevoked, Event, MemberChanged, Migration, Module, Subscription, Task, TaskExit,
    ThreadPeopleChanged, parse_hex,
};

pub use error::Code;
pub use group_routes::GROUP_BODY_LIMIT;
pub use groups::ConversationRecords;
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
            Migration::new(
                3,
                "revoked devices",
                include_str!("../migrations/0003_revoked_devices.sql"),
            ),
            Migration::new(4, "trees", include_str!("../migrations/0004_trees.sql")),
            Migration::new(5, "leaving", include_str!("../migrations/0005_leaving.sql")),
            Migration::new(
                6,
                "messages",
                include_str!("../migrations/0006_messages.sql"),
            ),
            Migration::new(
                7,
                "message tags",
                include_str!("../migrations/0007_message_tags.sql"),
            ),
            Migration::new(8, "fetches", include_str!("../migrations/0008_fetches.sql")),
            Migration::new(9, "founder", include_str!("../migrations/0009_founder.sql")),
            Migration::new(
                10,
                "invited",
                include_str!("../migrations/0010_invited.sql"),
            ),
            Migration::new(
                11,
                "group room",
                include_str!("../migrations/0011_group_room.sql"),
            ),
            Migration::new(
                12,
                "threads",
                include_str!("../migrations/0012_threads.sql"),
            ),
            Migration::new(13, "lost", include_str!("../migrations/0013_lost.sql")),
            Migration::new(
                14,
                "replacements",
                include_str!("../migrations/0014_replacements.sql"),
            ),
            Migration::new(
                15,
                "followed",
                include_str!("../migrations/0015_followed.sql"),
            ),
        ]
    }

    fn routes(&self) -> OpenApiRouter<AppState> {
        routes::router()
    }

    fn subscriptions(&self) -> Vec<Subscription> {
        vec![
            erase_on_deletion(),
            end_on_revocation(),
            settle_on_change(),
            settle_after::<MemberChanged>("settle_threads_of_a_member"),
            settle_after::<AccountSuspended>("settle_threads_after_a_closing"),
        ]
    }

    fn account_export(&self) -> Option<Arc<dyn AccountExport>> {
        Some(Arc::new(export::MessagingExport))
    }

    fn tasks(&self) -> Vec<Task> {
        vec![
            Task::new("expire_entries", expire_entries),
            Task::every("settle_threads", EXPIRY_INTERVAL, |state| async move {
                settle_threads_now(&state).await
            }),
        ]
    }
}

/// How often the worker looks for entries that waited too long. An hour is
/// short beside the 30 days they wait.
const EXPIRY_INTERVAL: Duration = Duration::from_secs(3600);

/// One round of the task: removes every queue entry that waited 30 days by
/// the hub clock, and the counts of fetches of past days. The worker runs it
/// every hour.
///
/// # Errors
///
/// A description fit for a log, which names no account and no group.
pub async fn expire_entries_now(state: &AppState) -> Result<(), String> {
    let expired = queues::expire(state).await;
    expired.map_err(|failure| failure.loggable())
}

/// One round of the task that takes out of every thread whoever belongs to it
/// no more, also when no event told of it. The worker runs it every hour.
///
/// # Errors
///
/// A description fit for a log, which names no account and no group.
pub async fn settle_threads_now(state: &AppState) -> Result<(), String> {
    let settled = threads::settle_all(state).await;
    settled.map_err(|failure| failure.loggable())
}

async fn expire_entries(state: AppState, shutdown: CancellationToken) -> TaskExit {
    loop {
        let round = async {
            if let Err(why) = expire_entries_now(&state).await {
                tracing::warn!(why, "messaging: removing expired entries failed");
            }
            tokio::time::sleep(EXPIRY_INTERVAL).await;
        };
        tokio::select! {
            () = shutdown.cancelled() => return TaskExit::ShutDown,
            () = round => {}
        }
    }
}

/// Removes the deleted account's key packages and queues, takes it off its
/// groups and tells their members. The name is from when there were only key
/// packages. Stored deliveries carry it, so it stays.
fn erase_on_deletion() -> Subscription {
    Subscription::new(
        "erase_messaging_key_packages",
        |state: AppState, delivery: Delivery<AccountDeleted>| async move {
            let account = delivery
                .event
                .account_id()
                .ok_or("the deletion event names no account")?;
            store::erase_account(state.pool(), &account).await?;
            let ended = groups::end_delivery(&state, &account, None).await;
            ended.map_err(|failure| failure.loggable().into())
        },
    )
}

/// Settles the threads of each account that an event names.
fn settle_after<E: Event>(handler: &'static str) -> Subscription {
    Subscription::new(
        handler,
        |state: AppState, delivery: Delivery<E>| async move {
            for account in delivery.event.accounts() {
                let settled = threads::settle_of(&state, &account).await;
                settled.map_err(|failure| failure.loggable())?;
            }
            Ok(())
        },
    )
}

/// Settles the thread of a request whose people changed.
fn settle_on_change() -> Subscription {
    Subscription::new(
        "settle_thread",
        |state: AppState, delivery: Delivery<ThreadPeopleChanged>| async move {
            let request = parse_hex(delivery.event.request.as_bytes());
            let request = request.ok_or("the event names no request")?;
            let settled = threads::settle_request(&state, &request).await;
            settled.map_err(|failure| failure.loggable().into())
        },
    )
}

/// Tells the members of its groups of a revoked device and removes its
/// queue.
fn end_on_revocation() -> Subscription {
    Subscription::new(
        "end_messaging_delivery",
        |state: AppState, delivery: Delivery<DeviceRevoked>| async move {
            let ids = delivery.event.ids();
            let (account, device) = ids.ok_or("the revocation event names no device")?;
            let ended = groups::end_delivery(&state, &account, Some(&device)).await;
            ended.map_err(|failure| failure.loggable().into())
        },
    )
}
