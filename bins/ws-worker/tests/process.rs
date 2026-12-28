//! Process-level smoke tests: the real `ws-worker` binary.

#![cfg(unix)]

use std::io::{BufRead, BufReader};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use sqlx::PgPool;

#[path = "../../ws-api/tests/common/template.rs"]
mod template;

/// Gives the test's database the hub's schema, so that a test waits for no
/// migration of the worker.
async fn migrate(pool: &PgPool) {
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    template::migrate(&registry, pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
}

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
        Self::start_with(database_url, &[])
    }

    /// Starts the worker with `settings` of the debug build, see the docs of
    /// `src/main.rs`.
    fn start_with(database_url: &str, settings: &[(&str, &str)]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ws-worker"))
            .envs(settings.iter().copied())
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
        self.wait_for(message, |_| true)
    }

    /// Waits for the first log line with this message about a task of
    /// `module`; the tasks of the modules start in any order.
    fn wait_for_task_log(&self, message: &str, module: &str) -> serde_json::Value {
        self.wait_for(message, |fields| fields["module"] == module)
    }

    fn wait_for(
        &self,
        message: &str,
        wanted: impl Fn(&serde_json::Value) -> bool,
    ) -> serde_json::Value {
        let deadline = Instant::now() + WAIT_LIMIT;
        loop {
            let left = deadline.saturating_duration_since(Instant::now());
            match self.logs.recv_timeout(left) {
                Ok(line) if line["fields"]["message"] == message && wanted(&line["fields"]) => {
                    return line;
                }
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
        let deadline = Instant::now() + WAIT_LIMIT;
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => return status,
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
                Ok(None) => panic!("ws-worker did not exit within {WAIT_LIMIT:?}"),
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

/// Waits until the worker has recorded itself among the programs.
async fn wait_until_reported(pool: &PgPool) {
    let deadline = Instant::now() + WAIT_LIMIT;
    loop {
        let programs = ws_core::running_programs(pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        if programs.iter().any(|p| p.name == "ws-worker" && !p.silent) {
            return;
        }
        assert!(Instant::now() < deadline, "the worker recorded no version");
        tokio::time::sleep(Duration::from_millis(10)).await;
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
    wait_until_reported(&pool).await;

    worker.terminate();
    let status = worker.wait_for_exit();
    assert!(status.success(), "ws-worker exited with {status}");
    worker.wait_for_log("stopped");
}

/// A log nobody reads any more, as after a crash of what collects it, is
/// lost, and the worker still stops when asked.
#[sqlx::test(migrations = false)]
async fn sigterm_after_the_reader_of_its_output_is_gone_exits_cleanly(pool: PgPool) {
    migrate(&pool).await;
    let (reader, writer) = std::io::pipe().unwrap_or_else(|err| panic!("{err}"));
    let stdout = writer.try_clone().unwrap_or_else(|err| panic!("{err}"));
    let child = Command::new(env!("CARGO_BIN_EXE_ws-worker"))
        .env("DATABASE_URL", database_url(&pool))
        .env("RUST_LOG", "info")
        .stdout(stdout)
        .stderr(writer)
        .spawn()
        .unwrap_or_else(|err| panic!("cannot start ws-worker: {err}"));
    let mut worker = Worker {
        child,
        logs: channel().1,
    };
    let started = BufReader::new(reader)
        .lines()
        .map_while(Result::ok)
        .any(|line| line.contains("dispatcher started"));
    assert!(started, "the output ended before the dispatcher started");

    worker.terminate();
    let status = worker.wait_for_exit();
    assert!(status.success(), "ws-worker exited with {status}");
}

/// The worker runs the tasks of the modules. Without a reviewer, the
/// comment review task says that comments wait, and that it has nothing to
/// run; the worker goes on delivering events.
#[sqlx::test(migrations = false)]
async fn runs_the_module_tasks(pool: PgPool) {
    let mut worker = Worker::start(&database_url(&pool));
    let started = worker.wait_for_task_log("starting a module task", "comments");
    assert_eq!(started["fields"]["task"], "review");
    worker.wait_for_log("comments: no reviewer is configured, so comments wait for one");
    let idle = worker.wait_for_task_log("a module task has nothing to run", "comments");
    assert_eq!(idle["fields"]["task"], "review");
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

/// One second to stop, where a deployment gives 40: the two tests below wait
/// until that time is over.
const SHORT_GRACE: (&str, &str) = ("WS_WORKER_TEST_GRACE_SECS", "1");

/// The worker stopped what did not end in the second of [`SHORT_GRACE`].
fn assert_stopped_at_the_deadline(worker: &mut Worker) {
    let status = worker.wait_for_exit();
    assert!(status.success(), "ws-worker exited with {status}");
    let line =
        worker.wait_for_log("the dispatcher or a module task did not stop in time and was stopped");
    assert_eq!(line["fields"]["grace_secs"], 1, "{line}");
    worker.wait_for_log("stopped");
}

#[sqlx::test(migrations = false)]
async fn sigterm_while_the_database_stalls_a_round_still_exits(pool: PgPool) {
    migrate(&pool).await;
    let mut worker = Worker::start_with(&database_url(&pool), &[SHORT_GRACE]);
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
    assert_stopped_at_the_deadline(&mut worker);
    stall.rollback().await.unwrap_or_else(|err| panic!("{err}"));
}

/// A module task that panics, or returns before the signal, stops the
/// worker with a status other than 0 and a log line that names the task.
#[sqlx::test(migrations = false)]
async fn a_task_that_panics_or_returns_stops_the_worker_with_a_failure(pool: PgPool) {
    migrate(&pool).await;
    for fault in ["panic", "return"] {
        let mut worker =
            Worker::start_with(&database_url(&pool), &[("WS_WORKER_TEST_FAULT", fault)]);
        let line = worker
            .wait_for_log("a module task ended before the shutdown signal, so the worker stops");
        assert_eq!(line["level"], "ERROR", "{line}");
        assert_eq!(line["fields"]["module"], "test", "{line}");
        assert_eq!(line["fields"]["task"], "fault", "{line}");
        assert_eq!(line["fields"]["panicked"], fault == "panic", "{line}");
        let status = worker.wait_for_exit();
        assert_eq!(
            status.code(),
            Some(1),
            "{fault}: ws-worker exited with {status}"
        );
        worker.wait_for_log("ws-worker failed");
    }
}

/// A task that never returns and ignores the signal does not keep the
/// worker from exiting within its bound.
#[sqlx::test(migrations = false)]
async fn sigterm_with_a_task_that_never_returns_still_exits(pool: PgPool) {
    migrate(&pool).await;
    let mut worker = Worker::start_with(
        &database_url(&pool),
        &[("WS_WORKER_TEST_FAULT", "hang"), SHORT_GRACE],
    );
    worker.wait_for_log("dispatcher started");
    worker.terminate();
    assert_stopped_at_the_deadline(&mut worker);
}

/// A worker that thinks a part is closed ends partnerships and sends the wrong
/// pushes, and nobody would notice.
#[sqlx::test(migrations = false)]
async fn the_worker_runs_only_beside_a_hub_that_opened_the_same_parts(pool: PgPool) {
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    registry
        .migrate(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let hub = async |host: &str, open_parts| {
        let hub = ws_core::Program {
            host: host.to_owned(),
            ..ws_app::this_program("ws-api", open_parts)
        };
        let reported = hub.report(&pool).await;
        reported.unwrap_or_else(|err| panic!("{err}"));
    };
    let refusal =
        |reason: &str| format!("{reason}: give both the same settings and start both again");
    // One that stopped, and one whose release did not know these settings.
    hub("gone", vec!["WS_OPEN_PROJECTS"]).await;
    hub("old", Vec::new()).await;
    sqlx::raw_sql(
        "UPDATE ws_core.programs SET last_seen = now() - interval '4 minutes' WHERE host = 'gone';
         UPDATE ws_core.programs SET open_parts = NULL WHERE host = 'old'",
    )
    .execute(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    hub("hub-1", vec!["WS_OPEN_VOICES"]).await;

    let url = database_url(&pool);
    let reason = "the hub on hub-1 opened WS_OPEN_VOICES and this worker nothing";
    let mut worker = Worker::start(&url);
    assert_eq!(worker.wait_for_exit().code(), Some(1));
    let begun = |line: &serde_json::Value| line["fields"]["message"] == "starting a module task";
    let (work, failed): (Vec<_>, Vec<_>) = worker.logs.iter().partition(begun);
    assert!(work.is_empty(), "{work:?}");
    let failed = failed.last().map(|line| line["fields"]["error"].clone());
    assert_eq!(failed, Some(refusal(reason).into()));

    let mut worker = Worker::start_with(&url, &[("WS_OPEN_VOICES", "on")]);
    let open = worker.wait_for_log("which parts are open");
    assert_eq!(open["fields"]["voices"], true, "{open}");
    wait_until_reported(&pool).await;
    // The hub alone starts again with another setting.
    hub("hub-1", Vec::new()).await;
    let reason = "the hub on hub-1 opened nothing and this worker WS_OPEN_VOICES";
    let failed = worker.wait_for_log("ws-worker failed");
    assert_eq!(failed["fields"]["error"], refusal(reason));
    assert_eq!(worker.wait_for_exit().code(), Some(1));
}

#[test]
fn a_setting_it_cannot_use_fails_with_a_clear_message() {
    let texts = "WS_API_LEGAL_TEXTS_DIR";
    for (set, reason) in [
        (vec![], "DATABASE_URL: is not set"),
        (
            vec![
                ("DATABASE_URL", "postgres://127.0.0.1/none"),
                (texts, "/no/such/folder"),
            ],
            "WS_API_LEGAL_TEXTS_DIR: /no/such/folder: ",
        ),
        (
            vec![
                ("DATABASE_URL", "postgres://127.0.0.1/none"),
                ("WS_OPEN_PAID_WORK", "on"),
            ],
            "WS_OPEN_PAID_WORK: is `on` and needs WS_OPEN_VOICES=on too",
        ),
    ] {
        let output = Command::new(env!("CARGO_BIN_EXE_ws-worker"))
            .env_remove("DATABASE_URL")
            .envs(set)
            .output()
            .unwrap_or_else(|err| panic!("cannot run ws-worker: {err}"));
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let said = String::from_utf8_lossy(&output.stderr);
        let expected = format!("ws-worker: invalid configuration: {reason}");
        assert!(said.starts_with(&expected), "{said}");
    }
}
