//! Process-level smoke tests: the real `ws-worker` binary.

#![cfg(unix)]

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use sqlx::PgPool;

/// Upper bound for any wait. Tests that pass never wait this long.
const WAIT_LIMIT: Duration = Duration::from_secs(30);

/// The URL of the database `sqlx::test` created for this test.
fn database_url(pool: &PgPool) -> String {
    let base = std::env::var("DATABASE_URL").unwrap_or_else(|err| panic!("DATABASE_URL: {err}"));
    let database = pool
        .connect_options()
        .get_database()
        .unwrap_or_else(|| panic!("the test pool has no database name"))
        .to_owned();
    // Keeps query options such as `sslmode`. The database name is the last
    // path segment before the query.
    let (location, query) = match base.split_once('?') {
        Some((location, query)) => (location, format!("?{query}")),
        None => (base.as_str(), String::new()),
    };
    let (server, _) = location
        .rsplit_once('/')
        .unwrap_or_else(|| panic!("DATABASE_URL has no database name"));
    format!("{server}/{database}{query}")
}

/// The key of the advisory lock that ws-core's migration runner takes
/// (`MIGRATION_LOCK_KEY` in `crates/ws-core/src/migrate.rs`).
const MIGRATION_LOCK_KEY: i64 = 0x7773_5f63_6f72_6501;

/// Waits until a backend of `application_name` in this test's database
/// waits for a lock of `locktype`.
async fn wait_until_blocked(pool: &PgPool, application_name: &str, locktype: &str) {
    let deadline = Instant::now() + WAIT_LIMIT;
    loop {
        let blocked: bool = sqlx::query_scalar(
            "SELECT EXISTS (
                SELECT 1 FROM pg_locks l JOIN pg_stat_activity a ON a.pid = l.pid
                WHERE a.datname = current_database() AND a.application_name = $1
                    AND l.locktype = $2 AND NOT l.granted
            )",
        )
        .bind(application_name)
        .bind(locktype)
        .fetch_one(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        if blocked {
            return;
        }
        assert!(
            Instant::now() < deadline,
            "{application_name} never waited for a {locktype} lock"
        );
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
}

/// A running `ws-worker` whose JSON log lines arrive on a channel.
struct Worker {
    child: Child,
    logs: Receiver<serde_json::Value>,
}

impl Worker {
    fn start(database_url: &str) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ws-worker"))
            .env("DATABASE_URL", database_url)
            .env("WS_LOG_FORMAT", "json")
            .env("RUST_LOG", "info")
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap_or_else(|err| panic!("cannot start ws-worker: {err}"));
        let stdout = child.stdout.take().unwrap_or_else(|| panic!("no stdout"));
        let (sender, logs) = channel();
        thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                let value = serde_json::from_str(&line)
                    .unwrap_or_else(|err| panic!("log line is not JSON ({err}): {line}"));
                if sender.send(value).is_err() {
                    break;
                }
            }
        });
        Self { child, logs }
    }

    /// Waits for the first log line with this message and returns it.
    fn wait_for_log(&self, message: &str) -> serde_json::Value {
        let deadline = Instant::now() + WAIT_LIMIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.logs.recv_timeout(left) {
                Ok(line) if line["fields"]["message"] == message => return line,
                Ok(_) => {}
                Err(err) => panic!("no {message:?} log line: {err}"),
            }
        }
    }

    fn terminate(&self) {
        let status = Command::new("kill")
            .args(["-TERM", &self.child.id().to_string()])
            .status()
            .unwrap_or_else(|err| panic!("cannot run kill: {err}"));
        assert!(status.success(), "kill failed: {status}");
    }

    fn wait_for_exit(&mut self) -> ExitStatus {
        self.wait_for_exit_within(WAIT_LIMIT)
    }

    fn wait_for_exit_within(&mut self, limit: Duration) -> ExitStatus {
        let deadline = Instant::now() + limit;
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => return status,
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
                Ok(None) => panic!("ws-worker did not exit within {limit:?}"),
                Err(err) => panic!("waiting for ws-worker: {err}"),
            }
        }
    }
}

impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[sqlx::test(migrations = false)]
async fn runs_until_sigterm_then_exits_cleanly(pool: PgPool) {
    let mut worker = Worker::start(&database_url(&pool));
    worker.wait_for_log("dispatcher started");

    // The worker migrated the database before it started dispatching.
    let migrated: bool = sqlx::query_scalar("SELECT to_regclass('ws_core.deliveries') IS NOT NULL")
        .fetch_one(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert!(migrated);

    worker.terminate();
    let status = worker.wait_for_exit();
    assert!(status.success(), "ws-worker exited with {status}");
    worker.wait_for_log("stopped");
}

/// The worker runs the tasks of the modules. Without a reviewer, the
/// comment review task says that comments wait, and returns; the worker
/// goes on delivering events.
#[sqlx::test(migrations = false)]
async fn runs_the_module_tasks(pool: PgPool) {
    let mut worker = Worker::start(&database_url(&pool));
    let started = worker.wait_for_log("starting a module task");
    assert_eq!(started["fields"]["module"], "comments");
    assert_eq!(started["fields"]["task"], "review");
    worker.wait_for_log("comments: no reviewer is configured, so comments wait for one");
    let status = worker
        .child
        .try_wait()
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(status, None, "ws-worker exited without a signal");
    worker.terminate();
    let status = worker.wait_for_exit();
    assert!(status.success(), "ws-worker exited with {status}");
}

#[sqlx::test(migrations = false)]
async fn sigterm_while_the_worker_waits_for_the_migration_lock_exits_cleanly(pool: PgPool) {
    // Another process holds the migration lock, so ws-worker waits at
    // startup.
    let mut holder = pool.acquire().await.unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(MIGRATION_LOCK_KEY)
        .execute(&mut *holder)
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    let mut worker = Worker::start(&database_url(&pool));
    wait_until_blocked(&pool, "ws-worker", "advisory").await;

    worker.terminate();
    let status = worker.wait_for_exit();
    assert!(status.success(), "ws-worker exited with {status}");
    worker.wait_for_log("stopped");
}

/// The longest a worker may take to exit after SIGTERM: the default
/// handler timeout (30 s) plus the shutdown margin (10 s) plus the pool
/// close bound (5 s), plus slack for a slow machine.
const SHUTDOWN_BOUND: Duration = Duration::from_secs(60);

#[sqlx::test(migrations = false)]
async fn sigterm_while_the_database_stalls_a_round_still_exits(pool: PgPool) {
    let mut worker = Worker::start(&database_url(&pool));
    worker.wait_for_log("dispatcher started");

    // Stall the dispatcher: its next round waits for this lock and would
    // never finish on its own while the test holds it.
    let mut stall = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("LOCK TABLE ws_core.deliveries IN ACCESS EXCLUSIVE MODE")
        .execute(&mut *stall)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    wait_until_blocked(&pool, "ws-worker", "relation").await;

    worker.terminate();
    let status = worker.wait_for_exit_within(SHUTDOWN_BOUND);
    assert!(status.success(), "ws-worker exited with {status}");
    worker.wait_for_log("the dispatcher did not finish its round in time and was stopped");
    worker.wait_for_log("stopped");
    stall.rollback().await.unwrap_or_else(|err| panic!("{err}"));
}

#[test]
fn missing_database_url_fails_with_a_clear_message() {
    let output = Command::new(env!("CARGO_BIN_EXE_ws-worker"))
        .env_remove("DATABASE_URL")
        .output()
        .unwrap_or_else(|err| panic!("cannot run ws-worker: {err}"));
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert_eq!(
        String::from_utf8_lossy(&output.stderr).trim(),
        "ws-worker: invalid configuration: DATABASE_URL: is not set"
    );
}
