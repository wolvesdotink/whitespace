//! Process-level smoke tests: the real `ws-api` binary on an ephemeral port.

#![cfg(unix)]

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use common::hub::{DIRECTORY_SEED, MEDIA_SEED, TempDir, certificate, root, seed_hex};
use sqlx::PgPool;
use ws_protocol::directory::{HubKeyRole, HubKeyState};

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

fn system_now() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

/// The hub's key files, as an operator makes them with `ws-rootkey`: the
/// root public key, and a directory with a certificate for each of the
/// media and directory keys. `media_until` is the valid until of the
/// media key's certificate.
struct KeyFiles {
    dir: TempDir,
}

impl KeyFiles {
    fn new(media_until: u64) -> Self {
        let dir = TempDir::new();
        dir.write("root.public", root().verifying_key().as_bytes());
        std::fs::create_dir_all(dir.path().join("certificates")).unwrap_or_else(|e| panic!("{e}"));
        let now = system_now();
        dir.write(
            "certificates/directory.cert",
            &certificate(
                &DIRECTORY_SEED,
                HubKeyRole::Directory,
                now - 60,
                now + 86_400,
                HubKeyState::Active,
            ),
        );
        dir.write(
            "certificates/media.cert",
            &certificate(
                &MEDIA_SEED,
                HubKeyRole::Media,
                now - 7200,
                media_until,
                HubKeyState::Active,
            ),
        );
        Self { dir }
    }

    /// Valid certificates for a day.
    fn valid() -> Self {
        Self::new(system_now() + 86_400)
    }

    /// The settings that name the files and the seeds.
    fn apply(&self, command: &mut Command) {
        command
            .env("WS_HUB_ROOT_KEY_FILE", self.dir.path().join("root.public"))
            .env(
                "WS_HUB_KEY_CERTIFICATES",
                self.dir.path().join("certificates"),
            )
            .env("WS_HUB_MEDIA_KEY_SEED", seed_hex(&MEDIA_SEED))
            .env("WS_HUB_DIRECTORY_KEY_SEED", seed_hex(&DIRECTORY_SEED))
            .env_remove("WS_API_AUDIENCE")
            .env_remove("WS_HUB_GRANT_KEY_SEED")
            .env_remove("WS_DIRECTORY_PROVIDERS_FILE");
    }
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

/// A running `ws-api` whose JSON log lines arrive on a channel.
struct Server {
    child: Child,
    logs: Receiver<serde_json::Value>,
    _keys: KeyFiles,
}

impl Server {
    fn start(database_url: &str) -> Self {
        Self::start_with(database_url, KeyFiles::valid())
    }

    fn start_with(database_url: &str, keys: KeyFiles) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ws-api"));
        keys.apply(&mut command);
        let mut child = command
            .env("DATABASE_URL", database_url)
            .env("WS_API_ADDR", "127.0.0.1:0")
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
        Self {
            child,
            logs,
            _keys: keys,
        }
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
    let keys = KeyFiles::valid();
    let mut command = Command::new(env!("CARGO_BIN_EXE_ws-api"));
    keys.apply(&mut command);
    let output = command
        // Written in pieces so the secret scanner in CI does not take this
        // made-up URL for a credential.
        .env(
            "DATABASE_URL",
            concat!("postgres://app:", "hunter2", "@db.internal/whitespace"),
        )
        .env("WS_API_REQUEST_TIMEOUT_SECS", "forever")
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
fn startup_fails_clearly_without_a_root_key_or_with_another_audience() {
    // Written in pieces so the secret scanner in CI does not take this
    // made-up URL for a credential.
    let database_url = concat!("postgres://app:", "hunter2", "@db.internal/whitespace");
    let keys = KeyFiles::valid();
    let other = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";
    for (var, value, message) in [
        (
            "WS_HUB_ROOT_KEY_FILE",
            None,
            "ws-api: invalid configuration: WS_HUB_ROOT_KEY_FILE: is not set. Set it to the path \
             of the hub root public key, as `ws-rootkey generate` writes it",
        ),
        (
            "WS_API_AUDIENCE",
            Some(other),
            "ws-api: invalid configuration: WS_API_AUDIENCE: \"00112233445566778899aabbccddeeff\
             00112233445566778899aabbccddeeff\" is not the key id of the hub root key in \
             WS_HUB_ROOT_KEY_FILE. Leave it unset, or set it to that key id",
        ),
    ] {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ws-api"));
        keys.apply(&mut command);
        command.env("DATABASE_URL", database_url).env_remove(var);
        if let Some(value) = value {
            command.env(var, value);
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
    let keys = KeyFiles::valid();
    let seed = seed_hex(&MEDIA_SEED);
    let short = &seed[..62];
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
        keys.apply(&mut command);
        command
            .env("DATABASE_URL", database_url)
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

/// Runs `ws-api` against the test database with `keys` until it exits,
/// and returns its exit code and the message of its last log line.
fn refused_start(pool: &PgPool, keys: &KeyFiles, extra: &[(&str, &str)]) -> (Option<i32>, String) {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ws-api"));
    keys.apply(&mut command);
    command
        .env("DATABASE_URL", database_url(pool))
        .env("WS_API_ADDR", "127.0.0.1:0")
        .env("WS_LOG_FORMAT", "json")
        .env("RUST_LOG", "info");
    for (var, value) in extra {
        command.env(var, value);
    }
    let output = command
        .output()
        .unwrap_or_else(|err| panic!("cannot run ws-api: {err}"));
    let stdout = String::from_utf8_lossy(&output.stdout);
    let last = stdout
        .lines()
        .rev()
        .filter_map(|line| serde_json::from_str::<serde_json::Value>(line).ok())
        .find(|line| line["level"] == "ERROR")
        .map(|line| {
            line["fields"]["error"]
                .as_str()
                .unwrap_or_default()
                .to_owned()
        })
        .unwrap_or_default();
    assert!(!stdout.contains("\"listening\""), "{stdout}");
    (output.status.code(), last)
}

#[sqlx::test(migrations = false)]
async fn startup_refuses_a_media_key_whose_certificate_ran_out(pool: PgPool) {
    let media_id: String =
        ws_protocol::KeyId::of(common::hub::working(&MEDIA_SEED).verifying_key())
            .as_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
    // Ran out an hour ago.
    let expired = KeyFiles::new(system_now() - 3600);
    let (code, error) = refused_start(&pool, &expired, &[]);
    assert_eq!(code, Some(1));
    assert!(
        error.starts_with(&format!(
            "hub keys: the hub may not sign with its media key (key id {media_id}): its \
             certificates ran out at"
        )),
        "{error}"
    );
}

#[sqlx::test(migrations = false)]
async fn startup_refuses_a_grant_key_without_a_certificate(pool: PgPool) {
    let keys = KeyFiles::valid();
    let grant = seed_hex(&common::hub::GRANT_SEED);
    let (code, error) = refused_start(&pool, &keys, &[("WS_HUB_GRANT_KEY_SEED", &grant)]);
    assert_eq!(code, Some(1));
    assert!(
        error.starts_with("hub keys: no hub key certificate names the grant key (key id "),
        "{error}"
    );
}

#[sqlx::test(migrations = false)]
async fn startup_refuses_one_key_for_two_roles(pool: PgPool) {
    let keys = KeyFiles::valid();
    let (code, error) = refused_start(
        &pool,
        &keys,
        &[("WS_HUB_DIRECTORY_KEY_SEED", &seed_hex(&MEDIA_SEED))],
    );
    assert_eq!(code, Some(1));
    assert_eq!(
        error,
        "hub keys: the same key is configured as the media key and the directory key. Each role \
         needs a key of its own"
    );
}

#[test]
fn rejects_unknown_arguments() {
    let output = Command::new(env!("CARGO_BIN_EXE_ws-api"))
        .arg("--serve")
        .output()
        .unwrap_or_else(|err| panic!("cannot run ws-api: {err}"));
    assert_eq!(output.status.code(), Some(2), "{output:?}");
}
