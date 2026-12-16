//! Test hooks: named points at which a test can pause an operation.
//!
//! The race tests need operations to happen in a given order, for example
//! a lookup that holds the shared lock on a device key while a revocation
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
    #[allow(
        clippy::enum_variant_names,
        reason = "every point so far is in the key standing lookup"
    )]
    pub(crate) enum Point {
        /// A key standing lookup holds the shared locks on the device keys
        /// it answers for and has read their records. It has read neither
        /// the cached answers nor the hub clock.
        StandingsLocked,
        /// A key standing lookup holds the shared locks on its keys and the
        /// signing locks of the keys whose answers it signs again, and has
        /// read the hub clock it signs with. It has signed nothing yet.
        StandingsSigning,
        /// A key standing lookup made one signature. Reached once for each
        /// answer it signs, also one a later check discards.
        StandingSigned,
        /// A key standing lookup stored the answers it signed and is about
        /// to commit. It holds every lock it took.
        StandingsStored,
        /// A key standing lookup committed a chunk it signed, must go on,
        /// and gave its signing permit back. It holds no lock and no permit.
        StandingsCommitted,
    }

    /// Receives the points the code reaches.
    pub(crate) trait Hooks: Send + Sync + 'static {
        /// Called when an operation reaches `point`. The operation goes on
        /// once the returned future completes.
        fn reached(&self, point: Point) -> Pin<Box<dyn Future<Output = ()> + Send + '_>>;
    }
}
