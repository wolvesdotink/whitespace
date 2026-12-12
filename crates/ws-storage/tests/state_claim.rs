//! The claim of one process on a provider state, and the instance id that
//! binds a backend directory to it.

// Every test here uses the filesystem backend, which is Unix only.
#![cfg(unix)]

mod common;

use common::*;
use sqlx::PgPool;
use ws_protocol::ProviderId;
use ws_storage::{BackendId, FsBackend, ManualClock, PgStateStore, StateClaim, StateStore};
use ws_storage::{StorageError, SystemClock};

/// Ends the session that holds the claim lock of this test's database,
/// and counts the sessions it ended. The claim lock's first key is
/// 0x5753_4f31; tests run in parallel, each on a database of its own.
const TERMINATE_CLAIM: &str = "SELECT count(pg_terminate_backend(pid)) FROM pg_locks \
     WHERE locktype = 'advisory' AND classid = 1465077553 AND objid = 0 AND objsubid = 2 \
       AND database = (SELECT oid FROM pg_database WHERE datname = current_database())";

const PROVIDER: ProviderId = ProviderId::from_bytes([0x70; 32]);

async fn migrated(pool: &PgPool) -> PgStateStore {
    let store = PgStateStore::new(pool.clone());
    store.migrate().await.unwrap();
    store
}

/// Claims `store` for `instance`, or for a new id if `instance` is
/// `None`, which `fresh` then is.
async fn claim(
    store: PgStateStore,
    instance: Option<BackendId>,
    fresh: BackendId,
) -> Result<(PgStateStore, StateClaim), StorageError> {
    store
        .claim(PROVIDER, instance, || async move { Ok(fresh) })
        .await
}

fn id(byte: u8) -> BackendId {
    BackendId::from_bytes([byte; 16])
}

fn clock() -> impl SystemClock {
    ManualClock::new(t(T0))
}

#[sqlx::test(migrations = false)]
async fn a_second_claim_is_refused_while_the_first_holds(pool: PgPool) {
    let store = migrated(&pool).await;
    let (first, held) = claim(store.clone(), None, id(1)).await.unwrap();
    assert!(matches!(
        claim(store.clone(), Some(id(1)), id(9)).await,
        Err(StorageError::StateClaimed)
    ));
    // The first store works on.
    first.clock(&clock()).await.unwrap();

    // Once released, the state can be claimed again by its own directory.
    held.release().await;
    assert!(matches!(
        first.clock(&clock()).await,
        Err(StorageError::StateLost)
    ));
    let (second, _held) = claim(store, Some(id(1)), id(9)).await.unwrap();
    second.clock(&clock()).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn a_claim_checks_the_provider_and_the_directory(pool: PgPool) {
    let store = migrated(&pool).await;
    let (_, held) = claim(store.clone(), None, id(1)).await.unwrap();
    held.release().await;

    // Another directory, one without an instance id, and another provider
    // are all refused, and refusing releases the claim lock.
    for instance in [Some(id(2)), None] {
        assert!(
            matches!(
                claim(store.clone(), instance, id(3)).await,
                Err(StorageError::StateMismatch(_))
            ),
            "{instance:?}"
        );
    }
    let other = store
        .clone()
        .claim(ProviderId::from_bytes([0x71; 32]), Some(id(1)), || async {
            Ok(id(3))
        })
        .await;
    assert!(matches!(other, Err(StorageError::StateMismatch(_))));
    claim(store.clone(), Some(id(1)), id(3)).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn a_directory_with_an_instance_id_does_not_bind_to_state_without_an_owner(pool: PgPool) {
    let store = migrated(&pool).await;
    assert!(matches!(
        claim(store.clone(), Some(id(1)), id(3)).await,
        Err(StorageError::StateMismatch(_))
    ));
    let owners: i64 = sqlx::query_scalar("SELECT count(*) FROM storage.provider_owner")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(owners, 0);
}

/// A process whose claim connection ended changes nothing once another
/// process claimed the state, even before it noticed the loss itself.
#[sqlx::test(migrations = false)]
async fn a_claim_taken_over_fences_the_process_that_lost_it(pool: PgPool) {
    let store = migrated(&pool).await;
    let (first, _held) = claim(store.clone(), None, id(1)).await.unwrap();
    let ended: i64 = sqlx::query_scalar(TERMINATE_CLAIM)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(ended, 1);
    // The database releases the lock when it ends the session, which it
    // may finish a moment after the call returned.
    let deadline = std::time::Instant::now() + WAIT_LIMIT;
    let (second, _second_held) = loop {
        match claim(store.clone(), Some(id(1)), id(9)).await {
            Ok(claimed) => break claimed,
            Err(StorageError::StateClaimed) if std::time::Instant::now() < deadline => {
                tokio::task::yield_now().await;
            }
            Err(err) => panic!("{err}"),
        }
    };
    assert!(matches!(
        first.clock(&clock()).await,
        Err(StorageError::StateLost)
    ));
    second.clock(&clock()).await.unwrap();
}

#[sqlx::test(migrations = false)]
async fn a_lost_claim_connection_stops_the_store(pool: PgPool) {
    let store = migrated(&pool).await;
    let (first, held) = claim(store, None, id(1)).await.unwrap();
    let ended: i64 = sqlx::query_scalar(TERMINATE_CLAIM)
        .fetch_one(&pool)
        .await
        .unwrap();
    assert_eq!(ended, 1);
    let deadline = std::time::Instant::now() + WAIT_LIMIT;
    while held.holds() {
        assert!(
            std::time::Instant::now() < deadline,
            "the loss went unnoticed"
        );
        tokio::time::sleep(std::time::Duration::from_millis(50)).await;
    }
    assert!(matches!(
        first.clock(&clock()).await,
        Err(StorageError::StateLost)
    ));
}

#[tokio::test]
async fn a_directory_keeps_its_instance_id() {
    let dir = TempDir::new();
    let backend = FsBackend::open(dir.path()).await.unwrap();
    assert_eq!(backend.instance_id().await.unwrap(), None);
    let created = backend.create_instance_id().await.unwrap();
    assert_eq!(backend.instance_id().await.unwrap(), Some(created));
    // It is never replaced.
    assert!(backend.create_instance_id().await.is_err());
    drop(backend);
    let backend = FsBackend::open(dir.path()).await.unwrap();
    assert_eq!(backend.instance_id().await.unwrap(), Some(created));
    std::fs::write(dir.path().join("instance"), b"short").unwrap();
    assert!(matches!(
        backend.instance_id().await,
        Err(StorageError::Corrupt(_))
    ));
}
