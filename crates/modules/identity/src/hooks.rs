//! Test hooks: named points at which a test can pause an operation.
//!
//! Some tests need two operations to happen in a given order, for example a
//! request accepted while a revocation waits for the key's lock. Postgres
//! does not promise which lock waiter goes next, so the order comes from
//! these hooks instead. The code calls `Hooks::reached` at each
//! `Point`, and a test's implementation can hold the operation there
//! until the test lets it go.
//!
//! Only the `test-hooks` feature compiles the hooks and the calls to them.
//! The crate turns the feature on for its own tests and for nothing else,
//! and a release build with the feature fails to compile. Without the
//! feature the `hook!` calls expand to nothing.

#[cfg(all(feature = "test-hooks", not(debug_assertions)))]
compile_error!("the test-hooks feature of ws-identity is for tests only, not for release builds");

#[cfg(feature = "test-hooks")]
pub use points::{Hooks, Point};

#[cfg(feature = "test-hooks")]
mod points {
    use std::future::Future;
    use std::pin::Pin;

    /// A named point in the code.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    #[non_exhaustive]
    pub enum Point {
        /// A signed request passed steps 1 to 7 of section 10.6 and is about
        /// to start the acceptance step. It holds no lock.
        RequestVerified,
        /// The acceptance step recorded the request's nonce and is about to
        /// commit. It holds the lock on the key.
        RequestAccepted,
        /// A revocation or sign-out was recorded and is about to commit. It
        /// holds the lock on the key.
        RevocationRecorded,
    }

    /// Receives the points the code reaches.
    pub trait Hooks: Send + Sync + 'static {
        /// Called when an operation reaches `point`. The operation goes on
        /// once the returned future completes.
        fn reached(&self, point: Point) -> Pin<Box<dyn Future<Output = ()> + Send + '_>>;
    }
}

/// Calls the hooks of an `Env` at a `Point`, or does nothing without the
/// `test-hooks` feature.
macro_rules! hook {
    ($env:expr, $point:ident) => {
        #[cfg(feature = "test-hooks")]
        $env.reached($crate::hooks::Point::$point).await;
    };
}

pub(crate) use hook;
