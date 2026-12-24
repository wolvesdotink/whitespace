//! The `ws-node` binary and its `run` function: a real provider on a
//! temporary directory and the test database, served over TCP on port 0.

#![cfg(unix)]

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::net::SocketAddr;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::routing::get;
use base64::engine::{Engine, general_purpose::URL_SAFE_NO_PAD};
use sqlx::{ConnectOptions, PgPool};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_node::config::{BucketConfig, Config, Place};
use ws_node::connect::{connect, statement};
use ws_node::hub_keys::{HubKeysError, NodeHubKeys};
use ws_node::{NodeError, hex, identity};
use ws_process::config::{CommonConfig, ConfigError, Vars};
use ws_protocol::directory::{HubKeyCertificate, HubKeyRole, HubKeyState};
use ws_protocol::http::{
    LeaseBatch, LeaseBatchAnswer, LeaseResult, ProviderDescription, encode_grant_header,
};
use ws_protocol::{
    AccountId, ContentId, GrantId, KeyId, Lease, MediaType, ProviderId, StructureType, UnixTime,
    UploadGrant, UploadGrantFields, decode_connect_code,
};
use ws_s3::Credentials;
use ws_s3::testing::{ACCESS_KEY_ID, Double, REGION, SECRET_ACCESS_KEY};
use ws_storage::{
    ClaimTimings, DEFAULT_MAX_STORED_BYTES, DEFAULT_MAX_UPLOADS, KeySource, PgStateStore,
};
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

fn key(algorithm: SignatureAlgorithm) -> SigningKey {
    SigningKey::generate(algorithm).unwrap()
}

/// A hub that serves its root key and the certificates a test gives it.
struct Hub {
    base: String,
    root: SigningKey,
    grant: SigningKey,
    /// The text of the root key answer and the served certificates.
    served: Arc<Mutex<(String, Vec<String>)>>,
    task: JoinHandle<()>,
}

impl Hub {
    /// A hub that certified its grant key.
    async fn start() -> Self {
        let root = key(SignatureAlgorithm::MlDsa87);
        let served = Arc::new(Mutex::new((String::new(), Vec::new())));
        let (keys, list) = (Arc::clone(&served), Arc::clone(&served));
        let router = axum::Router::new()
            .route(
                "/directory/hub-root-key",
                get(async move || format!(r#"{{"root_key":"{}"}}"#, keys.lock().unwrap().0)),
            )
            .route(
                "/directory/hub-keys",
                get(async move || format!(r#"{{"certificates":{:?}}}"#, list.lock().unwrap().1)),
            );
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let base = format!("http://{}", listener.local_addr().unwrap());
        let task = tokio::spawn(async { axum::serve(listener, router).await.unwrap() });
        let hub = Self {
            base,
            root,
            grant: key(SignatureAlgorithm::MlDsa65),
            served,
            task,
        };
        hub.serve_root(&hub.root);
        hub.serve([hub.certify(&hub.root, &hub.grant, HubKeyState::Active)]);
        hub
    }

    fn root_id(&self) -> String {
        hex(KeyId::of(self.root.verifying_key()).as_bytes())
    }

    fn serve_root(&self, root: &SigningKey) {
        let text = URL_SAFE_NO_PAD.encode(root.verifying_key().as_bytes());
        self.served.lock().unwrap().0 = text;
    }

    fn serve<const N: usize>(&self, certificates: [String; N]) {
        self.served.lock().unwrap().1 = certificates.to_vec();
    }

    fn certify(&self, root: &SigningKey, key: &SigningKey, state: HubKeyState) -> String {
        Self::certify_at(now(), root, key, state)
    }

    fn certify_at(at: UnixTime, root: &SigningKey, key: &SigningKey, state: HubKeyState) -> String {
        let until = at.saturating_add(86_400);
        let role = HubKeyRole::Grant;
        let certificate = HubKeyCertificate::new(role, key.verifying_key(), at, until, state);
        URL_SAFE_NO_PAD.encode(certificate.unwrap().sign(root).unwrap().as_bytes())
    }

    /// Connects the node of `pool` to this hub for `account`.
    async fn connect(&self, pool: &PgPool, account: [u8; 16]) {
        let asked = statement(&self.root_id(), &hex(&account), BASE_URL, now()).unwrap();
        connect(pool, &asked).await.unwrap();
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn test_config(dir: &Path, hub: &Hub) -> Config {
    Config {
        common: CommonConfig::from_vars(&Vars::from_process()).unwrap(),
        addr: SocketAddr::from(([127, 0, 0, 1], 0)),
        place: Place::Directory(dir.to_owned()),
        hub: HubConfig::new(&hub.base),
        sweep_interval: Duration::from_secs(300),
        max_account_bytes: DEFAULT_MAX_STORED_BYTES,
        max_uploads: DEFAULT_MAX_UPLOADS,
        limits: Limits::default(),
    }
}

/// A node on the bucket of `double`. Only a release lets another process in
/// during a test.
fn bucket_config(double: &Double, hub: &Hub) -> Config {
    let hour = Duration::from_secs(3600);
    let keys = Credentials::new(ACCESS_KEY_ID.to_owned(), SECRET_ACCESS_KEY.to_owned());
    let bucket = BucketConfig {
        url: double.url().to_owned(),
        region: REGION.to_owned(),
        credentials: keys.unwrap(),
        timings: ClaimTimings {
            renew: Duration::from_millis(200),
            hold: hour,
            take_over: hour,
        },
    };
    Config {
        place: Place::Bucket(bucket),
        ..test_config(Path::new(""), hub)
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

    /// Waits until the node knows the grant key of `hub`.
    async fn learned(&self, hub: &Hub) {
        let learning = async {
            while self.lease(&hub.grant, ACCOUNT).await == Err("wrong_signer".to_owned()) {
                tokio::time::sleep(Duration::from_millis(50)).await;
            }
        };
        let learned = tokio::time::timeout(WAIT, learning).await;
        learned.expect("the node did not learn the hub's grant key");
    }

    async fn provider(&self) -> ProviderId {
        let (status, body) = self.ask("GET /provider HTTP/1.1", b"").await;
        assert_eq!(status, 200, "description");
        ProviderDescription::from_bytes(&body).unwrap().provider()
    }
}

#[sqlx::test(migrations = false)]
async fn a_running_node_serves_once_connected_and_goes_on_after_a_restart_without_its_hub(
    pool: PgPool,
) {
    let (dir, hub) = (TempDir::new(), Hub::start().await);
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
    assert_eq!(node.upload(&hub.grant, data).await, 403, "before --connect");
    let printed = run_connect(&pool, [&hub.root_id(), &hex(&ACCOUNT), BASE_URL]);
    assert!(printed.status.success(), "{printed:?}");
    node.learned(&hub).await;
    assert_eq!(node.upload(&hub.grant, data).await, 204, "after --connect");
    assert_eq!(node.lease(&hub.grant, ACCOUNT).await, Ok(()));
    let refused = Err("account_not_served".to_owned());
    assert_eq!(node.lease(&hub.grant, [2; 16]).await, refused);
    node.stop().await;

    // The hub takes the printed code.
    let code = String::from_utf8(printed.stdout).unwrap();
    let root = KeyId::of(hub.root.verifying_key());
    let signed = verify_code(&code, root, now(), None);
    assert_eq!(signed, (provider, BASE_URL.as_bytes().to_vec()));

    hub.task.abort();
    let node = Node::start(&config, &pool).await;
    assert_eq!(node.provider().await, provider);
    assert_eq!(node.lease(&hub.grant, ACCOUNT).await, Ok(()), "hub away");
    let get = format!("GET /v1/objects/{} HTTP/1.1", ContentId::of(data).to_text());
    assert_eq!(node.ask(&get, b"").await, (200, data.to_vec()));
    node.stop().await;
}

#[sqlx::test(migrations = false)]
async fn a_disconnected_account_keeps_what_it_has_and_adds_nothing_until_connected(pool: PgPool) {
    let (dir, hub) = (TempDir::new(), Hub::start().await);
    let node = Node::start(&test_config(&dir.0, &hub), &pool).await;
    hub.connect(&pool, ACCOUNT).await;
    hub.connect(&pool, [2; 16]).await;
    node.learned(&hub).await;
    let data = b"hello storage node";
    assert_eq!(node.upload(&hub.grant, data).await, 204);

    // Twice, beside the running node.
    let account = hex(&ACCOUNT);
    for said in ["no longer serves", "Nothing changed"] {
        let ended = run_command(&pool, &["--disconnect", &account]);
        let printed = String::from_utf8_lossy(&ended.stdout).into_owned();
        assert!(
            ended.status.success() && printed.contains(said),
            "{ended:?}"
        );
        assert_eq!(node.upload(&hub.grant, b"another").await, 403);
        let refused = Err("account_not_served".to_owned());
        assert_eq!(node.lease(&hub.grant, ACCOUNT).await, refused);
    }
    assert_eq!(node.lease(&hub.grant, [2; 16]).await, Ok(()));
    let get = format!("GET /v1/objects/{} HTTP/1.1", ContentId::of(data).to_text());
    assert_eq!(node.ask(&get, b"").await, (200, data.to_vec()));

    hub.connect(&pool, ACCOUNT).await;
    assert_eq!(node.upload(&hub.grant, b"another").await, 204);
    node.stop().await;
}

#[sqlx::test(migrations = false)]
async fn a_later_connect_gives_a_code_the_hub_takes_and_another_hub_is_refused(pool: PgPool) {
    let (hub, account) = (hex(&HUB_ROOT), hex(&ACCOUNT));
    let mut last = None;
    for secs in [1000, 1001] {
        let at = UnixTime::from_secs(secs);
        let asked = statement(&hub, &account, BASE_URL, at).unwrap();
        let code = connect(&pool, &asked).await.unwrap();
        verify_code(&code, KeyId::from_bytes(HUB_ROOT), at, last);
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
    let (dir, hub) = (TempDir::new(), Hub::start().await);
    let config = test_config(&dir.0, &hub);
    Node::start(&config, &pool).await.stop().await;
    sqlx::raw_sql(
        "DROP TABLE node.connected_hub, node.served_accounts, node.hub_key_certificates;
         DELETE FROM ws_core.schema_migrations WHERE module = 'node' AND version >= 2;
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
    hub.connect(&pool, [9; 16]).await;
    node.learned(&hub).await;
    for (named_by, account) in [("object", 0x0a), ("hold", 0x0b), ("upload", 0x0c)] {
        assert_eq!(
            node.lease(&hub.grant, [account; 16]).await,
            Ok(()),
            "{named_by}"
        );
    }
    let refused = Err("account_not_served".to_owned());
    assert_eq!(node.lease(&hub.grant, ACCOUNT).await, refused);
    node.stop().await;
}

/// The state arrives after the node's own tables, so migration 2 found none.
#[sqlx::test(migrations = false)]
async fn a_node_serves_the_accounts_of_the_storage_it_adopts(pool: PgPool) {
    let (dir, hub) = (TempDir::new(), Hub::start().await);
    let config = test_config(&dir.0, &hub);
    let node = Node::start(&config, &pool).await;
    hub.connect(&pool, ACCOUNT).await;
    node.learned(&hub).await;
    assert_eq!(node.upload(&hub.grant, b"stored before").await, 204);
    node.stop().await;
    sqlx::raw_sql("DELETE FROM storage.provider_owner; DELETE FROM node.served_accounts")
        .execute(&pool)
        .await
        .unwrap();
    std::fs::remove_file(dir.0.join("instance")).unwrap();

    ws_node::adopt(&config, pool.clone()).await.unwrap();
    let node = Node::start(&config, &pool).await;
    assert_eq!(node.lease(&hub.grant, ACCOUNT).await, Ok(()));
    node.stop().await;

    // A repeat brings back no account that its operator ended.
    let account = AccountId::from_bytes(ACCOUNT);
    assert!(ws_node::connect::disconnect(&pool, account).await.unwrap());
    ws_node::adopt(&config, pool.clone()).await.unwrap();
    let node = Node::start(&config, &pool).await;
    let refused = Err("account_not_served".to_owned());
    assert_eq!(node.lease(&hub.grant, ACCOUNT).await, refused);
    node.stop().await;
}

/// The keys of the node of `pool`, connected to `hub`, as a start loads them.
async fn keys_of(pool: &PgPool, hub: &Hub) -> NodeHubKeys {
    hub.connect(pool, ACCOUNT).await;
    PgStateStore::new(pool.clone()).migrate().await.unwrap();
    load(pool, hub).await.unwrap()
}

async fn load(pool: &PgPool, hub: &Hub) -> Result<NodeHubKeys, HubKeysError> {
    NodeHubKeys::load(pool.clone(), PgStateStore::new(pool.clone()), &hub.base).await
}

/// Whether `keys` take a lease that `signer` signs `secs` from now.
fn leases(keys: &NodeHubKeys, signer: &SigningKey, secs: u64) -> bool {
    signs(keys, signer, StructureType::Lease, secs)
}

fn signs(keys: &NodeHubKeys, signer: &SigningKey, structure: StructureType, secs: u64) -> bool {
    let id = KeyId::of(signer.verifying_key());
    let at = now().saturating_add(secs);
    keys.hub_grant_key(&id, structure, at).is_some()
}

#[sqlx::test(migrations = false)]
async fn a_read_the_root_key_does_not_vouch_for_leaves_the_node_its_keys(pool: PgPool) {
    let hub = Hub::start().await;
    let stranger = key(SignatureAlgorithm::MlDsa87);
    let keys = keys_of(&pool, &hub).await;
    hub.serve_root(&stranger);
    let refused = keys.read().await;
    assert!(
        matches!(refused, Err(HubKeysError::OtherRoot(_))),
        "{refused:?}"
    );
    hub.serve_root(&hub.root);
    assert!(keys.read().await.unwrap());
    assert!(leases(&keys, &hub.grant, 0));

    let theirs = key(SignatureAlgorithm::MlDsa65);
    hub.serve_root(&stranger);
    hub.serve([
        hub.certify(&stranger, &theirs, HubKeyState::Active),
        hub.certify(&stranger, &hub.grant, HubKeyState::Revoked(now())),
    ]);
    let refused = keys.read().await;
    assert!(
        matches!(refused, Err(HubKeysError::NoCertificate)),
        "{refused:?}"
    );
    hub.task.abort();
    let refused = keys.read().await;
    assert!(
        matches!(refused, Err(HubKeysError::Fetch(_))),
        "{refused:?}"
    );
    for keys in [&keys, &keys_of(&pool, &hub).await] {
        assert!(leases(keys, &hub.grant, 0));
        assert!(!leases(keys, &theirs, 0));
    }
}

/// The node reads the old key's first certificate again after each step, as
/// from a hub that lost the later ones, and loads what it stored.
#[sqlx::test(migrations = false)]
async fn a_rotated_key_ends_at_its_cut_offs_and_a_revoked_one_at_once(pool: PgPool) {
    let hub = Hub::start().await;
    let keys = keys_of(&pool, &hub).await;
    let first = hub.served.lock().unwrap().1[0].clone();
    keys.read().await.unwrap();

    let next = key(SignatureAlgorithm::MlDsa65);
    hub.serve([
        hub.certify(&hub.root, &next, HubKeyState::Active),
        hub.certify(&hub.root, &hub.grant, HubKeyState::Retired(now())),
        "not a certificate".to_owned(),
    ]);
    keys.read().await.unwrap();
    hub.serve([first.clone()]);
    keys.read().await.unwrap();
    for keys in [&keys, &keys_of(&pool, &hub).await] {
        for (structure, end) in [
            (StructureType::UploadGrant, 3900),
            (StructureType::Lease, 3900),
            (StructureType::DelistPage, 900),
        ] {
            // The test may take up to a minute.
            assert!(
                signs(keys, &hub.grant, structure, end - 60),
                "{structure:?}"
            );
            assert!(!signs(keys, &hub.grant, structure, end), "{structure:?}");
            assert!(signs(keys, &next, structure, end), "{structure:?}");
        }
    }

    hub.serve([hub.certify(&hub.root, &next, HubKeyState::Revoked(now()))]);
    keys.read().await.unwrap();
    hub.serve([first, hub.certify(&hub.root, &next, HubKeyState::Active)]);
    keys.read().await.unwrap();
    for keys in [&keys, &keys_of(&pool, &hub).await] {
        assert!(!leases(keys, &next, 0));
        assert!(leases(keys, &hub.grant, 0));
    }

    // The system clock goes back after the node acted on a later time. What
    // the hub signed since then still counts.
    let later = now().saturating_add(1000);
    sqlx::query("UPDATE storage.provider_clock SET value = $1")
        .bind(i64::try_from(later.as_secs()).unwrap())
        .execute(&pool)
        .await
        .unwrap();
    let revoked = HubKeyState::Revoked(later);
    hub.serve([Hub::certify_at(later, &hub.root, &hub.grant, revoked)]);
    keys.read().await.unwrap();
    assert!(!leases(&keys, &hub.grant, 0));

    // Leaving out a stored certificate could bring a revoked key back.
    let stranger = key(SignatureAlgorithm::MlDsa87);
    let stranger = stranger.verifying_key().as_bytes();
    for damage in [
        "UPDATE node.hub_key_certificates SET envelope = '\\x00' WHERE $1 <> '' AND id = 1",
        "UPDATE node.connected_hub SET root_key = NULL WHERE $1 <> ''",
        "WITH gone AS (DELETE FROM node.hub_key_certificates)
         UPDATE node.connected_hub SET root_key = $1",
    ] {
        let damage = sqlx::query(damage).bind(stranger).execute(&pool).await;
        assert_eq!(damage.unwrap().rows_affected(), 1);
        let refused = load(&pool, &hub).await.err();
        assert!(
            matches!(refused, Some(HubKeysError::Corrupt(_))),
            "{refused:?}"
        );
    }
}

#[sqlx::test(migrations = false)]
async fn a_node_connected_to_the_hub_of_the_conformance_suite_passes_it(pool: PgPool) {
    let dir = TempDir::new();
    passes_the_suite(pool, |hub| test_config(&dir.0, hub)).await;
}

#[sqlx::test(migrations = false)]
async fn a_node_on_a_bucket_passes_the_conformance_suite(pool: PgPool) {
    let double = Double::start().await.unwrap();
    passes_the_suite(pool, |hub| bucket_config(&double, hub)).await;
}

async fn passes_the_suite(pool: PgPool, config: impl FnOnce(&Hub) -> Config) {
    let grant = key(SignatureAlgorithm::MlDsa65);
    let root = key(SignatureAlgorithm::MlDsa87);
    let suite = ws_conformance::hub::Hub::new(&root, &grant, now()).unwrap();
    let account = hex(&ACCOUNT);
    let asked = statement(&suite.root_key_id(), &account, BASE_URL, now()).unwrap();
    connect(&pool, &asked).await.unwrap();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let mut hub = Hub::start().await;
    hub.base = format!("http://{}", listener.local_addr().unwrap());
    hub.grant = grant;
    let serving = tokio::spawn(suite.serve(listener));
    let node = Node::start(&config(&hub), &pool).await;
    node.learned(&hub).await;
    let base = format!("http://{}", node.addr);
    let mut results = ws_conformance::run(&base, &hub.grant, now()).await.unwrap();
    // As the script in the suite's README does.
    let set_clock = async |to: UnixTime| {
        let set = "UPDATE storage.provider_clock
                   SET value = greatest(value, $1 - 9223372036854775808)";
        let secs = i64::try_from(to.as_secs()).unwrap();
        let set = sqlx::query(set).bind(secs).execute(&pool).await;
        set.map(drop).map_err(|e| e.to_string())
    };
    let timed = ws_conformance::run_with_clock(&base, &hub.grant, now(), set_clock).await;
    results.extend(timed.unwrap());
    for result in results {
        let line = ws_conformance::format_result(&result);
        assert!(line.ends_with("passed"), "{line}");
    }
    node.stop().await;
    serving.abort();
}

/// Another process may claim the state once the claim's connection is gone,
/// so a node without its claim ends, with an error for its supervisor.
#[sqlx::test(migrations = false)]
async fn a_node_that_loses_its_claim_ends(pool: PgPool) {
    let (dir, hub) = (TempDir::new(), Hub::start().await);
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

/// The restart does not wait an hour, so the first node gave the bucket up.
#[sqlx::test(migrations = false)]
async fn a_node_gives_its_bucket_up_when_it_stops_and_ends_when_it_is_taken(pool: PgPool) {
    let (double, hub) = (Double::start().await.unwrap(), Hub::start().await);
    let config = bucket_config(&double, &hub);
    let node = Node::start(&config, &pool).await;
    let provider = node.provider().await;
    node.stop().await;
    let node = Node::start(&config, &pool).await;
    assert_eq!(node.provider().await, provider);
    double.insert("claims/00000000000000000009", "held by another".into());
    assert!(matches!(node.ended().await, Err(NodeError::ClaimLost)));
}

#[sqlx::test(migrations = false)]
async fn a_node_that_waits_for_its_bucket_stops_when_told(pool: PgPool) {
    let (double, hub) = (Double::start().await.unwrap(), Hub::start().await);
    double.insert(
        "claims/00000000000000000001",
        "held by a crashed one".into(),
    );
    let node = Node::start(&bucket_config(&double, &hub), &pool).await;
    node.stop().await;
}

#[sqlx::test(migrations = false)]
async fn two_concurrent_key_creations_converge(pool: PgPool) {
    identity::migrate(&pool).await.unwrap();
    let (a, b) = tokio::join!(identity::identity_key(&pool), identity::identity_key(&pool),);
    assert_eq!(a.unwrap().provider_id(), b.unwrap().provider_id());
}

#[sqlx::test(migrations = false)]
async fn state_bound_to_another_id_stops_the_start(pool: PgPool) {
    let (dir, hub) = (TempDir::new(), Hub::start().await);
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
fn run_connect(pool: &PgPool, [hub, account, url]: [&str; 3]) -> std::process::Output {
    run_command(pool, &["--connect", hub, account, url])
}

/// Runs `ws-node` with `arguments` on the database of `pool`.
fn run_command(pool: &PgPool, arguments: &[&str]) -> std::process::Output {
    std::process::Command::new(env!("CARGO_BIN_EXE_ws-node"))
        .args(arguments)
        .env(
            "DATABASE_URL",
            pool.connect_options().to_url_lossy().as_str(),
        )
        .output()
        .unwrap()
}

/// Verifies a connect code for [`ACCOUNT`] and `hub` as the hub does at `now`. Returns the provider id and the base URL it names.
fn verify_code(
    code: &str,
    hub: KeyId,
    now: UnixTime,
    last: Option<UnixTime>,
) -> (ProviderId, Vec<u8>) {
    let (signed, key) = decode_connect_code(code).unwrap();
    let account = AccountId::from_bytes(ACCOUNT);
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

    let (dir, hub) = (TempDir::new(), Hub::start().await);
    let node = Node::start(&test_config(&dir.0, &hub), &pool).await;
    let served = node.provider().await;
    let served = hex(served.as_bytes()) + "\n";
    assert_eq!(String::from_utf8(printed.stdout).unwrap(), served);
    node.stop().await;
}

/// The required settings, all valid.
fn required_settings() -> BTreeMap<&'static str, String> {
    BTreeMap::from([
        ("DATABASE_URL", "postgres://127.0.0.1/ws_node".to_owned()),
        ("WS_NODE_DIR", "/tmp/x".to_owned()),
        ("WS_NODE_HUB_BASE", "http://127.0.0.1:8080".to_owned()),
    ])
}

/// The settings of a bucket in place of the directory, all valid.
fn bucket_settings() -> Vec<(&'static str, &'static str)> {
    vec![
        ("WS_NODE_DIR", ""),
        ("WS_NODE_S3_BUCKET_URL", "https://bucket.example.org"),
        ("WS_NODE_S3_REGION", "here-1"),
        ("WS_NODE_S3_ACCESS_KEY_ID", "id"),
        ("WS_NODE_S3_SECRET_ACCESS_KEY", "kept-quiet"),
    ]
}

/// Reads the required settings with `changes`: what to set, empty to unset.
fn read_changed(changes: &[(&'static str, &str)]) -> Result<Config, ConfigError> {
    let mut settings = required_settings();
    for &(name, value) in changes {
        settings.remove(name);
        if !value.is_empty() {
            settings.insert(name, value.to_owned());
        }
    }
    Config::from_vars(&Vars::new(|name| settings.get(name).cloned()))
}

#[test]
fn a_bucket_takes_the_place_of_the_directory() {
    let config = read_changed(&bucket_settings()).unwrap();
    assert!(matches!(config.place, Place::Bucket(_)));
    // Each download holds four times as much as from a directory.
    let of_directory = read_changed(&[]).unwrap().limits.max_concurrent_downloads;
    assert_eq!(config.limits.max_concurrent_downloads, of_directory / 4);
    assert!(!format!("{config:?}").contains("kept-quiet"));
    // One of the two, and a bucket with all its settings.
    let beside = read_changed(&bucket_settings()[1..2]).unwrap_err();
    assert_eq!(beside.var, "WS_NODE_S3_BUCKET_URL");
    for (name, wrong) in [
        ("WS_NODE_S3_BUCKET_URL", "http://bucket.example.org"),
        ("WS_NODE_S3_REGION", "here 1"),
        ("WS_NODE_S3_ACCESS_KEY_ID", "i d"),
        ("WS_NODE_S3_SECRET_ACCESS_KEY", "kept-quiet\n"),
    ] {
        for value in ["", wrong] {
            let mut settings = bucket_settings();
            settings.push((name, value));
            let refused = read_changed(&settings).unwrap_err();
            assert_eq!(refused.var, name);
            assert!(!refused.to_string().contains("kept-quiet"), "{refused}");
        }
    }
}

#[test]
fn a_missing_or_wrong_setting_stops_the_start() {
    // What to set, empty to unset, and the setting the error names.
    for (changes, named) in [
        (vec![("WS_NODE_DIR", "")], "WS_NODE_DIR"),
        (vec![("WS_NODE_HUB_BASE", "")], "WS_NODE_HUB_BASE"),
        (
            vec![("WS_NODE_HUB_BASE", "http://hub.example.org")],
            "WS_NODE_HUB_BASE",
        ),
        // Removed: the id follows from the identity key.
        (vec![("WS_NODE_PROVIDER_ID", "0f")], "WS_NODE_PROVIDER_ID"),
        // Removed: the node reads the hub's keys itself.
        (
            vec![("WS_NODE_HUB_GRANT_KEY", "0f")],
            "WS_NODE_HUB_GRANT_KEY",
        ),
        (
            vec![("WS_NODE_RETIRED_GRANT_KEY", "0f")],
            "WS_NODE_RETIRED_GRANT_KEY",
        ),
        (
            vec![("WS_NODE_GRANT_KEY_ROTATED_AT", "1")],
            "WS_NODE_GRANT_KEY_ROTATED_AT",
        ),
    ] {
        let refused = read_changed(&changes).unwrap_err();
        assert_eq!(refused.var, named, "{changes:?}");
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
    assert_eq!(settings.len(), 3 + 8, "a default lost its backticks");
    assert_eq!(read(&settings), defaults);

    let mut asked = asked.into_inner();
    // The node reads these to refuse them.
    for removed in [
        "WS_NODE_PROVIDER_ID",
        "WS_NODE_HUB_GRANT_KEY",
        "WS_NODE_RETIRED_GRANT_KEY",
        "WS_NODE_GRANT_KEY_ROTATED_AT",
    ] {
        assert!(asked.remove(removed), "{removed}");
    }
    assert_eq!(asked, rows.into_keys().collect());
}
