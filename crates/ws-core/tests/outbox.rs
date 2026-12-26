//! Outbox and dispatcher tests against a real Postgres. Each test gets its
//! own database from `sqlx::test`.
//!
//! No test sleeps to assert anything. Tests wait for a database state with
//! `eventually` and then check what the handlers saw.

use crate::common;

use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use common::{
    Calls, Other, Ping, Running, TestModule, count, counting, delivery, eventually, fast_config,
    has_status, publish, registry,
};
use sqlx::PgPool;
use uuid::Uuid;
use ws_core::{Delivery, DispatcherConfig, HandlerError, Subscription};

fn failing(handler: &'static str, calls: &Calls) -> Subscription {
    let calls = calls.clone();
    Subscription::new(handler, move |_state, delivery: Delivery<Ping>| {
        let calls = calls.clone();
        async move {
            calls.record(delivery.event_id);
            Err::<(), HandlerError>("boom".into())
        }
    })
}

#[sqlx::test(migrations = false)]
async fn delivers_to_every_subscribed_handler_once(pool: PgPool) {
    let (a, b, other) = (Calls::default(), Calls::default(), Calls::default());
    let other_calls = other.clone();
    let registry = registry([
        TestModule::new("feed")
            .subscribe(counting("a", &a))
            .subscribe(counting("b", &b)),
        TestModule::new("misc").subscribe(Subscription::new(
            "on_other",
            move |_state, delivery: Delivery<Other>| {
                let calls = other_calls.clone();
                async move {
                    calls.record(delivery.event_id);
                    Ok(())
                }
            },
        )),
    ]);
    registry.migrate(&pool).await.unwrap();
    let id = publish(&pool, &Ping { n: 1 }).await;

    let dispatcher = Running::start(&pool, &registry, fast_config());
    eventually("both deliveries done", || async {
        has_status(&pool, id, "feed.a", "done").await
            && has_status(&pool, id, "feed.b", "done").await
    })
    .await;
    dispatcher.stop().await;

    assert_eq!(a.snapshot().into_iter().collect::<Vec<_>>(), [(id, 1)]);
    assert_eq!(b.snapshot().into_iter().collect::<Vec<_>>(), [(id, 1)]);
    assert_eq!(other.total(), 0);
    assert!(delivery(&pool, id, "misc.on_other").await.is_none());
    assert_eq!(delivery(&pool, id, "feed.a").await.unwrap().attempts, 1);
}

#[sqlx::test(migrations = false)]
async fn handlers_receive_the_published_payload(pool: PgPool) {
    let seen = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&seen);
    let registry = registry([TestModule::new("feed").subscribe(Subscription::new(
        "record",
        move |_state, delivery: Delivery<Ping>| {
            let sink = Arc::clone(&sink);
            async move {
                sink.lock()
                    .unwrap()
                    .push((delivery.event_id, delivery.attempt, delivery.event));
                Ok(())
            }
        },
    ))]);
    registry.migrate(&pool).await.unwrap();
    let id = publish(&pool, &Ping { n: 42 }).await;

    let dispatcher = Running::start(&pool, &registry, fast_config());
    eventually("delivery done", || {
        has_status(&pool, id, "feed.record", "done")
    })
    .await;
    dispatcher.stop().await;

    assert_eq!(*seen.lock().unwrap(), [(id, 1, Ping { n: 42 })]);
}

#[sqlx::test(migrations = false)]
async fn an_event_from_a_rolled_back_transaction_is_never_delivered(pool: PgPool) {
    let calls = Calls::default();
    let registry = registry([TestModule::new("feed").subscribe(counting("a", &calls))]);
    registry.migrate(&pool).await.unwrap();

    let mut tx = pool.begin().await.unwrap();
    let rolled_back = ws_core::publish(&mut tx, &Ping { n: 1 }).await.unwrap();
    tx.rollback().await.unwrap();
    // Delivered after the rolled-back one would have been, so once it is
    // done the dispatcher has had every chance to deliver the first.
    let marker = publish(&pool, &Ping { n: 2 }).await;

    let dispatcher = Running::start(&pool, &registry, fast_config());
    eventually("marker done", || {
        has_status(&pool, marker, "feed.a", "done")
    })
    .await;
    dispatcher.stop().await;

    assert_eq!(calls.count(rolled_back), 0);
    assert_eq!(calls.total(), 1);
    assert_eq!(count(&pool, "SELECT count(*) FROM ws_core.events").await, 1);
}

#[sqlx::test(migrations = false)]
async fn a_failing_handler_goes_dead_while_its_sibling_succeeds_once(pool: PgPool) {
    let (flaky, steady) = (Calls::default(), Calls::default());
    let registry = registry([TestModule::new("feed")
        .subscribe(failing("flaky", &flaky))
        .subscribe(counting("steady", &steady))]);
    registry.migrate(&pool).await.unwrap();
    let id = publish(&pool, &Ping { n: 1 }).await;

    let config = fast_config();
    let dispatcher = Running::start(&pool, &registry, config.clone());
    eventually("flaky dead and steady done", || async {
        has_status(&pool, id, "feed.flaky", "dead").await
            && has_status(&pool, id, "feed.steady", "done").await
    })
    .await;
    dispatcher.stop().await;

    let dead = delivery(&pool, id, "feed.flaky").await.unwrap();
    assert_eq!(dead.attempts, i32::try_from(config.max_attempts).unwrap());
    assert_eq!(dead.last_error.as_deref(), Some("boom"));
    assert_eq!(flaky.count(id), config.max_attempts);

    let done = delivery(&pool, id, "feed.steady").await.unwrap();
    assert_eq!(done.attempts, 1);
    assert_eq!(steady.count(id), 1);
}

/// The SQL block of `docs/data-export-and-deletion.md` whose first line is
/// `first`, so the test runs exactly what an operator reads. The text comes
/// from the repository, not from input, so it is safe to run as SQL.
fn documented_sql(first: &str) -> String {
    const DOC: &str = include_str!("../../../docs/data-export-and-deletion.md");
    DOC.split("```sql\n")
        .skip(1)
        .filter_map(|block| block.split("```").next())
        .find(|block| block.starts_with(first))
        .unwrap_or_else(|| panic!("no SQL block starting with {first:?}"))
        .to_owned()
}

#[sqlx::test(migrations = false)]
async fn an_operator_restarts_a_dead_delivery(pool: PgPool) {
    let broken = Arc::new(AtomicBool::new(true));
    let calls = Calls::default();
    let (flag, recorder) = (Arc::clone(&broken), calls.clone());
    let registry = registry([TestModule::new("feed").subscribe(Subscription::new(
        "fixable",
        move |_state, delivery: Delivery<Ping>| {
            let (flag, calls) = (Arc::clone(&flag), recorder.clone());
            async move {
                calls.record(delivery.event_id);
                if flag.load(Ordering::SeqCst) {
                    return Err::<(), HandlerError>("broken".into());
                }
                Ok(())
            }
        },
    ))]);
    registry.migrate(&pool).await.unwrap();
    let id = publish(&pool, &Ping { n: 1 }).await;
    let other = publish(&pool, &Ping { n: 2 }).await;

    let config = fast_config();
    let dispatcher = Running::start(&pool, &registry, config.clone());
    eventually("both dead", || async {
        has_status(&pool, id, "feed.fixable", "dead").await
            && has_status(&pool, other, "feed.fixable", "dead").await
    })
    .await;
    dispatcher.stop().await;

    // The inspection query lists both. The test reads its columns but the
    // time through a wrapping query, as it has no date type to decode into.
    let inspect = documented_sql("-- Dead deliveries");
    let inspect = inspect.trim_end().trim_end_matches(';');
    let listed: Vec<(Uuid, String, i32, Option<String>)> = sqlx::query_as(sqlx::AssertSqlSafe(
        format!("SELECT event_id, handler, attempts, last_error FROM ({inspect}) AS dead"),
    ))
    .fetch_all(&pool)
    .await
    .unwrap();
    let max = i32::try_from(config.max_attempts).unwrap();
    let mut ids: Vec<Uuid> = listed.iter().map(|row| row.0).collect();
    ids.sort();
    let mut expected = vec![id, other];
    expected.sort();
    assert_eq!(ids, expected);
    assert!(
        listed
            .iter()
            .all(|row| row.1 == "feed.fixable" && row.2 == max)
    );
    assert!(listed.iter().all(|row| row.3.as_deref() == Some("broken")));

    // The cause is fixed, and the operator starts one delivery again.
    broken.store(false, Ordering::SeqCst);
    let recover = documented_sql("-- Start one dead delivery again");
    let changed = sqlx::query(sqlx::AssertSqlSafe(recover.clone()))
        .bind(id)
        .bind("feed.fixable")
        .execute(&pool)
        .await
        .unwrap()
        .rows_affected();
    assert_eq!(changed, 1);
    let (attempts, due): (i32, bool) = sqlx::query_as(
        "SELECT attempts, next_attempt_at <= now() FROM ws_core.deliveries
         WHERE event_id = $1 AND handler = 'feed.fixable'",
    )
    .bind(id)
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!((attempts, due), (0, true));
    // Running it again changes nothing: the delivery is no longer dead.
    let again = sqlx::query(sqlx::AssertSqlSafe(recover.clone()))
        .bind(id)
        .bind("feed.fixable")
        .execute(&pool)
        .await
        .unwrap()
        .rows_affected();
    assert_eq!(again, 0);

    let dispatcher = Running::start(&pool, &registry, config);
    eventually("restarted delivery done", || {
        has_status(&pool, id, "feed.fixable", "done")
    })
    .await;
    dispatcher.stop().await;
    let row = delivery(&pool, id, "feed.fixable").await.unwrap();
    assert_eq!(row.attempts, 1, "the count started again");
    assert_eq!(row.last_error, None);
    assert!(
        has_status(&pool, other, "feed.fixable", "dead").await,
        "only that delivery"
    );
    assert_eq!(calls.count(id), u32::try_from(max).unwrap() + 1);
}

#[sqlx::test(migrations = false)]
async fn a_handler_that_fails_once_succeeds_on_retry(pool: PgPool) {
    let calls = Calls::default();
    let recorder = calls.clone();
    let registry = registry([TestModule::new("feed").subscribe(Subscription::new(
        "second_time",
        move |_state, delivery: Delivery<Ping>| {
            let calls = recorder.clone();
            async move {
                calls.record(delivery.event_id);
                if delivery.attempt == 1 {
                    return Err::<(), HandlerError>("first attempt fails".into());
                }
                Ok(())
            }
        },
    ))]);
    registry.migrate(&pool).await.unwrap();
    let id = publish(&pool, &Ping { n: 1 }).await;

    let dispatcher = Running::start(&pool, &registry, fast_config());
    eventually("retry done", || {
        has_status(&pool, id, "feed.second_time", "done")
    })
    .await;
    dispatcher.stop().await;

    let row = delivery(&pool, id, "feed.second_time").await.unwrap();
    assert_eq!(row.attempts, 2);
    assert_eq!(row.last_error, None, "success clears the error");
    assert_eq!(calls.count(id), 2);
}

#[sqlx::test(migrations = false)]
async fn a_panicking_handler_does_not_stop_the_dispatcher(pool: PgPool) {
    let steady = Calls::default();
    let registry = registry([TestModule::new("feed")
        .subscribe(Subscription::new(
            "bomb",
            |_state, _delivery: Delivery<Ping>| async { panic!("kaboom") },
        ))
        .subscribe(counting("steady", &steady))]);
    registry.migrate(&pool).await.unwrap();
    let first = publish(&pool, &Ping { n: 1 }).await;

    let dispatcher = Running::start(&pool, &registry, fast_config());
    eventually("bomb dead", || {
        has_status(&pool, first, "feed.bomb", "dead")
    })
    .await;
    // Published after the panics, so only a live dispatcher delivers it.
    let second = publish(&pool, &Ping { n: 2 }).await;
    eventually("second done", || {
        has_status(&pool, second, "feed.steady", "done")
    })
    .await;
    dispatcher.stop().await;

    let dead = delivery(&pool, first, "feed.bomb").await.unwrap();
    assert_eq!(dead.last_error.as_deref(), Some("handler panicked: kaboom"));
    assert_eq!(steady.count(first), 1);
    assert_eq!(steady.count(second), 1);
}

/// Counts its drops, so a test can see when a handler future was dropped.
struct DropGuard(Arc<AtomicU32>);

impl Drop for DropGuard {
    fn drop(&mut self) {
        self.0.fetch_add(1, Ordering::SeqCst);
    }
}

#[sqlx::test(migrations = false)]
async fn a_handler_that_times_out_counts_as_failed(pool: PgPool) {
    let dropped = Arc::new(AtomicU32::new(0));
    let overlap = Arc::new(AtomicBool::new(false));
    let (guards, overlaps) = (dropped.clone(), overlap.clone());
    let registry = registry([TestModule::new("feed").subscribe(Subscription::new(
        "slow",
        move |_state, delivery: Delivery<Ping>| {
            let (dropped, overlap) = (guards.clone(), overlaps.clone());
            async move {
                // Every earlier attempt must have been dropped, not left
                // running in the background.
                if dropped.load(Ordering::SeqCst) < delivery.attempt - 1 {
                    overlap.store(true, Ordering::SeqCst);
                }
                let _guard = DropGuard(dropped);
                // check-allow(test-clock): a handler that never ends; the dispatcher's timeout cancels it.
                tokio::time::sleep(Duration::from_secs(3600)).await;
                Ok(())
            }
        },
    ))]);
    registry.migrate(&pool).await.unwrap();
    let id = publish(&pool, &Ping { n: 1 }).await;

    let config = DispatcherConfig {
        handler_timeout: Duration::from_millis(50),
        max_attempts: 2,
        ..fast_config()
    };
    let dispatcher = Running::start(&pool, &registry, config);
    eventually("slow dead", || has_status(&pool, id, "feed.slow", "dead")).await;
    dispatcher.stop().await;

    let dead = delivery(&pool, id, "feed.slow").await.unwrap();
    assert_eq!(dead.attempts, 2);
    assert_eq!(
        dead.last_error.as_deref(),
        Some("handler timed out after 50ms")
    );
    assert!(
        !overlap.load(Ordering::SeqCst),
        "a timed-out handler was still running when its retry started"
    );
    assert_eq!(dropped.load(Ordering::SeqCst), 2);
}

#[sqlx::test(migrations = false)]
async fn a_final_attempt_whose_lease_expired_goes_dead(pool: PgPool) {
    let calls = Calls::default();
    let registry = registry([TestModule::new("feed").subscribe(counting("a", &calls))]);
    registry.migrate(&pool).await.unwrap();
    let id = publish(&pool, &Ping { n: 1 }).await;
    let config = fast_config();
    // The final attempt was claimed, then its process died before it
    // recorded a result, and the lease has expired.
    sqlx::query(
        "UPDATE ws_core.deliveries \
         SET attempts = $2, last_error = 'boom', next_attempt_at = now() - interval '1 minute' \
         WHERE event_id = $1",
    )
    .bind(id)
    .bind(i32::try_from(config.max_attempts).unwrap())
    .execute(&pool)
    .await
    .unwrap();

    let dispatcher = Running::start(&pool, &registry, config.clone());
    eventually("delivery settled", || async {
        delivery(&pool, id, "feed.a")
            .await
            .is_some_and(|d| d.status != "pending")
    })
    .await;
    dispatcher.stop().await;

    let dead = delivery(&pool, id, "feed.a").await.unwrap();
    assert_eq!(dead.status, "dead");
    assert_eq!(dead.attempts, i32::try_from(config.max_attempts).unwrap());
    assert_eq!(
        dead.last_error.as_deref(),
        Some(
            "lease of the final attempt expired without a recorded result; \
             last recorded error: boom"
        )
    );
    assert_eq!(calls.total(), 0);
}

#[sqlx::test(migrations = false)]
async fn a_stale_result_does_not_overwrite_a_newer_claim(pool: PgPool) {
    // Each handler simulates another dispatcher that claimed the pair again
    // after this attempt's lease expired. The result of this attempt then
    // arrives late and must change nothing.
    fn reclaimed_then(handler: &'static str, fail: bool, calls: &Calls) -> Subscription {
        let calls = calls.clone();
        Subscription::new(handler, move |state, delivery: Delivery<Ping>| {
            let calls = calls.clone();
            async move {
                sqlx::query(
                    "UPDATE ws_core.deliveries \
                     SET attempts = attempts + 1, last_error = 'newer claim', \
                         next_attempt_at = now() + interval '1 hour' \
                     WHERE event_id = $1 AND handler = $2",
                )
                .bind(delivery.event_id)
                .bind(format!("feed.{handler}"))
                .execute(state.pool())
                .await?;
                calls.record(delivery.event_id);
                if fail {
                    return Err::<(), HandlerError>("boom".into());
                }
                Ok(())
            }
        })
    }

    let calls = Calls::default();
    let registry = registry([TestModule::new("feed")
        .subscribe(reclaimed_then("succeeds", false, &calls))
        .subscribe(reclaimed_then("fails", true, &calls))]);
    registry.migrate(&pool).await.unwrap();
    let id = publish(&pool, &Ping { n: 1 }).await;

    let dispatcher = Running::start(&pool, &registry, fast_config());
    eventually("both handlers called", || async { calls.count(id) == 2 }).await;
    // stop() returns only after the batch recorded its results.
    dispatcher.stop().await;

    for handler in ["feed.succeeds", "feed.fails"] {
        let row = delivery(&pool, id, handler).await.unwrap();
        assert_eq!(row.status, "pending", "{handler}");
        assert_eq!(row.attempts, 2, "{handler}");
        assert_eq!(row.last_error.as_deref(), Some("newer claim"), "{handler}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_payload_that_does_not_decode_counts_as_failed(pool: PgPool) {
    let calls = Calls::default();
    let registry = registry([TestModule::new("feed").subscribe(counting("a", &calls))]);
    registry.migrate(&pool).await.unwrap();
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO ws_core.events (id, topic, payload, occurred_at, accounts_recorded) \
         VALUES ($1, 'test.ping', '{\"n\": \"text\"}', now(), true)",
    )
    .bind(id)
    .execute(&pool)
    .await
    .unwrap();
    sqlx::query("INSERT INTO ws_core.deliveries (event_id, handler) VALUES ($1, 'feed.a')")
        .bind(id)
        .execute(&pool)
        .await
        .unwrap();

    let dispatcher = Running::start(&pool, &registry, fast_config());
    eventually("undecodable dead", || {
        has_status(&pool, id, "feed.a", "dead")
    })
    .await;
    dispatcher.stop().await;

    let dead = delivery(&pool, id, "feed.a").await.unwrap();
    assert!(dead.last_error.unwrap().starts_with("event payload:"));
    assert_eq!(calls.total(), 0);
}

#[sqlx::test(migrations = false)]
async fn late_subscribers_and_unsubscribed_events_get_nothing(pool: PgPool) {
    let before = registry([TestModule::new("feed")]);
    before.migrate(&pool).await.unwrap();
    let unheard = publish(&pool, &Ping { n: 1 }).await;
    assert_eq!(count(&pool, "SELECT count(*) FROM ws_core.events").await, 1);
    assert_eq!(
        count(&pool, "SELECT count(*) FROM ws_core.deliveries").await,
        0
    );

    let calls = Calls::default();
    let after = registry([TestModule::new("feed").subscribe(counting("a", &calls))]);
    after.migrate(&pool).await.unwrap();
    let heard = publish(&pool, &Ping { n: 2 }).await;

    let dispatcher = Running::start(&pool, &after, fast_config());
    eventually("heard done", || has_status(&pool, heard, "feed.a", "done")).await;
    dispatcher.stop().await;

    assert_eq!(calls.count(unheard), 0);
    assert_eq!(calls.count(heard), 1);
}

#[sqlx::test(migrations = false)]
async fn concurrent_dispatchers_never_overlap_and_deliver_everything(pool: PgPool) {
    const EVENTS: u32 = 200;
    const HANDLERS: [&str; 2] = ["a", "b"];

    let in_flight: Arc<Mutex<HashSet<(Uuid, &'static str)>>> = Arc::default();
    let overlap = Arc::new(AtomicBool::new(false));
    let calls: Vec<Calls> = HANDLERS.iter().map(|_| Calls::default()).collect();

    let mut module = TestModule::new("feed");
    for (handler, calls) in HANDLERS.into_iter().zip(&calls) {
        let (in_flight, overlap, calls) = (in_flight.clone(), overlap.clone(), calls.clone());
        module = module.subscribe(Subscription::new(
            handler,
            move |_state, d: Delivery<Ping>| {
                let (in_flight, overlap, calls) =
                    (in_flight.clone(), overlap.clone(), calls.clone());
                async move {
                    if !in_flight.lock().unwrap().insert((d.event_id, handler)) {
                        overlap.store(true, Ordering::SeqCst);
                    }
                    // Stay in flight across an await so overlapping claims
                    // would show up.
                    tokio::task::yield_now().await;
                    calls.record(d.event_id);
                    in_flight.lock().unwrap().remove(&(d.event_id, handler));
                    Ok(())
                }
            },
        ));
    }
    let registry = registry([module]);
    registry.migrate(&pool).await.unwrap();

    let mut ids = Vec::new();
    for n in 0..EVENTS {
        ids.push(publish(&pool, &Ping { n }).await);
    }

    let config = DispatcherConfig {
        batch_size: 8,
        ..fast_config()
    };
    let first = Running::start(&pool, &registry, config.clone());
    let second = Running::start(&pool, &registry, config);
    eventually("all deliveries done", || async {
        count(
            &pool,
            "SELECT count(*) FROM ws_core.deliveries WHERE status <> 'done'",
        )
        .await
            == 0
    })
    .await;
    first.stop().await;
    second.stop().await;

    assert!(
        !overlap.load(Ordering::SeqCst),
        "a pair was delivered concurrently"
    );
    assert_eq!(
        count(&pool, "SELECT count(*) FROM ws_core.deliveries").await,
        i64::from(EVENTS) * 2
    );
    for calls in &calls {
        let seen = calls.snapshot();
        assert_eq!(seen.len(), ids.len());
        for id in &ids {
            assert_eq!(
                seen.get(id),
                Some(&1),
                "event {id} not delivered exactly once"
            );
        }
    }
}

#[sqlx::test(migrations = false)]
async fn shutdown_interrupts_an_idle_dispatcher(pool: PgPool) {
    let calls = Calls::default();
    let registry = registry([TestModule::new("feed").subscribe(counting("a", &calls))]);
    registry.migrate(&pool).await.unwrap();
    let id = publish(&pool, &Ping { n: 1 }).await;

    let config = DispatcherConfig {
        poll_interval: Duration::from_secs(3600),
        ..fast_config()
    };
    let dispatcher = Running::start(&pool, &registry, config);
    // After this delivery the next round finds nothing and the dispatcher
    // goes to sleep for an hour. stop() fails unless cancel cuts that short.
    eventually("delivery done", || has_status(&pool, id, "feed.a", "done")).await;
    dispatcher.stop().await;
}

#[sqlx::test(migrations = false)]
async fn shutdown_lets_the_running_handler_finish(pool: PgPool) {
    let started = Arc::new(tokio::sync::Notify::new());
    let release = Arc::new(tokio::sync::Notify::new());
    let (started_tx, release_rx) = (started.clone(), release.clone());
    let registry = registry([TestModule::new("feed").subscribe(Subscription::new(
        "gate",
        move |_state, _delivery: Delivery<Ping>| {
            let (started, release) = (started_tx.clone(), release_rx.clone());
            async move {
                started.notify_one();
                release.notified().await;
                Ok(())
            }
        },
    ))]);
    registry.migrate(&pool).await.unwrap();
    let id = publish(&pool, &Ping { n: 1 }).await;

    let dispatcher = Running::start(&pool, &registry, fast_config());
    started.notified().await;
    // Cancel while the handler is still blocked, then let it finish.
    dispatcher.cancel();
    release.notify_one();
    dispatcher.stop().await;

    assert!(has_status(&pool, id, "feed.gate", "done").await);
}
