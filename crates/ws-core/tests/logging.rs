//! What the dispatcher logs when the database fails: the error's kind,
//! SQLSTATE and constraint, never its message, which can quote values. And
//! what it logs when the lease of a final attempt expires: never the error
//! text stored with the delivery.
//!
//! A trigger makes the database fail with a message that holds a marker.
//! The log lines are captured by a subscriber of this test, which stops the
//! dispatcher once the line it waits for was logged.

use crate::common;

use std::fmt::Write as _;
use std::sync::{Arc, Mutex};

use common::{Ping, TestModule, WAIT_LIMIT, fast_config, publish, registry};
use sqlx::PgPool;
use tokio_util::sync::CancellationToken;
use tracing::field::{Field, Visit};
use tracing::span::{Attributes, Id, Record};
use tracing::{Event, Metadata, Subscriber};
use ws_core::{AppState, Delivery, Dispatcher, Subscription};

/// The value a database message would quote.
const MARKER: &str = "00112233445566778899aabbccddeeff";

/// Collects every event of `ws-core` as one line of `name=value` fields,
/// and cancels `stop` once a line holds `until`.
struct Capture {
    lines: Arc<Mutex<Vec<String>>>,
    until: &'static str,
    stop: CancellationToken,
}

struct Line(String);

impl Visit for Line {
    fn record_debug(&mut self, field: &Field, value: &dyn std::fmt::Debug) {
        let _ = write!(self.0, " {}={value:?}", field.name());
    }

    fn record_str(&mut self, field: &Field, value: &str) {
        let _ = write!(self.0, " {}={value}", field.name());
    }
}

impl Subscriber for Capture {
    fn enabled(&self, _: &Metadata<'_>) -> bool {
        true
    }

    fn new_span(&self, _: &Attributes<'_>) -> Id {
        Id::from_u64(1)
    }

    fn record(&self, _: &Id, _: &Record<'_>) {}

    fn record_follows_from(&self, _: &Id, _: &Id) {}

    fn event(&self, event: &Event<'_>) {
        // Only the dispatcher's own lines. The database client logs the
        // statements it runs, the test's trigger among them.
        if !event.metadata().target().starts_with("ws_core") {
            return;
        }
        let mut line = Line(String::new());
        event.record(&mut line);
        if line.0.contains(self.until) {
            self.stop.cancel();
        }
        self.lines
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .push(line.0);
    }

    fn enter(&self, _: &Id) {}

    fn exit(&self, _: &Id) {}
}

/// Runs a dispatcher for `registry` on this thread until it logs a line
/// that holds `until`, and returns every line it logged.
async fn logs_until(
    pool: &PgPool,
    registry: &ws_core::ModuleRegistry,
    until: &'static str,
) -> Vec<String> {
    let lines = Arc::new(Mutex::new(Vec::new()));
    let stop = CancellationToken::new();
    let capture = Capture {
        lines: Arc::clone(&lines),
        until,
        stop: stop.clone(),
    };
    let dispatcher = Dispatcher::new(AppState::new(pool.clone()), registry, fast_config()).unwrap();
    {
        // The test runtime runs every task on this thread, so the
        // dispatcher and its delivery tasks log to this subscriber.
        let _guard = tracing::subscriber::set_default(capture);
        tokio::time::timeout(WAIT_LIMIT, dispatcher.run(stop))
            .await
            .unwrap_or_else(|_| panic!("the dispatcher never logged {until:?}"));
    }
    lines
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .clone()
}

fn the_line<'a>(lines: &'a [String], message: &str) -> &'a str {
    lines
        .iter()
        .find(|line| line.contains(message))
        .unwrap_or_else(|| panic!("no line {message:?} in {lines:?}"))
}

#[sqlx::test(migrations = false)]
async fn a_failed_round_logs_no_database_message(pool: PgPool) {
    let registry = registry([
        TestModule::new("feed").subscribe(common::counting("count", &common::Calls::default()))
    ]);
    registry.migrate(&pool).await.unwrap();
    // Every update of the deliveries fails, also one that matches no row,
    // so the first statement of each round fails.
    sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
        "CREATE FUNCTION public.refuse() RETURNS trigger LANGUAGE plpgsql AS $$
         BEGIN RAISE EXCEPTION 'refused for {MARKER}'; END $$;
         CREATE TRIGGER refuse BEFORE UPDATE ON ws_core.deliveries
         FOR EACH STATEMENT EXECUTE FUNCTION public.refuse();"
    )))
    .execute(&pool)
    .await
    .unwrap();

    let lines = logs_until(&pool, &registry, "dispatcher round failed").await;
    let line = the_line(&lines, "dispatcher round failed");
    assert!(line.contains("SQLSTATE P0001"), "{line}");
    for line in &lines {
        assert!(!line.contains(MARKER), "{line}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_failed_result_write_logs_no_database_message(pool: PgPool) {
    // The handler succeeds, and makes the write of its result fail.
    let handler = Subscription::new("arm", |state: AppState, _: Delivery<Ping>| async move {
        sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
            "CREATE FUNCTION public.refuse() RETURNS trigger LANGUAGE plpgsql AS $$
             BEGIN RAISE EXCEPTION 'refused for {MARKER}'; END $$;
             CREATE TRIGGER refuse BEFORE UPDATE ON ws_core.deliveries
             FOR EACH ROW EXECUTE FUNCTION public.refuse();"
        )))
        .execute(state.pool())
        .await?;
        Ok(())
    });
    let registry = registry([TestModule::new("feed").subscribe(handler)]);
    registry.migrate(&pool).await.unwrap();
    publish(&pool, &Ping { n: 1 }).await;

    let lines = logs_until(&pool, &registry, "could not record delivery result").await;
    let line = the_line(&lines, "could not record delivery result");
    assert!(line.contains("SQLSTATE P0001"), "{line}");
    for line in &lines {
        assert!(!line.contains(MARKER), "{line}");
    }
}

#[sqlx::test(migrations = false)]
async fn an_expired_final_lease_logs_no_stored_error(pool: PgPool) {
    let registry = registry([
        TestModule::new("feed").subscribe(common::counting("a", &common::Calls::default()))
    ]);
    registry.migrate(&pool).await.unwrap();
    let id = publish(&pool, &Ping { n: 1 }).await;
    // The final attempt was claimed with an earlier error stored, then its
    // process died before it recorded a result, and the lease expired.
    sqlx::query(
        "UPDATE ws_core.deliveries \
         SET attempts = $2, last_error = $3, next_attempt_at = now() - interval '1 minute' \
         WHERE event_id = $1",
    )
    .bind(id)
    .bind(i32::try_from(fast_config().max_attempts).unwrap())
    .bind(format!("an earlier release wrote {MARKER}"))
    .execute(&pool)
    .await
    .unwrap();

    let lines = logs_until(&pool, &registry, "delivery is dead").await;
    let line = the_line(&lines, "delivery is dead");
    assert!(line.contains("feed.a"), "{line}");
    for line in &lines {
        assert!(!line.contains(MARKER), "{line}");
    }
}
