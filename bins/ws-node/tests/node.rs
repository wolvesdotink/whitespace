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
use ws_node::connect::{connect, statement};
use ws_node::{NodeError, hex, identity};
use ws_process::config::{CommonConfig, Vars};
use ws_protocol::http::{
    LeaseBatch, LeaseBatchAnswer, LeaseResult, ProviderDescription, encode_grant_header,
};
use ws_protocol::{
    AccountId, ContentId, GrantId, KeyId, Lease, MediaType, ProviderId, UnixTime, UploadGrant,
    UploadGrantFields, decode_connect_code,
};
use ws_storage::{DEFAULT_MAX_STORED_BYTES, DEFAULT_MAX_UPLOADS, HubKeys};
use ws_storage_http::{HubConfig, Limits};

const WAIT: Duration = Duration::from_secs(30);

/// The account of every grant.
const ACCOUNT: [u8; 16] = [1; 16];
const HUB_ROOT: [u8; 32] = [7; 32];
const BASE_URL: &str = "https://node.example.org";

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
        account: AccountId::from_bytes(ACCOUNT),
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

    /// Uploads `bytes` for [`ACCOUNT`] and returns the status.
    async fn upload(&self, hub: &SigningKey, bytes: &[u8]) -> u16 {
        let grant = grant_for(hub, self.provider().await, bytes);
        let head = format!(
            "POST /v1/uploads HTTP/1.1\r\nWhitespace-Grant: {grant}\r\nContent-Length: {}",
            bytes.len()
        );
        self.ask(&head, bytes).await.0
    }

    /// Sends a lease of an hour for `account` and returns the code of its
    /// refusal, if it was refused.
    async fn lease(&self, hub: &SigningKey, account: [u8; 16]) -> Result<(), String> {
        let lease = Lease::new(
            AccountId::from_bytes(account),
            self.provider().await,
            ContentId::of(b"a manifest"),
            now(),
            now().saturating_add(3600),
            vec![ContentId::of(b"an object")],
        );
        let lease = lease.unwrap().sign(hub).unwrap().as_bytes().to_vec();
        let batch = LeaseBatch::new(vec![lease]).unwrap().to_bytes().unwrap();
        let head = format!(
            "POST /v1/leases HTTP/1.1\r\nContent-Length: {}",
            batch.len()
        );
        let (status, answer) = self.ask(&head, &batch).await;
        assert_eq!(status, 200, "lease batch");
        match LeaseBatchAnswer::from_bytes(&answer).unwrap().results() {
            [LeaseResult::Acknowledged(_)] => Ok(()),
            [LeaseResult::Refused(code)] => Err(code.as_str().to_owned()),
            other => panic!("{other:?}"),
        }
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
async fn a_running_node_serves_an_account_once_connected_and_keeps_its_objects_over_a_restart(
    pool: PgPool,
) {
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

    // The command runs beside the node, which serves nobody before it.
    let data = b"hello storage node";
    let refused = Err("account_not_served".to_owned());
    assert_eq!(node.upload(&hub, data).await, 403, "before --connect");
    assert_eq!(node.lease(&hub, ACCOUNT).await, refused);
    let printed = run_connect(&pool, [&hex(&HUB_ROOT), &hex(&ACCOUNT), BASE_URL]);
    assert!(printed.status.success(), "{printed:?}");
    assert_eq!(node.upload(&hub, data).await, 204, "after --connect");
    assert_eq!(node.lease(&hub, ACCOUNT).await, Ok(()));
    assert_eq!(node.lease(&hub, [2; 16]).await, refused);
    node.stop().await;

    // The hub takes the printed code.
    let code = String::from_utf8(printed.stdout).unwrap();
    let signed = verify_code(&code, now(), None);
    assert_eq!(signed, (provider, BASE_URL.as_bytes().to_vec()));

    let node = Node::start(&config, &pool).await;
    assert_eq!(node.provider().await, provider);
    let get = format!("GET /v1/objects/{} HTTP/1.1", ContentId::of(data).to_text());
    assert_eq!(node.ask(&get, b"").await, (200, data.to_vec()));
    node.stop().await;
}

#[sqlx::test(migrations = false)]
async fn a_later_connect_gives_a_code_the_hub_takes_and_another_hub_is_refused(pool: PgPool) {
    let (hub, account) = (hex(&HUB_ROOT), hex(&ACCOUNT));
    let mut last = None;
    for secs in [1000, 1001] {
        let at = UnixTime::from_secs(secs);
        let asked = statement(&hub, &account, BASE_URL, at).unwrap();
        verify_code(&connect(&pool, &asked).await.unwrap(), at, last);
        last = Some(at);
    }

    let other = statement(&hex(&[8; 32]), &hex(&[2; 16]), BASE_URL, now()).unwrap();
    let refused = connect(&pool, &other).await.unwrap_err().to_string();
    assert!(refused.contains(&hub), "{refused}");
    let served: Vec<Vec<u8>> = sqlx::query_scalar("SELECT account FROM node.served_accounts")
        .fetch_all(&pool)
        .await
        .unwrap();
    assert_eq!(served, [ACCOUNT]);
}

#[sqlx::test(migrations = false)]
async fn a_bad_argument_of_connect_is_refused_and_records_nothing(pool: PgPool) {
    let (hub, account) = (hex(&HUB_ROOT), hex(&ACCOUNT));
    let (upper, short, sign) = (
        hex(&[0xAB; 32]).to_uppercase(),
        &account[1..],
        "+1".repeat(16),
    );
    let long = format!("{BASE_URL}/{}", "a".repeat(255));
    let longer = format!("{BASE_URL}/{}", "a".repeat(2048));
    for (arguments, named) in [
        ([&account, &account, BASE_URL], "hub root key id"),
        ([&upper, &account, BASE_URL], "hub root key id"),
        ([&hub, short, BASE_URL], "account id"),
        ([&hub, &sign, BASE_URL], "account id"),
        ([&hub, &account, "http://node.example.org"], "not_https"),
        ([&hub, &account, "https://node.example.org:8443"], "port"),
        ([&hub, &account, "https://203.0.113.7"], "ip_literal"),
        ([&hub, &account, "https://node.example.org/"], "malformed"),
        ([&hub, &account, &long], "255 bytes"),
        ([&hub, &account, &longer], "255 bytes"),
    ] {
        let refused = run_connect(&pool, arguments);
        let said = String::from_utf8(refused.stderr).unwrap();
        assert!(!refused.status.success(), "{arguments:?}");
        assert!(said.contains(named), "{arguments:?}: {said}");
        assert!(refused.stdout.is_empty(), "{arguments:?}");
    }
    let recorded: bool = sqlx::query_scalar("SELECT to_regnamespace('node') IS NOT NULL")
        .fetch_one(&pool)
        .await
        .unwrap();
    assert!(!recorded);
}

/// The state a node from before the served accounts leaves names accounts in
/// three places. The hub renews their leases after the upgrade.
#[sqlx::test(migrations = false)]
async fn an_upgraded_node_serves_the_accounts_of_its_state(pool: PgPool) {
    let (dir, hub) = (TempDir::new(), hub_key());
    let config = test_config(&dir.0, &hub);
    Node::start(&config, &pool).await.stop().await;
    sqlx::raw_sql(
        "DROP TABLE node.connected_hub, node.served_accounts;
         DELETE FROM ws_core.schema_migrations WHERE module = 'node' AND version = 2;
         INSERT INTO storage.objects (content_id, retain_until, account)
             VALUES (decode(repeat('01', 33), 'hex'), 9223372036854775807,
                     decode(repeat('0a', 16), 'hex'));
         INSERT INTO storage.account_holds (content_id, account, retain_until)
             VALUES (decode(repeat('01', 33), 'hex'), decode(repeat('0b', 16), 'hex'),
                     9223372036854775807);
         INSERT INTO storage.grant_records
             (grant_id, state, grant_expires_at, upload_id, generation, account)
             VALUES (decode(repeat('02', 16), 'hex'), 'reserved', 9223372036854775807,
                     decode(repeat('03', 16), 'hex'), decode(repeat('04', 16), 'hex'),
                     decode(repeat('0c', 16), 'hex'));",
    )
    .execute(&pool)
    .await
    .unwrap();

    let node = Node::start(&config, &pool).await;
    for (named_by, account) in [("object", 0x0a), ("hold", 0x0b), ("upload", 0x0c)] {
        assert_eq!(node.lease(&hub, [account; 16]).await, Ok(()), "{named_by}");
    }
    let refused = Err("account_not_served".to_owned());
    assert_eq!(node.lease(&hub, ACCOUNT).await, refused);
    node.stop().await;
}

/// The state arrives after the node's own tables, so migration 2 found none.
#[sqlx::test(migrations = false)]
async fn a_node_serves_the_accounts_of_the_storage_it_adopts(pool: PgPool) {
    let (dir, hub) = (TempDir::new(), hub_key());
    let config = test_config(&dir.0, &hub);
    let node = Node::start(&config, &pool).await;
    let asked = statement(&hex(&HUB_ROOT), &hex(&ACCOUNT), BASE_URL, now()).unwrap();
    connect(&pool, &asked).await.unwrap();
    assert_eq!(node.upload(&hub, b"stored before").await, 204);
    node.stop().await;
    sqlx::raw_sql("DELETE FROM storage.provider_owner; DELETE FROM node.served_accounts")
        .execute(&pool)
        .await
        .unwrap();
    std::fs::remove_file(dir.0.join("instance")).unwrap();

    ws_node::adopt(&config, pool.clone()).await.unwrap();
    let node = Node::start(&config, &pool).await;
    assert_eq!(node.lease(&hub, ACCOUNT).await, Ok(()));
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

/// Runs `ws-node --connect` on the database of `pool`.
fn run_connect(pool: &PgPool, arguments: [&str; 3]) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_ws-node"))
        .arg("--connect")
        .args(arguments)
        .env(
            "DATABASE_URL",
            pool.connect_options().to_url_lossy().as_str(),
        )
        .output()
        .unwrap()
}

/// Verifies a connect code for [`ACCOUNT`] and [`HUB_ROOT`] as the hub does
/// at `now`. Returns the provider id and the base URL it names.
fn verify_code(code: &str, now: UnixTime, last: Option<UnixTime>) -> (ProviderId, Vec<u8>) {
    let (signed, key) = decode_connect_code(code).unwrap();
    let (account, hub) = (AccountId::from_bytes(ACCOUNT), KeyId::from_bytes(HUB_ROOT));
    let verified = signed.verify(&key, &account, &hub, now, last).unwrap();
    let base_url = verified.contents().base_url().to_vec();
    (verified.provider_id(), base_url)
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
    let served = hex(served.as_bytes()) + "\n";
    assert_eq!(String::from_utf8(printed.stdout).unwrap(), served);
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
