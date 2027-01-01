//! The costs module: usage metering and the cost ledger, the two parts of
//! the plan's "Cost transparency".
//!
//! # Metering
//!
//! Sources of cost publish [`ws_core::UsageRecorded`] through the outbox:
//! today the hub's storage provider, with the bytes it stores and serves,
//! and later the media pipeline, with its transcoding time. The module
//! adds each event to its totals per account and UTC day, and to the
//! platform's totals per day, once per event id. It stores totals only,
//! and never who viewed what. It depends on no other module crate and
//! reads no other module's tables.
//!
//! # Ledger
//!
//! What the platform paid, as entries with a month, a [`Category`], an
//! amount in minor units of the ledger's one [`Currency`] and a [`Source`].
//! Entries arrive through a [`CostSource`]; the first is the operator's
//! file of manual entries, [`ManualFile`], which `ws-api --enter-costs`
//! takes in with [`take_in`]. An entry never changes: a later entry
//! corrects it. The hub calls [`close_month`] every minute, which stores
//! the number of accounts once for the month that just ended. The module
//! docs of `ledger` hold the rules.
//!
//! # Commission
//!
//! The hub calls [`settle_payments`] every minute too, if it takes payments.
//! It stores what the public may know of the payments of each month, and once
//! a quarter the commission rate, which [`StoredRate`] answers to the
//! payments module. The module docs of `commission` hold the rules.
//!
//! # Routes
//!
//! | Route | What it does |
//! |---|---|
//! | `GET /costs/usage` | The caller's own usage per day, newest first |
//! | `GET /costs/months` | The platform's costs per finished month, for everyone |
//! | `POST /costs/entries` | A staff member with `enter_costs` takes in cost entries |
//! | `GET /costs/entries` | A staff member with `enter_costs` lists the entries of a month |
//!
//! The usage route is signed and answers about the caller only: it takes no
//! account id, so no account can read another's usage. Every answer
//! carries `Cache-Control: no-store`. It serves only finished UTC days,
//! by the hub's system time ([`Clock`]): the totals of a day that is not
//! over yet grow with each metering step, and a caller that polled them
//! would see when its objects were read, to the interval. The account
//! export leaves out the current day for the same reason. A finished day
//! can still grow: usage metered for it arrives with the next metering
//! step and its delivery, later after a failed step or a downtime.
//!
//! # Units
//!
//! Stored bytes are byte-seconds per day; served bytes are bytes;
//! transcoding is milliseconds. See [`ws_core::UsageKind`] and the README.
//!
//! # Events
//!
//! The module subscribes to `usage.recorded` and to
//! `identity.account_deleted`, and publishes nothing. The store's module
//! docs give the transaction of each handler. [`platform_totals`] reads
//! the platform totals, which name no account and stay after a deletion.
//!
//! # Tests
//!
//! The arithmetic is tested on a model in `src/totals.rs` with proptest,
//! and the store against the same model in `src/tests.rs`. The route,
//! deletion and export are tested in `tests/`, with a stand-in verifier
//! and account standing: this crate may not depend on the identity
//! module. `bins/ws-api` tests the whole path from a download at the
//! hosted provider to the route, with real signatures.

mod clock;
mod commission;
mod error;
mod handlers;
mod ledger;
mod routes;
mod stated;
mod store;
#[cfg(test)]
mod tests;
mod text;
mod totals;

// Lets the helpers in `tests/common`, which `src/tests.rs` shares with the
// integration tests, name this crate as `ws_costs` in both places.
#[cfg(test)]
extern crate self as ws_costs;

use std::sync::Arc;

use sqlx::PgPool;
use time::Date;
use utoipa_axum::router::OpenApiRouter;
use ws_core::{
    AccountCount, AccountExport, AppState, ConnectedNodes, Migration, Module, Subscription,
    UsageKind,
};
use ws_protocol::UnixTime;

pub use clock::{Clock, ManualClock, SystemClock};
pub use commission::{Settled, StoredRate, settle_payments};
pub use error::Code;
pub use ledger::store::{Closing, TakeInError, TakenIn};
pub use ledger::{
    Category, Change, CostSource, Currency, Entry, EntryId, MAX_FILE_BYTES, ManualFile, Month,
    Note, Refusal, RefusalKind, Source, SourceFuture, Sourced,
};
pub use routes::{BODY_LIMIT_BYTES, DEFAULT_DAYS, MAX_DAYS, NO_STORE, UsageDay, UsagePage};
pub use stated::{Electricity, Hosting, Stated, UnitPrices, WholeRange};

/// The costs module.
pub struct Costs {
    clock: Arc<dyn Clock>,
}

impl Costs {
    /// The module, reading the system time from the operating system.
    pub fn new() -> Self {
        Self::with_clock(Arc::new(SystemClock))
    }

    /// The module, reading the system time from `clock`. For tests.
    pub fn with_clock(clock: Arc<dyn Clock>) -> Self {
        Self { clock }
    }
}

impl Default for Costs {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Debug for Costs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Costs").finish_non_exhaustive()
    }
}

impl Module for Costs {
    fn name(&self) -> &'static str {
        "costs"
    }

    fn migrations(&self) -> Vec<Migration> {
        vec![
            Migration::new(
                1,
                "usage totals",
                include_str!("../migrations/0001_usage.sql"),
            ),
            Migration::new(
                2,
                "cost ledger",
                include_str!("../migrations/0002_ledger.sql"),
            ),
            Migration::new(
                3,
                "commission",
                include_str!("../migrations/0003_commission.sql"),
            ),
            Migration::new(
                4,
                "accounts with a node",
                include_str!("../migrations/0004_nodes.sql"),
            ),
        ]
    }

    fn routes(&self) -> OpenApiRouter<AppState> {
        routes::router(Arc::clone(&self.clock))
    }

    fn subscriptions(&self) -> Vec<Subscription> {
        vec![handlers::record_usage(), handlers::erase_on_deletion()]
    }

    fn account_export(&self) -> Option<Arc<dyn AccountExport>> {
        Some(Arc::new(handlers::CostsExport {
            clock: Arc::clone(&self.clock),
        }))
    }
}

/// The platform's totals of every day from `from` to `to`, both included,
/// as `(day, kind, amount)` in day and kind order. They name no account.
/// The cost page will read them.
///
/// # Errors
///
/// The database error, if the read fails.
pub async fn platform_totals(
    pool: &PgPool,
    from: Date,
    to: Date,
) -> Result<Vec<(Date, UsageKind, u128)>, sqlx::Error> {
    store::platform_days(pool, from, to)
        .await
        .map_err(sqlx::Error::from)
}

/// Takes in the entries of `source`, all of them or none: the ledger keeps
/// an entry it holds already with the same values, and refuses the whole
/// source if one entry breaks a rule. Two take-ins at once run one after
/// the other. The new entries are entered on the UTC day by the database's
/// clock, or on the latest day the ledger holds if that is later; the
/// caller's clock plays no part.
///
/// # Errors
///
/// [`TakeInError::Refused`] with every entry the ledger refuses and why,
/// each naming its place in the source; or the database error.
pub async fn take_in(pool: &PgPool, source: &dyn CostSource) -> Result<TakenIn, TakeInError> {
    ledger::store::take_in(pool, source).await
}

/// Stores the number of accounts, as `counter` reads it now, and how many of
/// them have one of `nodes` connected, for the month before the month of
/// `now`, unless that month has them. The hub calls it every minute; the
/// first call after a month ends closes it.
///
/// # Errors
///
/// The database error, if the count or the write fails.
pub async fn close_month(
    pool: &PgPool,
    counter: &dyn AccountCount,
    nodes: &dyn ConnectedNodes,
    now: UnixTime,
) -> Result<Closing, sqlx::Error> {
    ledger::store::close_month(pool, counter, nodes, ws_core::day_of(now))
        .await
        .map_err(sqlx::Error::from)
}
