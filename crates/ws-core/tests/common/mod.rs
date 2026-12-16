//! Helpers shared by the integration tests.

#![allow(dead_code, reason = "each test target uses part of these helpers")]

use std::collections::HashMap;
use std::future::Future;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use tokio::task::JoinHandle;
use uuid::Uuid;
use ws_core::{
    AppState, Backoff, CancellationToken, Dispatcher, DispatcherConfig, Event, Migration, Module,
    ModuleRegistry, Subscription,
};

/// Upper bound for any wait in these tests. Generous, because CI machines
/// can be slow. Tests that pass never wait this long.
pub const WAIT_LIMIT: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Ping {
    pub n: u32,
}

impl Event for Ping {
    const TOPIC: &'static str = "test.ping";
    fn accounts(&self) -> Vec<ws_protocol::AccountId> {
        Vec::new()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Other;

impl Event for Other {
    const TOPIC: &'static str = "test.other";
    fn accounts(&self) -> Vec<ws_protocol::AccountId> {
        Vec::new()
    }
}

/// A module built from parts, so each test declares only what it needs.
pub struct TestModule {
    pub name: &'static str,
    pub migrations: Vec<Migration>,
    pub subscriptions: Vec<Subscription>,
}

impl TestModule {
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            migrations: Vec::new(),
            subscriptions: Vec::new(),
        }
    }

    pub fn subscribe(mut self, subscription: Subscription) -> Self {
        self.subscriptions.push(subscription);
        self
    }
}

impl Module for TestModule {
    fn name(&self) -> &'static str {
        self.name
    }
    fn migrations(&self) -> Vec<Migration> {
        self.migrations.clone()
    }
    fn subscriptions(&self) -> Vec<Subscription> {
        self.subscriptions.clone()
    }
}

/// Counts handler calls per event id.
#[derive(Clone, Default)]
pub struct Calls(Arc<Mutex<HashMap<Uuid, u32>>>);

impl Calls {
    pub fn record(&self, event_id: Uuid) {
        let mut calls = self.0.lock().unwrap();
        *calls.entry(event_id).or_default() += 1;
    }

    pub fn count(&self, event_id: Uuid) -> u32 {
        self.0.lock().unwrap().get(&event_id).copied().unwrap_or(0)
    }

    pub fn total(&self) -> u32 {
        self.0.lock().unwrap().values().sum()
    }

    pub fn snapshot(&self) -> HashMap<Uuid, u32> {
        self.0.lock().unwrap().clone()
    }
}

/// A handler on `Ping` that records its calls and succeeds.
pub fn counting(handler: &'static str, calls: &Calls) -> Subscription {
    let calls = calls.clone();
    Subscription::new(handler, move |_state, delivery: ws_core::Delivery<Ping>| {
        let calls = calls.clone();
        async move {
            calls.record(delivery.event_id);
            Ok(())
        }
    })
}

/// Fast settings so retries finish in milliseconds.
pub fn fast_config() -> DispatcherConfig {
    DispatcherConfig {
        poll_interval: Duration::from_millis(10),
        batch_size: 16,
        max_attempts: 3,
        handler_timeout: Duration::from_secs(10),
        backoff: Backoff {
            initial: Duration::from_millis(5),
            max: Duration::from_millis(20),
        },
    }
}

pub fn registry(modules: impl IntoIterator<Item = TestModule>) -> ModuleRegistry {
    let mut registry = ModuleRegistry::new();
    for module in modules {
        registry.register(module).unwrap();
    }
    registry
}

/// A dispatcher running in the background.
pub struct Running {
    shutdown: CancellationToken,
    handle: JoinHandle<()>,
}

impl Running {
    pub fn start(pool: &PgPool, registry: &ModuleRegistry, config: DispatcherConfig) -> Self {
        let dispatcher = Dispatcher::new(AppState::new(pool.clone()), registry, config).unwrap();
        let shutdown = CancellationToken::new();
        let handle = tokio::spawn(dispatcher.run(shutdown.clone()));
        Self { shutdown, handle }
    }

    /// Cancels the dispatcher without waiting.
    pub fn cancel(&self) {
        self.shutdown.cancel();
    }

    /// Cancels the dispatcher and waits for it to return.
    pub async fn stop(self) {
        self.shutdown.cancel();
        tokio::time::timeout(WAIT_LIMIT, self.handle)
            .await
            .expect("dispatcher did not stop")
            .expect("dispatcher task failed");
    }
}

/// Polls `check` until it returns true. Panics after [`WAIT_LIMIT`].
pub async fn eventually<F, Fut>(what: &str, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: Future<Output = bool>,
{
    let deadline = Instant::now() + WAIT_LIMIT;
    while !check().await {
        assert!(Instant::now() < deadline, "timed out waiting for {what}");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// Publishes `event` in its own committed transaction.
pub async fn publish<E: Event>(pool: &PgPool, event: &E) -> Uuid {
    let mut tx = pool.begin().await.unwrap();
    let id = ws_core::publish(&mut tx, event).await.unwrap();
    tx.commit().await.unwrap();
    id
}

#[derive(Debug, Clone, PartialEq)]
pub struct DeliveryRow {
    pub status: String,
    pub attempts: i32,
    pub last_error: Option<String>,
}

pub async fn delivery(pool: &PgPool, event_id: Uuid, handler: &str) -> Option<DeliveryRow> {
    sqlx::query_as::<_, (String, i32, Option<String>)>(
        "SELECT status, attempts, last_error FROM ws_core.deliveries WHERE event_id = $1 AND handler = $2",
    )
    .bind(event_id)
    .bind(handler)
    .fetch_optional(pool)
    .await
    .unwrap()
    .map(|(status, attempts, last_error)| DeliveryRow {
        status,
        attempts,
        last_error,
    })
}

pub async fn has_status(pool: &PgPool, event_id: Uuid, handler: &str, status: &str) -> bool {
    delivery(pool, event_id, handler)
        .await
        .is_some_and(|d| d.status == status)
}

pub async fn count(pool: &PgPool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}
