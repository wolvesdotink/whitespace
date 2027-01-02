//! Tests that need the test hooks of [`crate::hooks`], which exist only in
//! this crate's unit test build. They share the helpers of the
//! integration tests in `tests/common`.

#[path = "../../tests/common/mod.rs"]
mod common;

mod concurrency;
mod deletion;
mod emails;
mod export;
mod proxy;
mod recoveries;
mod recovery_finish;
mod root_key;
mod waiting;

use std::collections::HashMap;
use std::future::Future;
use std::pin::Pin;
use std::sync::{Arc, Mutex};

use sqlx::PgPool;
use tokio::sync::Notify;

use crate::hooks::{Hooks, Point};
use common::{Hub, WAIT_LIMIT};

/// One armed point: the first operation to reach it waits there until the
/// test releases it.
pub(crate) struct Gate {
    reached: Notify,
    release: Notify,
}

impl Gate {
    pub(crate) fn new() -> Self {
        Self {
            reached: Notify::new(),
            release: Notify::new(),
        }
    }

    /// Says that an operation reached the point, and waits there.
    pub(crate) async fn wait(&self) {
        self.reached.notify_one();
        self.release.notified().await;
    }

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

/// The test hooks of a hub: the points a test armed.
#[derive(Default)]
pub(crate) struct Gates {
    armed: Mutex<HashMap<Point, Arc<Gate>>>,
}

impl Gates {
    /// Arms `point`. The next operation that reaches it waits there.
    pub(crate) fn arm(&self, point: Point) -> Arc<Gate> {
        let gate = Arc::new(Gate::new());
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
                gate.wait().await;
            }
        })
    }

    fn armed(&self, point: Point) -> bool {
        self.armed
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .contains_key(&point)
    }
}

/// A hub whose module and verifier stop at the points armed in the
/// returned gates.
pub(crate) async fn gated_hub(pool: PgPool) -> (Hub, Arc<Gates>) {
    gated_hub_with(pool, |identity| identity).await
}

/// As [`gated_hub`], with a module that `configure` may change first, for
/// example to set other limits.
pub(crate) async fn gated_hub_with(
    pool: PgPool,
    configure: impl FnOnce(crate::Identity) -> crate::Identity,
) -> (Hub, Arc<Gates>) {
    let gates = Arc::new(Gates::default());
    let hub = Hub::start_with(pool, |identity, verifier| {
        (
            configure(identity).with_hooks(gates.clone()),
            verifier.with_hooks(gates.clone()),
        )
    })
    .await;
    (hub, gates)
}
