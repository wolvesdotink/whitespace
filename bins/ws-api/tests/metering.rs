//! Usage metering end to end: a download at the hub's hosted provider, a
//! metering step, the outbox, the costs module, and the owner's read.
//!
//! The provider runs on a manual clock, so the stored byte-seconds are
//! exact. The principle 3 test downloads as a known reader, with a
//! signature, a forwarded address and a client address, and then searches
//! every column of every table for the reader's account id, device key id
//! and address: metering must not have stored any of them anywhere.

mod common;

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
    start_in(pool, TempDir::new(), ManualClock::new(now())).await
}

/// As [`start`], with the provider's files in `dir` and its system time
/// from `clock`. A second start on the same `dir`, `pool` and `clock` is a
/// restart of the hub.
async fn start_in(pool: &PgPool, dir: TempDir, clock: ManualClock) -> Hub {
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
        "media_type": MediaType::Jpeg.code(),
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
        MediaType::Jpeg,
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
    let mut request = setup.signed(reader, "GET", &path, "");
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
    let bytes = vec![0x5a; 300_000];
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

    // The first step of the task took the start reading. Two reads, then
    // ten minutes of the provider's clock.
    assert_eq!(download(setup, &reader, id).await, bytes);
    assert_eq!(download(setup, &reader, id).await, bytes);
    let start = clock.now();
    clock.advance(600);
    let metered = hosted
        .meter_now()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(metered.served_bytes, 600_000);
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
    let bytes = vec![0x3c; 50_000];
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
    let bytes = vec![0x42; 10_000];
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
    let hub = start_in(&pool, dir, clock).await;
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

#[sqlx::test(migrations = false)]
async fn a_clean_shutdown_hands_over_the_last_served_bytes(pool: PgPool) {
    let hub = start(&pool).await;
    let owner = hub.setup.device().await;
    let bytes = vec![0x11; 4_000];
    let id = store(&hub.setup, &owner, &bytes).await;
    download(&hub.setup, &owner, id).await;
    let Hub { setup, hosted, .. } = hub;
    hosted.shut_down(WAIT_LIMIT).await;
    run_outbox(&pool).await;
    let (_, _, served) = usage(&setup, &owner).await;
    assert_eq!(served, 4_000);
}

/// An account standing that answers from a fixed list: every account is
/// active except those in `deleted` and `unknown`.
struct Standings {
    deleted: Vec<AccountId>,
    unknown: Vec<AccountId>,
}

impl Standings {
    fn of(&self, account: &AccountId) -> Standing {
        if self.deleted.contains(account) {
            Standing::Deleted
        } else if self.unknown.contains(account) {
            Standing::Unknown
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
async fn the_sink_publishes_batches_of_active_accounts_only(pool: PgPool) {
    ws_app::registry()
        .unwrap_or_else(|err| panic!("{err}"))
        .migrate(&pool)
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
    let sink = OutboxSink::new(Standings {
        deleted: deleted.clone(),
        unknown: unknown.clone(),
    });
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
    let active: Vec<&AccountId> = accounts
        .iter()
        .filter(|a| !deleted.contains(a) && !unknown.contains(a))
        .collect();
    let expected = 2 * active.len() + 2;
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
        if active.contains(&account) {
            let amount = 1_000 + i as u128;
            want.push((*account, UsageKind::StoredByteSeconds, amount));
            want.push((*account, UsageKind::ServedBytes, amount));
        }
    }
    seen.sort();
    want.sort();
    assert_eq!(seen, want, "every active entry once, no other");
    // No event and no account index row names an account that is not
    // active.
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
