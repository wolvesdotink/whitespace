//! The provider clock, sections 10.3 and 13: durable, shared by every
//! process of a provider, and never going back.

// Every test here uses the filesystem backend, which is Unix only.
#![cfg(unix)]

use crate::common;

use common::*;
use sqlx::PgPool;
use ws_storage::{FsBackend, HubKeys, ManualClock, PgStateStore, Provider};

const AHEAD: u64 = T0 + 50_000;

#[sqlx::test(migrations = false)]
async fn the_system_clock_going_back_does_not_move_the_provider_clock(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let bytes = object(1, 100);
    let id = f.put(&bytes).await;
    let grant = f.grant(&object(2, 100));

    // The system clock jumps ahead, and the provider acts on it.
    f.clock.set(t(AHEAD));
    assert_eq!(code(f.read(id).await), "not_found");
    assert_eq!(f.stored_clock().await, AHEAD);

    // It goes back. The object stays expired and the grant stays expired.
    f.clock.set(t(T0));
    assert_eq!(code(f.read(id).await), "not_found");
    assert_eq!(code(f.provider.start_upload(&grant, None).await), "expired");
    assert_eq!(f.stored_clock().await, AHEAD);
    // A sweep deletes by the provider clock, not the system clock.
    assert_eq!(f.provider.sweep().await.unwrap().objects_deleted, 1);
}

#[sqlx::test(migrations = false)]
async fn the_provider_clock_survives_a_restart(pool: PgPool) {
    let mut f = Fixture::new(pool).await;
    let id = f.put(&object(3, 100)).await;
    f.clock.set(t(AHEAD));
    f.provider.sweep().await.unwrap();
    f.clock.set(t(T0));
    f.restart_and_recover().await;
    assert_eq!(f.stored_clock().await, AHEAD);
    assert_eq!(code(f.read(id).await), "not_found");
    // A grant that is valid by the system clock alone is refused.
    assert_eq!(
        code(
            f.provider
                .start_upload(&f.grant(&object(4, 10)), None)
                .await
        ),
        "expired"
    );
}

#[sqlx::test(migrations = false)]
async fn processes_of_one_provider_share_the_clock(pool: PgPool) {
    let f = Fixture::new(pool).await;
    let id = f.put(&object(5, 100)).await;
    // A second process whose system clock is behind, on the same
    // database. One provider uses a backend at a time, so it keeps its
    // bytes under a root of its own, with a copy of the object's file:
    // the test compares only what the shared state decides.
    let root = TempDir::new();
    let other = Provider::new(
        f.provider_id,
        FsBackend::open(root.path()).await.unwrap(),
        PgStateStore::new(f.pool.clone()),
        HubKeys::new(f.hub.verifying_key().clone()),
        ManualClock::new(t(T0)),
    )
    .unwrap();
    for name in f.files().objects {
        std::fs::copy(
            f.dir.path().join("objects").join(&name),
            root.path().join("objects").join(&name),
        )
        .unwrap();
    }
    other.recover().await.unwrap();
    other.open(id, None).await.unwrap();

    // The first process opens the object at a system time past its end.
    // The refusal stores that reading, and nothing detaches the object.
    f.clock.set(t(AHEAD));
    assert_eq!(code(f.read(id).await), "not_found");
    assert_eq!(f.stored_clock().await, AHEAD);
    assert_eq!(
        f.sql_count("SELECT count(*) FROM storage.objects WHERE generation IS NOT NULL")
            .await,
        1,
        "the object is still attached"
    );
    // The other process reads the stored clock, not its own system time,
    // which still finds the object live.
    assert_eq!(code(other.open(id, None).await), "not_found");
}

#[sqlx::test(migrations = false)]
async fn the_clock_only_moves_forward_under_any_sequence(pool: PgPool) {
    use proptest::prelude::*;
    use proptest::test_runner::{Config, TestRunner};
    let f = Fixture::new(pool).await;
    let runtime = tokio::runtime::Handle::current();
    let provider = f.provider.clone();
    let clock = f.clock.clone();
    let pool = f.pool.clone();
    tokio::task::spawn_blocking(move || {
        let mut runner = TestRunner::new(Config {
            cases: 8,
            failure_persistence: None,
            ..Config::default()
        });
        let times = proptest::collection::vec(0u64..2 * AHEAD, 1..12);
        runner
            .run(&times, |times| {
                runtime.block_on(async {
                    let mut highest = stored(&pool).await;
                    for secs in times {
                        clock.set(t(secs));
                        provider.sweep().await.unwrap();
                        let now = stored(&pool).await;
                        prop_assert!(now >= highest);
                        prop_assert!(now >= secs);
                        highest = now;
                    }
                    Ok(())
                })
            })
            .unwrap();
    })
    .await
    .unwrap();
}

async fn stored(pool: &PgPool) -> u64 {
    let v: i64 = sqlx::query_scalar("SELECT value FROM storage.provider_clock")
        .fetch_one(pool)
        .await
        .unwrap();
    u64::from_ne_bytes(v.to_ne_bytes()) ^ (1 << 63)
}
