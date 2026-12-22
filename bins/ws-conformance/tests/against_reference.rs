//! The reference provider passes the conformance suite.
//!
//! Starts the provider in process on an ephemeral port, configures it
//! with the suite's verification key, runs every check over real HTTP
//! and asserts that each one passes. This is the one place the
//! conformance crate may depend on `ws-storage` and `ws-storage-http`,
//! as dev-dependencies.

#![cfg(unix)]

use std::time::Duration;

use sqlx::PgPool;
use tokio::net::TcpListener;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::ProviderId;
use ws_protocol::UnixTime;
use ws_storage::{
    FsBackend, HubKeys, ManualClock, PgStateStore, Provider, ProviderOptions, UploadPolicy,
    WatchTimings,
};
use ws_storage_http::{Config, Limits, StorageHttp};

fn t(secs: u64) -> UnixTime {
    UnixTime::from_secs(secs)
}

struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new() -> Self {
        let name: [u8; 16] = ws_crypto::random_bytes().unwrap();
        let hex: String = name.iter().map(|b| format!("{b:02x}")).collect();
        let path = std::env::temp_dir().join(format!("ws-conf-test-{hex}"));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Starts a reference provider on an ephemeral port and returns its base
/// URL and a shutdown sender. The provider trusts `hub_key`.
async fn start_provider(
    pool: PgPool,
    hub_key: &SigningKey,
) -> (String, TempDir, tokio::sync::oneshot::Sender<()>) {
    let dir = TempDir::new();
    let provider_id = ProviderId::from_bytes([7; 32]);
    let clock = ManualClock::new(t(
        // check-allow(test-clock): the suite signs grants against the system clock
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_secs(),
    ));
    let keys = HubKeys::new(hub_key.verifying_key().clone());

    PgStateStore::new(pool.clone()).migrate().await.unwrap();
    let backend = FsBackend::open(&dir.0).await.unwrap();
    let provider = Provider::with_options(
        provider_id,
        backend,
        PgStateStore::new(pool),
        keys,
        clock,
        ProviderOptions {
            uploads: UploadPolicy::new(),
            watch: WatchTimings {
                tick: Duration::from_millis(50),
                recheck: Duration::from_millis(200),
            },
            ..ProviderOptions::default()
        },
    )
    .unwrap();
    provider.recover().await.unwrap();

    let limits = Limits::default();
    let api = StorageHttp::new(
        provider,
        Config {
            limits,
            ..Config::new()
        },
    )
    .unwrap();
    let _bg = api.start();

    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();

    let router = api.router();
    tokio::spawn(ws_storage_http::serve(
        listener,
        router,
        limits,
        async move {
            let _ = stop_rx.await;
        },
    ));

    let base_url = format!("http://127.0.0.1:{}", addr.port());
    (base_url, dir, stop_tx)
}

#[sqlx::test(migrations = false)]
async fn the_reference_provider_passes(pool: PgPool) {
    let hub_key = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let (base_url, _dir, _stop) = start_provider(pool, &hub_key).await;

    let provider_id = ProviderId::from_bytes([7; 32]);
    let keys = ws_conformance::SuiteKeys {
        grant_key: hub_key,
        provider_id,
    };

    let results = ws_conformance::run(&base_url, &keys).await;

    let mut failures = Vec::new();
    for result in &results {
        if let ws_conformance::Outcome::Failed { expected, got } = &result.outcome {
            failures.push(format!(
                "{} ({}): expected {expected}, got {got}",
                result.name, result.section,
            ));
        }
    }
    assert!(
        failures.is_empty(),
        "conformance failures:\n{}",
        failures.join("\n")
    );
}

#[sqlx::test(migrations = false)]
async fn a_provider_that_trusts_another_key_fails(pool: PgPool) {
    // The provider trusts one key, the suite uses another.
    let provider_key = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let suite_key = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let (base_url, _dir, _stop) = start_provider(pool, &provider_key).await;

    let provider_id = ProviderId::from_bytes([7; 32]);
    let keys = ws_conformance::SuiteKeys {
        grant_key: suite_key,
        provider_id,
    };

    let results = ws_conformance::run(&base_url, &keys).await;

    let any_failed = results
        .iter()
        .any(|r| matches!(r.outcome, ws_conformance::Outcome::Failed { .. }));
    assert!(any_failed, "expected at least one failure with a wrong key");
}
