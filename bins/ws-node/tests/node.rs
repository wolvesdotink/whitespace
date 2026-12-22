//! Tests of the `ws-node` binary through its `run` function: a real
//! provider on a temporary directory and the test database, served over
//! TCP on port 0.

#![cfg(unix)]

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::engine::{Engine, general_purpose::URL_SAFE_NO_PAD};
use sqlx::PgPool;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_node::config::Config;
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

fn provider_id() -> ProviderId {
    ProviderId::from_bytes([7; 32])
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
        provider_id: provider_id(),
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

fn grant(hub: &SigningKey, bytes: &[u8]) -> Vec<u8> {
    let t = now();
    UploadGrant::new(UploadGrantFields {
        id: GrantId::from_bytes(ws_crypto::random_bytes().unwrap()),
        provider: provider_id(),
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

// --- (a) Start, description, upload, read back, wrong key refused ---

#[sqlx::test(migrations = false)]
async fn the_node_serves_uploads_and_downloads(pool: PgPool) {
    let dir = TempDir::new();
    let hub = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let config = test_config(dir.path(), &hub);
    let mut handle = ws_node::start(config, pool).await.unwrap();
    let addr = handle.addr;

    // The description answers with the provider id.
    let (status, body) = http_get(addr, "/provider").await;
    assert_eq!(status, 200, "description");
    let desc = ProviderDescription::from_bytes(&body).unwrap();
    assert_eq!(desc.provider(), provider_id());

    // Upload under a valid grant.
    let data = b"hello storage node";
    let g = grant(&hub, data);
    let upload_status = http_upload(addr, &g, data).await;
    assert_eq!(upload_status, 204, "upload");

    // Read the object back.
    let content_id = ContentId::of(data);
    let path = format!("/v1/objects/{}", content_id.to_text());
    let (status, body) = http_get(addr, &path).await;
    assert_eq!(status, 200, "download");
    assert_eq!(body, data, "bytes match");

    // A grant signed by another key is refused.
    let other = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let bad_grant = grant(&other, b"other bytes");
    let bad_status = http_upload(addr, &bad_grant, b"other bytes").await;
    assert_eq!(bad_status, 403, "wrong key");

    handle.stop().await;
}

// --- (b) After a stop and a second start, the object is still served ---

#[sqlx::test(migrations = false)]
async fn the_object_survives_a_restart(pool: PgPool) {
    let dir = TempDir::new();
    let hub = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let config = test_config(dir.path(), &hub);
    let connect_opts = pool.connect_options();

    let data = b"persistent data";
    let content_id = ContentId::of(data);
    let path = format!("/v1/objects/{}", content_id.to_text());

    // First start: upload.
    let mut h1 = ws_node::start(config.clone(), pool).await.unwrap();
    let g = grant(&hub, data);
    let status = http_upload(h1.addr, &g, data).await;
    assert_eq!(status, 204);
    h1.stop().await;

    // A fresh pool for the second start: run closes its pool.
    let pool2 = sqlx::PgPool::connect_with((*connect_opts).clone())
        .await
        .unwrap();
    let mut h2 = ws_node::start(config, pool2).await.unwrap();
    let (status, body) = http_get(h2.addr, &path).await;
    assert_eq!(status, 200, "after restart");
    assert_eq!(body, data);
    h2.stop().await;
}

// --- (c) Each required setting, missing or malformed, stops the start ---

#[test]
fn missing_or_malformed_settings_stop_the_start() {
    let id = "0f".repeat(32);
    let key = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let valid_key = URL_SAFE_NO_PAD.encode(key.verifying_key().as_bytes());
    // CommonConfig reads DATABASE_URL first, so every case needs it.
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
            "WS_NODE_PROVIDER_ID missing",
            with(&[("WS_NODE_DIR", "/tmp/x")]),
            "WS_NODE_PROVIDER_ID",
        ),
        (
            "WS_NODE_PROVIDER_ID malformed",
            with(&[
                ("WS_NODE_DIR", "/tmp/x"),
                ("WS_NODE_PROVIDER_ID", "not-hex"),
            ]),
            "WS_NODE_PROVIDER_ID",
        ),
        (
            "WS_NODE_HUB_BASE missing",
            with(&[("WS_NODE_DIR", "/tmp/x"), ("WS_NODE_PROVIDER_ID", &id)]),
            "WS_NODE_HUB_BASE",
        ),
        (
            "WS_NODE_HUB_BASE https refused",
            with(&[
                ("WS_NODE_DIR", "/tmp/x"),
                ("WS_NODE_PROVIDER_ID", &id),
                ("WS_NODE_HUB_BASE", "https://hub.example.org"),
            ]),
            "WS_NODE_HUB_BASE",
        ),
        (
            "WS_NODE_HUB_GRANT_KEY missing",
            with(&[
                ("WS_NODE_DIR", "/tmp/x"),
                ("WS_NODE_PROVIDER_ID", &id),
                ("WS_NODE_HUB_BASE", "http://127.0.0.1:8080"),
            ]),
            "WS_NODE_HUB_GRANT_KEY",
        ),
        (
            "WS_NODE_HUB_GRANT_KEY malformed",
            with(&[
                ("WS_NODE_DIR", "/tmp/x"),
                ("WS_NODE_PROVIDER_ID", &id),
                ("WS_NODE_HUB_BASE", "http://127.0.0.1:8080"),
                ("WS_NODE_HUB_GRANT_KEY", "not-a-key"),
            ]),
            "WS_NODE_HUB_GRANT_KEY",
        ),
        (
            "WS_NODE_RETIRED_GRANT_KEY without rotation time",
            with(&[
                ("WS_NODE_DIR", "/tmp/x"),
                ("WS_NODE_PROVIDER_ID", &id),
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
                ("WS_NODE_PROVIDER_ID", &id),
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
                ("WS_NODE_PROVIDER_ID", &id),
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

// --- (d) The settings table of the README matches the code ---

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

    // Parse a minimal valid configuration and record which vars it reads.
    let id = "0f".repeat(32);
    let key = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let valid_key = URL_SAFE_NO_PAD.encode(key.verifying_key().as_bytes());
    let db = "postgres://whitespace:whitespace@127.0.0.1:15440/ws_node"; // check-allow(credential-url): local dev credentials
    let pairs: Vec<(&str, String)> = vec![
        ("DATABASE_URL", db.to_owned()),
        ("WS_NODE_DIR", "/tmp/x".to_owned()),
        ("WS_NODE_PROVIDER_ID", id),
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
    let asked = asked.into_inner();

    let unlisted: Vec<_> = asked.difference(&documented).collect();
    let unread: Vec<_> = documented.difference(&asked).collect();
    assert!(
        unlisted.is_empty() && unread.is_empty(),
        "the node reads {unlisted:?}, which the settings table of README.md does not list, \
         and README.md lists {unread:?}, which the node does not read"
    );

    // Check each default.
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
            None => continue, // "required" or similar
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
    // Every optional setting has a default in the table, in backticks.
    assert_eq!(checked, 8, "a default in the README lost its backticks");
}
