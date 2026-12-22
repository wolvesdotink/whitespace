//! The `ws-node` binary and its `run` function: a real provider on a
//! temporary directory and the test database, served over TCP on port 0.

#![cfg(unix)]

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::time::Duration;

use base64::engine::{Engine, general_purpose::URL_SAFE_NO_PAD};
use sqlx::{ConnectOptions, PgPool};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_node::config::Config;
use ws_node::{NodeError, identity};
use ws_process::config::{CommonConfig, Vars};
use ws_protocol::http::{ProviderDescription, encode_grant_header};
use ws_protocol::{
    AccountId, ContentId, GrantId, KeyId, MediaType, ProviderId, UnixTime, UploadGrant,
    UploadGrantFields,
};
use ws_storage::{DEFAULT_MAX_STORED_BYTES, DEFAULT_MAX_UPLOADS, HubKeys};
use ws_storage_http::{HubConfig, Limits};

const WAIT: Duration = Duration::from_secs(30);

struct TempDir(PathBuf);
impl TempDir {
    fn new() -> Self {
        let name: [u8; 16] = ws_crypto::random_bytes().unwrap();
        let hex: String = name.iter().map(|b| format!("{b:02x}")).collect();
        let path = std::env::temp_dir().join(format!("ws-node-test-{hex}"));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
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
        hub: HubConfig::new("http://127.0.0.1:1"),
        sweep_interval: Duration::from_secs(300),
        max_account_bytes: DEFAULT_MAX_STORED_BYTES,
        max_uploads: DEFAULT_MAX_UPLOADS,
        limits: Limits::default(),
    }
}

fn grant_for(hub: &SigningKey, provider: ProviderId, bytes: &[u8]) -> String {
    let t = now();
    let grant = UploadGrant::new(UploadGrantFields {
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
    .unwrap();
    encode_grant_header(grant.as_bytes()).unwrap()
}

/// A node on a pool of its own, which it closes when it ends.
struct Node {
    addr: SocketAddr,
    shutdown: CancellationToken,
    task: JoinHandle<Result<(), NodeError>>,
}

impl Node {
    async fn start(config: &Config, pool: &PgPool) -> Self {
        let own = PgPool::connect_with((*pool.connect_options()).clone());
        let (config, own) = (config.clone(), own.await.unwrap());
        let listener = TcpListener::bind(config.addr).await.unwrap();
        let addr = listener.local_addr().unwrap();
        let shutdown = CancellationToken::new();
        let stop = shutdown.clone();
        let task = tokio::spawn(async move { ws_node::run(&config, own, listener, stop).await });
        Self {
            addr,
            shutdown,
            task,
        }
    }

    async fn ended(self) -> Result<(), NodeError> {
        let ended = tokio::time::timeout(WAIT, self.task).await;
        ended.expect("the node did not end").unwrap()
    }

    async fn stop(self) {
        self.shutdown.cancel();
        self.ended().await.unwrap();
    }

    /// Sends one request, its head without the last line ends, and returns
    /// the status and the body of the answer.
    async fn ask(&self, head: &str, body: &[u8]) -> (u16, Vec<u8>) {
        let mut stream = TcpStream::connect(self.addr).await.unwrap();
        let head = format!("{head}\r\nHost: node\r\nConnection: close\r\n\r\n");
        stream.write_all(head.as_bytes()).await.unwrap();
        stream.write_all(body).await.unwrap();
        let mut answer = Vec::new();
        let read = tokio::time::timeout(WAIT, stream.read_to_end(&mut answer));
        read.await.unwrap().unwrap();
        let end = answer.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = std::str::from_utf8(&answer[..end]).unwrap();
        let status = head.split(' ').nth(1).unwrap().parse().unwrap();
        (status, answer[end + 4..].to_vec())
    }

    async fn provider(&self) -> ProviderId {
        let (status, body) = self.ask("GET /provider HTTP/1.1", b"").await;
        assert_eq!(status, 200, "description");
        ProviderDescription::from_bytes(&body).unwrap().provider()
    }
}

fn hub_key() -> SigningKey {
    SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap()
}

#[sqlx::test(migrations = false)]
async fn a_node_keeps_its_id_and_its_objects_over_a_restart(pool: PgPool) {
    let (dir, hub) = (TempDir::new(), hub_key());
    let config = test_config(&dir.0, &hub);
    let node = Node::start(&config, &pool).await;
    let provider = node.provider().await;

    // The id is the key id of the stored key.
    let seed: Vec<u8> = sqlx::query_scalar("SELECT seed FROM node.identity_key")
        .fetch_one(&pool)
        .await
        .unwrap();
    let seed = seed.as_slice().try_into().unwrap();
    let key = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, seed);
    assert_eq!(provider, ProviderId::of(key.verifying_key()));

    let data = b"hello storage node";
    let head = format!(
        "POST /v1/uploads HTTP/1.1\r\nWhitespace-Grant: {}\r\nContent-Length: {}",
        grant_for(&hub, provider, data),
        data.len()
    );
    assert_eq!(node.ask(&head, data).await.0, 204, "upload");
    node.stop().await;

    let node = Node::start(&config, &pool).await;
    assert_eq!(node.provider().await, provider);
    let get = format!("GET /v1/objects/{} HTTP/1.1", ContentId::of(data).to_text());
    assert_eq!(node.ask(&get, b"").await, (200, data.to_vec()));
    node.stop().await;
}

/// Another process may claim the state once the claim's connection is gone,
/// so a node without its claim ends, with an error for its supervisor.
#[sqlx::test(migrations = false)]
async fn a_node_that_loses_its_claim_ends(pool: PgPool) {
    let (dir, hub) = (TempDir::new(), hub_key());
    let node = Node::start(&test_config(&dir.0, &hub), &pool).await;
    node.provider().await;
    let ended: Vec<bool> = sqlx::query_scalar(
        "SELECT pg_terminate_backend(pid) FROM pg_locks \
         WHERE locktype = 'advisory' AND database = \
         (SELECT oid FROM pg_database WHERE datname = current_database())",
    )
    .fetch_all(&pool)
    .await
    .unwrap();
    assert_eq!(ended, [true], "the claim holds the only advisory lock");
    assert!(matches!(node.ended().await, Err(NodeError::ClaimLost)));
}

#[sqlx::test(migrations = false)]
async fn two_concurrent_key_creations_converge(pool: PgPool) {
    identity::migrate(&pool).await.unwrap();
    let (a, b) = tokio::join!(identity::identity_key(&pool), identity::identity_key(&pool),);
    assert_eq!(a.unwrap().provider_id(), b.unwrap().provider_id());
}

#[sqlx::test(migrations = false)]
async fn state_bound_to_another_id_stops_the_start(pool: PgPool) {
    let (dir, hub) = (TempDir::new(), hub_key());
    let config = test_config(&dir.0, &hub);
    let node = Node::start(&config, &pool).await;
    node.provider().await;
    node.stop().await;

    // The state stays bound to the first key's id; the node gets another key.
    sqlx::query("DELETE FROM node.identity_key")
        .execute(&pool)
        .await
        .unwrap();
    let refused = Node::start(&config, &pool).await.ended().await;
    let refused = refused.unwrap_err().to_string();
    assert!(refused.contains("another provider id"), "{refused}");
}

/// Also while the removed variable, whose refusal names the flag, is still
/// set.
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

    let (dir, hub) = (TempDir::new(), hub_key());
    let node = Node::start(&test_config(&dir.0, &hub), &pool).await;
    let served = node.provider().await;
    let hex: String = served
        .as_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect();
    assert_eq!(String::from_utf8(printed.stdout).unwrap(), hex + "\n");
    node.stop().await;
}

/// The required settings, all valid.
fn required_settings() -> BTreeMap<&'static str, String> {
    let key = URL_SAFE_NO_PAD.encode(hub_key().verifying_key().as_bytes());
    BTreeMap::from([
        ("DATABASE_URL", "postgres://127.0.0.1/ws_node".to_owned()),
        ("WS_NODE_DIR", "/tmp/x".to_owned()),
        ("WS_NODE_HUB_BASE", "http://127.0.0.1:8080".to_owned()),
        ("WS_NODE_HUB_GRANT_KEY", key),
    ])
}

#[test]
fn a_missing_or_wrong_setting_stops_the_start() {
    let other_key = &URL_SAFE_NO_PAD.encode(hub_key().verifying_key().as_bytes());
    let (retired, rotated) = ("WS_NODE_RETIRED_GRANT_KEY", "WS_NODE_GRANT_KEY_ROTATED_AT");
    // What to set, empty to unset, and the setting the error names.
    for (changes, named) in [
        (vec![("WS_NODE_DIR", "")], "WS_NODE_DIR"),
        (vec![("WS_NODE_HUB_BASE", "")], "WS_NODE_HUB_BASE"),
        (
            vec![("WS_NODE_HUB_BASE", "https://hub.example.org")],
            "WS_NODE_HUB_BASE",
        ),
        (vec![("WS_NODE_HUB_GRANT_KEY", "")], "WS_NODE_HUB_GRANT_KEY"),
        (
            vec![("WS_NODE_HUB_GRANT_KEY", "not-a-key")],
            "WS_NODE_HUB_GRANT_KEY",
        ),
        (vec![(retired, other_key)], rotated),
        (vec![(rotated, "1000")], retired),
        (vec![(retired, other_key), (rotated, "9999999999")], rotated),
        // Removed: the id follows from the identity key.
        (vec![("WS_NODE_PROVIDER_ID", "0f")], "WS_NODE_PROVIDER_ID"),
    ] {
        let mut settings = required_settings();
        for &(name, value) in &changes {
            settings.remove(name);
            if !value.is_empty() {
                settings.insert(name, value.to_owned());
            }
        }
        let vars = Vars::new(|name| settings.get(name).cloned());
        assert_eq!(
            Config::from_vars(&vars).unwrap_err().var,
            named,
            "{changes:?}"
        );
    }
}

#[test]
fn the_readme_lists_every_setting_and_its_default() {
    let readme = include_str!("../README.md");
    // The name and the default of each row, `None` without a default.
    let quoted = |cell: &str| cell.split('`').nth(1).map(str::to_owned);
    let rows: BTreeMap<String, Option<String>> = readme
        .lines()
        .skip_while(|line| !line.starts_with("| Variable"))
        .skip(2)
        .take_while(|line| line.starts_with('|'))
        .map(|line| {
            let cells: Vec<&str> = line.split('|').collect();
            (quoted(cells[1]).unwrap(), quoted(cells[2]))
        })
        .collect();

    let asked = RefCell::new(BTreeSet::new());
    let mut settings = required_settings();
    let read = |settings: &BTreeMap<&str, String>| {
        let config = Config::from_vars(&Vars::new(|name| {
            asked.borrow_mut().insert(name.to_owned());
            settings.get(name).cloned()
        }));
        format!("{:?}", config.unwrap())
    };
    let defaults = read(&settings);
    let with_defaults = rows
        .iter()
        .filter_map(|(name, default)| Some((name.as_str(), default.clone()?)));
    settings.extend(with_defaults);
    assert_eq!(settings.len(), 4 + 8, "a default lost its backticks");
    assert_eq!(read(&settings), defaults);

    let mut asked = asked.into_inner();
    // The node reads this one to refuse it.
    asked.remove("WS_NODE_PROVIDER_ID");
    assert_eq!(asked, rows.into_keys().collect());
}
