//! The profiles module: the public face of an account.
//!
//! An account has at most one profile: a handle, a display name, an optional
//! bio, optional links and an optional title. The module knows an account only by the [`AccountId`]
//! that a [`ws_core::SignedRequest`] hands it. It reads no other module's
//! tables and depends on no other module crate.
//!
//! [`AccountId`]: ws_protocol::AccountId
//!
//! # Routes
//!
//! | Route | Signed | What it does |
//! |---|---|---|
//! | `PUT /profiles/me` | yes | Creates or changes the caller's profile |
//! | `GET /profiles/me` | yes | The caller's profile, with what only the caller sees |
//! | `DELETE /profiles/me` | yes | Deletes the caller's profile and holds its handle |
//! | `GET /profiles/{handle}` | no | A profile by handle, in any case |
//! | `GET /profiles/by-account/{account}` | no | A profile by account id, 32 lowercase hex digits |
//! | `GET /profiles/by-account` | no | The profiles of up to 32 accounts |
//! | `GET /profiles/search` | no | Profiles whose handle or display name matches a query |
//!
//! The account of a signed route is always the one that signed it. No body
//! or path names it. The fields and their rules are in [`fields`].
//!
//! # Answers
//!
//! Every refusal is an RFC 9457 problem with a `code` member, see
//! [`Code`]. A refusal of one field also has a `pointer` member, the JSON
//! Pointer to it: `/handle`, `/display_name`, `/bio`, `/links`, `/title`
//! or `/legal_notice`.
//!
//! | Code | Status |
//! |---|---|
//! | `malformed`, `query_too_short`, `invalid_sort`, `invalid_cursor`, `invalid_limit` | 400 |
//! | `too_short`, `too_long`, `invalid_characters`, `check_mark`, `invalid_format`, `too_many_line_breaks`, `cluster_too_long`, `handle_reserved` | 422 |
//! | `handle_taken`, `handle_held`, `handle_change_too_soon`, `handle_removed`, `value_removed` | 409 |
//! | `profile_not_found` | 404 |
//! | `account_deleted` | 410 |
//!
//! `handle_change_too_soon` comes with `Retry-After`, the time the handle
//! can change again as an HTTP-date. `GET /profiles/me` gives the same time
//! as `next_handle_change_at`.
//!
//! # Handle changes and holds
//!
//! When an account changes its handle, or deletes its profile, the old
//! handle stays held for that account for 30 days ([`HOLD_SECS`]). Nobody
//! else can take it then, and the account can take it back. So nobody can
//! grab a handle the moment its owner renames, and impersonate them through
//! old links. After 30 days the handle is free.
//!
//! A handle change is any handle the account takes that is not its
//! profile's current handle: a new one, one of its held handles, or any
//! handle after it deleted its profile. After a change the next one is
//! possible after 14 days ([`HANDLE_CHANGE_INTERVAL_SECS`]). So one account
//! has at most four handles at a time, in use and held together, apart from
//! those a moderation decision removed. The first
//! handle an account takes is not a change, so a typo in it can be fixed at
//! once.
//!
//! A public lookup of a held handle answers 404, exactly as for a handle
//! that was never used. A redirect hint to the new handle would help old
//! links, but it would tell anyone which handles an account had before,
//! which a person who renamed may want to leave behind, and it would show
//! that a handle is held. A 404 tells nothing the profile does not already
//! show. The refusals of `PUT /profiles/me` do tell a signed caller that a
//! handle is taken, held or reserved. That cannot be avoided: the caller
//! needs to know why it cannot have the handle.
//!
//! # Removal by a moderator
//!
//! The moderation module withholds fields of a profile through
//! [`ProfileRecords`]. The record of a removal is a row with the field, the
//! value and the case id. While the profile has a removed handle, no public read shows
//! it, search included. While it has a removed display name, bio, links, title,
//! legal notice or picture, they show the handle or nothing in its place. The owner reads each with its
//! case in `removed_fields` and cannot save the value again. A reversal
//! shows each value again that the profile still has, and holds a handle it
//! no longer has for its owner for 30 days. While the owner may not know of a
//! removal ([`ws_core::ContentCases::told`]), the profile reads to them as to
//! everybody, the words of a goal as they wrote them, and saving the value again
//! gets the ordinary answer.
//!
//! # Caching
//!
//! A public read that finds a profile answers with `Cache-Control: public,
//! no-cache`: a cache may store it but must ask the hub again before each
//! use, so it never serves a profile that the hub stopped returning, for
//! example after an account deletion. Answers cached before this rule, with
//! `max-age=60`, can still be served until they expire. A public read that
//! finds no profile or gets a malformed account id answers with
//! `public, max-age=60`. The answer for a held handle is cached exactly
//! like the answer for a handle never used. Every answer to a signed route,
//! to a public read with a reading pass, and to a public read that failed
//! for a reason that may pass, carries `no-store`. So does a public 400 or
//! 404 that the module did not build itself. `Vary` names the header of the
//! reading pass on every public read.
//!
//! A path parameter that is not UTF-8 once its percent escapes are
//! decoded gets the module's own answer: `profile_not_found` for a handle,
//! exactly like a handle never used, and `malformed` for an account id.
//!
//! # Events
//!
//! Each change publishes exactly one event through the outbox, in the same
//! transaction: `profiles.profile_created`, `profiles.profile_updated` and
//! `profiles.profile_deleted`, see [`events`]. A refused or failed change
//! publishes nothing, and a request that changes nothing publishes nothing.
//! A payload names the account, the fields that changed and the current
//! handle if the public routes show it, never a handle the account gave up. The deletion event names no
//! handle.
//! The module subscribes to no event: the identity module publishes none
//! yet, not even for a deleted account.
//!
//! # Counts
//!
//! A profile has no follower, following, like or post count. No table,
//! type, event or response of this module has one, and a test checks the
//! names. Counts are visible only to the account they belong to, and they
//! belong to other modules.
//!
//! # Privacy
//!
//! The module stores nothing about who reads a profile. A public read is a
//! query by handle or account and nothing else.
//!
//! # Concurrency and time
//!
//! Every writing transaction runs at `READ COMMITTED` and takes its locks
//! in one order: the account's standing in the identity module, the
//! account's row, an advisory lock for each handle it
//! creates, releases or deletes, those handles' rows, and last the clock
//! row. Only then does it sample the system time, once, and it makes every
//! time decision and builds its answer with that reading. The store's
//! module docs give the reasons. The module clock is the larger of the system time
//! and the largest value it stored, so it never goes back. The system time
//! comes from a [`Clock`], which tests replace with a [`ManualClock`].
//!
//! # Account deletion and export
//!
//! Every write locks the account's standing through
//! [`ws_core::AccountStanding`] first and refuses a deleted account with
//! 410 `account_deleted`. The public reads find nothing for a deleted
//! account, from the moment the hub accepted the deletion. The handler of
//! [`ws_core::AccountDeleted`] removes the profile and the account's row,
//! and keeps each of its handles as a hold for no account until the hold
//! ends: at most 30 days. The module's section of the account export holds
//! the profile, the last handle change, the held handles and what decisions
//! removed.
//!
//! # Tests
//!
//! The tests of races live in the crate's own unit test target, in
//! `src/tests`. There the module `hooks` adds named points at which a test
//! can hold an operation, so that the tests fix the order of events instead
//! of relying on the order of Postgres lock waiters. The hooks exist only
//! under `cfg(test)`. The tests of the routes live in `tests/`. Both share
//! the helpers in `tests/common`, which use a stand-in verifier of signed
//! requests: this crate may not depend on the identity module. The tests
//! in `bins/ws-api` run the routes with the real verifier.

mod clock;
mod env;
mod error;
pub mod events;
mod export;
pub mod fields;
mod hooks;
mod http_date;
mod reserved;
mod routes;
mod store;
#[cfg(test)]
mod tests;
mod text;

// Lets the helpers in `tests/common`, which `src/tests` shares with the
// integration tests, name this crate as `ws_profiles` in both places.
#[cfg(test)]
extern crate self as ws_profiles;

use std::sync::Arc;

use utoipa_axum::router::OpenApiRouter;
use ws_core::{AccountExport, AppState, Migration, Module, Subscription};

use crate::env::Env;

pub use clock::{Clock, ManualClock, SystemClock};
pub use error::Code;
pub use reserved::RESERVED_HANDLES;
pub use routes::{
    BODY_LIMIT_BYTES, HeldHandleView, NO_STORE, OwnProfileView, PROFILE_CACHE, PUBLIC_CACHE,
    ProfileInput, ProfileView, RemovedFieldView, SearchPage,
};
pub use store::{HANDLE_CHANGE_INTERVAL_SECS, HOLD_SECS, Holder, ProfileRecords, holder};

/// The profiles module.
pub struct Profiles {
    env: Env,
}

impl Profiles {
    /// The module, reading the system time from the operating system.
    pub fn new() -> Self {
        Self::with_clock(Arc::new(SystemClock))
    }

    /// The module, reading the system time from `clock`. For tests.
    pub fn with_clock(clock: Arc<dyn Clock>) -> Self {
        Self {
            env: Env::new(clock),
        }
    }

    /// The same module, pausing at the points `hooks` asks for. Only in
    /// this crate's unit tests.
    #[cfg(test)]
    pub(crate) fn with_hooks(mut self, hooks: Arc<dyn hooks::Hooks>) -> Self {
        self.env = self.env.with_hooks(hooks);
        self
    }
}

impl Default for Profiles {
    fn default() -> Self {
        Self::new()
    }
}

impl Module for Profiles {
    fn name(&self) -> &'static str {
        "profiles"
    }

    fn migrations(&self) -> Vec<Migration> {
        vec![
            Migration::new(
                1,
                "profiles, handles and holds",
                include_str!("../migrations/0001_profiles.sql"),
            ),
            Migration::new(
                2,
                "holds of deleted accounts",
                include_str!("../migrations/0002_deletion.sql"),
            ),
            Migration::new(
                3,
                "indexes for profile search",
                include_str!("../migrations/0003_search.sql"),
            ),
            Migration::new(
                4,
                "handles a decision removed",
                include_str!("../migrations/0004_removed.sql"),
            ),
            Migration::new(
                5,
                "values a decision removed",
                include_str!("../migrations/0005_removed_values.sql"),
            ),
            Migration::new(
                6,
                "the words of a goal",
                include_str!("../migrations/0006_goal.sql"),
            ),
            Migration::new(
                7,
                "the links of a profile",
                include_str!("../migrations/0007_links.sql"),
            ),
            Migration::new(
                8,
                "the title of a person",
                include_str!("../migrations/0008_title.sql"),
            ),
            Migration::new(
                9,
                "the legal notice of a person",
                include_str!("../migrations/0009_legal_notice.sql"),
            ),
        ]
    }

    fn routes(&self) -> OpenApiRouter<AppState> {
        routes::router(self.env.clone())
    }

    fn subscriptions(&self) -> Vec<Subscription> {
        vec![export::erase_on_deletion(self.env.clone())]
    }

    fn account_export(&self) -> Option<Arc<dyn AccountExport>> {
        Some(Arc::new(export::ProfilesExport))
    }
}
