//! Hosted storage in the API process, below the routes: the connection
//! admission of the API's accept loop over real sockets, a graceful
//! shutdown with an upload in progress, the rotation of the hub grant key
//! on a manual provider clock, the check of the grant keys against the
//! hub key certificates before hosted storage starts, and the cut-offs of
//! a retired grant key as a provider takes them from the certificates. The
//! start of `ws-api` with hosted storage: a refused grant key check
//! activates nothing, and an overlapping start fails at the claim before
//! it activates.

use crate::common;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::http::{Request, StatusCode, header};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tower::ServiceExt;
use ws_api::config::{HostedConfig, RetiredGrantKey};
use ws_api::hosted::{self, Hosted};
use ws_core::CancellationToken;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_media::{Apply, GrantKey, LeaseAnswer};
use ws_protocol::directory::{HubKeyRole, HubKeyState};
use ws_protocol::http::{GRANT_HEADER, encode_grant_header};
use ws_protocol::{
    AccountId, ContentId, GrantId, KeyId, Lease, MediaType, ProviderId, UnixTime, UploadGrant,
    UploadGrantFields,
};
use ws_storage::ManualClock;
use ws_storage_http::ConnectionAdmission;

use common::devices::hex;

/// Upper bound for any wait. Tests that pass never wait this long.
const WAIT_LIMIT: Duration = Duration::from_secs(30);
/// The provider id of the test provider. A test value.
const PROVIDER: [u8; 32] = [0x70; 32];
/// The seed of the current test hub grant key. A test value.
const NEW_SEED: [u8; 32] = [0x67; 32];
/// The seed of the retired test hub grant key. A test value.
const OLD_SEED: [u8; 32] = [0x4b; 32];
const BASE_URL: &str = "https://hub.example/hosted-storage";
/// The rotation time of the tests.
const ROTATED_AT: u64 = 1_800_000_000;

/// A directory under the system temp directory, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let name: [u8; 16] = ws_crypto::random_bytes().unwrap_or_else(|err| panic!("{err}"));
        let path = std::env::temp_dir().join(format!("ws-api-hosted-{}", hex(&name)));
        std::fs::create_dir_all(&path).unwrap_or_else(|err| panic!("{err}"));
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn config(dir: &TempDir, retired: Option<RetiredGrantKey>) -> HostedConfig {
    HostedConfig {
        dir: dir.0.clone(),
        provider_id: ProviderId::from_bytes(PROVIDER),
        base_url: BASE_URL.to_owned(),
        grant_key: GrantKey::from_seed(&NEW_SEED),
        retired_grant_key: retired,
        limits: ws_media::Limits::default(),
        sweep_interval: Duration::from_secs(60),
        meter_interval: std::time::Duration::from_secs(3600),
        meter_lock_timeout: ws_api::config::DEFAULT_METER_LOCK_TIMEOUT,
        meter_read_timeout: ws_storage::DEFAULT_METER_READ_TIMEOUT,
    }
}

async fn provider_pool(pool: &PgPool) -> PgPool {
    PgPoolOptions::new()
        .max_connections(2)
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap_or_else(|err| panic!("{err}"))
}

/// Starts the provider with `config` on `clock` and the hub keys of
/// [`rotated_keys`].
async fn start(pool: &PgPool, config: &HostedConfig, clock: &ManualClock) -> Hosted {
    start_with_keys(pool, config, &rotated_keys(), clock).await
}

async fn start_with_keys(
    pool: &PgPool,
    config: &HostedConfig,
    keys: &ws_directory::HubKeys,
    clock: &ManualClock,
) -> Hosted {
    hosted::start_with_clock(config, keys, provider_pool(pool).await, clock.clone())
        .await
        .unwrap_or_else(|err| panic!("{err}"))
}

/// The hub keys of a start at `ROTATED_AT`: the grant key of `NEW_SEED`
/// active, and the one of `OLD_SEED` retired at `ROTATED_AT`, both
/// certified until a day after it.
fn rotated_keys() -> ws_directory::HubKeys {
    hub_keys(
        vec![
            grant_certificate(
                &NEW_SEED,
                HubKeyRole::Grant,
                HubKeyState::Active,
                ROTATED_AT,
            ),
            grant_certificate(
                &OLD_SEED,
                HubKeyRole::Grant,
                HubKeyState::Retired(UnixTime::from_secs(ROTATED_AT)),
                ROTATED_AT,
            ),
        ],
        ROTATED_AT,
    )
    .unwrap_or_else(|err| panic!("{err}"))
}

/// The signing key of a hub grant key seed.
fn signer(seed: &[u8; 32]) -> SigningKey {
    SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, seed)
}

/// A grant for `bytes` signed by `key`, issued at `issued_at` and valid
/// for the protocol's longest lifetime.
fn grant(key: &SigningKey, bytes: &[u8], issued_at: u64) -> Vec<u8> {
    let fields = UploadGrantFields {
        id: GrantId::from_bytes(ws_crypto::random_bytes().unwrap_or_else(|err| panic!("{err}"))),
        account: AccountId::from_bytes([1; 16]),
        device_key: KeyId::from_bytes([2; 32]),
        provider: ProviderId::from_bytes(PROVIDER),
        object: ContentId::of(bytes),
        size: u64::try_from(bytes.len()).unwrap_or(0),
        media_type: MediaType::Jpeg,
        issued_at: UnixTime::from_secs(issued_at),
        expires_at: UnixTime::from_secs(issued_at + 3600),
    };
    UploadGrant::new(fields)
        .and_then(|grant| grant.sign(key))
        .unwrap_or_else(|err| panic!("{err}"))
        .as_bytes()
        .to_vec()
}

/// A lease of `objects` signed by `key`, issued at `issued_at`.
fn lease(key: &SigningKey, objects: Vec<ContentId>, issued_at: u64) -> Vec<u8> {
    Lease::new(
        AccountId::from_bytes([1; 16]),
        ProviderId::from_bytes(PROVIDER),
        ContentId::of(b"a manifest"),
        UnixTime::from_secs(issued_at),
        UnixTime::from_secs(issued_at + 7 * 86_400),
        objects,
    )
    .and_then(|lease| lease.sign(key))
    .unwrap_or_else(|err| panic!("{err}"))
    .as_bytes()
    .to_vec()
}

/// Uploads `bytes` with `grant` through the provider's router, and returns
/// the status and the problem code, if any.
async fn upload(router: &Router, grant: &[u8], bytes: &[u8]) -> (StatusCode, String) {
    let request = Request::post("/v1/uploads")
        .header(
            GRANT_HEADER,
            encode_grant_header(grant).unwrap_or_else(|err| panic!("{err}")),
        )
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CONTENT_LENGTH, bytes.len())
        .body(Body::from(bytes.to_vec()))
        .unwrap_or_else(|err| panic!("{err}"));
    let response = router
        .clone()
        .oneshot(request)
        .await
        .unwrap_or_else(|err| match err {});
    let status = response.status();
    let body = to_bytes(response.into_body(), usize::MAX)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let code = serde_json::from_slice::<serde_json::Value>(&body)
        .ok()
        .and_then(|value| value["code"].as_str().map(str::to_owned))
        .unwrap_or_default();
    (status, code)
}

async fn deliver(hosted: &Hosted, lease: Vec<u8>) -> LeaseAnswer {
    hosted
        .media
        .storage()
        .deliver_lease(lease, Apply::Always)
        .await
        .unwrap_or_else(|err| panic!("{err:?}"))
}

/// After a rotation, a grant and a lease that the retired key signed
/// before the rotation stay valid until the cut-off of section 12: 3900
/// seconds after the rotation. One second before it they pass; at it they
/// are refused.
#[sqlx::test(migrations = false)]
async fn a_retired_grant_key_counts_until_its_cutoff(pool: PgPool) {
    let dir = TempDir::new();
    let old = signer(&OLD_SEED);
    let retired = RetiredGrantKey {
        key: GrantKey::from_seed(&OLD_SEED).verifying_key().clone(),
        rotated_at: UnixTime::from_secs(ROTATED_AT),
    };
    let clock = ManualClock::new(UnixTime::from_secs(ROTATED_AT));
    let hosted = start(&pool, &config(&dir, Some(retired)), &clock).await;
    let cutoff = ROTATED_AT + 3900;
    let (a, b) = (b"before the cut-off".to_vec(), b"at the cut-off".to_vec());
    let (grant_a, grant_b) = (grant(&old, &a, ROTATED_AT), grant(&old, &b, ROTATED_AT));

    // Right after the restart with the new key, the old grant works.
    clock.set(UnixTime::from_secs(cutoff - 1));
    assert_eq!(
        upload(&hosted.router, &grant_a, &a).await,
        (StatusCode::NO_CONTENT, String::new())
    );
    let answer = deliver(&hosted, lease(&old, vec![ContentId::of(&a)], ROTATED_AT)).await;
    assert!(matches!(answer, LeaseAnswer::Acknowledged(_)), "{answer:?}");

    clock.set(UnixTime::from_secs(cutoff));
    let (status, _) = upload(&hosted.router, &grant_b, &b).await;
    assert!(status.is_client_error(), "{status}");
    let answer = deliver(&hosted, lease(&old, vec![ContentId::of(&a)], ROTATED_AT)).await;
    assert!(matches!(answer, LeaseAnswer::Refused(_)), "{answer:?}");

    // The current key signs on.
    let new = signer(&NEW_SEED);
    let answer = deliver(&hosted, lease(&new, vec![ContentId::of(&a)], cutoff)).await;
    assert!(matches!(answer, LeaseAnswer::Acknowledged(_)), "{answer:?}");
}

/// Without the retired key in the settings, the provider refuses the old
/// key at once: the situation the settings exist for.
#[sqlx::test(migrations = false)]
async fn without_the_retired_key_an_old_grant_is_refused_at_once(pool: PgPool) {
    let dir = TempDir::new();
    let old = signer(&OLD_SEED);
    let clock = ManualClock::new(UnixTime::from_secs(ROTATED_AT));
    let hosted = start(&pool, &config(&dir, None), &clock).await;
    let bytes = b"signed before the restart".to_vec();
    let (status, code) = upload(&hosted.router, &grant(&old, &bytes, ROTATED_AT), &bytes).await;
    assert_eq!(
        (status, code.as_str()),
        (StatusCode::FORBIDDEN, "wrong_signer")
    );
}

/// Serves `router` on a loopback socket with `admission`, until the
/// returned token is cancelled.
async fn serve(
    router: Router,
    admission: ConnectionAdmission,
) -> (
    std::net::SocketAddr,
    CancellationToken,
    tokio::task::JoinHandle<()>,
) {
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let addr = listener.local_addr().unwrap_or_else(|err| panic!("{err}"));
    let token = CancellationToken::new();
    let server = tokio::spawn(ws_api::serve(
        listener,
        router,
        admission,
        Duration::from_secs(30),
        token.clone(),
    ));
    (addr, token, server)
}

async fn wait_until(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + WAIT_LIMIT;
    while !done() {
        assert!(Instant::now() < deadline, "never: {what}");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

async fn read_all(stream: &mut TcpStream) -> String {
    let mut got = Vec::new();
    tokio::time::timeout(WAIT_LIMIT, stream.read_to_end(&mut got))
        .await
        .unwrap_or_else(|_| panic!("the connection did not close"))
        .unwrap_or_else(|err| panic!("{err}"));
    String::from_utf8_lossy(&got).into_owned()
}

/// The API's accept loop admits as many connections as the provider's
/// limit allows, refuses one more with `503 unavailable` and
/// `Retry-After`, and admits again once a connection closed.
#[tokio::test]
async fn the_api_admits_connections_up_to_the_provider_limit() {
    let limits = ws_storage_http::Limits {
        max_connections: 1,
        ..ws_storage_http::Limits::default()
    };
    let admission = ConnectionAdmission::new(&limits);
    let router = Router::new().route("/ping", axum::routing::get(|| async { "pong" }));
    let (addr, token, server) = serve(router, admission.clone()).await;

    let first = TcpStream::connect(addr)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    wait_until("the first connection holds the place", || {
        admission.available() == 0
    })
    .await;
    let mut second = TcpStream::connect(addr)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let refused = read_all(&mut second).await;
    assert!(refused.starts_with("HTTP/1.1 503"), "{refused}");
    assert!(refused.contains("Retry-After: 5"), "{refused}");
    assert!(refused.contains("\"unavailable\""), "{refused}");
    assert_eq!(admission.available(), 0);

    drop(first);
    wait_until("the closed connection frees its place", || {
        admission.available() == 1
    })
    .await;
    let mut third = TcpStream::connect(addr)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    third
        .write_all(b"GET /ping HTTP/1.1\r\nhost: x\r\nconnection: close\r\n\r\n")
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let answer = read_all(&mut third).await;
    assert!(answer.starts_with("HTTP/1.1 200"), "{answer}");
    assert!(answer.ends_with("pong"), "{answer}");

    token.cancel();
    tokio::time::timeout(WAIT_LIMIT, server)
        .await
        .unwrap_or_else(|_| panic!("the server did not stop"))
        .unwrap_or_else(|err| panic!("{err}"));
}

/// A shutdown while an upload's body is still arriving lets the upload
/// finish and answer, then the server stops. The connection holds its
/// place under the limit until then.
#[sqlx::test(migrations = false)]
async fn a_shutdown_lets_an_upload_in_progress_finish(pool: PgPool) {
    let dir = TempDir::new();
    let clock = ManualClock::new(UnixTime::from_secs(ROTATED_AT));
    let hosted = start(&pool, &config(&dir, None), &clock).await;
    let limits = ws_storage_http::Limits {
        max_connections: 1,
        ..ws_storage_http::Limits::default()
    };
    let admission = ConnectionAdmission::new(&limits);
    let app = ws_api::mount_storage(Router::new(), hosted.router.clone());
    let (addr, token, server) = serve(app, admission.clone()).await;

    let bytes = vec![0x5a; 200_000];
    let key = signer(&NEW_SEED);
    let grant = grant(&key, &bytes, ROTATED_AT);
    let header_value = encode_grant_header(&grant).unwrap_or_else(|err| panic!("{err}"));
    let mut stream = TcpStream::connect(addr)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let head = format!(
        "POST /hosted-storage/v1/uploads HTTP/1.1\r\nhost: x\r\n{GRANT_HEADER}: {}\r\n\
         content-type: application/octet-stream\r\ncontent-length: {}\r\n\r\n",
        header_value,
        bytes.len()
    );
    stream
        .write_all(head.as_bytes())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    stream
        .write_all(&bytes[..100_000])
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    // The upload holds its reservation at the provider.
    let account = AccountId::from_bytes([1; 16]);
    let deadline = Instant::now() + WAIT_LIMIT;
    loop {
        let usage = hosted
            .media
            .storage()
            .account_usage(account)
            .await
            .unwrap_or_else(|err| panic!("{err:?}"));
        if usage.uploads == 1 {
            break;
        }
        assert!(Instant::now() < deadline, "the upload never started");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }

    token.cancel();
    stream
        .write_all(&bytes[100_000..])
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let answer = read_all(&mut stream).await;
    assert!(answer.starts_with("HTTP/1.1 204"), "{answer}");
    tokio::time::timeout(WAIT_LIMIT, server)
        .await
        .unwrap_or_else(|_| panic!("the server did not stop"))
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(admission.available(), 1);
    assert!(TcpStream::connect(addr).await.is_err());
}

/// Sends the headers and the first half of an upload of `bytes` with
/// `grant` to the API at `addr`, and waits until the provider holds the
/// upload's reservation.
async fn begin_upload(
    addr: std::net::SocketAddr,
    hosted: &Hosted,
    grant: &[u8],
    bytes: &[u8],
) -> TcpStream {
    let header_value = encode_grant_header(grant).unwrap_or_else(|err| panic!("{err}"));
    let mut stream = TcpStream::connect(addr)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let head = format!(
        "POST /hosted-storage/v1/uploads HTTP/1.1\r\nhost: x\r\n{GRANT_HEADER}: {header_value}\r\n\
         content-type: application/octet-stream\r\ncontent-length: {}\r\n\r\n",
        bytes.len()
    );
    stream
        .write_all(head.as_bytes())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    stream
        .write_all(&bytes[..bytes.len() / 2])
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let account = AccountId::from_bytes([1; 16]);
    let deadline = Instant::now() + WAIT_LIMIT;
    loop {
        let usage = hosted
            .media
            .storage()
            .account_usage(account)
            .await
            .unwrap_or_else(|err| panic!("{err:?}"));
        if usage.uploads == 1 {
            return stream;
        }
        assert!(Instant::now() < deadline, "the upload never started");
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// Downloads `id` through `router` and returns the status.
async fn download_status(router: &Router, id: ContentId) -> StatusCode {
    let request = Request::get(format!("/v1/objects/{}", id.to_text()))
        .body(Body::empty())
        .unwrap_or_else(|err| panic!("{err}"));
    router
        .clone()
        .oneshot(request)
        .await
        .unwrap_or_else(|err| match err {})
        .status()
}

async fn start_error(pool: &PgPool, config: &HostedConfig, clock: &ManualClock) -> String {
    let keys = rotated_keys();
    match hosted::start_with_clock(config, &keys, provider_pool(pool).await, clock.clone()).await {
        Ok(_) => panic!("a second hosted provider started"),
        Err(err) => err.to_string(),
    }
}

/// Two hosted processes with one storage database and two directories:
/// the second is refused while the first runs, and its startup touches no
/// upload of the first, which finishes. Once the first stopped, the
/// second is still refused, because the state belongs to the first
/// directory, which starts again and serves what it stored.
#[sqlx::test(migrations = false)]
async fn one_storage_database_admits_one_hosted_process_and_its_directory(pool: PgPool) {
    migrate(&pool).await;
    let (dir_a, dir_b) = (TempDir::new(), TempDir::new());
    let clock = ManualClock::new(UnixTime::from_secs(ROTATED_AT));
    let first = start(&pool, &config(&dir_a, None), &clock).await;
    let app = ws_api::mount_storage(Router::new(), first.router.clone());
    let admission = ConnectionAdmission::new(&ws_storage_http::Limits::default());
    let (addr, token, server) = serve(app, admission).await;
    let bytes = vec![0x3c; 200_000];
    let grant = grant(&signer(&NEW_SEED), &bytes, ROTATED_AT);
    let mut stream = begin_upload(addr, &first, &grant, &bytes).await;

    let refused = start_error(&pool, &config(&dir_b, None), &clock).await;
    assert!(
        refused.ends_with("another process holds this provider state"),
        "{refused}"
    );
    assert!(!dir_b.0.join("instance").exists());

    stream
        .write_all(&bytes[bytes.len() / 2..])
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let mut answer = vec![0u8; 12];
    tokio::time::timeout(WAIT_LIMIT, stream.read_exact(&mut answer))
        .await
        .unwrap_or_else(|_| panic!("no answer"))
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(&answer, b"HTTP/1.1 204");
    let id = ContentId::of(&bytes);
    assert_eq!(download_status(&first.router, id).await, StatusCode::OK);

    drop(stream);
    token.cancel();
    tokio::time::timeout(WAIT_LIMIT, server)
        .await
        .unwrap_or_else(|_| panic!("the server did not stop"))
        .unwrap_or_else(|err| panic!("{err}"));
    first.shut_down(Duration::from_secs(5)).await;

    let refused = start_error(&pool, &config(&dir_b, None), &clock).await;
    assert!(
        refused.contains("the provider state belongs to another backend directory"),
        "{refused}"
    );
    let again = start(&pool, &config(&dir_a, None), &clock).await;
    assert_eq!(download_status(&again.router, id).await, StatusCode::OK);
    again.shut_down(Duration::from_secs(5)).await;
}

/// A lost claim stops new provider state steps, and the API shuts down so
/// a replacement can acquire the backend root. The test stands in for a
/// takeover by marking the claim lost, so it waits for no connection
/// check.
#[sqlx::test(migrations = false)]
async fn a_lost_claim_shuts_the_server_down(pool: PgPool) {
    let dir = TempDir::new();
    let clock = ManualClock::new(UnixTime::from_secs(ROTATED_AT));
    let hosted = start(&pool, &config(&dir, None), &clock).await;
    let app = ws_api::mount_storage(Router::new(), hosted.router.clone());
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let addr = listener.local_addr().unwrap_or_else(|err| panic!("{err}"));
    let token = CancellationToken::new();
    let lost: ws_api::ClaimLost = Box::pin(hosted.claim_lost());
    let server = {
        let token = token.clone();
        tokio::spawn(async move {
            let limits = ws_storage_http::Limits::default();
            ws_api::serve_until(
                listener,
                app,
                &limits,
                token,
                Duration::from_secs(5),
                Some(lost),
            )
            .await
        })
    };
    // It serves before the loss.
    let mut stream = TcpStream::connect(addr)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let path = format!(
        "/hosted-storage/v1/objects/{}",
        ContentId::of(b"nothing").to_text()
    );
    stream
        .write_all(
            format!("GET {path} HTTP/1.1\r\nHost: x\r\nConnection: close\r\n\r\n").as_bytes(),
        )
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert!(read_all(&mut stream).await.starts_with("HTTP/1.1 404"));

    hosted.mark_claim_lost();
    let end = tokio::time::timeout(WAIT_LIMIT, server)
        .await
        .unwrap_or_else(|_| panic!("the server did not stop"))
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(end, ws_api::ServeEnd::ClaimLost);
    assert!(token.is_cancelled());
    // No new connection, and no new provider state step.
    assert!(TcpStream::connect(addr).await.is_err());
    let refused = hosted
        .media
        .storage()
        .deliver_lease(
            lease(&signer(&NEW_SEED), vec![ContentId::of(b"x")], ROTATED_AT),
            Apply::Always,
        )
        .await;
    assert!(refused.is_err(), "{refused:?}");
    assert!(!hosted.holds_claim());

    // Once it has shut down, a replacement takes the state and directory.
    hosted.shut_down(Duration::from_secs(5)).await;
    let again = start(&pool, &config(&dir, None), &clock).await;
    again.shut_down(Duration::from_secs(5)).await;
}

/// Turns bound storage back into storage from before the owner row: no
/// owner row and no instance file.
async fn unbind(pool: &PgPool, dir: &TempDir) {
    sqlx::query("DELETE FROM storage.provider_owner")
        .execute(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    std::fs::remove_file(dir.0.join("instance")).unwrap_or_else(|err| panic!("{err}"));
}

/// Startup automatically binds an empty database to an empty backend, and
/// existing unbound storage requires validated adoption before recovery.
/// Adoption checks the directory's files against the state and binds them
/// only if they match; a mismatch binds nothing.
#[sqlx::test(migrations = false)]
async fn existing_unbound_storage_starts_only_after_adoption(pool: PgPool) {
    migrate(&pool).await;
    let dir = TempDir::new();
    let clock = ManualClock::new(UnixTime::from_secs(ROTATED_AT));
    let first = start(&pool, &config(&dir, None), &clock).await;
    let bytes = b"stored before the owner row".to_vec();
    let (status, _) = upload(
        &first.router,
        &grant(&signer(&NEW_SEED), &bytes, ROTATED_AT),
        &bytes,
    )
    .await;
    assert!(status.is_success(), "{status}");
    first.shut_down(Duration::from_secs(5)).await;
    unbind(&pool, &dir).await;

    let refused = start_error(&pool, &config(&dir, None), &clock).await;
    assert!(
        refused.contains("existing unbound storage requires validated adoption"),
        "{refused}"
    );
    hosted::adopt(&config(&dir, None), provider_pool(&pool).await)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let adopted = start(&pool, &config(&dir, None), &clock).await;
    let id = ContentId::of(&bytes);
    assert_eq!(download_status(&adopted.router, id).await, StatusCode::OK);
    adopted.shut_down(Duration::from_secs(5)).await;

    // The same storage with the object's file gone: adoption refuses, and
    // the start is still refused.
    unbind(&pool, &dir).await;
    for entry in std::fs::read_dir(dir.0.join("objects")).unwrap_or_else(|err| panic!("{err}")) {
        std::fs::remove_file(entry.unwrap_or_else(|err| panic!("{err}")).path())
            .unwrap_or_else(|err| panic!("{err}"));
    }
    let refused = hosted::adopt(&config(&dir, None), provider_pool(&pool).await)
        .await
        .err()
        .map(|err| err.to_string())
        .unwrap_or_default();
    assert!(
        refused.contains("adoption refused: 1 attached generations"),
        "{refused}"
    );
    assert!(!dir.0.join("instance").exists());
    let refused = start_error(&pool, &config(&dir, None), &clock).await;
    assert!(
        refused.contains("existing unbound storage requires validated adoption"),
        "{refused}"
    );
}

/// The hub keys of a start at `now` whose working grant key is the key of
/// `NEW_SEED`, with `certificates` signed by the test hub root key.
fn hub_keys(certificates: Vec<Vec<u8>>, now: u64) -> Result<ws_directory::HubKeys, String> {
    let files: Vec<ws_directory::CertificateFile> = certificates
        .into_iter()
        .enumerate()
        .map(|(i, bytes)| ws_directory::CertificateFile {
            name: format!("{i}.cert"),
            bytes,
        })
        .collect();
    let grant = signer(&NEW_SEED);
    ws_directory::HubKeys::load(
        common::hub::root().verifying_key(),
        &files,
        &[(HubKeyRole::Grant, grant.verifying_key())],
        UnixTime::from_secs(now),
    )
    .map_err(|err| err.to_string())
}

/// A certificate for the grant key of `seed` in `state`, valid around
/// `now`.
fn grant_certificate(seed: &[u8; 32], role: HubKeyRole, state: HubKeyState, now: u64) -> Vec<u8> {
    common::hub::certificate(seed, role, now - 60, now + 86_400, state)
}

/// The message of `check_hub_keys` for `config` and `keys`, or `None`.
fn check(config: &HostedConfig, keys: &ws_directory::HubKeys) -> Option<String> {
    hosted::check_hub_keys(config, keys)
        .err()
        .map(|err| err.to_string())
}

/// Hosted storage starts only with a grant key that the directory
/// certifies as active: one that a certificate retires, also at a time in
/// the future, refuses the start, because the hub would keep signing with
/// it after that time.
#[test]
fn hosted_storage_needs_an_active_certified_grant_key() {
    let now = common::devices::now().as_secs();
    let dir = TempDir::new();
    let active = grant_certificate(&NEW_SEED, HubKeyRole::Grant, HubKeyState::Active, now);
    let keys = hub_keys(vec![active.clone()], now).unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(check(&config(&dir, None), &keys), None);

    // A grant key that is not the working key of the start.
    let other = GrantKey::from_seed(&OLD_SEED);
    let mut config_other = config(&dir, None);
    config_other.grant_key = other;
    let message = check(&config_other, &keys).unwrap_or_default();
    assert!(
        message.ends_with("is not a working key of the grant role"),
        "{message}"
    );

    // Retired in an hour: the directory lets the hub sign until then, and
    // hosted storage refuses.
    let retiring = grant_certificate(
        &NEW_SEED,
        HubKeyRole::Grant,
        HubKeyState::Retired(UnixTime::from_secs(now + 3600)),
        now,
    );
    let keys = hub_keys(vec![active, retiring], now).unwrap_or_else(|err| panic!("{err}"));
    let message = check(&config(&dir, None), &keys).unwrap_or_default();
    assert!(
        message.starts_with(&format!(
            "hosted storage: a certificate retires the grant key of WS_HUB_GRANT_KEY_SEED \
             (key id {}) at {}.",
            hex(KeyId::of(signer(&NEW_SEED).verifying_key()).as_bytes()),
            now + 3600
        )),
        "{message}"
    );
}

/// A retired grant key in the settings counts only as the certificates
/// state it: retired, for the grant role, at the rotation time of the
/// settings. So the cut-offs of the hosted provider are those of every
/// provider, and a revoked key never counts.
#[test]
fn a_retired_grant_key_must_be_certified_as_retired_at_the_rotation_time() {
    let now = common::devices::now().as_secs();
    let rotated_at = now - 600;
    let dir = TempDir::new();
    let retired = || RetiredGrantKey {
        key: signer(&OLD_SEED).verifying_key().clone(),
        rotated_at: UnixTime::from_secs(rotated_at),
    };
    let active = grant_certificate(&NEW_SEED, HubKeyRole::Grant, HubKeyState::Active, now);
    let with_old = |old: Option<Vec<u8>>| {
        let mut certificates = vec![active.clone()];
        certificates.extend(old);
        let keys = hub_keys(certificates, now).unwrap_or_else(|err| panic!("{err}"));
        check(&config(&dir, Some(retired())), &keys)
    };
    let old_id = hex(KeyId::of(signer(&OLD_SEED).verifying_key()).as_bytes());

    let retired_at = |at: u64| HubKeyState::Retired(UnixTime::from_secs(at));
    assert_eq!(
        with_old(Some(grant_certificate(
            &OLD_SEED,
            HubKeyRole::Grant,
            retired_at(rotated_at),
            now
        ))),
        None
    );
    assert_eq!(
        with_old(None),
        Some(format!(
            "hosted storage: no hub key certificate names the key of WS_HUB_RETIRED_GRANT_KEY \
             (key id {old_id}). Certify it as retired at WS_HUB_GRANT_KEY_ROTATED_AT with \
             `ws-rootkey certify --retired`"
        ))
    );
    assert_eq!(
        with_old(Some(grant_certificate(
            &OLD_SEED,
            HubKeyRole::Grant,
            retired_at(rotated_at + 1),
            now
        ))),
        Some(format!(
            "hosted storage: a certificate retires the key of WS_HUB_RETIRED_GRANT_KEY (key id \
             {old_id}) at {}, but WS_HUB_GRANT_KEY_ROTATED_AT is {rotated_at}. Set the time the \
             certificate states",
            rotated_at + 1
        ))
    );
    let revoked = with_old(Some(grant_certificate(
        &OLD_SEED,
        HubKeyRole::Grant,
        HubKeyState::Revoked(UnixTime::from_secs(rotated_at)),
        now,
    )))
    .unwrap_or_default();
    assert!(
        revoked.starts_with("hosted storage: a certificate revokes the key of"),
        "{revoked}"
    );
    let still_active = with_old(Some(grant_certificate(
        &OLD_SEED,
        HubKeyRole::Grant,
        HubKeyState::Active,
        now,
    )))
    .unwrap_or_default();
    assert!(
        still_active.starts_with("hosted storage: no certificate retires the key of"),
        "{still_active}"
    );
    let other_role = with_old(Some(grant_certificate(
        &OLD_SEED,
        HubKeyRole::Media,
        retired_at(rotated_at),
        now,
    )))
    .unwrap_or_default();
    assert!(
        other_role.ends_with("is certified for another role than the grant role"),
        "{other_role}"
    );
}

/// Several certificates retire one grant key at different times. The
/// keyring merges them to the earliest, as every provider takes it
/// (section 6.5 of `docs/protocol/directory.md`), so the rotation time of
/// the settings is compared with that earliest time, also when a later
/// certificate names the rotation time of the settings.
#[test]
fn the_earliest_of_several_retirements_counts() {
    let now = common::devices::now().as_secs();
    let (earlier, later) = (now - 900, now - 600);
    let dir = TempDir::new();
    let retired_at = |at: u64| HubKeyState::Retired(UnixTime::from_secs(at));
    let keys = hub_keys(
        vec![
            grant_certificate(&NEW_SEED, HubKeyRole::Grant, HubKeyState::Active, now),
            grant_certificate(&OLD_SEED, HubKeyRole::Grant, retired_at(later), now),
            grant_certificate(&OLD_SEED, HubKeyRole::Grant, retired_at(earlier), now),
        ],
        now,
    )
    .unwrap_or_else(|err| panic!("{err}"));
    let old_id = KeyId::of(signer(&OLD_SEED).verifying_key());
    let standing = keys
        .keyring()
        .standing(&old_id)
        .unwrap_or_else(|| panic!("no standing"));
    assert_eq!(standing.state(), retired_at(earlier));
    let retired = |at: u64| RetiredGrantKey {
        key: signer(&OLD_SEED).verifying_key().clone(),
        rotated_at: UnixTime::from_secs(at),
    };
    assert_eq!(check(&config(&dir, Some(retired(earlier))), &keys), None);
    assert_eq!(
        check(&config(&dir, Some(retired(later))), &keys),
        Some(format!(
            "hosted storage: a certificate retires the key of WS_HUB_RETIRED_GRANT_KEY (key id \
             {}) at {earlier}, but WS_HUB_GRANT_KEY_ROTATED_AT is {later}. Set the time the \
             certificate states",
            hex(old_id.as_bytes())
        ))
    );
    // The provider's cut-offs are the earliest retirement's.
    assert_cutoffs_as_keyring(&config(&dir, Some(retired(earlier))), &keys, &old_id);
}

/// The hosted provider accepts the retired grant key for a structure at a
/// time exactly when a provider that reads the keyring does: the keyring
/// lets it use the key, and the time is before the key's cut-off for the
/// structure. Checked at each second around every bound.
fn assert_cutoffs_as_keyring(config: &HostedConfig, keys: &ws_directory::HubKeys, old_id: &KeyId) {
    use ws_protocol::StructureType;
    use ws_storage::KeySource;
    let provider = hosted::hub_keys(config, keys).unwrap_or_else(|err| panic!("{err}"));
    let standing = keys
        .keyring()
        .standing(old_id)
        .unwrap_or_else(|| panic!("no standing"));
    let cutoffs = standing
        .grant_cutoffs()
        .unwrap_or_else(|| panic!("not retired"));
    let ended = standing.valid_until().as_secs() + 300;
    for (structure, cutoff) in [
        (StructureType::UploadGrant, cutoffs.grants),
        (StructureType::Lease, cutoffs.leases),
        (StructureType::DelistPage, cutoffs.delist_pages),
    ] {
        for bound in [cutoff.as_secs(), ended] {
            for at in [bound - 1, bound, bound + 1] {
                let at = UnixTime::from_secs(at);
                let keyring =
                    keys.keyring().usable(HubKeyRole::Grant, old_id, at).is_ok() && at < cutoff;
                let hosted = provider.hub_grant_key(old_id, structure, at).is_some();
                assert_eq!(hosted, keyring, "{structure:?} at {}", at.as_secs());
            }
        }
    }
}

/// A retired grant key whose certificates end before its cut-offs counts
/// only until they end, plus the clock skew: other providers refuse it
/// then, so the hosted provider does too. A key certified for longer keeps
/// its cut-offs.
#[test]
fn a_retired_grant_key_counts_no_longer_than_its_certificates() {
    let now = common::devices::now().as_secs();
    let rotated_at = now - 600;
    let dir = TempDir::new();
    let old_id = KeyId::of(signer(&OLD_SEED).verifying_key());
    let config = config(
        &dir,
        Some(RetiredGrantKey {
            key: signer(&OLD_SEED).verifying_key().clone(),
            rotated_at: UnixTime::from_secs(rotated_at),
        }),
    );
    let active = grant_certificate(&NEW_SEED, HubKeyRole::Grant, HubKeyState::Active, now);
    for until in [rotated_at + 1000, rotated_at + 2000, rotated_at + 86_400] {
        let retirement = common::hub::certificate(
            &OLD_SEED,
            HubKeyRole::Grant,
            now - 3600,
            until,
            HubKeyState::Retired(UnixTime::from_secs(rotated_at)),
        );
        let keys =
            hub_keys(vec![active.clone(), retirement], now).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(check(&config, &keys), None);
        assert_cutoffs_as_keyring(&config, &keys, &old_id);
    }
}

/// A grant signed by the retired key, whose certificate ends 1000 seconds
/// after the rotation, passes the provider one second before the end plus
/// the skew and is refused at it, long before the cut-off of section 12.
#[sqlx::test(migrations = false)]
async fn the_hosted_provider_refuses_a_retired_key_once_its_certificates_ended(pool: PgPool) {
    let dir = TempDir::new();
    let old = signer(&OLD_SEED);
    let retired = RetiredGrantKey {
        key: old.verifying_key().clone(),
        rotated_at: UnixTime::from_secs(ROTATED_AT),
    };
    let until = ROTATED_AT + 1000;
    let keys = hub_keys(
        vec![
            grant_certificate(
                &NEW_SEED,
                HubKeyRole::Grant,
                HubKeyState::Active,
                ROTATED_AT,
            ),
            common::hub::certificate(
                &OLD_SEED,
                HubKeyRole::Grant,
                ROTATED_AT - 3600,
                until,
                HubKeyState::Retired(UnixTime::from_secs(ROTATED_AT)),
            ),
        ],
        ROTATED_AT,
    )
    .unwrap_or_else(|err| panic!("{err}"));
    let clock = ManualClock::new(UnixTime::from_secs(ROTATED_AT));
    let hosted = start_with_keys(&pool, &config(&dir, Some(retired)), &keys, &clock).await;
    let (a, b) = (b"before the end".to_vec(), b"at the end".to_vec());

    clock.set(UnixTime::from_secs(until + 300 - 1));
    assert_eq!(
        upload(&hosted.router, &grant(&old, &a, ROTATED_AT), &a).await,
        (StatusCode::NO_CONTENT, String::new())
    );
    clock.set(UnixTime::from_secs(until + 300));
    let (status, code) = upload(&hosted.router, &grant(&old, &b, ROTATED_AT), &b).await;
    assert_eq!(
        (status, code.as_str()),
        (StatusCode::FORBIDDEN, "wrong_signer")
    );
}

// The start of `ws-api` with hosted storage: the grant key check runs
// inside the directory's activation, and the claim comes before it.

/// The rows of the directory's activation: the fingerprint, the last
/// working keys and the superseded keys.
#[derive(Debug, PartialEq, Eq)]
struct Activation {
    fingerprint: Vec<u8>,
    working: Vec<(i16, Vec<u8>)>,
    superseded: Vec<(i16, Vec<u8>)>,
}

async fn activation(pool: &PgPool) -> Activation {
    Activation {
        fingerprint: sqlx::query_scalar("SELECT fingerprint FROM directory.configuration")
            .fetch_one(pool)
            .await
            .unwrap_or_else(|err| panic!("{err}")),
        working: sqlx::query_as("SELECT role, key_id FROM directory.working_keys ORDER BY role")
            .fetch_all(pool)
            .await
            .unwrap_or_else(|err| panic!("{err}")),
        superseded: sqlx::query_as(
            "SELECT role, key_id FROM directory.superseded_keys ORDER BY role, key_id",
        )
        .fetch_all(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}")),
    }
}

/// The key id of the key of `seed`, as the directory stores it.
fn stored_id(seed: &[u8; 32]) -> Vec<u8> {
    KeyId::of(signer(seed).verifying_key()).as_bytes().to_vec()
}

/// The role code of the grant role, as the directory stores it.
fn grant_role() -> i16 {
    i16::from(HubKeyRole::Grant.code())
}

/// The hub's own test certificates and an active grant certificate for
/// each of `seeds`, valid around `now`.
fn files(now: u64, seeds: &[&[u8; 32]]) -> Vec<ws_directory::CertificateFile> {
    let mut files = common::hub::certificates(now);
    for (i, seed) in seeds.iter().enumerate() {
        files.push(ws_directory::CertificateFile {
            name: format!("grant-{i}.cert"),
            bytes: grant_certificate(seed, HubKeyRole::Grant, HubKeyState::Active, now),
        });
    }
    files
}

/// Starts the hub as `ws-api` does, with grant key `seed`, the
/// certificates `files` and hosted storage in `dir` with `retired`.
async fn start_hub(
    pool: &PgPool,
    dir: &TempDir,
    seed: &[u8; 32],
    retired: Option<RetiredGrantKey>,
    files: Vec<ws_directory::CertificateFile>,
) -> Result<ws_api::Started, ws_api::RunError> {
    let mut settings = common::hub::settings(files);
    settings.grant_key = Some(signer(seed).verifying_key().clone());
    let mut config = config(dir, retired);
    config.grant_key = GrantKey::from_seed(seed);
    ws_api::start_hub(
        pool,
        &ws_identity::IdentityDirectory::new(),
        settings,
        None,
        Some((&config, provider_pool(pool).await)),
    )
    .await
}

async fn migrate(pool: &PgPool) {
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    common::template::migrate(&registry, pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
}

/// Stops what `started` runs, as `run` does on shutdown.
async fn stop(started: ws_api::Started) {
    if let Some(hosted) = started.hosted {
        hosted.shut_down(Duration::from_secs(5)).await;
    }
}

/// The message of a start that refused with a key error.
fn refusal(result: Result<ws_api::Started, ws_api::RunError>) -> String {
    match result {
        Ok(_) => panic!("the start did not refuse"),
        Err(ws_api::RunError::Keys(err)) => err.to_string(),
        Err(err) => panic!("not a key refusal: {err}"),
    }
}

/// A rotation from grant key A to grant key B whose settings name A as
/// retired without a certificate that retires A: the grant key check
/// refuses inside the activation, so the fingerprint, the last working
/// keys and the superseded keys stay as A's start left them, and the claim
/// is released. Every certificate was stored by A's start, so the refusal
/// stores none and marks nothing unusable.
#[sqlx::test(migrations = false)]
async fn a_refused_grant_key_check_leaves_the_activation_unchanged(pool: PgPool) {
    migrate(&pool).await;
    let now = common::devices::now().as_secs();
    let dir = TempDir::new();
    let files = files(now, &[&OLD_SEED, &NEW_SEED]);
    let first = start_hub(&pool, &dir, &OLD_SEED, None, files.clone())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    stop(first).await;
    let before = activation(&pool).await;
    assert!(
        before
            .working
            .contains(&(grant_role(), stored_id(&OLD_SEED)))
    );
    assert!(before.superseded.is_empty());

    let retired = RetiredGrantKey {
        key: signer(&OLD_SEED).verifying_key().clone(),
        rotated_at: UnixTime::from_secs(now - 60),
    };
    let message = refusal(start_hub(&pool, &dir, &NEW_SEED, Some(retired), files.clone()).await);
    assert!(
        message.starts_with("hosted storage: no certificate retires the key of"),
        "{message}"
    );
    assert_eq!(activation(&pool).await, before);

    // The claim was released, and A starts again.
    let again = start_hub(&pool, &dir, &OLD_SEED, None, files)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    stop(again).await;
    assert_eq!(activation(&pool).await, before);
}

/// The rotation of the test above, as an operator makes it: B's
/// certificate comes with the rotation, so the refused start stores it
/// and marks A's configuration unusable, as every working-key refusal that
/// stores a certificate does. A is not superseded, so a start with the old
/// settings works again. Once a certificate retires A at the rotation
/// time, the rotation activates and supersedes A.
#[sqlx::test(migrations = false)]
async fn after_a_refused_rotation_the_old_settings_still_start(pool: PgPool) {
    migrate(&pool).await;
    let now = common::devices::now().as_secs();
    let dir = TempDir::new();
    let first = start_hub(&pool, &dir, &OLD_SEED, None, files(now, &[&OLD_SEED]))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    stop(first).await;
    let before = activation(&pool).await;

    let rotated_at = now - 60;
    let retired = || RetiredGrantKey {
        key: signer(&OLD_SEED).verifying_key().clone(),
        rotated_at: UnixTime::from_secs(rotated_at),
    };
    let message = refusal(
        start_hub(
            &pool,
            &dir,
            &NEW_SEED,
            Some(retired()),
            files(now, &[&NEW_SEED]),
        )
        .await,
    );
    assert!(
        message.starts_with("hosted storage: no certificate retires the key of"),
        "{message}"
    );
    let refused = activation(&pool).await;
    assert_eq!(
        (&refused.working, &refused.superseded),
        (&before.working, &before.superseded)
    );
    assert_ne!(refused.fingerprint, before.fingerprint);

    let old = start_hub(&pool, &dir, &OLD_SEED, None, files(now, &[&OLD_SEED]))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    stop(old).await;
    assert!(activation(&pool).await.superseded.is_empty());

    let mut rotation = files(now, &[&NEW_SEED]);
    rotation.push(ws_directory::CertificateFile {
        name: "grant-retired.cert".to_owned(),
        bytes: grant_certificate(
            &OLD_SEED,
            HubKeyRole::Grant,
            HubKeyState::Retired(UnixTime::from_secs(rotated_at)),
            now,
        ),
    });
    let new = start_hub(&pool, &dir, &NEW_SEED, Some(retired()), rotation)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    stop(new).await;
    assert_eq!(
        activation(&pool).await.superseded,
        vec![(grant_role(), stored_id(&OLD_SEED))]
    );
}

/// Whether `directory` passes the configuration check of a fenced
/// operation: its configuration is the active one.
async fn configuration_holds(pool: &PgPool, directory: &ws_directory::SignedDirectory) -> bool {
    use ws_core::HubDirectory;
    let mut conn = pool.acquire().await.unwrap_or_else(|err| panic!("{err}"));
    directory.check_configuration(&mut conn).await.is_ok()
}

/// A start with a changed hub key configuration while another process
/// holds hosted storage fails at the backend's lock or at the claim on the
/// provider state, before the directory's activation: the running process keeps its configuration
/// and serves on. Once it stopped, the changed configuration starts.
#[sqlx::test(migrations = false)]
async fn an_overlapping_start_leaves_the_running_process_serving(pool: PgPool) {
    migrate(&pool).await;
    let now = common::devices::now().as_secs();
    let dir = TempDir::new();
    let running = start_hub(&pool, &dir, &OLD_SEED, None, files(now, &[&OLD_SEED]))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let before = activation(&pool).await;
    assert!(configuration_holds(&pool, &running.directory).await);

    // A complete rotation to B, started while A runs.
    let rotated_at = now - 60;
    let retired = || RetiredGrantKey {
        key: signer(&OLD_SEED).verifying_key().clone(),
        rotated_at: UnixTime::from_secs(rotated_at),
    };
    let rotation = || {
        let mut rotation = files(now, &[&NEW_SEED]);
        rotation.push(ws_directory::CertificateFile {
            name: "grant-retired.cert".to_owned(),
            bytes: grant_certificate(
                &OLD_SEED,
                HubKeyRole::Grant,
                HubKeyState::Retired(UnixTime::from_secs(rotated_at)),
                now,
            ),
        });
        rotation
    };
    // On the same machine the backend directory's lock refuses it, and
    // with another directory the claim on the provider state does.
    let other_dir = TempDir::new();
    for (dir, refused) in [
        (&dir, "another backend holds the backend root"),
        (&other_dir, "another process holds this provider state"),
    ] {
        match start_hub(&pool, dir, &NEW_SEED, Some(retired()), rotation()).await {
            Ok(_) => panic!("an overlapping start started"),
            Err(err) => {
                let message = err.to_string();
                assert!(message.contains(refused), "{message}");
            }
        }
    }
    assert_eq!(activation(&pool).await, before);
    assert!(configuration_holds(&pool, &running.directory).await);
    assert!(running.hosted.as_ref().is_some_and(Hosted::holds_claim));

    let directory_of_a = {
        let ws_api::Started {
            directory, hosted, ..
        } = running;
        if let Some(hosted) = hosted {
            hosted.shut_down(Duration::from_secs(5)).await;
        }
        directory
    };
    let replacement = start_hub(&pool, &dir, &NEW_SEED, Some(retired()), rotation())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert!(configuration_holds(&pool, &replacement.directory).await);
    assert!(!configuration_holds(&pool, &directory_of_a).await);
    stop(replacement).await;
}
