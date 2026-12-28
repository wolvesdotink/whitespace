//! Tests that need the test hooks of [`crate::hooks`], which exist only in
//! this crate's unit test build. They share the helpers of the
//! integration tests in `tests/common`.

#[path = "../../tests/common/mod.rs"]
mod common;

mod collections;
mod concurrency;
mod deletion;
mod feed;
mod media;
mod plan;

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use sqlx::PgPool;
use tokio::sync::{Notify, Semaphore, SemaphorePermit};

use crate::hooks::{Hooks, Point};
use common::{Site, WAIT_LIMIT};

/// One armed point: the first operation to reach it waits there until the
/// test releases it.
pub(crate) struct Gate {
    reached: Notify,
    release: Notify,
}

impl Gate {
    /// Waits until an operation reached the point and waits there.
    pub(crate) async fn reached(&self) {
        tokio::time::timeout(WAIT_LIMIT, self.reached.notified())
            .await
            .unwrap_or_else(|_| panic!("no operation reached the gate"));
    }

    /// Lets the waiting operation go on.
    pub(crate) fn release(&self) {
        self.release.notify_one();
    }
}

/// How many tests with gates run at once. `sqlx::test` gives each test a
/// pool of at most 5 connections, all taken from one pool of 20 for the
/// whole test binary. A test with gates holds connections while an
/// operation waits at a gate or for a lock, so too many of them at once
/// can take all 20 and wait for each other until the pool times out.
/// The test of two publications and two revocations holds all 5 of its
/// pool at once. Two such tests need at most 10, which leaves the rest of
/// the pool to the tests without gates and to the creation of the test
/// databases, which takes connections from the same pool.
static GATED_TESTS: Semaphore = Semaphore::const_new(2);

/// The test hooks of a site: the points a test armed. It holds one of the
/// places of [`GATED_TESTS`] until the test drops it.
pub(crate) struct Gates {
    armed: Mutex<HashMap<Point, Arc<Gate>>>,
    _place: SemaphorePermit<'static>,
}

impl Gates {
    /// Arms `point`. The next operation that reaches it waits there.
    pub(crate) fn arm(&self, point: Point) -> Arc<Gate> {
        let gate = Arc::new(Gate {
            reached: Notify::new(),
            release: Notify::new(),
        });
        self.armed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(point, Arc::clone(&gate));
        gate
    }
}

impl Hooks for Gates {
    fn reached(&self, point: Point) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        let gate = self
            .armed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&point);
        Box::pin(async move {
            if let Some(gate) = gate {
                gate.reached.notify_one();
                gate.release.notified().await;
            }
        })
    }
}

/// A site whose module stops at the points armed in the returned gates.
pub(crate) async fn gated_site(pool: PgPool) -> (Site, Arc<Gates>) {
    let place = tokio::time::timeout(WAIT_LIMIT * 10, GATED_TESTS.acquire())
        .await
        .unwrap_or_else(|_| panic!("no place for a test with gates"))
        .unwrap_or_else(|err| panic!("{err}"));
    let gates = Arc::new(Gates {
        armed: Mutex::new(HashMap::new()),
        _place: place,
    });
    let site = Site::start_with(pool, |posts| posts.with_hooks(gates.clone())).await;
    (site, gates)
}
