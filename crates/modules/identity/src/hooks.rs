//! Test hooks: named points at which a test can pause an operation.
//!
//! Some tests need two operations to happen in a given order, for example a
//! request accepted while a revocation waits for the key's lock. Postgres
//! does not promise which lock waiter goes next, so the order comes from
//! these hooks instead. The code calls `Hooks::reached` at each `Point`,
//! and a test's implementation can hold the operation there until the test
//! lets it go.
//!
//! The hooks exist only under `cfg(test)`, that is in this crate's own unit
//! test build. No other build has them, not even the integration tests in
//! `tests/`, which link the crate as it is built for everyone else. Outside
//! `cfg(test)` the `hook!` calls expand to nothing.

/// Calls the hooks of an `Env` at a `Point`, or does nothing outside
/// `cfg(test)`.
macro_rules! hook {
    ($env:expr, $point:ident) => {
        #[cfg(test)]
        $env.reached($crate::hooks::Point::$point).await;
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
        /// A signed request, an enrolment request included, passed steps 1
        /// to 7 of section 10.6 and is about to start its atomic step. It
        /// holds no lock.
        RequestVerified,
        /// The acceptance step recorded the request's nonce and is about to
        /// commit. It holds the lock on the key.
        RequestAccepted,
        /// The acceptance step committed, and the request's route is about to
        /// start. It holds no lock.
        RequestPassed,
        /// A revocation or sign-out passed its verification and is about
        /// to start the transaction that records it. It holds no lock.
        RevocationVerified,
        /// A revocation or sign-out was recorded and is about to commit. It
        /// holds the lock on the key.
        RevocationRecorded,
        /// A backup key passed its verification and is about to be recorded.
        /// It holds no lock.
        BackupKeyVerified,
        /// A root key change passed its verification and is about to start
        /// its atomic step. It holds no lock.
        ChangeVerified,
        /// A root key change was recorded and is about to commit. It holds
        /// the locks on the account and its device keys.
        ChangeRecorded,
        /// The link in a mail named a way back that runs, which is about to be
        /// stopped. The request holds no lock.
        LinkFound,
        /// An account deletion passed its verification and is about to
        /// start its atomic step. It holds no lock.
        DeletionVerified,
        /// An account deletion holds the locks on the account and on its
        /// device keys, and is about to read the hub clock.
        DeletionLocked,
        /// An account deletion was recorded and is about to commit. It
        /// holds the locks on the account and its device keys.
        DeletionRecorded,
        /// An export request was accepted and its deadline started. The
        /// export holds no connection yet.
        ExportAccepted,
        /// An export holds a slot and its snapshot, and is about to lock
        /// the account.
        ExportSnapshot,
        /// An export holds the account's standing lock and its own lock,
        /// and is about to answer.
        ExportLocked,
        /// An export's writer started, within the export's deadline, and
        /// is about to write the first section.
        ExportWriting,
        /// An export's writer stopped, with its ending decided, and is
        /// about to let go of its connection.
        ExportEnded,
    }

    /// Receives the points the code reaches.
    pub(crate) trait Hooks: Send + Sync + 'static {
        /// Called when an operation reaches `point`. The operation goes on
        /// once the returned future completes.
        fn reached(&self, point: Point) -> Pin<Box<dyn Future<Output = ()> + Send + '_>>;

        /// Whether the next operation to reach `point` is held there.
        fn armed(&self, point: Point) -> bool;
    }
}
