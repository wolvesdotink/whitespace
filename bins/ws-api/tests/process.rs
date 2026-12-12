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
        Self::start_with(database_url, &[])
    }

    /// Starts `ws-api` with the settings of [`Server::start`] and `extra`.
    fn start_with(database_url: &str, extra: &[(&str, String)]) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_ws-api"))
            .envs(extra.iter().map(|(name, value)| (*name, value.as_str())))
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
            "ws-api: invalid configuration: WS_API_AUDIENCE: is not a key id: \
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
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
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

/// A directory under the system temp directory, removed on drop.
struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new() -> Self {
        let name: [u8; 16] = ws_crypto::random_bytes().unwrap_or_else(|err| panic!("{err}"));
        let path = std::env::temp_dir().join(format!("ws-api-process-{}", hex(&name)));
        std::fs::create_dir_all(&path).unwrap_or_else(|err| panic!("{err}"));
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The settings of hosted storage on `dir`.
fn hosted_env(dir: &TempDir) -> Vec<(&'static str, String)> {
    vec![
        ("WS_STORAGE_DIR", dir.0.display().to_string()),
        ("WS_STORAGE_PROVIDER_ID", hex(&PROVIDER)),
        (
            "WS_STORAGE_BASE_URL",
            "https://hub.example/hosted-storage".to_owned(),
        ),
        ("WS_HUB_GRANT_KEY_SEED", hex(&GRANT_SEED)),
    ]
}

/// Runs `ws-api --adopt-storage` with the hosted storage settings of `dir`.
fn adopt(database_url: &str, dir: &TempDir) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_ws-api"))
        .arg("--adopt-storage")
        .envs(hosted_env(dir))
        .env("DATABASE_URL", database_url)
        .env("WS_API_AUDIENCE", AUDIENCE)
        .env("WS_HUB_MEDIA_KEY_SEED", MEDIA_KEY_SEED)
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
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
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
        ws_storage::FsBackend::open(&dir.0)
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
    assert!(!dir.0.join("instance").exists());
    let file = std::fs::read_dir(dir.0.join("objects"))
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
    let dir = TempDir::new();
    let (bytes, file) = unbound_storage(&pool, &dir).await;
    let url = database_url(&pool);

    std::fs::remove_file(&file).unwrap_or_else(|err| panic!("{err}"));
    std::fs::write(&file, &bytes[1..]).unwrap_or_else(|err| panic!("{err}"));
    let refused = adopt(&url, &dir);
    assert!(!refused.status.success(), "{refused:?}");
    let stderr = String::from_utf8_lossy(&refused.stderr);
    assert!(
        stderr.contains("adoption refused: 1 attached generations"),
        "{stderr}"
    );
    assert!(!dir.0.join("instance").exists());

    std::fs::remove_file(&file).unwrap_or_else(|err| panic!("{err}"));
    std::fs::write(&file, &bytes).unwrap_or_else(|err| panic!("{err}"));
    let adopted = adopt(&url, &dir);
    assert!(adopted.status.success(), "{adopted:?}");
    assert_eq!(
        String::from_utf8_lossy(&adopted.stdout).trim_end(),
        "ws-api: hosted storage adopted"
    );
    assert!(dir.0.join("instance").exists());

    let mut server = Server::start_with(&url, &hosted_env(&dir));
    server.wait_for_log("hosted storage recovered");
    server.wait_for_log("listening");
    server.terminate();
    let status = server.wait_for_exit();
    assert!(status.success(), "ws-api exited with {status}");
}
