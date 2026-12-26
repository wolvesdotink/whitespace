//! Usage metering end to end: a download at the hub's hosted provider, a
//! metering step, the outbox, the costs module, and the owner's read.
//!
//! The provider runs on a manual clock, so the stored byte-seconds are
//! exact. The principle 3 test downloads as a known reader, with a
//! signature, a forwarded address and a client address, and then searches
//! every column of every table for the reader's account id, device key id
//! and address: metering must not have stored any of them anywhere.

use crate::common;

use std::collections::BTreeMap;
use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{HeaderValue, Request, StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Device, Setup, hex, now};
use common::scan::scan;
use serde_json::{Value, json};
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use ws_api::config::{HostedConfig, Limits, STORAGE_PATH};
use ws_api::hosted::Hosted;
use ws_api::metering::OutboxSink;
use ws_core::{
    AccountStanding, Dispatcher, DispatcherConfig, LookupFuture, MAX_USAGE_ENTRIES, Standing,
    UsageKind, UsageRecorded,
};
use ws_media::GrantKey;
use ws_protocol::http::{GRANT_HEADER, encode_grant_header};
use ws_protocol::{
    AccountId, ContentId, KeyId, Manifest, MediaType, ObjectEntry, ObjectRole, ProviderId,
};
use ws_storage::{ManualClock, SystemClock, UsageReport, UsageSink};

/// Upper bound for any wait. Tests that pass never wait this long.
const WAIT_LIMIT: Duration = Duration::from_secs(30);
/// The provider id of the test provider. A test value.
const PROVIDER: [u8; 32] = [0x70; 32];
/// The seed of the test hub grant key. A test value.
const GRANT_SEED: [u8; 32] = [0x67; 32];
/// The reader's address, from the documentation range of RFC 5737.
const READER_ADDRESS: &str = "203.0.113.77";

/// A directory under the system temp directory, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let name: [u8; 16] = ws_crypto::random_bytes().unwrap_or_else(|err| panic!("{err}"));
        let path = std::env::temp_dir().join(format!("ws-api-metering-{}", hex(&name)));
        std::fs::create_dir_all(&path).unwrap_or_else(|err| panic!("{err}"));
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Hub {
    setup: Setup,
    hosted: Hosted,
    clock: ManualClock,
    _dir: TempDir,
}

/// The app with hosted storage on, the provider on a manual clock that
/// starts at the real time. The costs module's clock is three days later,
/// so the route serves the days the tests record usage on: it serves only
/// finished days.
async fn start(pool: &PgPool) -> Hub {
    start_in(
        pool,
        TempDir::new(),
        ManualClock::new(now()),
        ws_api::config::DEFAULT_METER_LOCK_TIMEOUT,
    )
    .await
}

/// As [`start`], with the provider's files in `dir`, its system time from
/// `clock` and `lock_timeout` as `WS_STORAGE_METER_LOCK_TIMEOUT_MS`. A
/// second start on the same `dir`, `pool` and `clock` is a restart of the
/// hub.
async fn start_in(pool: &PgPool, dir: TempDir, clock: ManualClock, lock_timeout: Duration) -> Hub {
    let config = HostedConfig {
        dir: dir.0.clone(),
        provider_id: ProviderId::from_bytes(PROVIDER),
        base_url: "https://hub.example/hosted-storage".to_owned(),
        grant_key: GrantKey::from_seed(&GRANT_SEED),
        retired_grant_key: None,
        limits: ws_media::Limits::default(),
        sweep_interval: Duration::from_secs(600),
        // The task's first step runs at start, and `Setup` waits for it;
        // the next one would come after the test.
        meter_interval: Duration::from_secs(3600),
        meter_lock_timeout: lock_timeout,
        meter_read_timeout: ws_storage::DEFAULT_METER_READ_TIMEOUT,
    };
    let provider_pool = PgPoolOptions::new()
        .max_connections(2)
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let costs_clock = std::sync::Arc::new(ws_costs::ManualClock::new(now().as_secs() + 3 * 86_400));
    let (setup, hosted) = Setup::start_hosted_with_clock(
        pool.clone(),
        Limits::default(),
        &config,
        provider_pool,
        clock.clone(),
        costs_clock,
    )
    .await;
    Hub {
        setup,
        hosted,
        clock,
        _dir: dir,
    }
}

#[track_caller]
fn assert_status(reply: &common::Reply, status: StatusCode) {
    assert_eq!(reply.status, status, "{:?}", reply.body);
}

/// Uploads `bytes` as `device` and registers a manifest that names them,
/// so the provider holds them for the account. Returns the content id.
async fn store(setup: &Setup, device: &Device, bytes: &[u8]) -> ContentId {
    upload(setup, device, bytes).await;
    register(setup, device, bytes).await;
    ContentId::of(bytes)
}

/// Uploads `bytes` as `device` with a grant of the media module, and
/// registers no manifest: the upload hold alone keeps them.
async fn upload(setup: &Setup, device: &Device, bytes: &[u8]) {
    let body = json!({
        "content_id": ContentId::of(bytes).to_text(),
        "size": bytes.len(),
        "media_type": MediaType::Png.code(),
        "role": ObjectRole::Original.code(),
    })
    .to_string();
    let reply = setup
        .send(setup.signed(device, "POST", "/media/grants", &body))
        .await;
    assert_status(&reply, StatusCode::OK);
    let grant = URL_SAFE_NO_PAD
        .decode(reply.json()["grant"].as_str().unwrap_or_default())
        .unwrap_or_else(|err| panic!("{err}"));
    let upload = Request::post(format!("{STORAGE_PATH}/v1/uploads"))
        .header(
            GRANT_HEADER,
            encode_grant_header(&grant).unwrap_or_else(|err| panic!("{err}")),
        )
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CONTENT_LENGTH, bytes.len())
        .body(Body::from(bytes.to_vec()))
        .unwrap_or_else(|err| panic!("{err}"));
    assert_status(&setup.send(upload).await, StatusCode::NO_CONTENT);
}

/// Registers a manifest of `device` that names `bytes`, so the provider
/// holds them for its account. It does not upload them.
async fn register(setup: &Setup, device: &Device, bytes: &[u8]) {
    let entry = ObjectEntry::new(
        ContentId::of(bytes),
        u64::try_from(bytes.len()).unwrap_or(0),
        MediaType::Png,
        ObjectRole::Original,
        vec![ProviderId::from_bytes(PROVIDER)],
    )
    .unwrap_or_else(|err| panic!("{err}"));
    let manifest = Manifest::new(device.account, now(), vec![entry])
        .and_then(|manifest| manifest.sign(&device.key))
        .unwrap_or_else(|err| panic!("{err}"));
    let id = ContentId::of(manifest.as_bytes()).to_text();
    let body = json!({ "manifest": URL_SAFE_NO_PAD.encode(manifest.as_bytes()) }).to_string();
    let reply = setup
        .send(setup.signed(device, "PUT", &format!("/media/manifests/{id}"), &body))
        .await;
    assert_status(&reply, StatusCode::CREATED);
}

/// Downloads `id` as `reader` would: with the reader's signature, a
/// forwarded address and the client address of the connection.
async fn download(setup: &Setup, reader: &Device, id: ContentId) -> Vec<u8> {
    let path = format!("{STORAGE_PATH}/v1/objects/{}", id.to_text());
    download_at(setup, reader, &path).await
}

async fn download_at(setup: &Setup, reader: &Device, path: &str) -> Vec<u8> {
    let mut request = setup.signed(reader, "GET", path, "");
    let headers = request.headers_mut();
    headers.insert("x-forwarded-for", HeaderValue::from_static(READER_ADDRESS));
    headers.insert(
        "forwarded",
        HeaderValue::from_str(&format!("for={READER_ADDRESS}"))
            .unwrap_or_else(|err| panic!("{err}")),
    );
    let address: SocketAddr = format!("{READER_ADDRESS}:41234")
        .parse()
        .unwrap_or_else(|err| panic!("{err}"));
    request.extensions_mut().insert(ConnectInfo(address));
    let reply = setup.send(request).await;
    assert_status(&reply, StatusCode::OK);
    reply.body.to_vec()
}

async fn run_outbox(pool: &PgPool) {
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    Dispatcher::new(
        ws_app::handler_state(pool.clone()),
        &registry,
        DispatcherConfig::default(),
    )
    .unwrap_or_else(|err| panic!("{err}"))
    .run_until_idle()
    .await
    .unwrap_or_else(|err| panic!("{err}"));
}

/// The sum of one amount over every day of `device`'s usage.
async fn usage(setup: &Setup, device: &Device) -> (Value, u128, u128) {
    let reply = setup.call(device, "GET", "/costs/usage").await;
    assert_status(&reply, StatusCode::OK);
    assert_eq!(reply.header("cache-control"), "no-store");
    let body = reply.json();
    let sum = |name: &str| -> u128 {
        body["days"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|day| {
                day[name]
                    .as_str()
                    .and_then(ws_core::parse_amount)
                    .unwrap_or_else(|| panic!("{day}"))
            })
            .sum()
    };
    let (stored, served) = (sum("stored_byte_seconds"), sum("served_bytes"));
    (body, stored, served)
}

#[sqlx::test(migrations = false)]
async fn usage_reaches_its_owner_and_never_names_the_reader(pool: PgPool) {
    let hub = start(&pool).await;
    let Hub {
        setup,
        hosted,
        clock,
        ..
    } = &hub;
    let owner = setup.device().await;
    let reader = setup.device().await;
    let stranger = setup.device().await;
    let bytes = common::images::png(300_000, 0x5a);
    let id = store(setup, &owner, &bytes).await;

    // What the database holds about the reader before it reads: its
    // account and device key, from the identity module.
    let needles = BTreeMap::from([
        (
            "reader account id".to_owned(),
            hex(reader.account.as_bytes()),
        ),
        (
            "reader device key id".to_owned(),
            hex(KeyId::of(reader.key.verifying_key()).as_bytes()),
        ),
        ("reader address".to_owned(), READER_ADDRESS.to_owned()),
    ]);
    let before = scan(&pool, &needles).await;

    // The first step of the task took the start reading. Two reads and one
    // that asks to count for no account, then ten minutes of the provider's
    // clock.
    assert_eq!(download(setup, &reader, id).await, bytes);
    assert_eq!(download(setup, &reader, id).await, bytes);
    let object = format!("{STORAGE_PATH}/v1/objects/{}", id.to_text());
    let unattributed = format!("{object}?attribution=none");
    assert_eq!(download_at(setup, &reader, &unattributed).await, bytes);
    let start = clock.now();
    clock.advance(600);
    let metered = hosted
        .meter_now()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(metered.served_bytes, 900_000, "the platform counts all");
    assert_eq!(metered.interval, Some((start, clock.now())));
    run_outbox(&pool).await;

    let (_, stored, served) = usage(setup, &owner).await;
    assert_eq!(served, 600_000, "served bytes go to the owner");
    assert_eq!(stored, 300_000 * 600, "byte-seconds of ten minutes");
    // The reader and a stranger have no usage, and nobody can ask for
    // another account's.
    for device in [&reader, &stranger] {
        let (body, _, _) = usage(setup, device).await;
        assert_eq!(body, json!({"days": [], "next_before": null}));
    }
    let named = format!("/costs/usage?account={}", hex(owner.account.as_bytes()));
    let reply = setup.call(&stranger, "GET", &named).await;
    assert_status(&reply, StatusCode::BAD_REQUEST);
    assert_eq!(reply.json()["code"], "malformed");

    // Principle 3: nothing new names the reader, anywhere.
    let after = scan(&pool, &needles).await;
    assert_eq!(after, before, "metering stored something about the reader");
    for place in after.keys() {
        assert!(
            place.starts_with("identity."),
            "the reader is named in {place}"
        );
    }
    assert!(
        !before
            .values()
            .any(|names| names.contains("reader address"))
    );
}

#[sqlx::test(migrations = false)]
async fn an_object_two_accounts_hold_shows_neither_of_them_its_reads(pool: PgPool) {
    let hub = start(&pool).await;
    let Hub {
        setup,
        hosted,
        clock,
        ..
    } = &hub;
    let owner = setup.device().await;
    let watcher = setup.device().await;
    let reader = setup.device().await;
    let bytes = common::images::png(50_000, 0x3c);
    let id = store(setup, &owner, &bytes).await;
    // The watcher names the owner's photo in a manifest of its own, which
    // gives it a hold on the object.
    register(setup, &watcher, &bytes).await;
    hosted
        .meter_now()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    for _ in 0..3 {
        assert_eq!(download(setup, &reader, id).await, bytes);
    }
    clock.advance(60);
    hosted
        .meter_now()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    run_outbox(&pool).await;
    // The reads may be reads of the watcher's post, so the uploader sees
    // none of them while the watcher holds the bytes.
    let (_, stored, served) = usage(setup, &owner).await;
    assert_eq!(served, 0, "the uploader sees no reads of a shared object");
    assert_eq!(stored, 50_000 * 60);
    let (_, stored, served) = usage(setup, &watcher).await;
    assert_eq!(
        served, 0,
        "an account that only holds the object sees no reads"
    );
    assert_eq!(stored, 50_000 * 60, "it pays for keeping the object");
}

#[sqlx::test(migrations = false)]
async fn the_start_meters_the_downtime_before_recovery_changes_a_hold(pool: PgPool) {
    let Hub {
        setup,
        hosted,
        clock,
        _dir: dir,
    } = start(&pool).await;
    let owner = setup.device().await;
    let bytes = common::images::png(10_000, 0x42);
    upload(&setup, &owner, &bytes).await;
    let id = ContentId::of(&bytes);
    hosted.shut_down(WAIT_LIMIT).await;
    // The app holds the provider, and with it the backend directory.
    drop(setup);
    // What a crash between writing the bytes and attaching them leaves:
    // the bytes on disk, the grant record pending, no object and no hold.
    let key = id.to_bytes().to_vec();
    for statement in [
        "UPDATE storage.grant_records SET pending = true WHERE upload_content_id = $1",
        "DELETE FROM storage.objects WHERE content_id = $1",
    ] {
        sqlx::query(statement)
            .bind(&key)
            .execute(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    // Fifteen minutes down, inside the grant's lifetime of fifteen minutes
    // plus the clock skew. The restart's recovery attaches the upload and
    // gives it an upload hold from the restart on.
    clock.advance(900);
    let restarted = clock.now();
    let hub = start_in(
        &pool,
        dir,
        clock,
        ws_api::config::DEFAULT_METER_LOCK_TIMEOUT,
    )
    .await;
    assert_eq!(download(&hub.setup, &owner, id).await, bytes);
    hub.clock.advance(600);
    let metered = hub
        .hosted
        .meter_now()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(metered.interval, Some((restarted, hub.clock.now())));
    run_outbox(&pool).await;
    let (_, stored, served) = usage(&hub.setup, &owner).await;
    // Held from the restart on only: the first step charged the downtime
    // before recovery raised the hold.
    assert_eq!(stored, 10_000 * 600);
    assert_eq!(served, 10_000);
}

/// Ten days pass while the hub is away, three more than the lease lasts:
/// every stored time moves that far back.
async fn stay_away(pool: &PgPool) {
    for statement in [
        "UPDATE storage.provider_clock SET value = value - $1",
        "UPDATE storage.metering SET sampled_at = sampled_at - $1",
        "UPDATE storage.objects SET retain_until = retain_until - $1",
        "UPDATE storage.account_holds SET retain_until = retain_until - $1",
        "UPDATE media.leases SET issued_at = issued_at - $1, retain_until = retain_until - $1, \
         next_attempt_at = next_attempt_at - $1",
    ] {
        sqlx::query(statement)
            .bind(10 * 86_400_i64)
            .execute(pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }
}

#[sqlx::test(migrations = false)]
async fn a_photo_outlives_ten_days_without_the_hub_and_nobody_pays_twice(pool: PgPool) {
    let Hub {
        setup,
        hosted,
        clock,
        _dir: dir,
    } = start(&pool).await;
    let owner = setup.device().await;
    let bytes = common::images::png(10_000, 0x43);
    let id = store(&setup, &owner, &bytes).await;
    hosted.shut_down(WAIT_LIMIT).await;
    drop(setup);
    stay_away(&pool).await;

    let hub = start_in(
        &pool,
        dir,
        clock,
        ws_api::config::DEFAULT_METER_LOCK_TIMEOUT,
    )
    .await;
    run_outbox(&pool).await;
    let (_, downtime, _) = usage(&hub.setup, &owner).await;
    // The seven days of the lease, not the three after it.
    assert_eq!(downtime / (10_000 * 86_400), 7, "{downtime}");

    let report = ws_media::renew_leases(&hub.setup.state)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!((report.renewed, report.incomplete), (1, 0));
    assert_eq!(download(&hub.setup, &owner, id).await, bytes);
    hub.clock.advance(600);
    hub.hosted
        .meter_now()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    run_outbox(&pool).await;
    let (_, stored, _) = usage(&hub.setup, &owner).await;
    assert_eq!(stored, downtime + 10_000 * 600);
}

/// Log lines, as an operator reads them, while the guard lives.
fn capture_logs() -> (
    std::sync::Arc<std::sync::Mutex<Vec<u8>>>,
    tracing::subscriber::DefaultGuard,
) {
    #[derive(Clone)]
    struct Lines(std::sync::Arc<std::sync::Mutex<Vec<u8>>>);
    impl std::io::Write for Lines {
        fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
            self.0
                .lock()
                .unwrap_or_else(|err| err.into_inner())
                .extend_from_slice(buf);
            Ok(buf.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let lines = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
    let writer = Lines(std::sync::Arc::clone(&lines));
    let subscriber = tracing_subscriber::fmt()
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    (lines, tracing::subscriber::set_default(subscriber))
}

#[sqlx::test(migrations = false)]
async fn a_start_whose_first_step_fails_every_try_still_serves(pool: PgPool) {
    let lock_timeout = Duration::from_millis(200);
    let Hub {
        setup,
        hosted,
        clock,
        _dir: dir,
    } = start_in(&pool, TempDir::new(), ManualClock::new(now()), lock_timeout).await;
    let owner = setup.device().await;
    let bytes = common::images::png(5_000, 0x37);
    let id = store(&setup, &owner, &bytes).await;
    let cursor = clock.now();
    hosted.shut_down(WAIT_LIMIT).await;
    drop(setup);
    let stored_cursor = outbox_and_cursor(&pool).await.1;

    // Fifteen minutes down. Another transaction holds the owner's account
    // row as a deletion does, so every try of the restart's first step,
    // which charges the owner for the downtime, runs out of its limit, as
    // a step that charges too many accounts does.
    clock.advance(900);
    let mut deletion = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("SELECT 1 FROM identity.accounts WHERE account = $1 FOR UPDATE")
        .bind(&owner.account.as_bytes()[..])
        .execute(&mut *deletion)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let (lines, guard) = capture_logs();
    let hub = start_in(&pool, dir, clock, lock_timeout).await;
    drop(guard);
    let logged =
        String::from_utf8_lossy(&lines.lock().unwrap_or_else(|err| err.into_inner())).into_owned();
    let errors: Vec<&str> = logged
        .lines()
        .filter(|line| line.contains("ERROR"))
        .collect();
    let setting = "raise WS_STORAGE_METER_LOCK_TIMEOUT_MS";
    assert_eq!(
        errors.iter().filter(|line| line.contains(setting)).count(),
        5,
        "one error per try: {logged}"
    );
    assert!(
        errors
            .iter()
            .any(|line| line.contains("The hub starts without a first metering step")),
        "{logged}"
    );
    // The step committed nothing: the cursor is where the last one left it.
    assert_eq!(outbox_and_cursor(&pool).await.1, stored_cursor);
    deletion
        .rollback()
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    // The hub serves, and the next step charges from the old cursor.
    assert_eq!(download(&hub.setup, &owner, id).await, bytes);
    hub.clock.advance(600);
    let metered = hub
        .hosted
        .meter_now()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(metered.interval, Some((cursor, hub.clock.now())));
    run_outbox(&pool).await;
    let (_, stored, served) = usage(&hub.setup, &owner).await;
    assert_eq!(stored, 5_000 * 1_500, "the downtime and the time after it");
    assert_eq!(served, 5_000);
}

/// The ids of the outbox's events and the metering cursor.
async fn outbox_and_cursor(pool: &PgPool) -> (Vec<uuid::Uuid>, Option<i64>) {
    let events: Vec<uuid::Uuid> = sqlx::query_scalar("SELECT id FROM ws_core.events ORDER BY id")
        .fetch_all(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let cursor: Option<i64> = sqlx::query_scalar("SELECT sampled_at FROM storage.metering")
        .fetch_optional(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    (events, cursor)
}

#[sqlx::test(migrations = false)]
async fn a_step_that_holds_the_standings_too_long_commits_nothing(pool: PgPool) {
    let Hub {
        setup,
        hosted,
        clock,
        _dir,
    } = start_in(
        &pool,
        TempDir::new(),
        ManualClock::new(now()),
        Duration::from_millis(300),
    )
    .await;
    let owner = setup.device().await;
    let bytes = common::images::png(7_000, 0x21);
    let id = store(&setup, &owner, &bytes).await;
    assert_eq!(download(&setup, &owner, id).await, bytes);
    clock.advance(60);

    // Another transaction holds the owner's account row as a deletion
    // does, so the step's lock waits until its limit ends it.
    let mut deletion = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("SELECT 1 FROM identity.accounts WHERE account = $1 FOR UPDATE")
        .bind(&owner.account.as_bytes()[..])
        .execute(&mut *deletion)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let before = outbox_and_cursor(&pool).await;
    let failed = hosted.meter_now().await;
    assert!(
        matches!(
            failed,
            Err(ws_storage::StorageError::MeteringTimedOut(
                ws_storage::MeteringPart::Sink
            ))
        ),
        "{failed:?}"
    );
    assert_eq!(
        outbox_and_cursor(&pool).await,
        before,
        "the step committed something"
    );
    deletion
        .rollback()
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    // The served bytes went back to memory: the next step charges them.
    let metered = hosted
        .meter_now()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(metered.served_bytes, 7_000);
    run_outbox(&pool).await;
    let (_, stored, served) = usage(&setup, &owner).await;
    assert_eq!(served, 7_000);
    assert_eq!(stored, 7_000 * 60);
}

/// An account standing that answers that every account is active, but
/// only after the server ended the caller's session: it stays idle in the
/// transaction, as a hub process that stalls between two statements does.
struct Stalling {
    pool: PgPool,
}

impl AccountStanding for Stalling {
    fn lock_standing<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<Standing>> {
        Box::pin(async move {
            let pid: i32 = sqlx::query_scalar("SELECT pg_backend_pid()")
                .fetch_one(&mut *conn)
                .await?;
            let deadline = tokio::time::Instant::now() + WAIT_LIMIT;
            loop {
                let alive: bool = sqlx::query_scalar(
                    "SELECT EXISTS (SELECT 1 FROM pg_stat_activity WHERE pid = $1)",
                )
                .bind(pid)
                .fetch_one(&self.pool)
                .await?;
                if !alive {
                    break;
                }
                assert!(
                    tokio::time::Instant::now() < deadline,
                    "the server never ended the idle session"
                );
                tokio::task::yield_now().await;
            }
            Ok(vec![Standing::Active; accounts.len()])
        })
    }

    fn deleted<'a>(
        &'a self,
        _conn: &'a mut sqlx::PgConnection,
        _accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async { Ok(Vec::new()) })
    }
}

#[sqlx::test(migrations = false)]
async fn the_limit_holds_while_the_step_is_idle_between_statements(pool: PgPool) {
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    common::template::migrate(&registry, &pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let day = ws_core::day_of(now());
    let report = UsageReport {
        accounts: vec![(
            AccountId::from_bytes([5; 16]),
            day,
            UsageKind::ServedBytes,
            10,
        )],
        platform: vec![(day, UsageKind::ServedBytes, 10)],
    };
    let sink = OutboxSink::new(Stalling { pool: pool.clone() }, Duration::from_millis(200));
    let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    let failed = sink.record(&mut tx, &report).await;
    match failed {
        Err(err) => assert!(err.is::<ws_storage::SinkTimedOut>(), "{err}"),
        Ok(()) => panic!("a step idle past its limit went on"),
    }
    drop(tx);
    let events: i64 = sqlx::query_scalar("SELECT count(*) FROM ws_core.events")
        .fetch_one(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(events, 0);
}

#[sqlx::test(migrations = false)]
async fn a_step_that_charges_the_tested_number_of_accounts_fits_its_limit(pool: PgPool) {
    use ws_api::metering::TESTED_HOLDERS;
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    common::template::migrate(&registry, &pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let store = ws_storage::PgStateStore::new(pool.clone());
    store.migrate().await.unwrap_or_else(|err| panic!("{err}"));
    let holders = i32::try_from(TESTED_HOLDERS).unwrap_or(i32::MAX);
    // Active accounts, each with its device key, as the identity module
    // keeps them.
    sqlx::query(
        "WITH n AS (SELECT substring(sha256(int4send(i)) FROM 1 FOR 16) AS account, \
                           sha256(int4send(-i)) AS key_id \
                    FROM generate_series(1, $1) i), \
              a AS (INSERT INTO identity.account_ids (account, issued_at) \
                    SELECT account, 0 FROM n), \
              b AS (INSERT INTO identity.accounts \
                        (account, root_key, recorded_at, creation_key_id) \
                    SELECT account, key_id, 0, key_id FROM n) \
         INSERT INTO identity.device_keys \
             (key_id, account, device_key, certificate, recorded_at) \
         SELECT key_id, account, '\\x00'::bytea, '\\x00'::bytea, 0 FROM n",
    )
    .bind(holders)
    .execute(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    // The worst a step writes per account while every step succeeds: two
    // kinds over two days. Each account uploaded an object of its own and
    // is its only holder, so it is charged for stored bytes and for serving
    // them, on both sides of the midnight inside the interval.
    let accounts: Vec<Vec<u8>> = sqlx::query_scalar("SELECT account FROM identity.accounts")
        .fetch_all(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let objects: Vec<ContentId> = accounts.iter().map(|a| ContentId::of(a)).collect();
    let keys: Vec<Vec<u8>> = objects.iter().map(|id| id.to_bytes().to_vec()).collect();
    let never = i64::MAX;
    sqlx::query(
        "WITH o AS (SELECT * FROM unnest($1::bytea[], $2::bytea[]) AS o (content_id, account)), \
              i AS (INSERT INTO storage.objects \
                        (content_id, retain_until, generation, size, media_type, account) \
                    SELECT content_id, $3, substring(sha256(content_id) FROM 1 FOR 16), \
                           1000, 1, account FROM o) \
         INSERT INTO storage.account_holds (content_id, account, retain_until, size) \
         SELECT content_id, account, $3, 1000 FROM o",
    )
    .bind(&keys)
    .bind(&accounts)
    .bind(never)
    .execute(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));

    let sink = OutboxSink::new(
        ws_identity::IdentityDirectory::new(),
        ws_api::config::DEFAULT_METER_LOCK_TIMEOUT,
    );
    // Fixed readings 150 seconds on each side of a UTC midnight, never the
    // wall time: the database is fresh, so the provider clock takes them.
    let midnight = ws_protocol::UnixTime::from_secs(20_800 * 86_400);
    let before = ws_protocol::UnixTime::from_secs(midnight.as_secs() - 150);
    let after = midnight.saturating_add(150);
    let (first_day, second_day) = (ws_core::day_of(before), ws_core::day_of(midnight));
    assert_ne!(first_day, second_day);
    let read = ws_storage::DEFAULT_METER_READ_TIMEOUT;
    store
        .meter(before, &ws_storage::ServedTotals::default(), &sink, read)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let mut served = ws_storage::ServedTotals::default();
    for id in &objects {
        served.objects.insert((first_day, *id), 10);
        served.objects.insert((second_day, *id), 10);
    }
    let started = std::time::Instant::now();
    let metered = store
        .meter(after, &served, &sink, read)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    eprintln!(
        "a step for {TESTED_HOLDERS} accounts took {:?}",
        started.elapsed()
    );
    assert_eq!(metered.stored_accounts, TESTED_HOLDERS);
    assert_eq!(metered.served_bytes, 20 * TESTED_HOLDERS as u128);
    let entries: i64 = sqlx::query_scalar(
        "SELECT COALESCE(sum(jsonb_array_length(payload->'entries')), 0)::bigint \
         FROM ws_core.events WHERE topic = 'usage.recorded'",
    )
    .fetch_one(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(usize::try_from(entries).ok(), Some(4 * TESTED_HOLDERS));
}

#[sqlx::test(migrations = false)]
async fn a_clean_shutdown_hands_over_the_last_served_bytes(pool: PgPool) {
    let hub = start(&pool).await;
    let owner = hub.setup.device().await;
    let bytes = common::images::png(4_000, 0x11);
    let id = store(&hub.setup, &owner, &bytes).await;
    download(&hub.setup, &owner, id).await;
    let Hub { setup, hosted, .. } = hub;
    hosted.shut_down(WAIT_LIMIT).await;
    run_outbox(&pool).await;
    let (_, _, served) = usage(&setup, &owner).await;
    assert_eq!(served, 4_000);
}

/// An account standing that answers from a fixed list: every account is
/// active except those in `deleted` and `unknown` and `organisation`.
struct Standings {
    organisation: AccountId,
    deleted: Vec<AccountId>,
    unknown: Vec<AccountId>,
}

impl Standings {
    fn of(&self, account: &AccountId) -> Standing {
        if self.deleted.contains(account) {
            Standing::Deleted
        } else if self.unknown.contains(account) {
            Standing::Unknown
        } else if *account == self.organisation {
            Standing::Organisation
        } else {
            Standing::Active
        }
    }
}

impl AccountStanding for Standings {
    fn lock_standing<'a>(
        &'a self,
        _conn: &'a mut sqlx::PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<Standing>> {
        Box::pin(async move { Ok(accounts.iter().map(|a| self.of(a)).collect()) })
    }

    fn deleted<'a>(
        &'a self,
        _conn: &'a mut sqlx::PgConnection,
        accounts: &'a [AccountId],
    ) -> LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async move {
            Ok(accounts
                .iter()
                .filter(|a| self.of(a) == Standing::Deleted)
                .copied()
                .collect())
        })
    }
}

#[sqlx::test(migrations = false)]
async fn the_sink_publishes_batches_of_active_accounts_and_organisations_only(pool: PgPool) {
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    common::template::migrate(&registry, &pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let day = ws_core::day_of(now());
    let accounts: Vec<AccountId> = (0u16..900)
        .map(|i| {
            let mut bytes = [0u8; 16];
            bytes[..2].copy_from_slice(&i.to_be_bytes());
            AccountId::from_bytes(bytes)
        })
        .collect();
    let deleted: Vec<AccountId> = accounts.iter().step_by(7).copied().collect();
    let unknown: Vec<AccountId> = accounts.iter().skip(3).step_by(11).copied().collect();
    let mut report = UsageReport::default();
    for (i, account) in accounts.iter().enumerate() {
        let amount = 1_000 + i as u128;
        report
            .accounts
            .push((*account, day, UsageKind::StoredByteSeconds, amount));
        report
            .accounts
            .push((*account, day, UsageKind::ServedBytes, amount));
    }
    report.platform = vec![
        (day, UsageKind::StoredByteSeconds, 7),
        (day, UsageKind::ServedBytes, 8),
    ];
    let sink = OutboxSink::new(
        Standings {
            organisation: accounts[1],
            deleted: deleted.clone(),
            unknown: unknown.clone(),
        },
        ws_api::config::DEFAULT_METER_LOCK_TIMEOUT,
    );
    let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    sink.record(&mut tx, &report)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    tx.commit().await.unwrap_or_else(|err| panic!("{err}"));

    let payloads: Vec<Value> = sqlx::query_scalar(
        "SELECT payload FROM ws_core.events WHERE topic = 'usage.recorded' ORDER BY id",
    )
    .fetch_all(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let events: Vec<UsageRecorded> = payloads
        .into_iter()
        .map(|payload| serde_json::from_value(payload).unwrap_or_else(|err| panic!("{err}")))
        .collect();
    let charged: Vec<&AccountId> = accounts
        .iter()
        .filter(|a| !deleted.contains(a) && !unknown.contains(a))
        .collect();
    let expected = 2 * charged.len() + 2;
    assert!(
        expected > 2 * MAX_USAGE_ENTRIES,
        "the report needs three events"
    );
    assert_eq!(events.len(), expected.div_ceil(MAX_USAGE_ENTRIES));
    let mut seen = Vec::new();
    for event in &events {
        assert_eq!(event.source, ws_storage::METERING_SOURCE);
        assert!(event.entries.len() + event.platform.len() <= MAX_USAGE_ENTRIES);
        for entry in &event.entries {
            let (account, _, kind, amount) = entry.parts().unwrap_or_else(|| panic!("{entry:?}"));
            seen.push((account, kind, amount));
        }
    }
    let platform: Vec<_> = events.iter().flat_map(|e| e.platform.clone()).collect();
    assert_eq!(platform.len(), 2);
    let mut want = Vec::new();
    for (i, account) in accounts.iter().enumerate() {
        if charged.contains(&account) {
            let amount = 1_000 + i as u128;
            want.push((*account, UsageKind::StoredByteSeconds, amount));
            want.push((*account, UsageKind::ServedBytes, amount));
        }
    }
    seen.sort();
    want.sort();
    assert_eq!(seen, want, "every charged entry once, no other");
    // No event and no account index row names a deleted or unknown account.
    for account in deleted.iter().chain(&unknown) {
        let named: i64 = sqlx::query_scalar(
            "SELECT (SELECT count(*) FROM ws_core.event_accounts WHERE account = $1) \
                  + (SELECT count(*) FROM ws_core.events WHERE payload::text LIKE '%' || $2 || '%')",
        )
        .bind(&account.as_bytes()[..])
        .bind(hex(account.as_bytes()))
        .fetch_one(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(named, 0);
    }
}
