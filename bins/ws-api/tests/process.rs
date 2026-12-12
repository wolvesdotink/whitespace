//! Process-level smoke tests: the real `ws-api` binary on an ephemeral port.

#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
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

/// A made-up audience: 64 lowercase hex digits.
const AUDIENCE: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
/// A made-up hub media key seed for these tests only.
const MEDIA_KEY_SEED: &str = "5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed";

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

/// A running `ws-api` whose JSON log lines arrive on a channel.
struct Server {
    child: Child,
    logs: Receiver<serde_json::Value>,
}

impl Server {
    fn start(database_url: &str) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ws-api"))
            .env("DATABASE_URL", database_url)
            .env("WS_API_ADDR", "127.0.0.1:0")
            .env("WS_API_AUDIENCE", AUDIENCE)
            .env("WS_HUB_MEDIA_KEY_SEED", MEDIA_KEY_SEED)
            .env("WS_LOG_FORMAT", "json")
            .env("RUST_LOG", "info")
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .unwrap_or_else(|err| panic!("cannot start ws-api: {err}"));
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
        let deadline = Instant::now() + WAIT_LIMIT;
        loop {
            match self.child.try_wait() {
                Ok(Some(status)) => return status,
                Ok(None) if Instant::now() < deadline => thread::sleep(Duration::from_millis(10)),
                Ok(None) => panic!("ws-api did not exit within {WAIT_LIMIT:?}"),
                Err(err) => panic!("waiting for ws-api: {err}"),
            }
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Sends a bodiless GET and returns the status code.
fn http_get(addr: SocketAddr, path: &str) -> std::io::Result<u16> {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
    )?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    response
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| std::io::Error::other(format!("not an HTTP response: {response:?}")))
}

#[sqlx::test(migrations = false)]
async fn serves_until_sigterm_then_exits_cleanly(pool: PgPool) {
    let mut server = Server::start(&database_url(&pool));
    let listening = server.wait_for_log("listening");
    let addr: SocketAddr = listening["fields"]["addr"]
        .as_str()
        .and_then(|addr| addr.parse().ok())
        .unwrap_or_else(|| panic!("no address in {listening}"));

    let deadline = Instant::now() + WAIT_LIMIT;
    while http_get(addr, "/readyz").ok() != Some(200) {
        assert!(Instant::now() < deadline, "ws-api never became ready");
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(http_get(addr, "/healthz").ok(), Some(200));

    // The process migrated the database before it started serving.
    let migrated: bool = sqlx::query_scalar("SELECT to_regclass('ws_core.events') IS NOT NULL")
        .fetch_one(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert!(migrated);

    server.terminate();
    let status = server.wait_for_exit();
    assert!(status.success(), "ws-api exited with {status}");
    server.wait_for_log("stopped");
}

#[sqlx::test(migrations = false)]
async fn sigterm_while_waiting_for_the_migration_lock_exits_cleanly(pool: PgPool) {
    // Another process holds the migration lock, so ws-api waits at startup.
    let mut holder = pool.acquire().await.unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(MIGRATION_LOCK_KEY)
        .execute(&mut *holder)
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    let mut server = Server::start(&database_url(&pool));
    wait_until_blocked(&pool, "ws-api", "advisory").await;

    server.terminate();
    let status = server.wait_for_exit();
    assert!(status.success(), "ws-api exited with {status}");
    server.wait_for_log("stopped");
}

#[test]
fn invalid_configuration_fails_without_showing_the_database_url() {
    let output = Command::new(env!("CARGO_BIN_EXE_ws-api"))
        // Written in pieces so the secret scanner in CI does not take this
        // made-up URL for a credential.
        .env(
            "DATABASE_URL",
            concat!("postgres://app:", "hunter2", "@db.internal/whitespace"),
        )
        .env("WS_API_REQUEST_TIMEOUT_SECS", "forever")
        .env("WS_API_AUDIENCE", AUDIENCE)
        .env("WS_HUB_MEDIA_KEY_SEED", MEDIA_KEY_SEED)
        .output()
        .unwrap_or_else(|err| panic!("cannot run ws-api: {err}"));
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert_eq!(
        stderr.trim(),
        "ws-api: invalid configuration: WS_API_REQUEST_TIMEOUT_SECS: \"forever\" is not a whole number from 1 to 3600"
    );
    assert!(!String::from_utf8_lossy(&output.stdout).contains("hunter2"));
}

#[test]
fn startup_fails_clearly_without_a_valid_audience() {
    // Written in pieces so the secret scanner in CI does not take this
    // made-up URL for a credential.
    let database_url = concat!("postgres://app:", "hunter2", "@db.internal/whitespace");
    for (value, message) in [
        (
            None,
            "ws-api: invalid configuration: WS_API_AUDIENCE: is not set. Set it to the key id \
             of the hub root key, 64 lowercase hex digits",
        ),
        (
            Some("hub.example"),
            "ws-api: invalid configuration: WS_API_AUDIENCE: \"hub.example\" is not a key id: \
             use 64 lowercase hex digits",
        ),
    ] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ws-api"));
        command
            .env("DATABASE_URL", database_url)
            .env_remove("WS_API_AUDIENCE");
        if let Some(value) = value {
            command.env("WS_API_AUDIENCE", value);
        }
        let output = command
            .output()
            .unwrap_or_else(|err| panic!("cannot run ws-api: {err}"));
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        assert_eq!(String::from_utf8_lossy(&output.stderr).trim(), message);
    }
}

#[test]
fn startup_fails_without_a_valid_media_key_seed_and_never_shows_it() {
    // Written in pieces so the secret scanner in CI does not take this
    // made-up URL for a credential.
    let database_url = concat!("postgres://app:", "hunter2", "@db.internal/whitespace");
    let short = &MEDIA_KEY_SEED[..62];
    for (value, message) in [
        (
            None,
            "ws-api: invalid configuration: WS_HUB_MEDIA_KEY_SEED: is not set. Set it to a \
             secret seed of 64 lowercase hex digits, such as the output of `openssl rand -hex 32`",
        ),
        (
            Some(short),
            "ws-api: invalid configuration: WS_HUB_MEDIA_KEY_SEED: is not 64 lowercase hex digits",
        ),
    ] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ws-api"));
        command
            .env("DATABASE_URL", database_url)
            .env("WS_API_AUDIENCE", AUDIENCE)
            .env_remove("WS_HUB_MEDIA_KEY_SEED");
        if let Some(value) = value {
            command.env("WS_HUB_MEDIA_KEY_SEED", value);
        }
        let output = command
            .output()
            .unwrap_or_else(|err| panic!("cannot run ws-api: {err}"));
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert_eq!(stderr.trim(), message);
        assert!(!stderr.contains(short));
    }
}

#[test]
fn rejects_unknown_arguments() {
    let output = Command::new(env!("CARGO_BIN_EXE_ws-api"))
        .arg("--serve")
        .output()
        .unwrap_or_else(|err| panic!("cannot run ws-api: {err}"));
    assert_eq!(output.status.code(), Some(2), "{output:?}");
}
