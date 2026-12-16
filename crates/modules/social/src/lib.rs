//! The social module: the follow graph.
//!
//! An account follows other accounts. The module keeps who follows whom
//! and the two counts of each account, and nothing about who reads what.
//! It knows an account only by the [`AccountId`] of a signed request or of
//! a path. It reads no other module's tables and depends on no other
//! module crate.
//!
//! [`AccountId`]: ws_protocol::AccountId
//!
//! # Routes
//!
//! Every route is signed, and the account that acts is always the one that
//! signed.
//!
//! | Route | What it does |
//! |---|---|
//! | `PUT /social/following/{account}` | The caller follows the account |
//! | `DELETE /social/following/{account}` | The caller stops following it |
//! | `GET /social/following/{account}` | Whether the caller follows it |
//! | `GET /social/following` | The accounts the caller follows, in pages |
//! | `GET /social/followers` | The accounts that follow the caller, in pages |
//! | `DELETE /social/followers/{account}` | The caller removes a follower |
//! | `GET /social/me` | The caller's two counts |
//!
//! # Who sees what
//!
//! Follower and following counts are visible to the account they belong
//! to and to nobody else, and so are the two lists: an account that could
//! page through another's list could count it. So every route answers
//! about the caller's own graph only. About another account X the caller
//! learns exactly two facts: whether the caller follows X, and, through
//! its own followers list, whether X follows the caller. Every answer is
//! the same whether or not an account has the id X, apart from timing.
//!
//! # Lists
//!
//! Both lists are in one stated order: newest follow first. A follow that
//! ends and begins again counts as new. There is no ranking and no
//! suggestion. A page holds at most `limit` accounts, 50 by default and
//! [`MAX_PAGE_LIMIT`] at most, and an opaque `next_cursor` leads to the
//! next page. A walk shows each account at most once, and shows every
//! follow that existed when it began and was not removed before the walk
//! reached it. The store's module docs explain why.
//!
//! A cursor is a position in the caller's own list of that kind. Any
//! well-formed cursor of the right list is accepted, also one the caller
//! made up, and it can only move the caller through its own list. A cursor
//! is refused with `invalid_cursor` only if it is malformed or belongs to
//! the other list. Clients must still treat a cursor as opaque, because
//! its format may change.
//!
//! # Answers
//!
//! Every refusal is an RFC 9457 problem with a `code` member, see
//! [`Code`]. No route takes a body.
//!
//! | Code | Status |
//! |---|---|
//! | `malformed`, `invalid_cursor`, `invalid_limit` | 400 |
//! | `cannot_follow_self` | 422 |
//! | `following_limit_reached` | 409 |
//! | `account_deleted` | 410 |
//!
//! Every answer carries `Cache-Control: no-store`.
//!
//! # Accounts that do not exist
//!
//! The module cannot check that a followed account exists: it reads no
//! other module's data. So any well-formed account id can be followed,
//! and a follow of an id that no account has is inert.
//!
//! # Deleted accounts
//!
//! The module asks [`ws_core::AccountStanding`] whether an account was
//! deleted. Every write locks the standing of both its accounts first,
//! and refuses a deleted caller or followee with `account_deleted`. Every
//! read leaves deleted accounts out. The handler of
//! `identity.account_deleted` removes every follow of the deleted account
//! and to it, in batches, and the section `social` of the account export
//! lists both of an account's lists. The store's module docs give the
//! lock order.
//!
//! # The graph for other modules
//!
//! [`SocialGraph`] implements [`ws_core::FollowGraph`]: the following feed
//! of the posts module reads whom the caller follows through it, inside
//! its own transaction, without reading this module's tables. It answers
//! for one account at a time, and the caller shows the answer only to
//! that account.
//!
//! # Events
//!
//! Each change publishes exactly one event through the outbox, in the same
//! transaction: `social.followed`, `social.unfollowed` and
//! `social.follower_removed`, see [`events`]. Each names the two accounts
//! and nothing else. A request that changes nothing publishes nothing, and
//! neither does a refused or failed one.
//!
//! # Concurrency
//!
//! Every write runs at `READ COMMITTED`, locks the standing of its two
//! accounts, then the rows of its two accounts in the order of their ids, then changes the edge and both
//! counts in the same transaction. The store's module docs give the
//! reasons.
//!
//! # Tests
//!
//! The tests of races live in the crate's own unit test target, in
//! `src/tests`. There the module `hooks` adds named points at which a test
//! can hold an operation. The hooks exist only under `cfg(test)`. The
//! tests of the routes live in `tests/`. Both share the helpers in
//! `tests/common`, which use a stand-in verifier of signed requests: this
//! crate may not depend on the identity module. The tests in `bins/ws-api`
//! run the routes with the real verifier.

mod env;
mod error;
pub mod events;
mod export;
mod graph;
mod hooks;
mod routes;
mod store;
#[cfg(test)]
mod tests;
mod text;

// Lets the helpers in `tests/common`, which `src/tests` shares with the
// integration tests, name this crate as `ws_social` in both places.
#[cfg(test)]
extern crate self as ws_social;

use std::sync::Arc;

use utoipa_axum::router::OpenApiRouter;
use ws_core::{AccountExport, AppState, Migration, Module, Subscription};

use crate::env::Env;

pub use error::Code;
pub use graph::SocialGraph;
pub use routes::{
    AccountEntry, AccountPage, BODY_LIMIT_BYTES, CountsView, DEFAULT_PAGE_LIMIT, FollowView,
    MAX_PAGE_LIMIT, NO_STORE,
};
pub use store::FOLLOWING_LIMIT;

/// The social module.
#[derive(Default)]
pub struct Social {
    env: Env,
}

impl Social {
    /// The module.
    pub fn new() -> Self {
        Self::default()
    }

    /// The same module, pausing at the points `hooks` asks for. Only in
    /// this crate's unit tests.
    #[cfg(test)]
    pub(crate) fn with_hooks(mut self, hooks: std::sync::Arc<dyn hooks::Hooks>) -> Self {
        self.env = self.env.with_hooks(hooks);
        self
    }
}

impl Module for Social {
    fn name(&self) -> &'static str {
        "social"
    }

    fn migrations(&self) -> Vec<Migration> {
        vec![
            Migration::new(
                1,
                "follows and counts",
                include_str!("../migrations/0001_follows.sql"),
            ),
            Migration::new(
                2,
                "deletion: accounts of earlier events, inbound follow index",
                include_str!("../migrations/0002_deletion.sql"),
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
        Some(Arc::new(export::SocialExport))
    }
}
