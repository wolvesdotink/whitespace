//! Helpers shared by the integration tests. Each test gets its own
//! database from `sqlx::test` and its own directory for bytes.

#![allow(dead_code)]

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use sqlx::PgPool;
use tokio::sync::Semaphore;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::{
    AccountId, ContentId, GrantId, KeyId, Lease, LeaseAcknowledgement, MediaType, ObjectState,
    ProviderId, UnixTime, UploadGrant, UploadGrantFields,
};
use ws_storage::hooks::{HookAction, HookPoint, Hooks};
use ws_storage::{
    ByteRange, FsBackend, HubKeys, ManualClock, PgStateStore, Provider, ProviderError, Refusal,
    UploadReceipt,
};

/// Upper bound for any wait. Tests that pass never wait this long.
pub const WAIT_LIMIT: Duration = Duration::from_secs(30);

/// The system time every test starts at.
pub const T0: u64 = 1_800_000_000;

/// How long test grants are valid.
pub const GRANT_LIFETIME: u64 = 900;

pub type TestProvider = Provider<FsBackend, PgStateStore, HubKeys, ManualClock>;

pub fn t(secs: u64) -> UnixTime {
    UnixTime::from_secs(secs)
}

/// A directory under the system temp directory, removed on drop.
pub struct TempDir(PathBuf);

impl TempDir {
    pub fn new() -> Self {
        let name: [u8; 16] = ws_crypto::random_bytes().unwrap();
        let hex: String = name.iter().map(|b| format!("{b:02x}")).collect();
        let path = std::env::temp_dir().join(format!("ws-storage-test-{hex}"));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// One provider with its stores, keys and clock.
pub struct Fixture {
    pub pool: PgPool,
    pub dir: TempDir,
    pub hub: SigningKey,
    pub provider_id: ProviderId,
    pub clock: ManualClock,
    pub hooks: Hooks,
    pub provider: TestProvider,
}

impl Fixture {
    /// Migrates the database, builds a provider and runs recovery.
    pub async fn new(pool: PgPool) -> Self {
        let dir = TempDir::new();
        let hub = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
        let provider_id = ProviderId::from_bytes([7; 32]);
        let clock = ManualClock::new(t(T0));
        let hooks = Hooks::new();
        let store = PgStateStore::new(pool.clone());
        store.migrate().await.unwrap();
        let provider = build(&pool, dir.path(), &hub, provider_id, &clock, &hooks).await;
        provider.recover().await.unwrap();
        Self {
            pool,
            dir,
            hub,
            provider_id,
            clock,
            hooks,
            provider,
        }
    }

    /// A new provider on the same database and directory, as after a
    /// restart. Recovery has not run on it.
    pub async fn restart(&self) -> TestProvider {
        build(
            &self.pool,
            self.dir.path(),
            &self.hub,
            self.provider_id,
            &self.clock,
            &self.hooks,
        )
        .await
    }

    /// A restarted provider that has run recovery, replacing the current
    /// one.
    pub async fn restart_and_recover(&mut self) -> ws_storage::RecoveryReport {
        self.hooks_clear_all();
        let provider = self.restart().await;
        let report = provider.recover().await.unwrap();
        self.provider = provider;
        report
    }

    pub fn hooks_clear_all(&self) {
        for point in ALL_POINTS {
            self.hooks.clear(point);
        }
    }

    pub fn now(&self) -> UnixTime {
        use ws_storage::SystemClock;
        self.clock.now()
    }

    /// A grant for `bytes`, valid from now for [`GRANT_LIFETIME`].
    pub fn grant(&self, bytes: &[u8]) -> Vec<u8> {
        self.grant_with(GrantSpec::new(self, bytes))
    }

    pub fn grant_with(&self, spec: GrantSpec) -> Vec<u8> {
        UploadGrant::new(spec.fields)
            .unwrap()
            .sign(&self.hub)
            .unwrap()
            .as_bytes()
            .to_vec()
    }

    /// A lease issued now that keeps `objects` until `retain_until`.
    pub fn lease(&self, objects: &[ContentId], retain_until: UnixTime) -> Vec<u8> {
        self.lease_with(
            self.now(),
            objects,
            retain_until,
            self.provider_id,
            &self.hub,
        )
    }

    pub fn lease_with(
        &self,
        issued_at: UnixTime,
        objects: &[ContentId],
        retain_until: UnixTime,
        provider: ProviderId,
        key: &SigningKey,
    ) -> Vec<u8> {
        Lease::new(
            AccountId::from_bytes([1; 16]),
            provider,
            ContentId::of(b"the manifest this lease serves"),
            issued_at,
            retain_until,
            objects.to_vec(),
        )
        .unwrap()
        .sign(key)
        .unwrap()
        .as_bytes()
        .to_vec()
    }

    /// Uploads `bytes` under `grant` in pieces.
    pub async fn upload(&self, grant: &[u8], bytes: &[u8]) -> Result<UploadReceipt, ProviderError> {
        upload(&self.provider, grant, bytes).await
    }

    /// Uploads `bytes` under a fresh grant and expects success.
    pub async fn put(&self, bytes: &[u8]) -> ContentId {
        let receipt = self.upload(&self.grant(bytes), bytes).await.unwrap();
        receipt.content_id
    }

    pub async fn read(&self, id: ContentId) -> Result<Vec<u8>, ProviderError> {
        read(&self.provider, id, None).await
    }

    pub async fn accept(&self, lease: &[u8]) -> Result<Vec<ObjectState>, ProviderError> {
        self.provider
            .accept_lease(lease)
            .await
            .map(|ack| ack.states().to_vec())
    }

    /// Files in the backend directories, by kind.
    pub fn files(&self) -> Files {
        files(self.dir.path())
    }

    pub async fn sql_count(&self, sql: &'static str) -> i64 {
        sqlx::query_scalar(sql).fetch_one(&self.pool).await.unwrap()
    }

    pub async fn stored_clock(&self) -> u64 {
        let v: i64 = sqlx::query_scalar("SELECT value FROM storage.provider_clock")
            .fetch_one(&self.pool)
            .await
            .unwrap();
        u64::from_ne_bytes(v.to_ne_bytes()) ^ (1 << 63)
    }

    pub async fn retain_until(&self, id: ContentId) -> Option<u64> {
        let v: Option<i64> =
            sqlx::query_scalar("SELECT retain_until FROM storage.objects WHERE content_id = $1")
                .bind(id.to_bytes().to_vec())
                .fetch_optional(&self.pool)
                .await
                .unwrap();
        v.map(|v| u64::from_ne_bytes(v.to_ne_bytes()) ^ (1 << 63))
    }

    pub async fn record_state(&self, grant: &[u8]) -> Option<String> {
        let id = grant_id_of(grant);
        sqlx::query_scalar("SELECT state FROM storage.grant_records WHERE grant_id = $1")
            .bind(id.as_bytes().to_vec())
            .fetch_optional(&self.pool)
            .await
            .unwrap()
    }
}

pub async fn build(
    pool: &PgPool,
    dir: &Path,
    hub: &SigningKey,
    provider_id: ProviderId,
    clock: &ManualClock,
    hooks: &Hooks,
) -> TestProvider {
    let backend = FsBackend::open(dir).await.unwrap();
    let store = PgStateStore::new(pool.clone()).with_hooks(hooks.clone());
    Provider::with_hooks(
        provider_id,
        backend,
        store,
        HubKeys::new(hub.verifying_key().clone()),
        clock.clone(),
        hooks.clone(),
    )
}

/// The fields of a grant, with defaults a test changes as it needs.
pub struct GrantSpec {
    pub fields: UploadGrantFields,
}

impl GrantSpec {
    pub fn new(fixture: &Fixture, bytes: &[u8]) -> Self {
        let now = fixture.now();
        Self {
            fields: UploadGrantFields {
                id: GrantId::from_bytes(ws_crypto::random_bytes().unwrap()),
                account: AccountId::from_bytes([1; 16]),
                device_key: KeyId::from_bytes([2; 32]),
                provider: fixture.provider_id,
                object: ContentId::of(bytes),
                size: bytes.len() as u64,
                media_type: MediaType::Jpeg,
                issued_at: now,
                expires_at: now.saturating_add(GRANT_LIFETIME),
            },
        }
    }
}

pub fn grant_id_of(grant: &[u8]) -> GrantId {
    // The grant id is the 16 bytes after the payload version byte.
    let start = ws_protocol::ENVELOPE_HEADER_LEN + 1;
    GrantId::from_bytes(grant[start..start + 16].try_into().unwrap())
}

pub async fn upload(
    provider: &TestProvider,
    grant: &[u8],
    bytes: &[u8],
) -> Result<UploadReceipt, ProviderError> {
    let mut upload = provider
        .start_upload(grant, Some(bytes.len() as u64))
        .await?;
    for piece in bytes.chunks(1000) {
        upload.write(piece).await?;
    }
    upload.finish().await
}

pub async fn read(
    provider: &TestProvider,
    id: ContentId,
    range: Option<ByteRange>,
) -> Result<Vec<u8>, ProviderError> {
    let mut download = provider.open(id, range).await?;
    let mut out = Vec::new();
    while let Some(chunk) = download.next_chunk().await? {
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

/// Test bytes: `len` bytes in a pattern that `seed` changes.
pub fn object(seed: u8, len: usize) -> Vec<u8> {
    (0..len)
        .map(|i| (i as u8).wrapping_mul(31).wrapping_add(seed))
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Files {
    pub objects: Vec<String>,
    pub staging: Vec<String>,
}

pub fn files(root: &Path) -> Files {
    let list = |dir: &str| {
        let mut names: Vec<String> = std::fs::read_dir(root.join(dir))
            .map(|entries| {
                entries
                    .map(|e| e.unwrap().file_name().into_string().unwrap())
                    .collect()
            })
            .unwrap_or_default();
        names.sort();
        names
    };
    Files {
        objects: list("objects"),
        staging: list("staging"),
    }
}

pub fn refusal(result: Result<impl std::fmt::Debug, ProviderError>) -> Refusal {
    match result {
        Err(ProviderError::Refused(refusal)) => refusal,
        other => panic!("expected a refusal, got {other:?}"),
    }
}

pub fn code(result: Result<impl std::fmt::Debug, ProviderError>) -> &'static str {
    refusal(result).code()
}

pub fn is_crash<T: std::fmt::Debug>(result: &Result<T, ProviderError>) -> bool {
    matches!(
        result,
        Err(ProviderError::Storage(ws_storage::StorageError::Crashed))
    )
}

pub fn states(ack: &LeaseAcknowledgement) -> Vec<ObjectState> {
    ack.states().to_vec()
}

pub const ALL_POINTS: [HookPoint; 16] = [
    HookPoint::GrantVerified,
    HookPoint::Reserved,
    HookPoint::BytesVerified,
    HookPoint::StagedDurable,
    HookPoint::Completed,
    HookPoint::Servable,
    HookPoint::Settled,
    HookPoint::LeaseVerified,
    HookPoint::ChunkRead,
    HookPoint::Decided,
    HookPoint::ReserveLocked,
    HookPoint::CompleteLocked,
    HookPoint::ServableLocked,
    HookPoint::LeaseLocked,
    HookPoint::DecisionLocked,
    HookPoint::RemovalLocked,
];

/// Makes every arrival at `point` stop as a crash would.
pub fn crash_at(hooks: &Hooks, point: HookPoint) {
    hooks.set(point, || async { HookAction::Crash });
}

/// Runs `action` the first time an operation reaches `point`.
pub fn on_first<F>(hooks: &Hooks, point: HookPoint, action: F)
where
    F: Fn() + Send + Sync + 'static,
{
    let calls = Arc::new(AtomicUsize::new(0));
    let action = Arc::new(action);
    hooks.set(point, move || {
        let first = calls.fetch_add(1, Ordering::SeqCst) == 0;
        let action = Arc::clone(&action);
        async move {
            if first {
                action();
            }
            HookAction::Continue
        }
    });
}

/// Holds the first `count` operations that reach a point until the test
/// releases them. Later arrivals pass.
#[derive(Clone)]
pub struct Pause {
    reached: Arc<Semaphore>,
    release: Arc<Semaphore>,
    arrivals: Arc<AtomicUsize>,
    count: usize,
}

impl Pause {
    pub fn install(hooks: &Hooks, point: HookPoint, count: usize) -> Self {
        let pause = Self {
            reached: Arc::new(Semaphore::new(0)),
            release: Arc::new(Semaphore::new(0)),
            arrivals: Arc::new(AtomicUsize::new(0)),
            count,
        };
        let p = pause.clone();
        hooks.set(point, move || {
            let p = p.clone();
            async move {
                if p.arrivals.fetch_add(1, Ordering::SeqCst) < p.count {
                    p.reached.add_permits(1);
                    p.release.acquire().await.unwrap().forget();
                }
                HookAction::Continue
            }
        });
        pause
    }

    /// Waits until `n` more operations are held.
    pub async fn reached(&self, n: u32) {
        tokio::time::timeout(WAIT_LIMIT, self.reached.acquire_many(n))
            .await
            .expect("no operation reached the pause point")
            .unwrap()
            .forget();
    }

    /// Lets `n` held operations go on.
    pub fn release(&self, n: usize) {
        self.release.add_permits(n);
    }
}

/// Waits until `n` sessions of this test's database wait for a lock.
/// It checks a condition, so it orders the test without guessing times.
pub async fn lock_waiters(pool: &PgPool, n: i64) {
    let check = async {
        loop {
            let waiting: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM pg_stat_activity \
                 WHERE datname = current_database() AND wait_event_type = 'Lock'",
            )
            .fetch_one(pool)
            .await
            .unwrap();
            if waiting >= n {
                return;
            }
            tokio::task::yield_now().await;
        }
    };
    tokio::time::timeout(WAIT_LIMIT, check)
        .await
        .expect("no session started to wait for the lock");
}

/// Awaits a spawned task with the wait limit.
pub async fn join<T>(handle: tokio::task::JoinHandle<T>) -> T {
    tokio::time::timeout(WAIT_LIMIT, handle)
        .await
        .expect("task did not finish")
        .expect("task failed")
}
