//! Pause points and simulated crashes, for tests only.
//!
//! The integration tests order concurrent operations by pausing them at
//! named points, and simulate a crash by stopping an operation at a point
//! with nothing after it run. The module exists only with the
//! `test-hooks` feature, and the crate does not build with that feature
//! in a release profile, so no release binary can contain it.

#[cfg(all(feature = "test-hooks", not(debug_assertions)))]
compile_error!("the test-hooks feature of ws-storage is for debug builds of tests only");

#[cfg(feature = "test-hooks")]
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
    #[non_exhaustive]
    pub enum HookPoint {
        /// After the grant envelope verified, before the grant id is reserved.
        GrantVerified,
        /// After the grant id is reserved, before the staged generation exists.
        Reserved,
        /// After every byte is written to the staged generation and the bytes
        /// verified, before the generation is made durable.
        BytesVerified,
        /// After the staged generation is durable, before step 1.
        StagedDurable,
        /// After step 1 of section 10.3, before step 2.
        Completed,
        /// After step 2, before the grant record is marked as handled.
        Servable,
        /// After the grant record is marked as handled, before success is
        /// reported.
        Settled,
        /// After the lease envelope verified, before the atomic step.
        LeaseVerified,
        /// After a download read a chunk, before it checks that the object is
        /// still served.
        ChunkRead,
        /// After a deletion decision, before the cleanup of its generation.
        Decided,
        /// Step 4 of section 10.3 holds the grant id lock.
        ReserveLocked,
        /// Step 1 of section 10.3 holds the grant id lock.
        CompleteLocked,
        /// Step 2 of section 10.3 holds the content id lock.
        ServableLocked,
        /// Lease acceptance holds every content id lock of the lease.
        LeaseLocked,
        /// The deletion decision holds the content id lock.
        DecisionLocked,
        /// Record removal holds the grant id lock.
        RemovalLocked,
    }

    /// What an operation does after a hook returns.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum HookAction {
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
    pub struct Hooks(Arc<Mutex<HashMap<HookPoint, Handler>>>);

    impl std::fmt::Debug for Hooks {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.write_str("Hooks")
        }
    }

    impl Hooks {
        /// An empty table: every point continues.
        pub fn new() -> Self {
            Self::default()
        }

        /// Runs `handler` each time an operation reaches `point`.
        pub fn set<F, Fut>(&self, point: HookPoint, handler: F)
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
        pub fn clear(&self, point: HookPoint) {
            self.0
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .remove(&point);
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
}

#[cfg(feature = "test-hooks")]
pub use imp::{HookAction, HookPoint, Hooks};

/// Runs the hook of a point and returns `StorageError::Crashed` from the
/// enclosing function if the hook asks for a crash. Expands to nothing
/// without the `test-hooks` feature.
macro_rules! hook {
    ($hooks:expr, $point:ident) => {
        #[cfg(feature = "test-hooks")]
        {
            if $hooks.at($crate::hooks::HookPoint::$point).await == $crate::hooks::HookAction::Crash
            {
                return Err($crate::hooks::crashed());
            }
        }
    };
}

pub(crate) use hook;

/// The error a simulated crash returns, in the caller's error type.
#[cfg(feature = "test-hooks")]
pub(crate) fn crashed<E: From<crate::StorageError>>() -> E {
    E::from(crate::StorageError::Crashed)
}
