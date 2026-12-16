//! Tests that need the test hooks of [`crate::hooks`], which exist only in
//! this crate's unit test build. They share the helpers of the
//! integration tests in `tests/common`.

#[path = "../../tests/common/mod.rs"]
mod common;

mod accounts;
mod attach;
mod cancel;
mod claim;
mod concurrency;
mod delist;
mod download;
mod ending;
mod fence;
mod keys;
mod lease;
mod recovery;

use std::ops::{Deref, DerefMut};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use sqlx::PgPool;
use tokio::sync::Semaphore;

use crate::hooks::{HookAction, HookPoint, Hooks};
use crate::{Provider, ProviderError, StorageError};
use common::{Fixture, Parts, WAIT_LIMIT};

/// A [`Fixture`] whose providers and state stores run the hooks in
/// `hooks`. It derefs to the fixture.
pub(crate) struct Hooked {
    pub(crate) f: Fixture,
    pub(crate) hooks: Hooks,
}

impl Hooked {
    pub(crate) async fn new(pool: PgPool) -> Self {
        Self::with_options(pool, crate::ProviderOptions::default()).await
    }

    /// Like [`new`](Self::new), with providers built with `options`.
    pub(crate) async fn with_options(pool: PgPool, options: crate::ProviderOptions) -> Self {
        let hooks = Hooks::new();
        let h = hooks.clone();
        let setup: common::Setup = Arc::new(move |p: Parts| {
            Provider::with_options_and_hooks(
                (
                    p.id,
                    p.backend,
                    p.store.with_hooks(h.clone()),
                    p.keys,
                    p.clock,
                ),
                options.clone(),
                h.clone(),
            )
            .expect("the backend is free")
        });
        Self {
            f: Fixture::with_setup(pool, setup).await,
            hooks,
        }
    }

    /// Clears every hook, then restarts and recovers as
    /// [`Fixture::restart_and_recover`] does.
    pub(crate) async fn restart_and_recover(&mut self) -> crate::RecoveryReport {
        self.hooks.clear_all();
        self.f.restart_and_recover().await
    }
}

impl Deref for Hooked {
    type Target = Fixture;

    fn deref(&self) -> &Fixture {
        &self.f
    }
}

impl DerefMut for Hooked {
    fn deref_mut(&mut self) -> &mut Fixture {
        &mut self.f
    }
}

pub(crate) fn is_crash<T: std::fmt::Debug>(result: &Result<T, ProviderError>) -> bool {
    matches!(result, Err(ProviderError::Storage(StorageError::Crashed)))
}

/// Makes every arrival at `point` stop as a crash would.
pub(crate) fn crash_at(hooks: &Hooks, point: HookPoint) {
    hooks.set(point, || async { HookAction::Crash });
}

/// Runs `action` the first time an operation reaches `point`.
pub(crate) fn on_first<F>(hooks: &Hooks, point: HookPoint, action: F)
where
    F: Fn() + Send + Sync + 'static,
{
    let calls = Arc::new(AtomicUsize::new(0));
    let action = Arc::new(action);
    hooks.set(point, move || {
        let first = calls.fetch_add(1, Ordering::SeqCst) == 0;
        let action = Arc::clone(&action);
        async move {
            if first {
                action();
            }
            HookAction::Continue
        }
    });
}

/// Holds the first `count` operations that reach a point until the test
/// releases them. Later arrivals pass.
#[derive(Clone)]
pub(crate) struct Pause {
    reached: Arc<Semaphore>,
    release: Arc<Semaphore>,
    arrivals: Arc<AtomicUsize>,
    count: usize,
}

impl Pause {
    pub(crate) fn install(hooks: &Hooks, point: HookPoint, count: usize) -> Self {
        let pause = Self {
            reached: Arc::new(Semaphore::new(0)),
            release: Arc::new(Semaphore::new(0)),
            arrivals: Arc::new(AtomicUsize::new(0)),
            count,
        };
        let p = pause.clone();
        hooks.set(point, move || {
            let p = p.clone();
            async move {
                if p.arrivals.fetch_add(1, Ordering::SeqCst) < p.count {
                    p.reached.add_permits(1);
                    p.release.acquire().await.unwrap().forget();
                }
                HookAction::Continue
            }
        });
        pause
    }

    /// Waits until `n` more operations are held.
    pub(crate) async fn reached(&self, n: u32) {
        tokio::time::timeout(WAIT_LIMIT, self.reached.acquire_many(n))
            .await
            .expect("no operation reached the pause point")
            .unwrap()
            .forget();
    }

    /// Lets `n` held operations go on.
    pub(crate) fn release(&self, n: usize) {
        self.release.add_permits(n);
    }
}
