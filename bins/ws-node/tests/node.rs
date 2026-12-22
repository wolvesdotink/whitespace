//! Tests of the `ws-node` binary through its `run_on` function: a real
//! provider on a temporary directory and the test database, served over
//! TCP on port 0.

#![cfg(unix)]

use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use sqlx::PgPool;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_node::config::Config;
use ws_protocol::http::{ProviderDescription, encode_grant_header};
use ws_protocol::{
    AccountId, ContentId, GrantId, KeyId, MediaType, ProviderId, UnixTime, UploadGrant,
    UploadGrantFields,
};
use ws_storage::HubKeys;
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
        common: ws_app::config::CommonConfig::from_vars(&ws_app::config::Vars::from_process())
            .unwrap(),
        addr: SocketAddr::from(([127, 0, 0, 1], 0)),
        dir: dir.to_owned(),
        provider_id: provider_id(),
        base_url: "http://127.0.0.1:8070".to_owned(),
        hub_keys: HubKeys::new(hub_key.verifying_key().clone()),
        hub: ws_storage_http::HubConfig {
            base: "http://127.0.0.1:1".to_owned(),
            timings: PollTimings {
                interval: Duration::from_secs(300),
                ..PollTimings::default()
            },
        },
        sweep_interval: Duration::from_secs(300),
        max_account_bytes: 10_737_418_240,
        max_uploads: 8,
        limits: Limits::default(),
        poll_interval: Duration::from_secs(300),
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
    let text = String::from_utf8_lossy(response);
    // Find the body after \r\n\r\n, handling chunked transfer encoding
    if let Some(pos) = text.find("\r\n\r\n") {
        let body_start = pos + 4;
        let raw_body = &response[body_start..];
        // Check for chunked transfer encoding
        let headers = &text[..pos];
        if headers
            .to_lowercase()
            .contains("transfer-encoding: chunked")
        {
            let body = decode_chunked(raw_body);
            (status, body)
        } else {
            (status, raw_body.to_vec())
        }
    } else {
        (status, Vec::new())
    }
}

fn base64url_encode(data: &[u8]) -> String {
    const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for chunk in data.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(ALPHABET[(n >> 18 & 63) as usize] as char);
        out.push(ALPHABET[(n >> 12 & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(ALPHABET[(n >> 6 & 63) as usize] as char);
        }
        if chunk.len() > 2 {
            out.push(ALPHABET[(n & 63) as usize] as char);
        }
    }
    out
}

fn decode_chunked(data: &[u8]) -> Vec<u8> {
    let mut result = Vec::new();
    let mut pos = 0;
    loop {
        // Find the end of the chunk size line
        let mut end = pos;
        while end + 1 < data.len() && !(data[end] == b'\r' && data[end + 1] == b'\n') {
            end += 1;
        }
        if end + 1 >= data.len() {
            break;
        }
        let size_str = String::from_utf8_lossy(&data[pos..end]);
        let size = usize::from_str_radix(size_str.trim(), 16).unwrap_or(0);
        if size == 0 {
            break;
        }
        let chunk_start = end + 2;
        let chunk_end = chunk_start + size;
        if chunk_end > data.len() {
            result.extend_from_slice(&data[chunk_start..]);
            break;
        }
        result.extend_from_slice(&data[chunk_start..chunk_end]);
        pos = chunk_end + 2; // skip \r\n after chunk
    }
    result
}

// --- (a) Start, description, upload, read back, wrong key refused ---

#[sqlx::test(migrations = false)]
async fn the_node_serves_uploads_and_downloads(pool: PgPool) {
    let dir = TempDir::new();
    let hub = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let config = test_config(dir.path(), &hub);
    let mut handle = ws_node::run_on(&config, pool).await.unwrap();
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
    let mut h1 = ws_node::run_on(&config, pool).await.unwrap();
    let g = grant(&hub, data);
    let status = http_upload(h1.addr, &g, data).await;
    assert_eq!(status, 204);
    h1.stop().await;

    // A fresh pool for the second start: run_on closes its pool.
    let pool2 = sqlx::PgPool::connect_with((*connect_opts).clone())
        .await
        .unwrap();
    let mut h2 = ws_node::run_on(&config, pool2).await.unwrap();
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
    let valid_key = base64url_encode(key.verifying_key().as_bytes());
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
            "WS_NODE_BASE_URL missing",
            with(&[("WS_NODE_DIR", "/tmp/x"), ("WS_NODE_PROVIDER_ID", &id)]),
            "WS_NODE_BASE_URL",
        ),
        (
            "WS_NODE_BASE_URL malformed",
            with(&[
                ("WS_NODE_DIR", "/tmp/x"),
                ("WS_NODE_PROVIDER_ID", &id),
                ("WS_NODE_BASE_URL", "not a url"),
            ]),
            "WS_NODE_BASE_URL",
        ),
        (
            "WS_NODE_HUB_BASE missing",
            with(&[
                ("WS_NODE_DIR", "/tmp/x"),
                ("WS_NODE_PROVIDER_ID", &id),
                ("WS_NODE_BASE_URL", "http://127.0.0.1:8070"),
            ]),
            "WS_NODE_HUB_BASE",
        ),
        (
            "WS_NODE_HUB_GRANT_KEY missing",
            with(&[
                ("WS_NODE_DIR", "/tmp/x"),
                ("WS_NODE_PROVIDER_ID", &id),
                ("WS_NODE_BASE_URL", "http://127.0.0.1:8070"),
                ("WS_NODE_HUB_BASE", "http://127.0.0.1:8080"),
            ]),
            "WS_NODE_HUB_GRANT_KEY",
        ),
        (
            "WS_NODE_HUB_GRANT_KEY malformed",
            with(&[
                ("WS_NODE_DIR", "/tmp/x"),
                ("WS_NODE_PROVIDER_ID", &id),
                ("WS_NODE_BASE_URL", "http://127.0.0.1:8070"),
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
                ("WS_NODE_BASE_URL", "http://127.0.0.1:8070"),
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
                ("WS_NODE_BASE_URL", "http://127.0.0.1:8070"),
                ("WS_NODE_HUB_BASE", "http://127.0.0.1:8080"),
                ("WS_NODE_HUB_GRANT_KEY", &valid_key),
                ("WS_NODE_GRANT_KEY_ROTATED_AT", "1000"),
            ]),
            "WS_NODE_RETIRED_GRANT_KEY",
        ),
    ];

    for (label, env, expected_var) in &cases {
        let vars = ws_app::config::Vars::new(|name| {
            env.iter().find(|(k, _)| k == name).map(|(_, v)| v.clone())
        });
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
    // Find the settings table: lines that start with `|`.
    let table_lines: Vec<&str> = readme
        .lines()
        .skip_while(|l| !l.starts_with("| Variable"))
        .take_while(|l| l.starts_with('|'))
        .collect();
    let defaults = Config::setting_defaults();
    for (name, default) in &defaults {
        let row = table_lines.iter().find(|l| l.contains(name));
        assert!(
            row.is_some(),
            "the README settings table does not list {name}"
        );
        let row = row.unwrap();
        if let Some(d) = default {
            assert!(
                row.contains(d),
                "the README does not show the default {d} of {name}: {row}"
            );
        } else {
            assert!(
                row.contains("required"),
                "{name} is required but the README does not say so: {row}"
            );
        }
    }
}
