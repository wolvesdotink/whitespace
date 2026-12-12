//! Tests that need the test hooks of [`crate::hooks`], which exist only in
//! this crate's unit test build. They share the helpers of the
//! integration tests in `tests/common`.

#[path = "../../tests/common/mod.rs"]
mod common;

mod limits;
mod races;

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

/// How many tests with gates run at once. Each holds connections of the
/// test binary's shared pool while an operation waits at a gate or for a
/// lock, so too many at once could take all of them.
static GATED_TESTS: Semaphore = Semaphore::const_new(2);

/// The test hooks of a site: the points a test armed, and how often each
/// point was reached. It holds one of the places of [`GATED_TESTS`] until
/// the test drops it.
pub(crate) struct Gates {
    armed: Mutex<HashMap<Point, Arc<Gate>>>,
    counts: Mutex<HashMap<Point, usize>>,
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

    /// How often operations reached `point`.
    pub(crate) fn count(&self, point: Point) -> usize {
        self.counts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(&point)
            .copied()
            .unwrap_or(0)
    }
}

impl Hooks for Gates {
    fn reached(&self, point: Point) -> Pin<Box<dyn Future<Output = ()> + Send + '_>> {
        *self
            .counts
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .entry(point)
            .or_insert(0) += 1;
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

/// A site whose directory stops at the points armed in the returned gates.
pub(crate) async fn gated_site(pool: PgPool) -> (Site, Arc<Gates>) {
    gated_site_with(pool, common::hub_certificates(common::DEFAULT_LIFETIME)).await
}

/// As [`gated_site`], with the work limits `limits`.
pub(crate) async fn gated_site_with_limits(
    pool: PgPool,
    limits: crate::store::Limits,
) -> (Site, Arc<Gates>) {
    gated_site_configured(
        pool,
        common::hub_certificates(common::DEFAULT_LIFETIME),
        limits,
    )
    .await
}

/// As [`gated_site`], with the certificate files `certificates`.
pub(crate) async fn gated_site_with(
    pool: PgPool,
    certificates: Vec<crate::CertificateFile>,
) -> (Site, Arc<Gates>) {
    gated_site_configured(pool, certificates, crate::store::Limits::default()).await
}

async fn gated_site_configured(
    pool: PgPool,
    certificates: Vec<crate::CertificateFile>,
    limits: crate::store::Limits,
) -> (Site, Arc<Gates>) {
    let place = tokio::time::timeout(WAIT_LIMIT * 10, GATED_TESTS.acquire())
        .await
        .unwrap_or_else(|_| panic!("no place for a test with gates"))
        .unwrap_or_else(|err| panic!("{err}"));
    let gates = Arc::new(Gates {
        armed: Mutex::new(HashMap::new()),
        counts: Mutex::new(HashMap::new()),
        _place: place,
    });
    let site = Site::build(pool, certificates, Vec::new(), |directory| {
        directory.with_hooks(gates.clone()).with_limits(limits)
    })
    .await;
    (site, gates)
}
