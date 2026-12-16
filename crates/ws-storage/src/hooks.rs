//! Pause points and simulated crashes, for tests only.
//!
//! The tests order concurrent operations by pausing them at named points,
//! and simulate a crash by stopping an operation at a point with nothing
//! after it run.
//!
//! Every item here exists only under `cfg(test)`, that is in this crate's
//! own unit test build. No other build has them, in any profile, not even
//! the integration tests in `tests/`, which link the crate as it is built
//! for everyone else. Outside `cfg(test)` the `hook!` calls expand to
//! nothing. The tests that need hooks live in `src/tests`.

/// Runs the hook of a point and returns `StorageError::Crashed` from the
/// enclosing function if the hook asks for a crash, after it ran the
/// optional third argument. Expands to nothing outside `cfg(test)`.
macro_rules! hook {
    ($hooks:expr, $point:ident) => {
        $crate::hooks::hook!($hooks, $point, ())
    };
    ($hooks:expr, $point:ident, $on_crash:expr) => {
        #[cfg(test)]
        {
            if $hooks.at($crate::hooks::HookPoint::$point).await == $crate::hooks::HookAction::Crash
            {
                $on_crash;
                return Err($crate::hooks::crashed());
            }
        }
    };
}

/// Runs `$on_crash` if `$error` is the error of a simulated crash, so
/// that a crash runs no cleanup, as a real one would not. Expands to
/// nothing outside `cfg(test)`.
macro_rules! on_crash {
    ($error:expr, $on_crash:expr) => {
        #[cfg(test)]
        {
            if matches!($error, $crate::StorageError::Crashed) {
                $on_crash;
            }
        }
    };
}

pub(crate) use {hook, on_crash};

#[cfg(test)]
pub(crate) use imp::{HookAction, HookPoint, Hooks, crashed};

#[cfg(test)]
mod imp {
    use std::collections::HashMap;
    use std::future::Future;
    use std::pin::Pin;
    use std::sync::{Arc, Mutex, PoisonError};

    /// A point in an operation where a test can pause it or stop it.
    ///
    /// The points named `...Locked` are inside a state store transaction,
    /// after the lock of section 10.3 "Locks and the clock" is held and before
    /// the provider clock is read.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
    pub(crate) enum HookPoint {
        /// After the grant envelope verified, before the grant id is reserved.
        GrantVerified,
        /// A failed or aborted upload is about to release its reservation.
        /// Only pauses: a crash here runs nothing else either.
        Releasing,
        /// After the grant id is reserved, before the staged generation exists.
        Reserved,
        /// After every byte is written to the staged generation and the bytes
        /// verified, before the generation is made durable.
        BytesVerified,
        /// After the staged generation is durable, before step 1.
        StagedDurable,
        /// After step 1 of section 10.3, before step 2.
        Completed,
        /// An upload or restart recovery is about to run step 2: every
        /// check it makes before the step is done, and the step has not
        /// yet taken the content id lock.
        Attaching,
        /// After step 2, which noted its outcome in the grant record.
        Servable,
        /// After step 2 and the deletion of a staged generation it did not
        /// attach, before success is reported.
        Settled,
        /// A recovery pass holds the provider's recovery lock and has
        /// started.
        RecoveryStarted,
        /// A call of `recover` found another pass running and is about to
        /// wait for it. Only pauses.
        RecoveryWaits,
        /// Restart recovery or record removal has verified the staged bytes
        /// of a pending record, or found them past the deadline, and has
        /// not yet attached or discarded them.
        PendingVerified,
        /// After the lease envelope verified, before the atomic step.
        LeaseVerified,
        /// After a download read a chunk, before it checks that the object is
        /// still served.
        ChunkRead,
        /// A download's check before a chunk found the object served, and
        /// the download has not yet looked at its end signal again.
        ChunkChecked,
        /// Opening a download found the object served, and has not yet
        /// registered the download's end signal.
        DownloadServed,
        /// Opening a download found the selected generation without its
        /// bytes, and has not yet detached it.
        DownloadMissing,
        /// After a deletion decision, before the cleanup of its generation.
        Decided,
        /// The deletion of a listed generation holds its fence and has not
        /// yet asked the backend to delete the bytes. A crash here stands
        /// for a deletion that fails.
        Deleting,
        /// After a reserved record was removed for expiry, before the
        /// cleanup of its staged generation.
        Removed,
        /// Step 4 of section 10.3 holds the grant id lock and the lock of
        /// the grant's account, and has not yet counted the account's
        /// usage.
        AccountLocked,
        /// Step 4 of section 10.3 holds the grant id lock.
        ReserveLocked,
        /// Counting an account's usage has read its stored and pending
        /// bytes, and has not yet used them.
        UsageRead,
        /// The staging step holds the grant id lock, has found the reserved
        /// record and has not yet waited for the fence of the generation.
        StagingLocked,
        /// The staging step holds the fence of the generation and has not
        /// yet confirmed that its session still holds the locks.
        StagingFenced,
        /// The task of `start_upload` has handed its result to the caller,
        /// or released the reservation because the caller was gone. Only
        /// pauses.
        SetupEnded,
        /// A download sampled the system time and has not yet read the
        /// stored provider clock.
        ClockSampled,
        /// Step 1 of section 10.3 holds the grant id lock.
        CompleteLocked,
        /// Step 2 of section 10.3 holds the content id lock.
        ServableLocked,
        /// Step 2 of section 10.3 holds the grant record row, has found
        /// the account not ended and the grant not revoked, and has not
        /// read the clock.
        ServableChecked,
        /// The reconciliation of a generation without bytes holds the
        /// content id lock and has not yet waited for the fence.
        MissingLocked,
        /// A sweep listed content ids with holds that passed, and has not
        /// yet taken the lock of the first.
        HoldsListed,
        /// The removal of passed holds holds the content id lock and has
        /// not yet read the provider clock.
        HoldsLocked,
        /// Lease acceptance holds every content id lock of the lease and
        /// the lock of its account.
        LeaseLocked,
        /// The atomic step of a lease committed, and the provider has not
        /// yet checked the files of the objects it decided present.
        LeaseApplied,
        /// The deletion decision holds the content id lock.
        DecisionLocked,
        /// Record removal holds the grant id lock.
        RemovalLocked,
        /// A sweep found a record busy, waited for the fence of its staged
        /// generation outside any step and released it, and has not yet
        /// tried the removal again.
        RemovalRetries,
        /// The removal of passed revocations deleted its rows and has not
        /// committed.
        RevocationsDeleted,
        /// The removal of ended accounts read the entries no sweep has
        /// seen and then the clock, and has not yet stamped them.
        EndingsRead,
        /// A delisting holds the content id lock and has not yet put the
        /// content id on the delist list.
        DelistLocked,
        /// A delisting that detached a generation is durable, and its task
        /// has not yet set the end signal of the generation's downloads.
        /// Only pauses.
        Detached,
    }

    /// What an operation does after a hook returns.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(crate) enum HookAction {
        /// Go on as normal.
        Continue,
        /// Stop here as if the process crashed: return
        /// [`StorageError::Crashed`](crate::StorageError::Crashed) and run no
        /// cleanup. Inside a transaction, the transaction rolls back, as it
        /// would when the connection drops.
        Crash,
    }

    type Handler = Arc<dyn Fn() -> Pin<Box<dyn Future<Output = HookAction> + Send>> + Send + Sync>;

    /// A shared table of hook handlers. Clones share the table.
    #[derive(Clone, Default)]
    pub(crate) struct Hooks(Arc<Mutex<HashMap<HookPoint, Handler>>>);

    impl std::fmt::Debug for Hooks {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("Hooks")
        }
    }

    impl Hooks {
        /// An empty table: every point continues.
        pub(crate) fn new() -> Self {
            Self::default()
        }

        /// Runs `handler` each time an operation reaches `point`.
        pub(crate) fn set<F, Fut>(&self, point: HookPoint, handler: F)
        where
            F: Fn() -> Fut + Send + Sync + 'static,
            Fut: Future<Output = HookAction> + Send + 'static,
        {
            let handler: Handler = Arc::new(move || Box::pin(handler()));
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(point, handler);
        }

        /// Removes the handler of `point`.
        pub(crate) fn clear(&self, point: HookPoint) {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&point);
        }

        /// Removes every handler.
        pub(crate) fn clear_all(&self) {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .clear();
        }

        /// Runs the handler of `point`, if any.
        pub(crate) async fn at(&self, point: HookPoint) -> HookAction {
            let handler = self
                .0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .get(&point)
                .cloned();
            match handler {
                Some(handler) => handler().await,
                None => HookAction::Continue,
            }
        }
    }

    /// The error a simulated crash returns, in the caller's error type.
    pub(crate) fn crashed<E: From<crate::StorageError>>() -> E {
        E::from(crate::StorageError::Crashed)
    }
}
