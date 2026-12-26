//! Account erasure in the outbox, against a real Postgres. The dispatcher
//! runs with `run_until_idle`, so every test decides exactly when rounds
//! happen, and a failed delivery waits an hour for its retry until the
//! test makes it due.

use crate::common;

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use common::{TestModule, registry};
use serde::{Deserialize, Serialize};
use sqlx::PgPool;
use ws_core::{
    AccountDeleted, AppState, Backoff, Delivery, Dispatcher, DispatcherConfig, Event, HandlerError,
    ModuleRegistry, Subscription, erase_account, erasure_pending,
};
use ws_protocol::AccountId;

const X: AccountId = AccountId::from_bytes([0x11; 16]);
const Y: AccountId = AccountId::from_bytes([0x22; 16]);

/// An event that names the accounts it carries.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Mention {
    accounts: Vec<[u8; 16]>,
}

impl Mention {
    fn of(accounts: &[AccountId]) -> Self {
        Self {
            accounts: accounts.iter().map(|a| *a.as_bytes()).collect(),
        }
    }
}

impl Event for Mention {
    const TOPIC: &'static str = "test.mention";
    fn accounts(&self) -> Vec<AccountId> {
        self.accounts
            .iter()
            .copied()
            .map(AccountId::from_bytes)
            .collect()
    }
}

fn config(max_attempts: u32) -> DispatcherConfig {
    DispatcherConfig {
        poll_interval: Duration::from_millis(10),
        batch_size: 16,
        max_attempts,
        handler_timeout: Duration::from_secs(10),
        backoff: Backoff {
            initial: Duration::from_secs(3600),
            max: Duration::from_secs(3600),
        },
    }
}

/// A module that handles deletions and mentions. Mentions fail while
/// `fail` is set.
fn module(fail: &Arc<AtomicBool>) -> ModuleRegistry {
    let fail = Arc::clone(fail);
    registry([TestModule::new("m")
        .subscribe(Subscription::new(
            "on_deleted",
            |_state, _delivery: Delivery<AccountDeleted>| async { Ok(()) },
        ))
        .subscribe(Subscription::new(
            "on_mention",
            move |_state, _delivery: Delivery<Mention>| {
                let fail = fail.load(Ordering::SeqCst);
                async move {
                    if fail {
                        Err::<(), HandlerError>("boom".into())
                    } else {
                        Ok(())
                    }
                }
            },
        ))])
}

async fn publish(pool: &PgPool, event: &impl Event) {
    let mut tx = pool.begin().await.unwrap();
    ws_core::publish(&mut tx, event).await.unwrap();
    tx.commit().await.unwrap();
}

async fn erase(pool: &PgPool, account: &AccountId) {
    let mut tx = pool.begin().await.unwrap();
    erase_account(&mut tx, account).await.unwrap();
    tx.commit().await.unwrap();
}

async fn pending(pool: &PgPool, account: &AccountId) -> bool {
    let mut conn = pool.acquire().await.unwrap();
    erasure_pending(&mut conn, account).await.unwrap()
}

/// Events that name `account`, counted from the events table itself so
/// that a missing `event_accounts` row cannot hide one.
async fn events_naming(pool: &PgPool, account: &AccountId) -> i64 {
    let hex: String = account
        .as_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    let bytes: Vec<i64> = account.as_bytes().iter().map(|&b| i64::from(b)).collect();
    sqlx::query_scalar(
        "SELECT count(*) FROM ws_core.events \
         WHERE payload::text LIKE '%' || $1 || '%' \
            OR payload -> 'accounts' @> jsonb_build_array(to_jsonb($2::bigint[]))",
    )
    .bind(hex)
    .bind(bytes)
    .fetch_one(pool)
    .await
    .unwrap()
}

async fn count(pool: &PgPool, sql: &'static str) -> i64 {
    sqlx::query_scalar(sql).fetch_one(pool).await.unwrap()
}

#[sqlx::test(migrations = false)]
async fn publish_records_each_named_account_once(pool: PgPool) {
    let fail = Arc::new(AtomicBool::new(false));
    module(&fail).migrate(&pool).await.unwrap();
    publish(&pool, &Mention::of(&[X, Y, X])).await;
    publish(&pool, &Mention::of(&[])).await;
    let rows: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT account FROM ws_core.event_accounts ORDER BY account")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(rows, [X.as_bytes().to_vec(), Y.as_bytes().to_vec()]);
}

#[sqlx::test(migrations = false)]
async fn publish_all_writes_each_event_its_accounts_and_deliveries(pool: PgPool) {
    let fail = Arc::new(AtomicBool::new(false));
    module(&fail).migrate(&pool).await.unwrap();
    let mut tx = pool.begin().await.unwrap();
    let ids = ws_core::publish_all(
        &mut tx,
        &[Mention::of(&[X, Y, X]), Mention::of(&[]), Mention::of(&[Y])],
    )
    .await
    .unwrap();
    assert!(
        ws_core::publish_all::<Mention>(&mut tx, &[])
            .await
            .unwrap()
            .is_empty()
    );
    tx.commit().await.unwrap();
    assert_eq!(ids.len(), 3);
    let named: std::collections::BTreeSet<(uuid::Uuid, Vec<u8>)> =
        sqlx::query_as("SELECT event_id, account FROM ws_core.event_accounts")
            .fetch_all(&pool)
            .await
            .unwrap()
            .into_iter()
            .collect();
    let expected = [
        (ids[0], X.as_bytes().to_vec()),
        (ids[0], Y.as_bytes().to_vec()),
        (ids[2], Y.as_bytes().to_vec()),
    ];
    assert_eq!(named, expected.into_iter().collect());
    assert_eq!(count(&pool, "SELECT count(*) FROM ws_core.events").await, 3);
    assert_eq!(
        count(&pool, "SELECT count(*) FROM ws_core.deliveries").await,
        3,
        "one delivery per event for the one handler of the topic"
    );
}

#[sqlx::test(migrations = false)]
async fn an_erasure_finishes_only_when_every_handler_is_done(pool: PgPool) {
    let fail = Arc::new(AtomicBool::new(true));
    let registry = module(&fail);
    registry.migrate(&pool).await.unwrap();
    publish(&pool, &Mention::of(&[X])).await;
    publish(&pool, &Mention::of(&[X, Y])).await;
    publish(&pool, &Mention::of(&[Y])).await;
    erase(&pool, &X).await;
    assert!(pending(&pool, &X).await);
    assert_eq!(
        events_naming(&pool, &X).await,
        3,
        "two mentions and the deletion"
    );

    let dispatcher = Dispatcher::new(AppState::new(pool.clone()), &registry, config(5)).unwrap();
    dispatcher.run_until_idle().await.unwrap();
    // The mentions failed and wait for their retry, so the erasure waits.
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM ws_core.deliveries WHERE status = 'pending'"
        )
        .await,
        3
    );
    assert!(pending(&pool, &X).await);
    assert_eq!(events_naming(&pool, &X).await, 3);

    fail.store(false, Ordering::SeqCst);
    sqlx::query("UPDATE ws_core.deliveries SET next_attempt_at = now()")
        .execute(&pool)
        .await
        .unwrap();
    dispatcher.run_until_idle().await.unwrap();

    assert!(!pending(&pool, &X).await);
    assert_eq!(events_naming(&pool, &X).await, 0);
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM ws_core.event_accounts WHERE account = '\\x11111111111111111111111111111111'"
        )
        .await,
        0
    );
    // The event that names only Y stays, with its delivery.
    assert_eq!(events_naming(&pool, &Y).await, 1);
    assert_eq!(
        count(&pool, "SELECT count(*) FROM ws_core.deliveries").await,
        1
    );
    assert!(!pending(&pool, &Y).await);
}

#[sqlx::test(migrations = false)]
async fn a_dead_delivery_holds_the_erasure_until_an_operator_retries_it(pool: PgPool) {
    let fail = Arc::new(AtomicBool::new(true));
    let registry = module(&fail);
    registry.migrate(&pool).await.unwrap();
    publish(&pool, &Mention::of(&[X])).await;
    erase(&pool, &X).await;

    let dispatcher = Dispatcher::new(AppState::new(pool.clone()), &registry, config(1)).unwrap();
    dispatcher.run_until_idle().await.unwrap();
    assert_eq!(
        count(
            &pool,
            "SELECT count(*) FROM ws_core.deliveries WHERE status = 'dead'"
        )
        .await,
        1
    );
    assert!(pending(&pool, &X).await);
    assert_eq!(events_naming(&pool, &X).await, 2);

    // The operator's step: fix the handler, then set the delivery back.
    fail.store(false, Ordering::SeqCst);
    sqlx::query(
        "UPDATE ws_core.deliveries SET status = 'pending', attempts = 0, next_attempt_at = now() \
         WHERE status = 'dead'",
    )
    .execute(&pool)
    .await
    .unwrap();
    dispatcher.run_until_idle().await.unwrap();
    assert!(!pending(&pool, &X).await);
    assert_eq!(events_naming(&pool, &X).await, 0);
}
