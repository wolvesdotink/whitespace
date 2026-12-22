//! Tests of the `ws-node` binary through its `run` function: a real
//! provider on a temporary directory and the test database, served over
//! TCP on port 0.

#![cfg(unix)]

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::engine::{Engine, general_purpose::URL_SAFE_NO_PAD};
use sqlx::{ConnectOptions, PgPool};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_node::config::Config;
use ws_node::identity;
use ws_process::config::{CommonConfig, Vars};
use ws_protocol::http::{ProviderDescription, encode_grant_header};
use ws_protocol::{
    AccountId, ContentId, GrantId, KeyId, MediaType, ProviderId, UnixTime, UploadGrant,
    UploadGrantFields,
};
use ws_storage::{DEFAULT_MAX_STORED_BYTES, DEFAULT_MAX_UPLOADS, HubKeys};
use ws_storage_http::{Limits, PollTimings};

const WAIT: Duration = Duration::from_secs(10);

struct TempDir(PathBuf);
impl TempDir {
    fn new() -> Self {
        let name: [u8; 16] = ws_crypto::random_bytes().unwrap();
        let hex: String = name.iter().map(|b| format!("{b:02x}")).collect();
        let path = std::env::temp_dir().join(format!("ws-node-test-{hex}"));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
    fn path(&self) -> &Path {
        &self.0
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn now() -> UnixTime {
    // check-allow(test-clock): the provider checks grants against the system clock
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    UnixTime::from_secs(secs)
}

fn test_config(dir: &Path, hub_key: &SigningKey) -> Config {
    Config {
        common: CommonConfig::from_vars(&Vars::from_process()).unwrap(),
        addr: SocketAddr::from(([127, 0, 0, 1], 0)),
        dir: dir.to_owned(),
        hub_keys: HubKeys::new(hub_key.verifying_key().clone()),
        hub: ws_storage_http::HubConfig {
            base: "http://127.0.0.1:1".to_owned(),
            timings: PollTimings {
                interval: Duration::from_secs(300),
                ..PollTimings::default()
            },
        },
        sweep_interval: Duration::from_secs(300),
        max_account_bytes: DEFAULT_MAX_STORED_BYTES,
        max_uploads: DEFAULT_MAX_UPLOADS,
        limits: Limits::default(),
    }
}

fn grant_for(hub: &SigningKey, provider: ProviderId, bytes: &[u8]) -> Vec<u8> {
    let t = now();
    UploadGrant::new(UploadGrantFields {
        id: GrantId::from_bytes(ws_crypto::random_bytes().unwrap()),
        provider,
        object: ContentId::of(bytes),
        size: bytes.len() as u64,
        media_type: MediaType::Jpeg,
        account: AccountId::from_bytes([1; 16]),
        device_key: KeyId::from_bytes([2; 32]),
        issued_at: t,
        expires_at: t.saturating_add(900),
    })
    .unwrap()
    .sign(hub)
    .unwrap()
    .as_bytes()
    .to_vec()
}

async fn http_get(addr: SocketAddr, path: &str) -> (u16, Vec<u8>) {
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let request = format!("GET {path} HTTP/1.1\r\nHost: node\r\nConnection: close\r\n\r\n");
    stream.write_all(request.as_bytes()).await.unwrap();
    let mut buf = Vec::new();
    tokio::time::timeout(WAIT, stream.read_to_end(&mut buf))
        .await
        .unwrap()
        .unwrap();
    parse_response(&buf)
}

async fn http_upload(addr: SocketAddr, grant_envelope: &[u8], body: &[u8]) -> u16 {
    let header_value = encode_grant_header(grant_envelope).unwrap();
    let mut stream = TcpStream::connect(addr).await.unwrap();
    let header = format!(
        "POST /v1/uploads HTTP/1.1\r\n\
         Host: node\r\n\
         Whitespace-Grant: {header_value}\r\n\
         Content-Type: application/octet-stream\r\n\
         Content-Length: {}\r\n\
         Connection: close\r\n\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes()).await.unwrap();
    stream.write_all(body).await.unwrap();
    let mut buf = Vec::new();
    tokio::time::timeout(WAIT, stream.read_to_end(&mut buf))
        .await
        .unwrap()
        .unwrap();
    parse_status(&buf)
}

fn parse_status(response: &[u8]) -> u16 {
    let text = String::from_utf8_lossy(response);
    let status_line = text.lines().next().unwrap_or("");
    let parts: Vec<&str> = status_line.split(' ').collect();
    parts.get(1).unwrap_or(&"0").parse().unwrap_or(0)
}

fn parse_response(response: &[u8]) -> (u16, Vec<u8>) {
    let status = parse_status(response);
    if let Some(pos) = response.windows(4).position(|w| w == b"\r\n\r\n") {
        let body_start = pos + 4;
        (status, response[body_start..].to_vec())
    } else {
        (status, Vec::new())
    }
}

// --- (a) A first start on an empty database serves a description whose
// provider id is the key id of the stored key, and uploads work ---

#[sqlx::test(migrations = false)]
async fn the_node_derives_its_provider_id_from_the_identity_key(pool: PgPool) {
    let dir = TempDir::new();
    let hub = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let config = test_config(dir.path(), &hub);
    let mut handle = ws_node::start(config, pool.clone()).await.unwrap();
    let addr = handle.addr;

    let (status, body) = http_get(addr, "/provider").await;
    assert_eq!(status, 200, "description");
    let desc = ProviderDescription::from_bytes(&body).unwrap();

    let stored_seed: Vec<u8> = sqlx::query_scalar("SELECT seed FROM node.identity_key")
        .fetch_one(&pool)
        .await
        .unwrap();
    let key = SigningKey::from_random_seed(
        SignatureAlgorithm::MlDsa65,
        stored_seed.as_slice().try_into().unwrap(),
    );
    let expected = ProviderId::of(key.verifying_key());
    assert_eq!(desc.provider(), expected);

    // Upload under a grant that names the derived provider id.
    let data = b"hello storage node";
    let g = grant_for(&hub, desc.provider(), data);
    let upload_status = http_upload(addr, &g, data).await;
    assert_eq!(upload_status, 204, "upload");

    let content_id = ContentId::of(data);
    let path = format!("/v1/objects/{}", content_id.to_text());
    let (status, body) = http_get(addr, &path).await;
    assert_eq!(status, 200, "download");
    assert_eq!(body, data, "bytes match");

    handle.stop().await;
}

// --- (b) A second start on the same database serves the same id ---

#[sqlx::test(migrations = false)]
async fn the_provider_id_survives_a_restart(pool: PgPool) {
    let dir = TempDir::new();
    let hub = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let config = test_config(dir.path(), &hub);
    let connect_opts = pool.connect_options();

    let mut h1 = ws_node::start(config.clone(), pool).await.unwrap();
    let (_, body1) = http_get(h1.addr, "/provider").await;
    let id1 = ProviderDescription::from_bytes(&body1).unwrap().provider();
    h1.stop().await;

    let pool2 = sqlx::PgPool::connect_with((*connect_opts).clone())
        .await
        .unwrap();
    let mut h2 = ws_node::start(config, pool2).await.unwrap();
    let (_, body2) = http_get(h2.addr, "/provider").await;
    let id2 = ProviderDescription::from_bytes(&body2).unwrap().provider();
    h2.stop().await;

    assert_eq!(id1, id2);
}

// --- (c) Two key creations at once end with one key ---

#[sqlx::test(migrations = false)]
async fn two_concurrent_key_creations_converge(pool: PgPool) {
    identity::migrate(&pool).await.unwrap();
    let (a, b) = tokio::join!(identity::identity_key(&pool), identity::identity_key(&pool),);
    assert_eq!(a.unwrap().provider_id(), b.unwrap().provider_id());
}

// --- (d) A start with WS_NODE_PROVIDER_ID set is refused ---

#[test]
fn setting_the_removed_provider_id_stops_the_start() {
    let key = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let valid_key = URL_SAFE_NO_PAD.encode(key.verifying_key().as_bytes());
    let db = "postgres://127.0.0.1/ws_node";
    let env: Vec<(String, String)> = vec![
        ("DATABASE_URL".to_owned(), db.to_owned()),
        ("WS_NODE_DIR".to_owned(), "/tmp/x".to_owned()),
        ("WS_NODE_PROVIDER_ID".to_owned(), "0f".repeat(32)),
        (
            "WS_NODE_HUB_BASE".to_owned(),
            "http://127.0.0.1:8080".to_owned(),
        ),
        ("WS_NODE_HUB_GRANT_KEY".to_owned(), valid_key),
    ];
    let vars = Vars::new(|name| env.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()));
    let err = Config::from_vars(&vars).unwrap_err();
    assert_eq!(err.var, "WS_NODE_PROVIDER_ID");
    assert!(err.reason.contains("was removed"), "reason: {}", err.reason);
}

// --- (e) State bound to another id ends the start with a message ---

#[sqlx::test(migrations = false)]
async fn state_bound_to_another_id_stops_the_start(pool: PgPool) {
    let dir = TempDir::new();
    let hub = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let config = test_config(dir.path(), &hub);
    let options = (*pool.connect_options()).clone();
    let mut handle = ws_node::start(config.clone(), pool).await.unwrap();
    http_get(handle.addr, "/provider").await;
    handle.stop().await;

    // The state stays bound to the first key's id; the node gets another key.
    let pool = PgPool::connect_with(options).await.unwrap();
    sqlx::query("DELETE FROM node.identity_key")
        .execute(&pool)
        .await
        .unwrap();
    let listener = tokio::net::TcpListener::bind(config.addr).await.unwrap();
    let shutdown = tokio_util::sync::CancellationToken::new();
    let refused = ws_node::run(&config, pool, listener, shutdown)
        .await
        .unwrap_err()
        .to_string();
    assert!(refused.contains("another provider id"), "{refused}");
}

// --- (f) --print-provider-id answers the id the node then serves, also
// while the removed variable, whose refusal names the flag, is still set ---

#[sqlx::test(migrations = false)]
async fn print_provider_id_prints_the_served_id(pool: PgPool) {
    let url = pool.connect_options().to_url_lossy();
    let printed = std::process::Command::new(env!("CARGO_BIN_EXE_ws-node"))
        .arg("--print-provider-id")
        .env("DATABASE_URL", url.as_str())
        .env("WS_NODE_PROVIDER_ID", "0f".repeat(32))
        .output()
        .unwrap();
    assert!(printed.status.success(), "{printed:?}");

    let dir = TempDir::new();
    let hub = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let mut handle = ws_node::start(test_config(dir.path(), &hub), pool)
        .await
        .unwrap();
    let (_, body) = http_get(handle.addr, "/provider").await;
    let served = ProviderDescription::from_bytes(&body).unwrap().provider();
    let hex: String = served
        .as_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(String::from_utf8(printed.stdout).unwrap(), hex + "\n");
    handle.stop().await;
}

// --- (g) Each required setting, missing or malformed, stops the start ---

#[test]
fn missing_or_malformed_settings_stop_the_start() {
    let key = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let valid_key = URL_SAFE_NO_PAD.encode(key.verifying_key().as_bytes());
    let db = "postgres://whitespace:whitespace@127.0.0.1:15440/ws_node"; // check-allow(credential-url): local dev credentials
    let base = [("DATABASE_URL", db.to_owned())];
    let with = |extra: &[(&str, &str)]| -> Vec<(String, String)> {
        base.iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .chain(extra.iter().map(|(k, v)| (k.to_string(), v.to_string())))
            .collect()
    };

    type Case<'a> = (&'a str, Vec<(String, String)>, &'a str);
    let cases: Vec<Case<'_>> = vec![
        ("WS_NODE_DIR missing", with(&[]), "WS_NODE_DIR"),
        (
            "WS_NODE_HUB_BASE missing",
            with(&[("WS_NODE_DIR", "/tmp/x")]),
            "WS_NODE_HUB_BASE",
        ),
        (
            "WS_NODE_HUB_BASE https refused",
            with(&[
                ("WS_NODE_DIR", "/tmp/x"),
                ("WS_NODE_HUB_BASE", "https://hub.example.org"),
            ]),
            "WS_NODE_HUB_BASE",
        ),
        (
            "WS_NODE_HUB_GRANT_KEY missing",
            with(&[
                ("WS_NODE_DIR", "/tmp/x"),
                ("WS_NODE_HUB_BASE", "http://127.0.0.1:8080"),
            ]),
            "WS_NODE_HUB_GRANT_KEY",
        ),
        (
            "WS_NODE_HUB_GRANT_KEY malformed",
            with(&[
                ("WS_NODE_DIR", "/tmp/x"),
                ("WS_NODE_HUB_BASE", "http://127.0.0.1:8080"),
                ("WS_NODE_HUB_GRANT_KEY", "not-a-key"),
            ]),
            "WS_NODE_HUB_GRANT_KEY",
        ),
        (
            "WS_NODE_RETIRED_GRANT_KEY without rotation time",
            with(&[
                ("WS_NODE_DIR", "/tmp/x"),
                ("WS_NODE_HUB_BASE", "http://127.0.0.1:8080"),
                ("WS_NODE_HUB_GRANT_KEY", &valid_key),
                ("WS_NODE_RETIRED_GRANT_KEY", "BBBB"),
            ]),
            "WS_NODE_GRANT_KEY_ROTATED_AT",
        ),
        (
            "WS_NODE_GRANT_KEY_ROTATED_AT without retired key",
            with(&[
                ("WS_NODE_DIR", "/tmp/x"),
                ("WS_NODE_HUB_BASE", "http://127.0.0.1:8080"),
                ("WS_NODE_HUB_GRANT_KEY", &valid_key),
                ("WS_NODE_GRANT_KEY_ROTATED_AT", "1000"),
            ]),
            "WS_NODE_RETIRED_GRANT_KEY",
        ),
        (
            "WS_NODE_GRANT_KEY_ROTATED_AT in the future",
            with(&[
                ("WS_NODE_DIR", "/tmp/x"),
                ("WS_NODE_HUB_BASE", "http://127.0.0.1:8080"),
                ("WS_NODE_HUB_GRANT_KEY", &valid_key),
                (
                    "WS_NODE_RETIRED_GRANT_KEY",
                    &URL_SAFE_NO_PAD.encode(
                        SigningKey::generate(SignatureAlgorithm::MlDsa65)
                            .unwrap()
                            .verifying_key()
                            .as_bytes(),
                    ),
                ),
                ("WS_NODE_GRANT_KEY_ROTATED_AT", "9999999999"),
            ]),
            "WS_NODE_GRANT_KEY_ROTATED_AT",
        ),
    ];

    for (label, env, expected_var) in &cases {
        let vars = Vars::new(|name| env.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone()));
        let err = Config::from_vars(&vars).unwrap_err();
        assert!(
            err.var == *expected_var,
            "{label}: expected var {expected_var}, got {} ({})",
            err.var,
            err.reason
        );
    }
}

// --- (h) The settings table of the README matches the code ---

#[test]
fn the_readme_lists_every_setting_the_node_reads() {
    let readme =
        std::fs::read_to_string(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("README.md"))
            .unwrap();
    let table_rows: Vec<Vec<&str>> = readme
        .lines()
        .skip_while(|l| !l.starts_with("| Variable"))
        .take_while(|l| l.starts_with('|'))
        .skip(2) // header + separator
        .map(|line| {
            line.trim()
                .strip_prefix('|')
                .unwrap_or(line)
                .strip_suffix('|')
                .unwrap_or(line)
                .split('|')
                .map(str::trim)
                .collect()
        })
        .collect();
    let documented: std::collections::BTreeSet<String> = table_rows
        .iter()
        .filter_map(|row| {
            let cell = row.first()?;
            cell.split('`').nth(1).map(str::to_owned)
        })
        .collect();

    let key = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let valid_key = URL_SAFE_NO_PAD.encode(key.verifying_key().as_bytes());
    let db = "postgres://whitespace:whitespace@127.0.0.1:15440/ws_node"; // check-allow(credential-url): local dev credentials
    let pairs: Vec<(&str, String)> = vec![
        ("DATABASE_URL", db.to_owned()),
        ("WS_NODE_DIR", "/tmp/x".to_owned()),
        ("WS_NODE_HUB_BASE", "http://127.0.0.1:8080".to_owned()),
        ("WS_NODE_HUB_GRANT_KEY", valid_key),
    ];
    let asked = std::cell::RefCell::new(std::collections::BTreeSet::new());
    let config = Config::from_vars(&Vars::new(|name| {
        asked.borrow_mut().insert(name.to_owned());
        pairs
            .iter()
            .find(|(k, _)| *k == name)
            .map(|(_, v)| v.clone())
    }));
    config.unwrap_or_else(|err| panic!("{err}"));
    let mut asked = asked.into_inner();
    // The node checks this variable to refuse it, not to read a setting.
    asked.remove("WS_NODE_PROVIDER_ID");

    let unlisted: Vec<_> = asked.difference(&documented).collect();
    let unread: Vec<_> = documented.difference(&asked).collect();
    assert!(
        unlisted.is_empty() && unread.is_empty(),
        "the node reads {unlisted:?}, which the settings table of README.md does not list, \
         and README.md lists {unread:?}, which the node does not read"
    );

    let mut checked = 0;
    for row in &table_rows {
        let var = match row.first().and_then(|c| c.split('`').nth(1)) {
            Some(v) => v,
            None => continue,
        };
        let default_cell = match row.get(1) {
            Some(c) => *c,
            None => continue,
        };
        let default = match default_cell.split('`').nth(1) {
            Some(d) => d,
            None => continue,
        };
        let without = {
            let vars = Vars::new(|name| {
                pairs
                    .iter()
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| v.clone())
            });
            format!("{:?}", Config::from_vars(&vars))
        };
        let with = {
            let vars = Vars::new(|name| {
                if name == var {
                    return Some(default.to_owned());
                }
                pairs
                    .iter()
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| v.clone())
            });
            format!("{:?}", Config::from_vars(&vars))
        };
        assert_eq!(
            with, without,
            "{var}: the README gives the default {default}"
        );
        checked += 1;
    }
    assert_eq!(checked, 8, "a default in the README lost its backticks");
}
