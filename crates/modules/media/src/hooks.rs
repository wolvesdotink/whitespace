//! Test hooks: named points at which a test can pause an operation.
//!
//! The race tests need writes to happen in a given order, for example a
//! registration that holds the lock on its signing key while a revocation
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
        /// A registration of a new manifest id holds the lock of the id,
        /// has signed its lease and has not delivered it. It holds no
        /// other lock.
        RegisterSigned,
        /// A registration of a new manifest id holds the lock of the id
        /// and the shared lock on the manifest's signing key. Every
        /// acknowledgement arrived. It has not read the receipt time.
        RegisterLocked,
        /// A registration recorded the manifest and its event and is about
        /// to commit. It holds every lock it took.
        RegisterRecorded,
        /// A deletion holds the lock of its manifest id and has read
        /// nothing yet.
        DeleteLocked,
        /// A deletion changed all it changes and is about to commit.
        DeleteRecorded,
        /// A renewal holds the exclusive lock of a manifest id and has
        /// read nothing yet.
        RenewLocked,
        /// A renewal delivered its lease and has not stored it.
        RenewDelivered,
    }

    /// Receives the points the code reaches.
    pub(crate) trait Hooks: Send + Sync + 'static {
        /// Called when an operation reaches `point`. The operation goes on
        /// once the returned future completes.
        fn reached(&self, point: Point) -> Pin<Box<dyn Future<Output = ()> + Send + '_>>;
    }
}
