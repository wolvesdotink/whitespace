//! Helpers shared by the tests. Each test gets its own database from
//! `sqlx::test` and its own directory for bytes.
//!
//! The integration tests in `tests/` and the unit tests in `src/tests`
//! both include this file. In the second case it is part of the crate,
//! which names itself `ws_storage` for that reason. Nothing here names
//! the test hooks, which exist only in the unit test build; `src/tests`
//! adds them through [`Setup`].

#![allow(dead_code, reason = "each test target uses part of these helpers")]

use std::ops::Deref;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use sqlx::PgPool;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::{
    AccountId, ContentId, DelistPage, GrantId, KeyId, Lease, LeaseAcknowledgement, MediaType,
    ObjectState, ProviderId, UnixTime, UploadGrant, UploadGrantFields,
};
use ws_storage::{
    ByteRange, FsBackend, HubKeys, KeySource, ManualClock, PgStateStore, Provider, ProviderError,
    Refusal, ServedAccounts, ServesFuture, StorageBackend, StorageError, UploadPolicy,
    UploadReceipt,
};

/// Upper bound for any wait. Tests that pass never wait this long.
pub const WAIT_LIMIT: Duration = Duration::from_secs(30);

/// The system time every test starts at.
pub const T0: u64 = 1_800_000_000;

/// How long test grants are valid.
pub const GRANT_LIFETIME: u64 = 900;

pub type TestProvider = Provider<FsBackend, PgStateStore, HubKeys, ManualClock>;

/// Serves one account, or with `None` cannot tell which it serves.
#[derive(Debug)]
struct Only(Option<[u8; 16]>);

impl ServedAccounts for Only {
    fn serves(&self, account: AccountId) -> ServesFuture<'_> {
        let served = self.0.map(|only| only == *account.as_bytes());
        Box::pin(async move { served.ok_or(StorageError::Task) })
    }
}

/// A policy that serves only `account`; with `None` every check fails.
pub fn serve_only(account: Option<[u8; 16]>) -> UploadPolicy {
    UploadPolicy::new().serve_only(Arc::new(Only(account)))
}

/// What a provider is built from.
pub struct Parts {
    pub id: ProviderId,
    pub backend: FsBackend,
    pub store: PgStateStore,
    pub keys: HubKeys,
    pub clock: ManualClock,
}

/// Builds a provider from its parts. The unit tests use it to add hooks.
pub type Setup = Arc<dyn Fn(Parts) -> TestProvider + Send + Sync>;

/// A provider without hooks.
pub fn plain() -> Setup {
    Arc::new(|p: Parts| {
        Provider::new(p.id, p.backend, p.store, p.keys, p.clock).expect("the backend is free")
    })
}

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
///
/// Every provider a fixture builds shares one [`FsBackend`]: only one
/// backend object may use a root at a time, and one provider a backend.
/// So a restart first closes the fixture's provider and waits until it is
/// gone, and a test that builds a provider of its own first calls
/// [`close_provider`](Self::close_provider).
pub struct Fixture {
    pub pool: PgPool,
    pub dir: TempDir,
    pub backend: FsBackend,
    pub hub: SigningKey,
    pub provider_id: ProviderId,
    pub clock: ManualClock,
    pub setup: Setup,
    pub provider: Slot,
}

/// The fixture's provider, until a test closes it. It derefs to the
/// provider.
pub struct Slot(Option<TestProvider>);

impl Deref for Slot {
    type Target = TestProvider;

    fn deref(&self) -> &TestProvider {
        self.0.as_ref().expect("the fixture's provider is closed")
    }
}

/// Closes `provider` and waits until every clone of it is gone.
pub async fn close(provider: TestProvider) {
    tokio::time::timeout(WAIT_LIMIT, provider.close())
        .await
        .expect("a clone of the closed provider still lives");
}

impl Fixture {
    /// Migrates the database, builds a provider without hooks and runs
    /// recovery.
    pub async fn new(pool: PgPool) -> Self {
        Self::with_setup(pool, plain()).await
    }

    /// Like [`new`](Self::new), with providers built by `setup`.
    pub async fn with_setup(pool: PgPool, setup: Setup) -> Self {
        let dir = TempDir::new();
        let hub = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
        let provider_id = ProviderId::from_bytes([7; 32]);
        let clock = ManualClock::new(t(T0));
        PgStateStore::new(pool.clone()).migrate().await.unwrap();
        let backend = FsBackend::open(dir.path()).await.unwrap();
        let provider = build(&setup, &pool, &backend, &hub, provider_id, &clock);
        provider.recover().await.unwrap();
        Self {
            pool,
            dir,
            backend,
            hub,
            provider_id,
            clock,
            setup,
            provider: Slot(Some(provider)),
        }
    }

    /// Closes the fixture's provider, if it has one, and waits until it is
    /// gone. Its backend is then free for another provider.
    pub async fn close_provider(&mut self) {
        if let Some(provider) = self.provider.0.take() {
            close(provider).await;
        }
    }

    /// Takes the fixture's provider out without closing it.
    pub fn take_provider(&mut self) -> TestProvider {
        self.provider
            .0
            .take()
            .expect("the fixture's provider is closed")
    }

    /// Restarts with a provider that checks envelopes against `keys`, and
    /// recovers it. It replaces the fixture's provider, which is returned.
    pub async fn with_keys(&mut self, keys: HubKeys) -> TestProvider {
        self.close_provider().await;
        let provider = (self.setup)(Parts {
            id: self.provider_id,
            backend: self.backend.clone(),
            store: PgStateStore::new(self.pool.clone()),
            keys,
            clock: self.clock.clone(),
        });
        provider.recover().await.unwrap();
        self.provider = Slot(Some(provider.clone()));
        provider
    }

    /// Closes the fixture's provider and builds a new one on the same
    /// database and directory, as after a restart. The new one replaces
    /// the fixture's provider and is returned. Recovery has not run on it.
    pub async fn restart(&mut self) -> TestProvider {
        self.close_provider().await;
        let provider = build(
            &self.setup,
            &self.pool,
            &self.backend,
            &self.hub,
            self.provider_id,
            &self.clock,
        );
        self.provider = Slot(Some(provider.clone()));
        provider
    }

    /// Restarts as [`restart`](Self::restart) does, and recovers.
    pub async fn restart_and_recover(&mut self) -> ws_storage::RecoveryReport {
        self.restart().await.recover().await.unwrap()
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
        self.lease_for([1; 16], issued_at, objects, retain_until, provider, key)
    }

    /// A lease of `account`, otherwise as [`lease_with`](Self::lease_with).
    pub fn lease_for(
        &self,
        account: [u8; 16],
        issued_at: UnixTime,
        objects: &[ContentId],
        retain_until: UnixTime,
        provider: ProviderId,
        key: &SigningKey,
    ) -> Vec<u8> {
        Lease::new(
            AccountId::from_bytes(account),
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

    /// A delist page for this provider, signed by the fixture's hub key and
    /// issued now, that answers `after` and lists `ids`. Its next is
    /// `after` plus the number of ids.
    pub fn page(&self, after: u64, ids: &[ContentId], more: bool) -> Vec<u8> {
        self.page_with(
            self.provider_id,
            after,
            after + ids.len() as u64,
            self.now(),
            more,
            ids,
            &self.hub,
        )
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "one per field of the page it signs"
    )]
    pub fn page_with(
        &self,
        provider: ProviderId,
        after: u64,
        next: u64,
        issued_at: UnixTime,
        more: bool,
        ids: &[ContentId],
        key: &SigningKey,
    ) -> Vec<u8> {
        DelistPage::new(provider, after, next, issued_at, more, ids.to_vec())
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

pub fn build(
    setup: &Setup,
    pool: &PgPool,
    backend: &FsBackend,
    hub: &SigningKey,
    id: ProviderId,
    clock: &ManualClock,
) -> TestProvider {
    setup(Parts {
        id,
        backend: backend.clone(),
        store: PgStateStore::new(pool.clone()),
        keys: HubKeys::new(hub.verifying_key().clone()),
        clock: clock.clone(),
    })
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

impl GrantSpec {
    /// The same grant for another account.
    pub fn account(mut self, account: [u8; 16]) -> Self {
        self.fields.account = AccountId::from_bytes(account);
        self
    }
}

pub fn grant_id_of(grant: &[u8]) -> GrantId {
    // The grant id is the 16 bytes after the payload version byte.
    let start = ws_protocol::ENVELOPE_HEADER_LEN + 1;
    GrantId::from_bytes(grant[start..start + 16].try_into().unwrap())
}

pub async fn upload<B: StorageBackend, K: KeySource>(
    provider: &Provider<B, PgStateStore, K, ManualClock>,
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

pub async fn read<B: StorageBackend, K: KeySource>(
    provider: &Provider<B, PgStateStore, K, ManualClock>,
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

pub fn states(ack: &LeaseAcknowledgement) -> Vec<ObjectState> {
    ack.states().to_vec()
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
