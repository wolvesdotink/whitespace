//! Test hooks: named points at which a test can pause an operation.
//!
//! The race tests need writes to happen in a given order, for example one
//! follow that holds the lock of the first account while a second follow
//! starts. Postgres does not promise which lock waiter goes next, so the
//! order comes from these hooks instead. The code calls `Hooks::reached` at
//! each `Point`, and a test's implementation can hold the operation there
//! until the test lets it go.
//!
//! The hooks exist only under `cfg(test)`, that is in this crate's own unit
//! test build. No other build has them, not even the integration tests in
//! `tests/`, which link the crate as it is built for everyone else. Outside
//! `cfg(test)` the `hook!` calls only borrow the `Env`, so they do nothing.

/// Calls the hooks of an `Env` at a `Point`, or does nothing outside
/// `cfg(test)`.
macro_rules! hook {
    ($env:expr, $point:ident) => {
        #[cfg(test)]
        $env.reached($crate::hooks::Point::$point).await;
        #[cfg(not(test))]
        let _ = &$env;
    };
}

pub(crate) use hook;

#[cfg(test)]
pub(crate) use points::{Hooks, Point};

#[cfg(test)]
mod points {
    use std::future::Future;
    use std::pin::Pin;

    /// A named point in the code.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub(crate) enum Point {
        /// A write holds the shared locks on the standing of both its
        /// accounts and no row of this module. An unlike holds the
        /// liker's alone.
        StandingLocked,
        /// A like holds the shared lock on the post or story and nothing
        /// else.
        PostLocked,
        /// A like or an unlike holds the post's row in `liked_posts` and
        /// has changed nothing yet.
        LikedPostLocked,
        /// One batch of an account erasure, or of the removal of a post's
        /// likes, holds the rows it locked and has changed nothing yet.
        ErasureLocked,
        /// A write holds the lock on the first of its two account rows,
        /// in the order of their ids, and has not asked for the second.
        FirstAccountLocked,
        /// A write holds the locks on both account rows and has read
        /// nothing else yet.
        AccountsLocked,
        /// A write recorded its change and its event and is about to
        /// commit. It holds every lock it took.
        ChangeRecorded,
    }

    /// Receives the points the code reaches.
    pub(crate) trait Hooks: Send + Sync + 'static {
        /// Called when an operation reaches `point`. The operation goes on
        /// once the returned future completes.
        fn reached(&self, point: Point) -> Pin<Box<dyn Future<Output = ()> + Send + '_>>;
    }
}
