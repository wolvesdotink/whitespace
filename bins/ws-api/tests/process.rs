//! Process-level smoke tests: the real `ws-api` binary on an ephemeral port.

#![cfg(unix)]

mod common;

use std::io::{BufRead, BufReader, Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use std::time::{Duration, Instant};

use common::devices::Setup;
use common::hub::{DIRECTORY_SEED, FRANKING_KEY, MEDIA_SEED, TempDir, certificate, root, seed_hex};
use common::{database_url, stories};
use sqlx::PgPool;
use ws_protocol::directory::{HubKeyRole, HubKeyState};
use ws_protocol::post::TextBlock;
use ws_protocol::story::StoryContent;

/// Upper bound for any wait. Tests that pass never wait this long.
const WAIT_LIMIT: Duration = Duration::from_secs(30);

fn system_now() -> u64 {
    // check-allow(test-clock): the ws-api process under test reads the system clock.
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

    /// Adds a certificate for the grant key of `seed` in `state`, valid
    /// for a day, as the grant key of hosted storage needs.
    fn with_grant(self, seed: &[u8; 32], state: HubKeyState) -> Self {
        let now = system_now();
        self.dir.write(
            "certificates/grant.cert",
            &certificate(seed, HubKeyRole::Grant, now - 60, now + 86_400, state),
        );
        self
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
            .env("WS_HUB_FRANKING_KEY", seed_hex(&FRANKING_KEY))
            .env("WS_API_LEGAL_TEXTS_DIR", "none")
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
        Self::start_with(database_url, KeyFiles::valid(), &[])
    }

    /// Starts `ws-api` with `keys` and `extra` on top of the settings of
    /// [`Server::start`].
    fn start_with(database_url: &str, keys: KeyFiles, extra: &[(&str, String)]) -> Self {
        let mut command = Command::new(env!("CARGO_BIN_EXE_ws-api"));
        keys.apply(&mut command);
        let mut child = command
            .envs(extra.iter().map(|(name, value)| (*name, value.as_str())))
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

/// Sends a bodiless GET and returns the whole response.
fn http_response(addr: SocketAddr, path: &str) -> std::io::Result<String> {
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_secs(5))?;
    stream.set_read_timeout(Some(Duration::from_secs(5)))?;
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
    )?;
    let mut response = String::new();
    stream.read_to_string(&mut response)?;
    Ok(response)
}

/// Sends a bodiless GET and returns the status code.
fn http_get(addr: SocketAddr, path: &str) -> std::io::Result<u16> {
    let response = http_response(addr, path)?;
    response
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .ok_or_else(|| std::io::Error::other(format!("not an HTTP response: {response:?}")))
}

#[sqlx::test(migrations = false)]
async fn serves_until_sigterm_then_exits_cleanly(pool: PgPool) {
    let texts = [("WS_API_LEGAL_TEXTS_DIR", common::LEGAL_TEXTS.to_owned())];
    let mut server = Server::start_with(&database_url(&pool), KeyFiles::valid(), &texts);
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
    assert_eq!(http_get(addr, "/legal/terms/en").ok(), Some(200));
    let sign_up = http_response(addr, "/identity/sign-up").unwrap_or_default();
    assert!(sign_up.ends_with(r#"{"sign_up":"invited"}"#), "{sign_up}");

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

/// The hub holds a reported view in memory, and writes it before it exits.
#[sqlx::test(migrations = false)]
async fn a_view_that_waits_is_written_when_the_hub_stops(pool: PgPool) {
    let setup = Setup::start(pool.clone()).await;
    let (author, reader) = (setup.device().await, setup.device().await);
    let content = StoryContent::Text(TextBlock::new("Moss.").unwrap_or_else(|e| panic!("{e}")));
    let story = stories::signed(&author, setup.now().as_secs(), content);
    let published = stories::put(&setup, &author, &story).await;
    assert_eq!(published.status.as_u16(), 201, "{:?}", published.body);

    let mut server = Server::start(&database_url(&pool));
    let listening = server.wait_for_log("listening");
    let addr = listening["fields"]["addr"].as_str().unwrap_or_default();
    let body = format!(r#"{{"ids":["{}"]}}"#, stories::id(&story));
    let report = setup.signed(&reader, "POST", "/stories/views", &body);
    let mut request = format!("POST /stories/views HTTP/1.1\r\nHost: {addr}\r\n");
    for (name, value) in report.headers() {
        let value = value.to_str().unwrap_or_else(|e| panic!("{e}"));
        request += &format!("{name}: {value}\r\n");
    }
    request += &format!(
        "Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let mut stream = TcpStream::connect(addr).unwrap_or_else(|e| panic!("{e}"));
    let mut response = String::new();
    stream
        .write_all(request.as_bytes())
        .and_then(|()| stream.read_to_string(&mut response))
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(response.starts_with("HTTP/1.1 204"), "{response}");

    server.terminate();
    let status = server.wait_for_exit();
    assert!(status.success(), "ws-api exited with {status}");
    let written: i64 = sqlx::query_scalar("SELECT views FROM stories.views")
        .fetch_one(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(written, 1);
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
            "ws-api: invalid configuration: WS_API_AUDIENCE: is not the key id of the hub root \
             key in WS_HUB_ROOT_KEY_FILE. Leave it unset, or set it to that key id",
        ),
        (
            "WS_API_AUDIENCE",
            Some("hub.example"),
            "ws-api: invalid configuration: WS_API_AUDIENCE: is not a key id: \
             use 64 lowercase hex digits",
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

#[sqlx::test(migrations = false)]
async fn invite_prints_a_code_for_at_least_one_account(pool: PgPool) {
    migrate(&pool).await;
    let run = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_ws-api"))
            .args(args)
            .env_clear()
            .env("DATABASE_URL", database_url(&pool))
            .output()
            .unwrap_or_else(|err| panic!("cannot run ws-api: {err}"));
        let answer = String::from_utf8_lossy(&output.stdout).trim().to_owned();
        (output.status.code(), answer)
    };
    let (status, code) = run(&["--invite", "3", "14"]);
    assert_eq!((status, code.len()), (Some(0), 14), "{code}");
    assert_eq!(run(&["--invite", "0", "14"]).0, Some(2));
}

/// Runs `ws-api --enter-costs` on the file `text`, with only the database
/// setting.
fn enter_costs(database_url: &str, dir: &TempDir, text: &str) -> std::process::Output {
    dir.write("costs.jsonl", text.as_bytes());
    Command::new(env!("CARGO_BIN_EXE_ws-api"))
        .arg("--enter-costs")
        .arg(dir.path().join("costs.jsonl"))
        .env_clear()
        .env("DATABASE_URL", database_url)
        .output()
        .unwrap_or_else(|err| panic!("cannot run ws-api: {err}"))
}

/// Migrates the database to this version, as the hub does at start.
async fn migrate(pool: &PgPool) {
    ws_app::registry()
        .unwrap_or_else(|err| panic!("{err}"))
        .migrate(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
}

/// `ws-api --enter-costs FILE` takes the file in once into a database at
/// its version, says what it did, and takes in nothing from a file with a
/// bad line, which it names.
#[sqlx::test(migrations = false)]
async fn enter_costs_takes_a_file_in_once_and_names_a_bad_line(pool: PgPool) {
    migrate(&pool).await;
    let url = database_url(&pool);
    let dir = TempDir::new();
    let good = "\
{\"id\": \"servers\", \"month\": \"2020-01\", \"category\": \"infrastructure\", \"amount\": \"182.40\", \"currency\": \"EUR\"}
{\"id\": \"credit\", \"corrects\": \"servers\", \"amount\": \"-2.40\", \"currency\": \"EUR\"}
";
    let first = enter_costs(&url, &dir, good);
    assert!(first.status.success(), "{first:?}");
    assert_eq!(
        String::from_utf8_lossy(&first.stdout),
        "ws-api: 2 entries added to the cost ledger, 0 were in it already\n"
    );
    let again = enter_costs(&url, &dir, good);
    assert!(again.status.success(), "{again:?}");
    assert_eq!(
        String::from_utf8_lossy(&again.stdout),
        "ws-api: 0 entries added to the cost ledger, 2 were in it already\n"
    );

    let bad = "\
{\"id\": \"fees\", \"month\": \"2020-01\", \"category\": \"payment_fees\", \"amount\": \"1.00\", \"currency\": \"EUR\"}
{\"id\": \"servers\", \"month\": \"2020-01\", \"category\": \"infrastructure\", \"amount\": \"100.00\", \"currency\": \"EUR\"}
";
    let refused = enter_costs(&url, &dir, bad);
    assert_eq!(refused.status.code(), Some(1), "{refused:?}");
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(stderr.contains("took in nothing from "), "{stderr}");
    assert!(
        stderr.contains("line 2: the ledger holds an entry servers with other values"),
        "{stderr}"
    );
    assert!(!stderr.contains("line 1"), "{stderr}");
    let ids: Vec<String> = sqlx::query_scalar("SELECT id FROM costs.ledger_entries ORDER BY id")
        .fetch_all(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(ids, ["credit", "servers"]);

    let missing = Command::new(env!("CARGO_BIN_EXE_ws-api"))
        .arg("--enter-costs")
        .arg(dir.path().join("missing.jsonl"))
        .env_clear()
        .env("DATABASE_URL", &url)
        .output()
        .unwrap_or_else(|err| panic!("cannot run ws-api: {err}"));
    assert_eq!(missing.status.code(), Some(1), "{missing:?}");
    assert!(String::from_utf8_lossy(&missing.stderr).contains("cannot read"));
}

/// `ws-api --enter-costs FILE` migrates nothing. On a database behind its
/// version it says to start the hub of this version first; on one ahead of
/// it, or with a migration that differs, it says to run the command of the
/// running hub's version. Each time it exits with 1 and takes in nothing.
#[sqlx::test(migrations = false)]
async fn enter_costs_refuses_a_database_not_at_its_version(pool: PgPool) {
    let url = database_url(&pool);
    let dir = TempDir::new();
    let line = "{\"id\": \"a\", \"month\": \"2020-01\", \"category\": \"other\", \"amount\": \"1.00\", \"currency\": \"EUR\"}\n";
    let refused = |output: &std::process::Output, advice: &str| {
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(stderr.contains("took in nothing"), "{stderr}");
        assert!(stderr.contains(advice), "{stderr}");
        assert!(output.stdout.is_empty(), "{output:?}");
    };
    let entries = || async {
        sqlx::query_scalar::<_, i64>("SELECT count(*) FROM costs.ledger_entries")
            .fetch_one(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    };

    // Behind: a database no hub has migrated. The command creates nothing.
    refused(
        &enter_costs(&url, &dir, line),
        "Start the hub of this version first, which migrates the database, then run this \
         command again",
    );
    let schemas: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM pg_namespace WHERE nspname IN ('ws_core', 'costs')",
    )
    .fetch_one(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(schemas, 0);

    // Changed: the database applied another text of a migration this
    // binary holds.
    migrate(&pool).await;
    let checksum: String = sqlx::query_scalar(
        "SELECT encode(checksum, 'hex') FROM ws_core.schema_migrations \
         WHERE module = 'costs' AND version = 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let set_checksum = |checksum: String| {
        let pool = pool.clone();
        async move {
            sqlx::query(
                "UPDATE ws_core.schema_migrations SET checksum = decode($1, 'hex') \
                 WHERE module = 'costs' AND version = 1",
            )
            .bind(checksum)
            .execute(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        }
    };
    set_checksum("00".to_owned()).await;
    refused(
        &enter_costs(&url, &dir, line),
        "A migration of this ws-api differs from the one the database applied: run the \
         command from the version of the running hub",
    );
    assert_eq!(entries().await, 0);
    set_checksum(checksum).await;

    // Ahead: a newer hub applied a migration this binary does not have.
    sqlx::query(
        "INSERT INTO ws_core.schema_migrations (module, version, name, checksum) \
         VALUES ('costs', 1000, 'from a later version', '\\x00')",
    )
    .execute(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    refused(
        &enter_costs(&url, &dir, line),
        "The database is newer than this ws-api: run the command from the version of the \
         running hub",
    );
    assert_eq!(entries().await, 0);
}

/// The running hub closes the cost month that ended, at start: it stores
/// the number of accounts once.
#[sqlx::test(migrations = false)]
async fn the_hub_closes_the_cost_month_that_ended(pool: PgPool) {
    let mut server = Server::start(&database_url(&pool));
    // This hub has no legal texts, which the operator learns from the log.
    server.wait_for_log(
        "this hub publishes no legal texts and records no acceptance: set WS_API_LEGAL_TEXTS_DIR \
         before it opens to people",
    );
    let closed = server.wait_for_log("cost month closed");
    assert_eq!(closed["fields"]["accounts"], 0, "{closed}");
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM costs.month_accounts")
        .fetch_one(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(rows, 1);
    server.terminate();
    let status = server.wait_for_exit();
    assert!(status.success(), "ws-api exited with {status}");
}

/// With hosted storage off, the background task still runs: the first run
/// at startup removes a grant that expired by the hub clock plus the
/// allowed skew, and keeps one that has not.
#[sqlx::test(migrations = false)]
async fn with_hosted_storage_off_expired_grants_are_removed(pool: PgPool) {
    ws_app::registry()
        .unwrap_or_else(|err| panic!("{err}"))
        .migrate(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let now = system_now();
    let now = i64::try_from(now).unwrap_or(i64::MAX);
    for (seed, expires_at) in [(1u8, 1_000_i64), (2, now + 3600)] {
        sqlx::query(
            "INSERT INTO media.grants (grant_id, account, device_key_id, provider_id, content_id,
                                       size, media_type, issued_at, expires_at)
             VALUES ($1, $2, $3, $4, $5, 1, 1, 1, $6)",
        )
        .bind(vec![seed; 16])
        .bind(vec![1u8; 16])
        .bind(vec![2u8; 32])
        .bind(vec![3u8; 32])
        .bind(vec![4u8; 33])
        .bind(expires_at)
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    }

    let mut server = Server::start(&database_url(&pool));
    server.wait_for_log("hosted storage is off");
    let renewed = server.wait_for_log("media leases renewed");
    assert!(
        renewed["fields"]["report"]
            .as_str()
            .is_some_and(|report| report.contains("grants_reclaimed: 1")),
        "{renewed}"
    );
    let left: Vec<Vec<u8>> = sqlx::query_scalar("SELECT grant_id FROM media.grants")
        .fetch_all(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(left, vec![vec![2u8; 16]]);

    server.terminate();
    let status = server.wait_for_exit();
    assert!(status.success(), "ws-api exited with {status}");
}

/// `ws-api --print-grant-key` prints the verification key of the grant
/// key seed, in the form `WS_HUB_RETIRED_GRANT_KEY` takes, and starts no
/// server: it needs no database or any other setting.
#[test]
fn print_grant_key_prints_the_verification_key_of_the_seed() {
    const SEED: &str = "4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b";
    let output = Command::new(env!("CARGO_BIN_EXE_ws-api"))
        .arg("--print-grant-key")
        .env_clear()
        .env("WS_HUB_GRANT_KEY_SEED", SEED)
        .output()
        .unwrap_or_else(|err| panic!("cannot run ws-api: {err}"));
    assert!(output.status.success(), "{output:?}");
    let printed = String::from_utf8(output.stdout).unwrap_or_else(|err| panic!("{err}"));
    let expected = ws_media::GrantKey::from_seed_hex(SEED)
        .unwrap_or_else(|| panic!("seed"))
        .verifying_key_text();
    assert_eq!(printed.trim_end(), expected);
    assert!(ws_media::parse_grant_verifying_key(printed.trim_end()).is_some());

    let output = Command::new(env!("CARGO_BIN_EXE_ws-api"))
        .arg("--print-grant-key")
        .env_clear()
        .output()
        .unwrap_or_else(|err| panic!("cannot run ws-api: {err}"));
    assert!(!output.status.success());
    assert_eq!(
        String::from_utf8_lossy(&output.stderr).trim_end(),
        "ws-api: WS_HUB_GRANT_KEY_SEED: is not set"
    );
}

/// The provider id of the hosted storage tests. A test value.
const PROVIDER: [u8; 32] = [0x70; 32];
/// The seed of the hub grant key of the hosted storage tests. A test value.
const GRANT_SEED: [u8; 32] = [0x67; 32];

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The settings of hosted storage on `dir`.
fn hosted_env(dir: &TempDir) -> Vec<(&'static str, String)> {
    vec![
        ("WS_STORAGE_DIR", dir.path().display().to_string()),
        ("WS_STORAGE_PROVIDER_ID", hex(&PROVIDER)),
        (
            "WS_STORAGE_BASE_URL",
            "https://hub.example/hosted-storage".to_owned(),
        ),
        ("WS_HUB_GRANT_KEY_SEED", hex(&GRANT_SEED)),
    ]
}

/// Runs `ws-api --adopt-storage` with `keys` and the hosted storage
/// settings of `dir`.
fn adopt(database_url: &str, keys: &KeyFiles, dir: &TempDir) -> std::process::Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_ws-api"));
    keys.apply(&mut command);
    command
        .arg("--adopt-storage")
        .envs(hosted_env(dir))
        .env("DATABASE_URL", database_url)
        .output()
        .unwrap_or_else(|err| panic!("cannot run ws-api: {err}"))
}

/// Storage from before the binding: a provider without a claim stores one
/// object, so the database has no owner row and the directory no instance
/// id. Returns the object's bytes and the path of its file.
async fn unbound_storage(pool: &PgPool, dir: &TempDir) -> (Vec<u8>, std::path::PathBuf) {
    use ws_protocol::{
        AccountId, ContentId, GrantId, KeyId, MediaType, ProviderId, UnixTime, UploadGrant,
        UploadGrantFields,
    };
    let now = system_now();
    let key = ws_crypto::SigningKey::from_random_seed(
        ws_crypto::SignatureAlgorithm::MlDsa65,
        &GRANT_SEED,
    );
    ws_storage::PgStateStore::new(pool.clone())
        .migrate()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let provider = ws_storage::Provider::new(
        ProviderId::from_bytes(PROVIDER),
        ws_storage::FsBackend::open(dir.path())
            .await
            .unwrap_or_else(|err| panic!("{err}")),
        ws_storage::PgStateStore::new(pool.clone()),
        ws_storage::HubKeys::new(key.verifying_key().clone()),
        ws_storage::ManualClock::new(UnixTime::from_secs(now)),
    )
    .unwrap_or_else(|err| panic!("{err}"));
    provider
        .recover()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let bytes = b"stored before the owner row".to_vec();
    let fields = UploadGrantFields {
        id: GrantId::from_bytes([9; 16]),
        account: AccountId::from_bytes([1; 16]),
        device_key: KeyId::from_bytes([2; 32]),
        provider: ProviderId::from_bytes(PROVIDER),
        object: ContentId::of(&bytes),
        size: u64::try_from(bytes.len()).unwrap_or(0),
        media_type: MediaType::Jpeg,
        issued_at: UnixTime::from_secs(now),
        expires_at: UnixTime::from_secs(now + 3600),
    };
    let grant = UploadGrant::new(fields)
        .and_then(|grant| grant.sign(&key))
        .unwrap_or_else(|err| panic!("{err}"));
    let mut upload = provider
        .start_upload(
            grant.as_bytes(),
            Some(u64::try_from(bytes.len()).unwrap_or(0)),
        )
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    upload
        .write(&bytes)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    upload.finish().await.unwrap_or_else(|err| panic!("{err}"));
    tokio::time::timeout(WAIT_LIMIT, provider.close())
        .await
        .unwrap_or_else(|_| panic!("the provider did not close"));
    // A provider used without a claim records no owner, as an older
    // version did.
    let owners: i64 = sqlx::query_scalar("SELECT count(*) FROM storage.provider_owner")
        .fetch_one(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(owners, 0);
    assert!(!dir.path().join("instance").exists());
    let file = std::fs::read_dir(dir.path().join("objects"))
        .unwrap_or_else(|err| panic!("{err}"))
        .map(|entry| entry.unwrap_or_else(|err| panic!("{err}")).path())
        .next()
        .unwrap_or_else(|| panic!("no file"));
    (bytes, file)
}

/// `ws-api --adopt-storage` through the binary: it refuses storage whose
/// file has another length than the recorded size and binds nothing, then
/// adopts the storage once the file matches, and `ws-api` then starts with
/// it as usual.
#[sqlx::test(migrations = false)]
async fn adopt_storage_refuses_then_adopts_then_the_api_starts(pool: PgPool) {
    let keys = KeyFiles::valid().with_grant(&GRANT_SEED, HubKeyState::Active);
    let dir = TempDir::new();
    let (bytes, file) = unbound_storage(&pool, &dir).await;
    let url = database_url(&pool);

    std::fs::remove_file(&file).unwrap_or_else(|err| panic!("{err}"));
    std::fs::write(&file, &bytes[1..]).unwrap_or_else(|err| panic!("{err}"));
    let refused = adopt(&url, &keys, &dir);
    assert!(!refused.status.success(), "{refused:?}");
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        stderr.contains("adoption refused: 1 attached generations"),
        "{stderr}"
    );
    assert!(!dir.path().join("instance").exists());

    std::fs::remove_file(&file).unwrap_or_else(|err| panic!("{err}"));
    std::fs::write(&file, &bytes).unwrap_or_else(|err| panic!("{err}"));
    let adopted = adopt(&url, &keys, &dir);
    assert!(adopted.status.success(), "{adopted:?}");
    assert_eq!(
        String::from_utf8_lossy(&adopted.stdout).trim_end(),
        "ws-api: hosted storage adopted"
    );
    assert!(dir.path().join("instance").exists());

    let mut server = Server::start_with(&url, keys, &hosted_env(&dir));
    server.wait_for_log("hosted storage recovered");
    server.wait_for_log("listening");
    server.terminate();
    let status = server.wait_for_exit();
    assert!(status.success(), "ws-api exited with {status}");
}

/// The one startup path with hosted storage on and a certified grant key:
/// the hub keys are checked first, then hosted storage recovers, then the
/// server listens. The directory serves the grant key's certificate next
/// to the others, and the hub has no other grant key to publish.
#[sqlx::test(migrations = false)]
async fn hosted_storage_starts_after_the_hub_keys_with_a_certified_grant_key(pool: PgPool) {
    let keys = KeyFiles::valid().with_grant(&GRANT_SEED, HubKeyState::Active);
    let dir = TempDir::new();
    let mut server = Server::start_with(&database_url(&pool), keys, &hosted_env(&dir));
    server.wait_for_log("hub keys checked");
    server.wait_for_log("hosted storage recovered");
    let listening = server.wait_for_log("listening");
    let addr: SocketAddr = listening["fields"]["addr"]
        .as_str()
        .and_then(|addr| addr.parse().ok())
        .unwrap_or_else(|| panic!("no address in {listening}"));
    let certificates = hub_key_certificates(addr);
    let grant = common::hub::working(&GRANT_SEED);
    let roles: Vec<(HubKeyRole, bool)> = certificates
        .iter()
        .map(|bytes| {
            let certificate = ws_protocol::directory::SignedHubKeyCertificate::from_bytes(bytes)
                .and_then(|signed| {
                    signed.verify(
                        root().verifying_key(),
                        ws_protocol::UnixTime::from_secs(system_now()),
                    )
                })
                .unwrap_or_else(|err| panic!("{err}"));
            let contents = certificate.contents();
            (contents.role(), contents.key() == grant.verifying_key())
        })
        .collect();
    assert!(roles.contains(&(HubKeyRole::Grant, true)), "{roles:?}");
    assert_eq!(
        roles
            .iter()
            .filter(|(role, _)| *role == HubKeyRole::Grant)
            .count(),
        1,
        "{roles:?}"
    );
    server.terminate();
    let status = server.wait_for_exit();
    assert!(status.success(), "ws-api exited with {status}");
}

/// The running hub takes a reported video and ends its scan, here one whose
/// original is gone, and still exits cleanly.
#[sqlx::test(migrations = false)]
async fn the_hub_scans_a_reported_video(pool: PgPool) {
    migrate(&pool).await;
    sqlx::query(
        "INSERT INTO media.video_scans (content_id, media_type, parser, state, account)
         VALUES ($1, 16, 'ws-video r2', 'waiting', $2)",
    )
    .bind(&ws_protocol::ContentId::of(b"gone").to_bytes()[..])
    .bind(vec![1u8; 16])
    .execute(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let keys = KeyFiles::valid().with_grant(&GRANT_SEED, HubKeyState::Active);
    let dir = TempDir::new();
    let mut server = Server::start_with(&database_url(&pool), keys, &hosted_env(&dir));
    let deadline = Instant::now() + WAIT_LIMIT;
    let code = loop {
        let code: Option<String> = sqlx::query_scalar("SELECT code FROM media.video_scans")
            .fetch_one(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        if code.is_some() || Instant::now() > deadline {
            break code;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    assert_eq!(code.as_deref(), Some("objects_missing"));
    server.terminate();
    let status = server.wait_for_exit();
    assert!(status.success(), "ws-api exited with {status}");
}

/// The certificates of `GET /directory/hub-keys` on `addr`, decoded.
fn hub_key_certificates(addr: SocketAddr) -> Vec<Vec<u8>> {
    let mut stream = TcpStream::connect(addr).unwrap_or_else(|err| panic!("{err}"));
    stream
        .set_read_timeout(Some(WAIT_LIMIT))
        .unwrap_or_else(|err| panic!("{err}"));
    write!(
        stream,
        "GET /directory/hub-keys HTTP/1.1\r\nHost: {addr}\r\nConnection: close\r\n\r\n"
    )
    .unwrap_or_else(|err| panic!("{err}"));
    let mut response = String::new();
    stream
        .read_to_string(&mut response)
        .unwrap_or_else(|err| panic!("{err}"));
    assert!(response.starts_with("HTTP/1.1 200"), "{response}");
    let body = response
        .split_once("\r\n\r\n")
        .map(|(_, body)| body)
        .unwrap_or_default();
    let body: serde_json::Value =
        serde_json::from_str(body).unwrap_or_else(|err| panic!("{err}: {body}"));
    common::hub::list(&body["certificates"])
}

/// Hosted storage signs with the grant key, so it does not start without
/// a certificate for it: the directory's check refuses the start before
/// the provider recovers or serves. The claim before the check binds the
/// empty directory to the empty storage database, and a later start uses
/// that binding.
#[sqlx::test(migrations = false)]
async fn startup_refuses_hosted_storage_without_a_certified_grant_key(pool: PgPool) {
    let keys = KeyFiles::valid();
    let dir = TempDir::new();
    let env = hosted_env(&dir);
    let extra: Vec<(&str, &str)> = env.iter().map(|(k, v)| (*k, v.as_str())).collect();
    let (code, error) = refused_start(&pool, &keys, &extra);
    assert_eq!(code, Some(1));
    assert!(
        error.starts_with("hub keys: no hub key certificate names the grant key (key id "),
        "{error}"
    );
    assert!(dir.path().join("instance").exists());
}

/// A retired grant key in the hosted storage settings needs a certificate
/// that retires it at the rotation time of the settings. Without one, the
/// server names the setting and does not start.
#[sqlx::test(migrations = false)]
async fn startup_refuses_a_retired_grant_key_that_no_certificate_retires(pool: PgPool) {
    let keys = KeyFiles::valid().with_grant(&GRANT_SEED, HubKeyState::Active);
    let dir = TempDir::new();
    let retired = ws_media::GrantKey::from_seed(&common::hub::GRANT_SEED).verifying_key_text();
    let rotated_at = (system_now() - 600).to_string();
    let mut extra: Vec<(&str, &str)> = Vec::new();
    let env = hosted_env(&dir);
    extra.extend(env.iter().map(|(k, v)| (*k, v.as_str())));
    extra.push(("WS_HUB_RETIRED_GRANT_KEY", &retired));
    extra.push(("WS_HUB_GRANT_KEY_ROTATED_AT", &rotated_at));
    let (code, error) = refused_start(&pool, &keys, &extra);
    assert_eq!(code, Some(1));
    assert!(
        error.starts_with(
            "hub keys: hosted storage: no hub key certificate names the key of \
             WS_HUB_RETIRED_GRANT_KEY"
        ),
        "{error}"
    );
    // The claim comes before the key check, so the refused start has
    // bound the empty directory.
    assert!(dir.path().join("instance").exists());
}
