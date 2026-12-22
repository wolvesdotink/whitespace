//! Test hooks: named points at which a test can pause an operation.
//!
//! The race tests need writes to happen in a given order, for example a
//! publication that holds the lock on its signing key while a revocation
//! of that key starts. Postgres does not promise which lock waiter goes
//! next, so the order comes from these hooks instead. The code calls
//! `Hooks::reached` at each `Point`, and a test's implementation can hold
//! the operation there until the test lets it go.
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
        /// A publication holds the lock of its post id, the configuration
        /// row and, for a post that names a manifest, the manifest's
        /// shared lock, and has read the manifest's receipt. It has locked
        /// no key.
        ManifestLocked,
        /// A publication of a new post id passed the checks that need no
        /// time and read its receipt time. It holds the lock of its post
        /// id and the shared lock on the post's signing key. It has not
        /// locked the counter, and holds no lock of the hub clock: the
        /// receipt reading stores nothing.
        PublishChecked,
        /// A publication holds the lock of its post id and the shared lock
        /// on the post's signing key, and has read the hub clock: for a new
        /// post its publication time, after it locked the counter, for a
        /// retry or a refusal without it. It has run no check that needs
        /// the time and has written nothing yet.
        PublishLocked,
        /// A publication wrote its sequence number to the counter, whose
        /// row it holds. It has not inserted the post yet.
        PublishCounted,
        /// A publication recorded the post and its event and is about to
        /// commit. It holds every lock it took.
        PublishRecorded,
        /// A deletion holds the lock of its post id and has read nothing
        /// yet.
        DeleteLocked,
        /// The explore draw chose its posts and has stored none of them.
        ExploreChosen,
    }

    /// Receives the points the code reaches.
    pub(crate) trait Hooks: Send + Sync + 'static {
        /// Called when an operation reaches `point`. The operation goes on
        /// once the returned future completes.
        fn reached(&self, point: Point) -> Pin<Box<dyn Future<Output = ()> + Send + '_>>;
    }
}
