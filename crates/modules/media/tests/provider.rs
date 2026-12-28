//! The module with a real hosted provider: a `ws_storage::Provider` over a
//! filesystem backend in a temporary directory, its state in the schema
//! `storage` of the test database on a pool of its own, and a manual
//! provider clock that the test moves with the hub clock.
//!
//! An object goes through the whole path: a grant from the hub, an upload
//! to the provider, a registration, a deletion, which ends its serving, and
//! the provider's sweep.

use crate::common;
#[path = "provider/node_videos.rs"]
mod node_videos;
#[path = "provider/photos.rs"]
mod photos;
#[path = "provider/renditions.rs"]
mod renditions;

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::postgres::PgPoolOptions;
use sqlx::{PgPool, Postgres, Transaction};
use tokio::sync::Notify;
use ws_core::{ManifestRecords, ManifestUse, Recording, UsageKind};
use ws_fetch::{CheckedAddress, FetchError, NodeCheckError, NodeObject, Pieces, Trial, Upload};
use ws_media::{
    Apply, Code, Delister, DerivationError, Fetched, GrantKey, HostedMedia, HostedStorage,
    LeaseAnswer, Limits, MediaRecords, NodeAccess, NodeFuture, Nodes, ProviderStorage, ScanSize,
    StorageFailure, StorageFuture, attach_derivation, scan_next_video, store_derived,
};
use ws_protocol::http::{LeaseResult, ProblemCode};
use ws_protocol::limits::{MAX_CLOCK_SKEW_SECS, UPLOAD_HOLD_SECS};
use ws_protocol::{
    ContentId, LeaseAcknowledgement, MediaType, ObjectEntry, ObjectRole, SignedDerivation,
    SignedGrant, SignedManifest, UnixTime,
};
use ws_storage::{
    ByteRange, FsBackend, HubKeys, ManualClock, PgStateStore, Provider, ProviderError,
    ProviderOptions, Refusal, SinkFuture, UploadPolicy, UsageReport, UsageSink,
};

use common::*;

type TestProvider = Provider<FsBackend, PgStateStore, HubKeys, ManualClock>;

/// A gate on the next lease delivery to the hosted provider. Once armed,
/// the next delivery waits in a task of its own until the test releases
/// it, and then goes to the provider. The task goes on when the caller
/// drops the delivery, as the provider's own task does once it started:
/// so a test can drop a registration or a renewal after it signed its
/// lease and let the lease reach the provider later.
#[derive(Default)]
struct DeliveryGate {
    armed: AtomicBool,
    /// Which upload from now on waits instead, or 0. The test lets it go
    /// through `release` itself.
    upload: AtomicUsize,
    /// Whether the provider can store nothing.
    away: AtomicBool,
    reached: Notify,
    release: Notify,
    finished: Notify,
    answer: Mutex<Option<Result<LeaseAnswer, StorageFailure>>>,
}

impl DeliveryGate {
    fn arm(&self) {
        self.armed.store(true, Ordering::SeqCst);
    }

    fn stop_upload(&self, number: usize) {
        self.upload.store(number, Ordering::SeqCst);
    }

    /// Waits until a delivery or an upload waits at the gate.
    async fn reached(&self) {
        tokio::time::timeout(WAIT_LIMIT, self.reached.notified())
            .await
            .unwrap_or_else(|_| panic!("nothing reached the gate"));
    }

    /// Lets the waiting delivery go on, and returns the provider's answer
    /// to it.
    async fn release(&self) -> Result<LeaseAnswer, StorageFailure> {
        let finished = self.finished.notified();
        self.release.notify_one();
        tokio::time::timeout(WAIT_LIMIT, finished)
            .await
            .unwrap_or_else(|_| panic!("the held delivery did not finish"));
        self.answer
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .unwrap_or_else(|| panic!("no answer"))
    }
}

/// The world's provider as hosted storage, with a [`DeliveryGate`].
struct GatedStorage {
    inner: Arc<ProviderStorage<FsBackend, PgStateStore, HubKeys, ManualClock>>,
    gate: Arc<DeliveryGate>,
}

impl HostedStorage for GatedStorage {
    fn kept_object(&self, id: ContentId, size: ScanSize) -> StorageFuture<'_, Option<Vec<u8>>> {
        self.inner.kept_object(id, size)
    }

    fn provider_id(&self) -> ws_protocol::ProviderId {
        self.inner.provider_id()
    }

    fn account_usage(
        &self,
        account: ws_protocol::AccountId,
    ) -> StorageFuture<'_, ws_storage::AccountUsage> {
        self.inner.account_usage(account)
    }

    fn upload_usage(
        &self,
        account: ws_protocol::AccountId,
        id: ContentId,
        size: u64,
    ) -> StorageFuture<'_, ws_storage::AccountUsage> {
        self.inner.upload_usage(account, id, size)
    }

    fn object_size(&self, id: ContentId) -> StorageFuture<'_, Option<u64>> {
        self.inner.object_size(id)
    }

    fn held_size(
        &self,
        account: ws_protocol::AccountId,
        id: ContentId,
    ) -> StorageFuture<'_, Option<u64>> {
        self.inner.held_size(account, id)
    }

    fn read_range(&self, id: ContentId, range: ByteRange) -> StorageFuture<'_, Option<Vec<u8>>> {
        self.inner.read_range(id, range)
    }

    fn fetch_object(&self, id: ContentId, size: ScanSize) -> StorageFuture<'_, Fetched> {
        self.inner.fetch_object(id, size)
    }

    fn store_object(
        &self,
        grant: Vec<u8>,
        bytes: tokio::sync::mpsc::Receiver<Vec<u8>>,
    ) -> StorageFuture<'_, Result<(), &'static str>> {
        Box::pin(async move {
            if self.gate.away.load(Ordering::SeqCst) {
                return Err(StorageFailure::Unavailable);
            }
            let count = |left: usize| left.checked_sub(1);
            let upload = &self.gate.upload;
            if upload.try_update(Ordering::SeqCst, Ordering::SeqCst, count) == Ok(1) {
                self.gate.reached.notify_one();
                self.gate.release.notified().await;
            }
            self.inner.store_object(grant, bytes).await
        })
    }

    fn deliver_lease(&self, envelope: Vec<u8>, apply: Apply) -> StorageFuture<'_, LeaseAnswer> {
        if !self.gate.armed.swap(false, Ordering::SeqCst) {
            return self.inner.deliver_lease(envelope, apply);
        }
        let inner = Arc::clone(&self.inner);
        let gate = Arc::clone(&self.gate);
        let task = tokio::spawn(async move {
            let release = gate.release.notified();
            gate.reached.notify_one();
            release.await;
            let answer = inner.deliver_lease(envelope, apply).await;
            *gate.answer.lock().unwrap_or_else(PoisonError::into_inner) = Some(answer.clone());
            gate.finished.notify_one();
            answer
        });
        Box::pin(async move { task.await.unwrap_or(Err(StorageFailure::Unavailable)) })
    }
}

/// The node of the people who connected one: [`node_id`] 1, which keeps its
/// objects and leases in the site's [`FakeStorage`]. It answers nothing while
/// that is `unavailable`.
struct TestNode {
    store: Arc<FakeStorage>,
    /// The fetches and leases it was asked for, and the one of them, counted
    /// from 1, that waits until it may end.
    asked: AtomicUsize,
    holds: AtomicUsize,
    waiting: Notify,
    may_end: Notify,
    /// Whether it has no room for another upload.
    full: AtomicBool,
    /// One object it has no room left for.
    too_much: Mutex<Option<ContentId>>,
    /// The size of each upload it took, and the largest piece of one.
    took: Mutex<Vec<usize>>,
    largest: AtomicUsize,
}

impl TestNode {
    fn new(store: Arc<FakeStorage>) -> Self {
        Self {
            store,
            asked: AtomicUsize::new(0),
            holds: AtomicUsize::new(0),
            waiting: Notify::new(),
            may_end: Notify::new(),
            full: AtomicBool::new(false),
            too_much: Mutex::default(),
            took: Mutex::default(),
            largest: AtomicUsize::new(0),
        }
    }

    async fn asked(&self) {
        let request = self.asked.fetch_add(1, Ordering::SeqCst) + 1;
        if self.holds.load(Ordering::SeqCst) == request {
            self.waiting.notify_one();
            self.may_end.notified().await;
        }
    }

    /// Starts to count again, and holds the request `n` from now.
    fn hold(&self, n: usize) {
        self.asked.store(0, Ordering::SeqCst);
        self.holds.store(n, Ordering::SeqCst);
    }

    /// The outcome of `work`, with `act` once the node holds the request `n`
    /// of it.
    async fn during<T>(
        &self,
        n: usize,
        work: impl Future<Output = T>,
        act: impl Future<Output = ()>,
    ) -> T
    where
        T: std::fmt::Debug,
    {
        self.hold(n);
        let mut work = std::pin::pin!(work);
        tokio::select! {
            early = &mut work => panic!("the node got fewer than {n} requests: {early:?}"),
            () = self.waiting.notified() => {}
        }
        act.await;
        work.await
    }
}

/// How long a registration waits for the node: only a test that moves the
/// clock gets there.
const PATIENCE: std::time::Duration = std::time::Duration::from_secs(60);

const SILENT: NodeCheckError = NodeCheckError::Unreachable(FetchError::Deadline);

impl NodeAccess for TestNode {
    fn check<'a>(&'a self, _: &'a CheckedAddress, _: Trial<'a>) -> NodeFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn confirm<'a>(&'a self, _: &'a CheckedAddress, _: ws_protocol::ProviderId) -> NodeFuture<'a> {
        Box::pin(async { Ok(()) })
    }

    fn fetch<'a>(
        &'a self,
        _: &'a CheckedAddress,
        id: ContentId,
        size: u64,
    ) -> NodeFuture<'a, NodeObject> {
        Box::pin(async move {
            self.asked().await;
            let state = self.store.state();
            if state.unavailable {
                return Err(SILENT);
            }
            Ok(match state.objects.get(&id) {
                None => NodeObject::Absent,
                Some(bytes) if u64::try_from(bytes.len()) != Ok(size) => NodeObject::OtherSize,
                Some(bytes) => NodeObject::Bytes(bytes.clone().into()),
            })
        })
    }

    fn upload<'a>(
        &'a self,
        _: &'a CheckedAddress,
        grant: String,
        mut body: Pieces,
    ) -> NodeFuture<'a, Upload> {
        Box::pin(async move {
            self.asked().await;
            if self.store.state().unavailable {
                return Err(SILENT);
            }
            if self.full.load(Ordering::SeqCst) {
                return Ok(Upload::NoMore);
            }
            let (key, now) = (GrantKey::from_seed(&GRANT_SEED), self.store.clock());
            let grant = SignedGrant::from_bytes(&unb64(&grant)).unwrap();
            let grant = grant.verify(key.verifying_key(), &node_id(1), now).unwrap();
            if *self.too_much.lock().unwrap() == Some(grant.contents().fields().object) {
                return Ok(Upload::NoMore);
            }
            let mut bytes = Vec::new();
            while let Some(piece) = body.next().await.map_err(|_| NodeCheckError::Hub("cut"))? {
                self.largest.fetch_max(piece.len(), Ordering::SeqCst);
                bytes.extend_from_slice(&piece);
            }
            assert_eq!(ContentId::of(&bytes), grant.contents().fields().object);
            self.took.lock().unwrap().push(bytes.len());
            self.store.put(&bytes);
            Ok(Upload::Stored)
        })
    }

    fn lease<'a>(
        &'a self,
        _: &'a CheckedAddress,
        envelope: Vec<u8>,
    ) -> NodeFuture<'a, LeaseResult> {
        Box::pin(async move {
            self.asked().await;
            Ok(
                match self.store.deliver_lease(envelope, Apply::Always).await {
                    Ok(LeaseAnswer::Acknowledged(bytes)) => {
                        LeaseResult::Acknowledged(LeaseAcknowledgement::from_bytes(&bytes).unwrap())
                    }
                    Ok(LeaseAnswer::Refused(code)) => {
                        LeaseResult::Refused(ProblemCode::new(code).unwrap())
                    }
                    Ok(LeaseAnswer::NotApplied(_)) | Err(_) => return Err(SILENT),
                },
            )
        })
    }
}

/// A directory under the system temp directory, removed on drop.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let name: [u8; 16] = ws_crypto::random_bytes().unwrap_or_else(|err| panic!("{err}"));
        let path = std::env::temp_dir().join(format!("ws-media-test-{}", hex(&name)));
        std::fs::create_dir_all(&path).unwrap_or_else(|err| panic!("{err}"));
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct World {
    site: Site,
    node: Arc<TestNode>,
    provider: TestProvider,
    clock: ManualClock,
    pool: PgPool,
    provider_pool: PgPool,
    backend: FsBackend,
    limits: Limits,
    dir: TempDir,
    gate: Arc<DeliveryGate>,
    /// Whether the hub scans with the real scanner, or accepts everything.
    scanning: bool,
}

const WORLD_LIMITS: Limits = Limits {
    max_stored_bytes: 1_000_000,
    max_uploads: 4,
    lease_term_secs: TERM,
};

impl World {
    async fn new(pool: PgPool) -> Self {
        Self::with_limits(pool, WORLD_LIMITS).await
    }

    async fn with_limits(pool: PgPool, limits: Limits) -> Self {
        Self::open(pool, limits, false).await
    }

    /// A world whose hub scans with the real scanner of the module.
    async fn scanning(pool: PgPool) -> Self {
        Self::open(pool, WORLD_LIMITS, true).await
    }

    async fn open(pool: PgPool, limits: Limits, scanning: bool) -> Self {
        let dir = TempDir::new();
        // The provider's own pool, as in the binary: a registration holds
        // a connection of the hub's pool while the provider takes its own.
        let provider_pool = PgPoolOptions::new()
            .max_connections(2)
            .connect_with((*pool.connect_options()).clone())
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        PgStateStore::new(provider_pool.clone())
            .migrate()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let backend = FsBackend::open(&dir.0)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let clock = ManualClock::new(UnixTime::from_secs(START));
        let gate = Arc::new(DeliveryGate::default());
        let (site, node, provider) = Self::assemble(
            &pool,
            &provider_pool,
            &backend,
            &clock,
            limits,
            &gate,
            scanning,
        )
        .await;
        Self {
            site,
            node,
            provider,
            clock,
            pool,
            provider_pool,
            backend,
            limits,
            dir,
            gate,
            scanning,
        }
    }

    /// A provider on the world's directory and state, recovered, and the
    /// site that uses it.
    async fn assemble(
        pool: &PgPool,
        provider_pool: &PgPool,
        backend: &FsBackend,
        clock: &ManualClock,
        limits: Limits,
        gate: &Arc<DeliveryGate>,
        scanning: bool,
    ) -> (Site, Arc<TestNode>, TestProvider) {
        let grant_key = GrantKey::from_seed(&GRANT_SEED);
        let options = ProviderOptions {
            uploads: UploadPolicy::new()
                .max_stored_bytes(limits.max_stored_bytes)
                .max_concurrent_uploads(limits.max_uploads),
            ..ProviderOptions::default()
        };
        let provider = Provider::with_options(
            PROVIDER,
            backend.clone(),
            PgStateStore::new(provider_pool.clone())
                .renewed_by(PROVIDER, ws_media::renewed_objects)
                .withheld_by(ws_media::withheld)
                .attached_by(ws_media::attached_objects),
            HubKeys::new(grant_key.verifying_key().clone()),
            clock.clone(),
            options,
        )
        .unwrap_or_else(|err| panic!("{err}"));
        provider
            .recover()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let storage = GatedStorage {
            inner: Arc::new(ProviderStorage::new(provider.clone())),
            gate: Arc::clone(gate),
        };
        let hosted = HostedMedia::new(Arc::new(storage), grant_key, BASE_URL, limits)
            .unwrap_or_else(|err| panic!("{err}"));
        let hosted = if scanning { hosted } else { passing(hosted) };
        let site = Site::build_with(
            pool.clone(),
            |media| media,
            Some(hosted),
            Arc::new(FakeStorage::of(node_id(1))),
        )
        .await;
        let node = Arc::new(TestNode::new(Arc::clone(&site.storage)));
        let nodes = Nodes::with_access(hub_root().verifying_key(), node.clone());
        let nodes = nodes.with_uploads().with_patience(PATIENCE);
        (site.with_nodes(nodes), node, provider)
    }

    /// Stops the hub and its provider and starts both again on the same
    /// database and directory. The new provider runs restart recovery
    /// before anything is served.
    async fn restart(self) -> Self {
        let Self {
            site,
            node: _,
            provider,
            clock,
            pool,
            provider_pool,
            backend,
            limits,
            dir,
            gate,
            scanning,
        } = self;
        drop(site);
        tokio::time::timeout(WAIT_LIMIT, provider.close())
            .await
            .unwrap_or_else(|_| panic!("a clone of the provider still lives"));
        let (site, node, provider) = Self::assemble(
            &pool,
            &provider_pool,
            &backend,
            &clock,
            limits,
            &gate,
            scanning,
        )
        .await;
        Self {
            site,
            node,
            provider,
            clock,
            pool,
            provider_pool,
            backend,
            limits,
            dir,
            gate,
            scanning,
        }
    }

    async fn set_clock(&self, at: u64) {
        self.site.set_clock(at).await;
        self.clock.set(UnixTime::from_secs(at));
    }

    /// Asks the hub for a grant as `creator` for `bytes`.
    async fn grant(&self, creator: &Creator, bytes: &[u8]) -> Vec<u8> {
        let id = ContentId::of(bytes);
        let size = u64::try_from(bytes.len()).unwrap_or(0);
        let reply = self.site.grant(creator.account, id, size, 1, 1).await;
        unb64(
            reply.assert_status(StatusCode::OK)["grant"]
                .as_str()
                .unwrap_or_default(),
        )
    }

    /// Uploads `bytes` with `grant`.
    async fn upload_with(&self, grant: &[u8], bytes: &[u8]) -> ContentId {
        let id = ContentId::of(bytes);
        let size = u64::try_from(bytes.len()).unwrap_or(0);
        let mut upload = self
            .provider
            .start_upload(grant, Some(size))
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        for piece in bytes.chunks(1000) {
            upload
                .write(piece)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
        }
        let receipt = upload.finish().await.unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(receipt.content_id, id);
        id
    }

    /// Asks the hub for a grant as `creator` and uploads `bytes` with it.
    async fn upload(&self, creator: &Creator, bytes: &[u8]) -> ContentId {
        let grant = self.grant(creator, bytes).await;
        self.upload_with(&grant, bytes).await
    }

    async fn served(&self, id: ContentId) -> bool {
        match self.provider.open_range(id, None).await {
            Ok(_) => true,
            Err(ProviderError::Refused(Refusal::NotFound)) => false,
            Err(err) => panic!("{err}"),
        }
    }

    async fn sweep(&self) {
        self.provider
            .sweep()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    /// The files of generations in the backend's directory.
    fn stored_files(&self) -> usize {
        std::fs::read_dir(self.dir.0.join("objects"))
            .map(|entries| entries.count())
            .unwrap_or(0)
    }

    async fn usage(&self, account: ws_protocol::AccountId) -> ws_storage::AccountUsage {
        self.provider
            .account_usage(account)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    async fn grant_rows(&self) -> i64 {
        sqlx::query_scalar("SELECT count(*) FROM media.grants")
            .fetch_one(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }
}

/// When nothing but the upload hold keeps an object uploaded at [`START`],
/// it is no longer live.
const HOLD_ENDS: u64 = START + UPLOAD_HOLD_SECS + MAX_CLOCK_SKEW_SECS;

/// The photos of a deleted post: one that nothing else names is served to
/// nobody at once and frees its place, and one that another manifest of the
/// account, a story of it or another account names goes on being served.
#[sqlx::test(migrations = false)]
async fn what_only_a_deleted_post_named_is_served_to_nobody(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let wren = world.site.creator(account(2), 2).await;
    let photos = [2500, 1000, 700, 900].map(|size| object(1, size));
    let [alone, both, told, shared] = &photos;
    for photo in &photos {
        world.upload(&quill, photo).await;
    }
    let ends = START + 86_400;
    let envelope = quill.manifest(&photos.each_ref().map(Vec::as_slice));
    for (creator, envelope) in [
        (&quill, &envelope),
        (&quill, &quill.manifest(&[both])),
        (
            &quill,
            &quill.manifest_with(&[Item::of(told)], START, Some(ends)),
        ),
        (&wren, &wren.manifest(&[shared])),
    ] {
        world
            .site
            .register(creator, envelope)
            .await
            .assert_status(StatusCode::CREATED);
    }
    let files = world.stored_files();
    let manifest = ContentId::of(&envelope);

    // Another post still names the manifest.
    world.site.name_manifest(&manifest, true).await;
    world.site.release(quill.account, &manifest).await;
    assert!(world.served(ContentId::of(alone)).await);

    world.site.name_manifest(&manifest, false).await;
    world.site.release(quill.account, &manifest).await;
    assert!(!world.served(ContentId::of(alone)).await);
    for photo in [both, told, shared] {
        assert!(world.served(ContentId::of(photo)).await);
    }
    assert_eq!(world.usage(quill.account).await.stored_bytes, 1700);
    world.sweep().await;
    assert_eq!(world.stored_files(), files - 1);

    // The story's photo stays no longer than the story.
    world.set_clock(ends + MAX_CLOCK_SKEW_SECS).await;
    assert!(!world.served(ContentId::of(told)).await);
    assert!(world.served(ContentId::of(both)).await);
}

/// What moderators alone need is served to nobody, and the sweep leaves its
/// bytes for as long as they need it. A reversal serves it again. To its
/// account, a manifest that only a case keeps is a deleted one.
/// The bytes served that a metering step reports to its account and in all.
#[derive(Default)]
struct Served(Mutex<(u128, u128)>);

impl UsageSink for Served {
    fn record<'a>(
        &'a self,
        _: &'a mut Transaction<'static, Postgres>,
        report: &'a UsageReport,
    ) -> SinkFuture<'a> {
        let served = UsageKind::ServedBytes;
        let own = report.accounts.iter().filter(|row| row.2 == served);
        let all = report.platform.iter().filter(|row| row.1 == served);
        let sums = (own.map(|row| row.3).sum(), all.map(|row| row.2).sum());
        *self.0.lock().unwrap_or_else(PoisonError::into_inner) = sums;
        Box::pin(async { Ok(()) })
    }
}

#[sqlx::test(migrations = false)]
async fn who_sent_an_attachment_never_learns_that_it_was_read(pool: PgPool) {
    let world = World::new(pool.clone()).await;
    let creator = world.site.creator(account(1), 1).await;
    let group = [0x77; 32];
    sqlx::query("INSERT INTO test_posts.members VALUES ($1, $2)")
        .bind(&group[..])
        .bind(&REQUEST_KEY_ID[..])
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let attach = async |bytes: &[u8]| {
        let id = ContentId::of(bytes).to_text();
        let body = json!({"group_id": hex(&group), "content_id": id, "size": bytes.len()});
        let body = body.to_string().into_bytes();
        let caller = Some(creator.account);
        let reply = world
            .site
            .call_with("POST", "/media/attachments", caller, body);
        reply.await.assert_status(StatusCode::OK);
    };
    // The uploader's app also asks for a grant for a post, so the provider
    // takes either for a photo of one.
    let [before, after, posted] = [(1, 2_000), (2, 2_000), (3, 10)].map(|(n, len)| object(n, len));
    let before_id = world.upload(&creator, &before).await;
    attach(&before).await;
    attach(&after).await;
    let after_id = world.upload(&creator, &after).await;
    let posted_id = world.upload(&creator, &posted).await;
    let sink = Arc::new(Served::default());
    let meter = async || {
        let step = world.provider.meter(sink.clone() as Arc<dyn UsageSink>);
        step.await.unwrap_or_else(|err| panic!("{err}"));
    };
    meter().await;
    for id in [before_id, after_id, posted_id] {
        bytes_of(&world.provider, id).await;
    }
    // An ended one is served until its last lease ends.
    let path = format!("/media/attachments/{}", before_id.to_text());
    let ended = world.site.call("DELETE", &path, Some(creator.account));
    ended.await.assert_status(StatusCode::NO_CONTENT);
    world.set_clock(START + 60).await;
    meter().await;
    let served = *sink.0.lock().unwrap_or_else(PoisonError::into_inner);
    assert_eq!(served, (10, 4_010));
}

#[sqlx::test(migrations = false)]
async fn a_photo_that_moderators_alone_need_is_served_to_nobody_and_stays(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let photo = object(1, 2500);
    let id = world.upload(&quill, &photo).await;
    let envelope = quill.manifest(&[&photo]);
    let manifest = ContentId::of(&envelope);
    world
        .site
        .register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    let need = async |need| {
        world.site.need_manifest(&manifest, need).await;
        world.site.release(quill.account, &manifest).await;
    };
    let kept = async || {
        world.sweep().await;
        let bytes = world.provider.read_unserved(id, 2500).await;
        bytes.unwrap_or_else(|err| panic!("{err}")) == Some(photo.clone())
    };
    need(ManifestUse::Withheld).await;
    // Past the lease that ran when the removal came.
    world.set_clock(START + 2 * TERM).await;
    world.site.renew().await;
    assert!(!world.served(id).await && kept().await);

    need(ManifestUse::Served).await;
    world.site.renew().await;
    assert!(world.served(id).await);

    need(ManifestUse::Kept).await;
    world.set_clock(START + 4 * TERM).await;
    world.site.renew().await;
    assert!(!world.served(id).await && kept().await);
    let seen = async || {
        let read = world.site.read(&manifest.to_text()).await;
        (read.status, world.site.export(quill.account).await)
    };
    let while_kept = seen().await;

    need(ManifestUse::Unused).await;
    assert!(!kept().await);
    assert_eq!(world.stored_files(), 0);
    let envelopes: i64 = sqlx::query_scalar("SELECT count(kept_envelope) FROM media.manifests")
        .fetch_one(&world.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(envelopes, 0);
    assert_eq!(seen().await, while_kept);
}

/// A reversal gives its own photo back without a round of renewals, at the
/// hosted provider and at a node. A photo removed again since, also while the
/// event of that removal is on its way, one that its author deleted and one
/// that never was removed get nothing from it.
#[sqlx::test(migrations = false)]
async fn a_reversal_alone_gives_its_photo_back_at_once(pool: PgPool) {
    use ManifestUse::{Kept, Served, Unused, Withheld};
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let wren = world.site.creator(account(2), 2).await;
    world.connect_node(&wren).await;
    let now = START + 2 * TERM;
    // The last need of the second comes without its event.
    let histories: [&[ManifestUse]; 7] = [
        &[Withheld, Served],
        &[Withheld, Served, Withheld],
        &[Withheld, Served, Withheld],
        &[Withheld, Served, Kept],
        &[Withheld, Served, Unused],
        &[Withheld],
        &[Served],
    ];
    let mut posts = Vec::new();
    for (seed, history) in (1..).zip(histories) {
        let photo = object(seed, 700);
        let id = world.upload(&quill, &photo).await;
        let envelope = quill.manifest(&[&photo]);
        let registered = world.site.register(&quill, &envelope).await;
        registered.assert_status(StatusCode::CREATED);
        let on_node = world.publish_on_node(&wren, seed, None).await;
        posts.push((id, ContentId::of(&envelope), on_node, history));
    }
    // Every lease has ended, so also the untouched one is due by the clock.
    world.set_clock(now).await;
    for (post, (_, hosted, on_node, history)) in posts.iter().enumerate() {
        for (step, need) in history.iter().enumerate() {
            for (account, manifest) in [(quill.account, hosted), (wren.account, on_node)] {
                world.site.need_manifest(manifest, *need).await;
                if (post, step) != (1, 2) {
                    world.site.release(account, manifest).await;
                }
            }
        }
    }

    let report = ws_media::renew_reversed(&world.site.state).await.unwrap();
    assert_eq!((report.renewed, report.failed), (1, 0));
    let at_nodes = ws_media::renew_reversed_at_nodes(&world.site.state);
    at_nodes.await.unwrap();
    for (id, _, on_node, history) in posts {
        let back = history == [Withheld, Served];
        assert_eq!(world.served(id).await, back, "{history:?}");
        let leases = world.site.storage.leases_for(on_node);
        let renewed = leases.last().is_some_and(|lease| lease.0 == now);
        assert_eq!(renewed, back, "{history:?}");
    }
}

/// A reversal serves a story's photo again until the story's expiry and no
/// longer. Its bytes then wait until the stories module says whether a case
/// needs them, and at most two days.
#[sqlx::test(migrations = false)]
async fn a_story_s_photo_outlasts_its_expiry_only_for_a_case(pool: PgPool) {
    const ENDS: u64 = START + 30_000;
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let mut manifests = Vec::new();
    for photo in [object(1, 2500), object(2, 2600)] {
        world.upload(&quill, &photo).await;
        let envelope = quill.manifest_with(&[Item::of(&photo)], START, Some(ENDS));
        let registered = world.site.register(&quill, &envelope).await;
        registered.assert_status(StatusCode::CREATED);
        manifests.push(ContentId::of(&envelope));
    }
    let need = async |need| {
        world.site.need_manifest(&manifests[0], need).await;
        world.site.release(quill.account, &manifests[0]).await;
    };
    let photo = ContentId::of(&object(1, 2500));
    need(ManifestUse::Withheld).await;
    need(ManifestUse::Served).await;
    for (at, served, stored) in [
        (ENDS - 1, true, 2),
        (ENDS + MAX_CLOCK_SKEW_SECS, false, 2),
        (ENDS + 2 * 86_400, false, 1),
    ] {
        world.set_clock(at).await;
        world.site.renew().await;
        world.sweep().await;
        let seen = (world.served(photo).await, world.stored_files());
        assert_eq!(seen, (served, stored), "{at}");
        if !served {
            need(ManifestUse::Kept).await;
        }
    }
}

/// The holds of a deleted manifest end while a new manifest that names the
/// same photo registers: the ending waits, and the new one keeps the photo.
#[sqlx::test(migrations = false)]
async fn a_photo_registered_again_during_the_ending_stays(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let photo = object(1, 2500);
    let id = world.upload(&quill, &photo).await;
    let old = quill.manifest_with(&[Item::of(&photo)], START - 1, None);
    let new = quill.manifest(&[&photo]);
    world
        .site
        .register(&quill, &old)
        .await
        .assert_status(StatusCode::CREATED);
    world
        .site
        .delete(quill.account, &manifest_id(&old))
        .await
        .assert_status(StatusCode::NO_CONTENT);

    world.gate.arm();
    let site = world.site.clone();
    let register = tokio::spawn(async move { site.register_as(account(1), &new).await });
    world.gate.reached().await;
    let site = world.site.clone();
    let ending = tokio::spawn(async move { site.run_outbox().await });
    world.site.wait_for_lock_waiters(1).await;
    assert!(world.gate.release().await.is_ok());
    register
        .await
        .unwrap_or_else(|err| panic!("{err}"))
        .assert_status(StatusCode::CREATED);
    ending.await.unwrap_or_else(|err| panic!("{err}"));
    assert!(world.served(id).await);
}

#[sqlx::test(migrations = false)]
async fn an_object_another_account_still_names_stays(pool: PgPool) {
    let world = World::with_limits(
        pool,
        Limits {
            max_stored_bytes: 5000,
            ..WORLD_LIMITS
        },
    )
    .await;
    let quill = world.site.creator(account(1), 1).await;
    let wren = world.site.creator(account(2), 2).await;
    let bytes = object(1, 2500);
    let id = world.upload(&quill, &bytes).await;
    let first = quill.manifest(&[&bytes]);
    let second = wren.manifest(&[&bytes]);
    world
        .site
        .register(&quill, &first)
        .await
        .assert_status(StatusCode::CREATED);
    world
        .site
        .register(&wren, &second)
        .await
        .assert_status(StatusCode::CREATED);
    // Both accounts' leases keep the bytes, and both pay for them.
    assert_eq!(world.usage(quill.account).await.stored_bytes, 2500);
    assert_eq!(world.usage(wren.account).await.stored_bytes, 2500);
    world
        .site
        .delete(quill.account, &manifest_id(&first))
        .await
        .assert_status(StatusCode::NO_CONTENT);

    // The renewal loop runs while the clock goes on, and the other
    // manifest's leases keep the object past the deleted one's end.
    let mut now = START;
    while now < START + 3 * TERM {
        now += TERM / 4;
        world.set_clock(now).await;
        world.site.renew().await;
        world.sweep().await;
        assert!(world.served(id).await, "at {now}");
    }
    // The deleted manifest's last lease and the upload hold ended: only
    // the other account pays now, and the uploader has its whole quota
    // back.
    assert_eq!(world.usage(quill.account).await.stored_bytes, 0);
    assert_eq!(world.usage(wren.account).await.stored_bytes, 2500);
    let fresh = object(2, 5000);
    let grant = world.grant(&quill, &fresh).await;
    world.upload_with(&grant, &fresh).await;
    assert_eq!(world.usage(quill.account).await.stored_bytes, 5000);
}

#[sqlx::test(migrations = false)]
async fn a_story_keeps_its_objects_no_longer_than_its_expiry_and_the_upload_hold(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let bytes = object(1, 2500);
    let id = world.upload(&quill, &bytes).await;
    let envelope = quill.manifest_with(&[Item::of(&bytes)], START, Some(START + 3600));
    world
        .site
        .register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    // The upload hold outlasts this story's lease, and nothing renews it.
    world.set_clock(HOLD_ENDS - 1).await;
    world.site.renew().await;
    world.sweep().await;
    assert!(world.served(id).await);
    world.set_clock(HOLD_ENDS).await;
    world.site.renew().await;
    world.sweep().await;
    assert!(!world.served(id).await);
}

/// A highlight is a post that names the photo of a story in a manifest of its own
/// (section 17.3 of docs/protocol/storage.md). Once the hub let go of the photo, the app
/// uploads it again.
#[sqlx::test(migrations = false)]
async fn a_running_story_s_photo_takes_a_lasting_manifest_without_an_upload(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let (kept, left) = (object(1, 2500), object(2, 2500));
    let ends = START + 86_400;
    for photo in [&kept, &left] {
        world.upload(&quill, photo).await;
        let story = quill.manifest_with(&[Item::of(photo)], START, Some(ends));
        let story = world.site.register(&quill, &story).await;
        story.assert_status(StatusCode::CREATED);
    }
    // The holds of the uploads are over, and the stories run.
    world.set_clock(HOLD_ENDS).await;
    let highlight = world.site.register(&quill, &quill.manifest(&[&kept])).await;
    highlight.assert_status(StatusCode::CREATED);
    world.pass(ends + MAX_CLOCK_SKEW_SECS).await;
    assert!(world.served(ContentId::of(&kept)).await);
    assert!(!world.served(ContentId::of(&left)).await);
    let late = world.site.register(&quill, &quill.manifest(&[&left])).await;
    late.assert_refused_objects(
        StatusCode::CONFLICT,
        "objects_missing",
        &[ContentId::of(&left)],
    );
}

/// The grant check takes the projected usage from one provider read, as
/// the reservation counts it: a new upload of an object the account's
/// live hold already charges at that size adds nothing, so a repair upload
/// at the limit gets a grant, while a new object over the limit does not.
#[sqlx::test(migrations = false)]
async fn the_grant_check_counts_an_upload_the_account_already_holds_once(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let held = object(1, 1_000_000);
    world.upload(&quill, &held).await;
    world
        .site
        .grant(quill.account, ContentId::of(&held), 1_000_000, 1, 1)
        .await
        .assert_status(StatusCode::OK);
    world
        .site
        .grant(quill.account, ContentId::of(&object(2, 1)), 1, 1, 1)
        .await
        .assert_refused(StatusCode::CONFLICT, "storage_full");
}

/// The hub checks the limits when it signs a grant, against the usage
/// the provider reports then. The provider checks them again when the
/// upload starts, so a grant signed before the account filled up cannot
/// pass the limit.
#[sqlx::test(migrations = false)]
async fn the_provider_enforces_the_limits_the_hub_checks_early(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let late = object(2, 400_001);
    let late_grant = world
        .site
        .grant(quill.account, ContentId::of(&late), 400_001, 1, 1)
        .await;
    let late_grant = unb64(
        late_grant.assert_status(StatusCode::OK)["grant"]
            .as_str()
            .unwrap_or_default(),
    );
    world.upload(&quill, &object(1, 600_000)).await;
    // 600000 + 400000 is the limit; one byte more is refused by the hub
    // now, and by the provider for the grant the hub signed before.
    world
        .site
        .grant(quill.account, ContentId::of(&late), 400_001, 1, 1)
        .await
        .assert_refused(StatusCode::CONFLICT, "storage_full");
    let started = world
        .provider
        .start_upload(&late_grant, Some(400_001))
        .await;
    assert!(
        matches!(started, Err(ProviderError::Refused(Refusal::RateLimited))),
        "{:?}",
        started.err()
    );
    world.upload(&quill, &object(3, 400_000)).await;
}

/// The hub misses the end of a lease, with a restart or without, by a
/// second less than the clock skew or by weeks, and also after the operator
/// lowered the byte limit below what the account stores.
#[sqlx::test(migrations = false)]
async fn a_late_renewal_finds_the_photo_and_until_then_nobody_is_served_it(pool: PgPool) {
    let mut world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let bytes = object(1, 2500);
    let id = world.upload(&quill, &bytes).await;
    let envelope = quill.manifest(&[&bytes]);
    let manifest = manifest_id(&envelope);
    world
        .site
        .register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    // Another account publishes the same photo, so one of the two renewals
    // finds the object live again and not yet charged to its account.
    let wren = world.site.creator(account(2), 2).await;
    world.upload(&wren, &bytes).await;
    let theirs = wren.manifest(&[&bytes]);
    world
        .site
        .register(&wren, &theirs)
        .await
        .assert_status(StatusCode::CREATED);
    for envelope in [&envelope, &theirs] {
        let posted = ContentId::of(envelope);
        world.site.name_manifest(&posted, true).await;
    }
    let mut ends = START + TERM;
    for (case, late, restart, max_stored_bytes) in [
        ("within the skew", 299, true, 1_000_000),
        ("after a restart", 300, true, 1_000_000),
        ("while it runs", 40 * 86_400, false, 1_000_000),
        ("over a lowered limit", 300, true, 1000),
    ] {
        let now = ends + late;
        world.set_clock(now).await;
        world.limits.max_stored_bytes = max_stored_bytes;
        if restart {
            world = world.restart().await;
        }
        world.sweep().await;
        assert_eq!(world.served(id).await, late < 300, "{case}");
        assert_eq!(world.stored_files(), 1, "{case}");

        let report = world.site.renew().await;
        assert_eq!((report.renewed, report.incomplete), (2, 0), "{case}");
        assert!(world.served(id).await, "{case}");
        assert_eq!(world.usage(quill.account).await.stored_bytes, 2500);
        assert_eq!(world.usage(wren.account).await.stored_bytes, 2500);
        let view = world.site.read(&manifest).await;
        assert_eq!(
            view.assert_status(StatusCode::OK)["objects"][0]["locations"][0]["base_url"],
            BASE_URL
        );
        ends = now + TERM;
    }
}

/// The provider clock jumps ahead by weeks and never comes back, so it
/// refuses every lease the hub signs until the hub's clock is there too.
/// Such a photo waits, and a deletion by its owner still ends the wait.
#[sqlx::test(migrations = false)]
async fn photos_wait_while_renewals_fail_unless_their_owner_deletes_them(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let mut photos = Vec::new();
    for seed in [1, 2] {
        let bytes = object(seed, 2500);
        let id = world.upload(&quill, &bytes).await;
        let envelope = quill.manifest(&[&bytes]);
        world
            .site
            .register(&quill, &envelope)
            .await
            .assert_status(StatusCode::CREATED);
        photos.push((id, manifest_id(&envelope)));
    }
    let jumped = START + 60 * 86_400;
    world.clock.set(UnixTime::from_secs(jumped));
    world.sweep().await;
    world.set_clock(START + TERM).await;
    let report = world.site.renew().await;
    assert_eq!((report.renewed, report.failed), (0, 2));
    world.sweep().await;
    assert_eq!(world.stored_files(), 2);
    assert!(!world.served(photos[0].0).await);
    // A lease at another provider keeps no copy here.
    let elsewhere = ws_protocol::ProviderId::from_bytes([1; 32]);
    let mut conn = world.pool.acquire().await.unwrap_or_else(|e| panic!("{e}"));
    let clock = UnixTime::from_secs(START);
    let kept = ws_media::renewed_objects(&mut conn, elsewhere, clock, &[photos[0].0]).await;
    assert_eq!(kept.unwrap_or_else(|e| panic!("{e}")), []);

    world
        .site
        .delete(quill.account, &photos[1].1)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    world.sweep().await;
    assert_eq!(world.stored_files(), 1);

    world.set_clock(jumped).await;
    let report = world.site.renew().await;
    assert_eq!((report.renewed, report.failed), (1, 0));
    assert!(world.served(photos[0].0).await);
    assert!(!world.served(photos[1].0).await);
}

/// A picture on a list of known pictures is downloaded by nobody, while the hub
/// itself still has it: the same picture uploaded again is no missing object,
/// which would tell its author.
#[sqlx::test(migrations = false)]
async fn a_withheld_picture_is_served_to_nobody_and_still_registered(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let bytes = object(1, 2500);
    let id = world.upload(&quill, &bytes).await;
    let publish = async |created_at| {
        let envelope = quill.manifest_with(&[Item::of(&bytes)], created_at, None);
        let reply = world.site.register(&quill, &envelope).await;
        reply.assert_status(StatusCode::CREATED);
    };
    publish(START).await;
    assert!(world.served(id).await);
    let matched = "INSERT INTO media.known_images (content_id, state, list, category, exact)
                   VALUES ($1, 'match', 'test list', 'test', true)";
    let matched = sqlx::query(matched).bind(id.to_bytes().to_vec());
    matched.execute(&world.pool).await.unwrap();
    assert!(!world.served(id).await);
    publish(START - 1).await;
    let refuted = "UPDATE media.known_images SET state = 'refuted'";
    sqlx::query(refuted).execute(&world.pool).await.unwrap();
    assert!(world.served(id).await);
}

/// Deletion stops renewal. A hub and provider that are down when the
/// retention ends keep the bytes on disk; the restart's recovery removes
/// them before the provider serves anything.
#[sqlx::test(migrations = false)]
async fn a_restart_after_the_retention_deadline_removes_the_bytes_before_serving(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let bytes = object(1, 2500);
    let id = world.upload(&quill, &bytes).await;
    let envelope = quill.manifest(&[&bytes]);
    let manifest = manifest_id(&envelope);
    world
        .site
        .register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    world
        .site
        .delete(quill.account, &manifest)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    // Down from now on: no renewal, no sweep.
    world.set_clock(START + TERM + MAX_CLOCK_SKEW_SECS).await;
    assert_eq!(world.stored_files(), 1);
    let world = world.restart().await;
    assert_eq!(world.stored_files(), 0);
    assert!(!world.served(id).await);
}

/// Grant issuance is not upload admission: two grants for one account
/// with room for one upload at a time are both issued, and the provider
/// admits one upload at a time. The second grant stays usable.
#[sqlx::test(migrations = false)]
async fn grants_issued_at_once_compete_at_upload_admission(pool: PgPool) {
    let world = World::with_limits(
        pool,
        Limits {
            max_uploads: 1,
            ..WORLD_LIMITS
        },
    )
    .await;
    let quill = world.site.creator(account(1), 1).await;
    let (a, b) = (object(1, 2500), object(2, 2500));
    let (grant_a, grant_b) = tokio::join!(world.grant(&quill, &a), world.grant(&quill, &b));
    let mut first = world
        .provider
        .start_upload(&grant_a, Some(2500))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let refused = world.provider.start_upload(&grant_b, Some(2500)).await;
    assert!(
        matches!(refused, Err(ProviderError::Refused(Refusal::RateLimited))),
        "{:?}",
        refused.err()
    );
    first.write(&a).await.unwrap_or_else(|err| panic!("{err}"));
    first.finish().await.unwrap_or_else(|err| panic!("{err}"));
    world.upload_with(&grant_b, &b).await;
}

/// The rows of expired grants are reclaimed by the renewal loop; a grant
/// still in its validity window keeps its row and stays usable. A row
/// stays one clock skew longer than the grant's validity, for a provider
/// whose clock lags the hub's, so that an account deletion still finds
/// every grant a provider may accept.
#[sqlx::test(migrations = false)]
async fn expired_grants_are_reclaimed_and_open_ones_stay_usable(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let (a, b) = (object(1, 2500), object(2, 2500));
    let lifetime = ws_media::grant_lifetime(2500);
    let grant_a = world.grant(&quill, &a).await;
    world.set_clock(START + 600).await;
    let grant_b = world.grant(&quill, &b).await;
    assert_eq!(world.grant_rows().await, 2);

    // At the end of grant A's validity the provider refuses it, and its
    // row stays for one more skew.
    let a_ends = START + lifetime + MAX_CLOCK_SKEW_SECS;
    world.set_clock(a_ends).await;
    let expired = world.provider.start_upload(&grant_a, Some(2500)).await;
    assert!(expired.is_err());
    let a_goes = a_ends + MAX_CLOCK_SKEW_SECS;
    world.set_clock(a_goes - 1).await;
    assert_eq!(world.site.renew().await.grants_reclaimed, 0);
    world.set_clock(a_goes).await;
    assert_eq!(world.site.renew().await.grants_reclaimed, 1);
    assert_eq!(world.grant_rows().await, 1);
    // Grant B still works.
    world.upload_with(&grant_b, &b).await;
    world
        .set_clock(START + 600 + lifetime + 2 * MAX_CLOCK_SKEW_SECS)
        .await;
    assert_eq!(world.site.renew().await.grants_reclaimed, 1);
    assert_eq!(world.grant_rows().await, 0);
}

/// The bytes the provider serves for `id`.
async fn bytes_of(provider: &TestProvider, id: ContentId) -> Vec<u8> {
    let mut download = provider
        .open(id, None)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let mut out = Vec::new();
    while let Some(chunk) = download
        .next_chunk()
        .await
        .unwrap_or_else(|err| panic!("{err}"))
    {
        out.extend_from_slice(&chunk);
    }
    out
}

/// A manifest of two objects whose provider loses the file of one. The
/// renewal finds it absent, so the hub marks it lost and names no location
/// for it, while the other keeps its location. After the creator uploads a
/// missing object under a new grant, renewal restores its location once
/// the provider confirms that the replacement bytes are available.
#[sqlx::test(migrations = false)]
async fn a_missing_file_is_repaired_by_a_new_upload(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let first = object(1, 2500);
    let second = object(2, 1800);
    let first_id = world.upload(&quill, &first).await;
    let first_file = std::fs::read_dir(world.dir.0.join("objects"))
        .unwrap_or_else(|err| panic!("{err}"))
        .map(|entry| entry.unwrap_or_else(|err| panic!("{err}")).path())
        .next()
        .unwrap_or_else(|| panic!("no file"));
    let second_id = world.upload(&quill, &second).await;
    let envelope = quill.manifest(&[&first, &second]);
    let manifest = manifest_id(&envelope);
    world
        .site
        .register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);

    // The file of the first object goes missing.
    std::fs::remove_file(&first_file).unwrap_or_else(|err| panic!("{err}"));
    let due = START + TERM - TERM / 2 - ws_media::RENEW_MARGIN_SECS;
    world.set_clock(due).await;
    let report = world.site.renew().await;
    assert_eq!((report.renewed, report.incomplete), (0, 1));
    assert_eq!(world.site.lost(&manifest).await, vec![first_id]);
    let view = world.site.read(&manifest).await;
    let objects = &view.assert_status(StatusCode::OK)["objects"];
    assert_eq!(objects[0]["lost"], true);
    assert_eq!(objects[0]["locations"], serde_json::json!([]));
    assert_eq!(objects[1]["lost"], false);
    assert_eq!(objects[1]["locations"][0]["base_url"], BASE_URL);
    assert!(!world.served(first_id).await);

    // The creator uploads it again under a new grant. The provider
    // attaches the replacement, and the next renewal confirms it.
    world.upload(&quill, &first).await;
    world.set_clock(due + ws_media::RENEW_RETRY_MIN_SECS).await;
    let report = world.site.renew().await;
    assert_eq!((report.renewed, report.incomplete), (1, 0));
    assert!(world.site.lost(&manifest).await.is_empty());
    let view = world.site.read(&manifest).await;
    let objects = &view.assert_status(StatusCode::OK)["objects"];
    for object_view in objects.as_array().unwrap_or_else(|| panic!("no objects")) {
        assert_eq!(object_view["lost"], false);
        assert_eq!(object_view["unconfirmed"], false);
        assert_eq!(object_view["locations"][0]["base_url"], BASE_URL);
    }
    assert_eq!(bytes_of(&world.provider, first_id).await, first);
    assert_eq!(bytes_of(&world.provider, second_id).await, second);
}

/// The provider admits a new account hold only if it fits within the
/// account's byte limit. A manifest whose lease would charge the account
/// for another account's object over its limit gets `storage_full`, and
/// the account is charged nothing more.
#[sqlx::test(migrations = false)]
async fn a_lease_over_the_byte_limit_refuses_the_registration(pool: PgPool) {
    let world = World::with_limits(
        pool,
        Limits {
            max_stored_bytes: 3000,
            ..WORLD_LIMITS
        },
    )
    .await;
    let quill = world.site.creator(account(1), 1).await;
    let wren = world.site.creator(account(2), 2).await;
    let own = object(1, 2500);
    world.upload(&quill, &own).await;
    let foreign = object(2, 2500);
    world.upload(&wren, &foreign).await;

    let envelope = quill.manifest(&[&foreign]);
    world
        .site
        .register(&quill, &envelope)
        .await
        .assert_refused(StatusCode::CONFLICT, "storage_full");
    assert_eq!(world.site.rows().await, 0);
    assert_eq!(world.usage(quill.account).await.stored_bytes, 2500);

    // A manifest of its own object fits: the upload hold charges it once.
    let envelope = quill.manifest(&[&own]);
    world
        .site
        .register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    assert_eq!(world.usage(quill.account).await.stored_bytes, 2500);
}

/// The path of a loss at the exact byte limit: a grant, an upload, a
/// registration, the loss of the file, and a grant for the replacement.
/// The account's hold still charges the lost object's size, so the hub's
/// check adds nothing for the replacement and signs the grant, and the
/// provider admits the upload against that hold.
#[sqlx::test(migrations = false)]
async fn a_replacement_grant_at_the_exact_limit_is_signed(pool: PgPool) {
    let world = World::with_limits(
        pool,
        Limits {
            max_stored_bytes: 2500,
            ..WORLD_LIMITS
        },
    )
    .await;
    let quill = world.site.creator(account(1), 1).await;
    let bytes = object(1, 2500);
    let id = world.upload(&quill, &bytes).await;
    let envelope = quill.manifest(&[&bytes]);
    let manifest = manifest_id(&envelope);
    world
        .site
        .register(&quill, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    assert_eq!(world.usage(quill.account).await.stored_bytes, 2500);

    for entry in std::fs::read_dir(world.dir.0.join("objects")).unwrap_or_else(|e| panic!("{e}")) {
        std::fs::remove_file(entry.unwrap_or_else(|e| panic!("{e}")).path())
            .unwrap_or_else(|e| panic!("{e}"));
    }
    let due = START + TERM - TERM / 2 - ws_media::RENEW_MARGIN_SECS;
    world.set_clock(due).await;
    assert_eq!(world.site.renew().await.incomplete, 1);
    assert_eq!(world.site.lost(&manifest).await, vec![id]);
    assert_eq!(world.usage(quill.account).await.stored_bytes, 2500);

    // A different object of one byte is over the limit.
    world
        .site
        .grant(quill.account, ContentId::of(&object(2, 1)), 1, 1, 1)
        .await
        .assert_refused(StatusCode::CONFLICT, "storage_full");
    // The replacement is not.
    world.upload(&quill, &bytes).await;
    assert_eq!(world.usage(quill.account).await.stored_bytes, 2500);
    world.set_clock(due + ws_media::RENEW_RETRY_MIN_SECS).await;
    assert_eq!(world.site.renew().await.renewed, 1);
    assert!(world.site.lost(&manifest).await.is_empty());
    assert_eq!(bytes_of(&world.provider, id).await, bytes);
}

/// A registration whose lease names an object the provider lost after the
/// hub verified it: the provider applies the lease only if every object is
/// present, so the refused registration charges the account nothing, not
/// even for the present object.
#[sqlx::test(migrations = false)]
async fn a_registration_refused_for_a_missing_object_charges_nothing(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let wren = world.site.creator(account(2), 2).await;
    let present = object(1, 2500);
    let lost = object(2, 1800);
    world.upload(&wren, &present).await;
    let files_before = world.stored_files();
    let lost_id = world.upload(&wren, &lost).await;
    assert_eq!(world.stored_files(), files_before + 1);
    // Wren's manifest records both objects as verified.
    world
        .site
        .register(&wren, &wren.manifest(&[&present, &lost]))
        .await
        .assert_status(StatusCode::CREATED);
    let generation: Vec<u8> =
        sqlx::query_scalar("SELECT generation FROM storage.objects WHERE content_id = $1")
            .bind(&lost_id.to_bytes()[..])
            .fetch_one(&world.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    let name = ws_storage::GenerationId::from_slice(&generation)
        .unwrap_or_else(|err| panic!("{err}"))
        .to_text();
    std::fs::remove_file(world.dir.0.join("objects").join(name))
        .unwrap_or_else(|err| panic!("{err}"));

    let envelope = quill.manifest(&[&present, &lost]);
    world
        .site
        .register(&quill, &envelope)
        .await
        .assert_refused_objects(StatusCode::CONFLICT, "objects_missing", &[lost_id]);
    assert_eq!(world.site.rows().await, 1);
    assert_eq!(world.usage(quill.account).await.stored_bytes, 0);
}

/// The orphan-hold policy: the provider applied the registration's lease
/// and the hub failed to record the registration. The hub keeps no record
/// of the lease and never renews it, and the holds stay chargeable through
/// the lease's deadline plus the clock skew, then the provider releases
/// them.
#[sqlx::test(migrations = false)]
async fn holds_of_a_lease_the_hub_failed_to_record_end_with_the_lease(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let wren = world.site.creator(account(2), 2).await;
    let bytes = object(1, 2500);
    world.upload(&wren, &bytes).await;
    // Recording a lease fails, as a database failure after the delivery.
    sqlx::query(
        "CREATE FUNCTION media.test_refuse() RETURNS trigger LANGUAGE plpgsql AS
         $$ BEGIN RAISE EXCEPTION 'refused by the test'; END $$",
    )
    .execute(&world.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    sqlx::query(
        "CREATE TRIGGER test_refuse BEFORE INSERT ON media.leases
         FOR EACH ROW EXECUTE FUNCTION media.test_refuse()",
    )
    .execute(&world.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));

    let envelope = quill.manifest(&[&bytes]);
    let reply = world.site.register(&quill, &envelope).await;
    assert!(reply.status.is_server_error(), "{}", reply.status);
    assert_eq!(world.site.rows().await, 0);
    assert_eq!(world.usage(quill.account).await.stored_bytes, 2500);

    let end = START + TERM + MAX_CLOCK_SKEW_SECS;
    world.set_clock(end - 1).await;
    let report = world.site.renew().await;
    assert_eq!(
        (report.renewed, report.incomplete, report.failed),
        (0, 0, 0)
    );
    assert_eq!(world.usage(quill.account).await.stored_bytes, 2500);
    world.set_clock(end).await;
    world.sweep().await;
    assert_eq!(world.usage(quill.account).await.stored_bytes, 0);
}

/// The rows of the media tables that name `account`.
async fn media_rows(world: &World, account: ws_protocol::AccountId) -> i64 {
    sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM media.manifests WHERE account = $1)
              + (SELECT count(*) FROM media.grants WHERE account = $1)
              + (SELECT count(*) FROM media.leases l JOIN media.manifests m
                   ON m.manifest_id = l.manifest_id WHERE m.account = $1)",
    )
    .bind(&account.as_bytes()[..])
    .fetch_one(&world.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"))
}

/// The rows of the provider's state that name `account`.
async fn provider_rows(world: &World, account: ws_protocol::AccountId) -> i64 {
    sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM storage.account_holds WHERE account = $1)
              + (SELECT count(*) FROM storage.objects WHERE account = $1)
              + (SELECT count(*) FROM storage.grant_records WHERE account = $1)",
    )
    .bind(&account.as_bytes()[..])
    .fetch_one(&world.provider_pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"))
}

#[sqlx::test(migrations = false)]
async fn a_deleted_accounts_media_leaves_and_another_accounts_copy_stays(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let wren = world.site.creator(account(2), 2).await;
    let only = object(1, 2000);
    let shared = object(2, 3000);
    let only_id = world.upload(&quill, &only).await;
    let shared_id = world.upload(&quill, &shared).await;
    let first = quill.manifest(&[&only, &shared]);
    world
        .site
        .register(&quill, &first)
        .await
        .assert_status(StatusCode::CREATED);
    let second = wren.manifest(&[&shared]);
    world
        .site
        .register(&wren, &second)
        .await
        .assert_status(StatusCode::CREATED);
    // A grant the account holds and has not used yet.
    let unused = object(3, 1000);
    let open_grant = world.grant(&quill, &unused).await;
    assert_eq!(world.usage(quill.account).await.stored_bytes, 5000);
    assert_eq!(world.usage(wren.account).await.stored_bytes, 3000);
    let files = world.stored_files();

    world.site.delete_account(quill.account).await;
    // The account's standing refuses every write before the erasure ran.
    world
        .site
        .grant(quill.account, ContentId::of(&unused), 1000, 1, 1)
        .await
        .assert_refused(StatusCode::GONE, "account_deleted");
    world
        .site
        .delete(quill.account, &manifest_id(&first))
        .await
        .assert_refused(StatusCode::GONE, "account_deleted");
    world.site.run_outbox().await;
    assert!(!world.site.erasure_pending(quill.account).await);

    // No row of the hub or of the provider names the account, and its
    // usage is zero.
    assert_eq!(media_rows(&world, quill.account).await, 0);
    assert_eq!(provider_rows(&world, quill.account).await, 0);
    let usage = world.usage(quill.account).await;
    assert_eq!((usage.stored_bytes, usage.uploads), (0, 0));
    // Its object is no longer served, at once; the other account's lease
    // keeps the shared one served and charged.
    assert!(!world.served(only_id).await);
    assert!(world.served(shared_id).await);
    assert_eq!(world.usage(wren.account).await.stored_bytes, 3000);
    // The grant it still held lets nothing through.
    let size = u64::try_from(unused.len()).unwrap_or(0);
    match world.provider.start_upload(&open_grant, Some(size)).await {
        Err(ProviderError::Refused(Refusal::AccountNotServed)) => {}
        Err(err) => panic!("{err}"),
        Ok(_) => panic!("the grant of a deleted account started an upload"),
    }
    // The sweep removes the bytes of its object, and only those.
    world.sweep().await;
    assert_eq!(world.stored_files(), files - 1);
    assert!(world.served(shared_id).await);
    // The renewal goes on for the other account's manifest.
    world.set_clock(START + TERM).await;
    world.site.renew().await;
    world.sweep().await;
    assert!(world.served(shared_id).await);
}

#[sqlx::test(migrations = false)]
async fn an_erasure_with_hosted_storage_off_still_completes(pool: PgPool) {
    let site = Site::without_storage(pool).await;
    let quill = site.creator(account(1), 1).await;
    // A grant row left from a time when hosted storage was on. The
    // provider's state was never created in this database.
    sqlx::query(
        "INSERT INTO media.grants (grant_id, account, device_key_id, provider_id,
             content_id, size, media_type, issued_at, expires_at)
         VALUES ($1, $2, $3, $4, $5, 10, 1, $6, $7)",
    )
    .bind(&[7u8; 16][..])
    .bind(&quill.account.as_bytes()[..])
    .bind(&quill.key_id().as_bytes()[..])
    .bind(&PROVIDER.as_bytes()[..])
    .bind(&ContentId::of(b"left").to_bytes()[..])
    .bind(i64::try_from(START).unwrap_or(i64::MAX))
    .bind(i64::try_from(START + 600).unwrap_or(i64::MAX))
    .execute(&site.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    site.delete_account(quill.account).await;
    site.run_outbox().await;
    assert!(!site.erasure_pending(quill.account).await);
    let left: i64 = sqlx::query_scalar("SELECT count(*) FROM media.grants")
        .fetch_one(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(left, 0);
}

/// Puts `moderation.post_removed` for `post` into the outbox, as the
/// moderation module does for a removal.
async fn removal(world: &World, post: ContentId, delist_media: bool) {
    let event = ws_core::PostRemoved {
        case_id: hex(&[9; 16]),
        post_id: post.to_text(),
        account: Some(id(account(1))),
        delist_media,
    };
    let mut tx = world
        .pool
        .begin()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    ws_core::publish(&mut tx, &event)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
}

/// A removal that delists the post's media takes every object of the
/// post's manifest off the provider at once, whatever its leases, also
/// from another account's manifest, whose reader is told; the hub then
/// grants those bytes to nobody. A removal without the choice, a post
/// without media and a second delivery change nothing.
#[sqlx::test(migrations = false)]
async fn a_removal_that_delists_takes_the_bytes_off_every_manifest(pool: PgPool) {
    let world = World::new(pool).await;
    let (quill, other) = (
        world.site.creator(account(1), 1).await,
        world.site.creator(account(2), 2).await,
    );
    let (photo, unrelated) = (object(1, 2500), object(2, 2600));
    let photo_id = world.upload(&quill, &photo).await;
    let unrelated_id = world.upload(&other, &unrelated).await;
    world.upload(&other, &photo).await;
    let envelope = quill.manifest(&[&photo]);
    let theirs = other.manifest(&[&photo, &unrelated]);
    for (creator, envelope) in [(&quill, &envelope), (&other, &theirs)] {
        world
            .site
            .register(creator, envelope)
            .await
            .assert_status(StatusCode::CREATED);
    }
    let post = world
        .site
        .post_naming(b"a post", &ContentId::of(&envelope))
        .await;

    removal(&world, post, false).await;
    removal(&world, ContentId::of(b"a post without media"), true).await;
    world.site.run_outbox().await;
    assert!(world.served(photo_id).await);

    removal(&world, post, true).await;
    removal(&world, post, true).await;
    world.site.run_outbox().await;
    // The dispatcher retries a failed delivery later, so look for one.
    let open: i64 =
        sqlx::query_scalar("SELECT count(*) FROM ws_core.deliveries WHERE status <> 'done'")
            .fetch_one(&world.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(open, 0);
    assert!(!world.served(photo_id).await);
    assert!(world.served(unrelated_id).await);
    let read = world.site.read(&manifest_id(&theirs)).await;
    let objects = &read.assert_status(StatusCode::OK)["objects"];
    assert_eq!(
        [
            (&objects[0]["delisted"], &objects[0]["locations"][0]),
            (
                &objects[1]["delisted"],
                &objects[1]["locations"][0]["base_url"]
            ),
        ],
        [
            (&json!(true), &Value::Null),
            (&json!(false), &json!(BASE_URL))
        ]
    );
    let size = u64::try_from(photo.len()).unwrap_or(0);
    world
        .site
        .grant(other.account, photo_id, size, 1, 1)
        .await
        .assert_refused(StatusCode::FORBIDDEN, "delisted");
}

/// Two decisions that list the media of two posts sharing an object, at
/// once, both end: the second waits for the first's entry of the shared
/// object, then finds it and goes on. Every object of both posts is then
/// listed, and the hub grants them to nobody.
#[sqlx::test(migrations = false)]
async fn two_decisions_that_list_a_shared_object_at_once_both_end(pool: PgPool) {
    use ws_core::MediaDelisting;
    let world = World::new(pool).await;
    let (quill, other) = (
        world.site.creator(account(1), 1).await,
        world.site.creator(account(2), 2).await,
    );
    let (photo, unrelated) = (object(1, 2500), object(2, 2600));
    let photo_id = world.upload(&quill, &photo).await;
    let unrelated_id = world.upload(&other, &unrelated).await;
    world.upload(&other, &photo).await;
    let (mine, theirs) = (
        quill.manifest(&[&photo]),
        other.manifest(&[&unrelated, &photo]),
    );
    for (creator, envelope) in [(&quill, &mine), (&other, &theirs)] {
        world
            .site
            .register(creator, envelope)
            .await
            .assert_status(StatusCode::CREATED);
    }
    let first_post = world.site.post_naming(b"one", &ContentId::of(&mine)).await;
    let second_post = world
        .site
        .post_naming(b"two", &ContentId::of(&theirs))
        .await;

    let mut first = world.pool.begin().await.unwrap_or_else(|e| panic!("{e}"));
    Delister(TestPosts)
        .delist_media(&mut first, &first_post)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let second = {
        let pool = world.pool.clone();
        tokio::spawn(async move {
            let mut tx = pool.begin().await?;
            Delister(TestPosts)
                .delist_media(&mut tx, &second_post)
                .await
                .map_err(|e| sqlx::Error::Protocol(e.to_string()))?;
            tx.commit().await
        })
    };
    world.site.wait_for_lock_waiters(1).await;
    first.commit().await.unwrap_or_else(|e| panic!("{e}"));
    let ended = second.await.unwrap_or_else(|e| panic!("{e}"));
    assert!(ended.is_ok(), "{ended:?}");
    for (id, bytes) in [(photo_id, &photo), (unrelated_id, &unrelated)] {
        let size = u64::try_from(bytes.len()).unwrap_or(0);
        world
            .site
            .grant(quill.account, id, size, 1, 1)
            .await
            .assert_refused(StatusCode::FORBIDDEN, "delisted");
    }
}

/// Registers `envelope` as `creator` with the next lease delivery held at
/// the world's gate, and drops the registration once the delivery waits
/// there, as the hub drops a request whose stream was reset: the hub's
/// transaction rolls back and lets go of the account's standing, while
/// the delivery goes on.
async fn drop_registration_at_delivery(world: &World, creator: &Creator, envelope: &[u8]) {
    world.gate.arm();
    let register = {
        let site = world.site.clone();
        let account = creator.account;
        let envelope = envelope.to_vec();
        tokio::spawn(async move { site.register_as(account, &envelope).await })
    };
    world.gate.reached().await;
    register.abort();
    assert!(
        register
            .await
            .err()
            .is_some_and(|err: tokio::task::JoinError| err.is_cancelled())
    );
}

/// A registration signs its lease and is dropped before the delivery
/// reaches the provider. The account is deleted and erased; then the
/// lease arrives. The provider refuses it with `account_not_served`, and
/// no hold names the account, also on an object another account keeps
/// present, which a conditional lease would otherwise hold.
#[sqlx::test(migrations = false)]
async fn a_dropped_registrations_lease_after_the_erasure_leaves_nothing(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let wren = world.site.creator(account(2), 2).await;
    let shared = object(1, 2000);
    let shared_id = world.upload(&wren, &shared).await;
    world
        .site
        .register(&wren, &wren.manifest(&[&shared]))
        .await
        .assert_status(StatusCode::CREATED);
    let theirs = world.usage(wren.account).await;

    drop_registration_at_delivery(&world, &quill, &quill.manifest(&[&shared])).await;
    world.site.delete_account(quill.account).await;
    world.site.run_outbox().await;
    assert!(!world.site.erasure_pending(quill.account).await);

    assert_eq!(
        world.gate.release().await,
        Ok(LeaseAnswer::Refused("account_not_served"))
    );
    assert_eq!(provider_rows(&world, quill.account).await, 0);
    assert_eq!(media_rows(&world, quill.account).await, 0);
    let usage = world.usage(quill.account).await;
    assert_eq!((usage.stored_bytes, usage.uploads), (0, 0));
    assert_eq!(world.usage(wren.account).await, theirs);
    assert!(world.served(shared_id).await);
}

/// A renewal signs its lease and is dropped before the delivery reaches
/// the provider, as at a shutdown. The account is deleted and erased;
/// then the lease arrives, is refused, and leaves no hold, so the object
/// that only the account kept stays unserved.
#[sqlx::test(migrations = false)]
async fn a_dropped_renewals_lease_after_the_erasure_leaves_nothing(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let only = object(1, 2000);
    let only_id = world.upload(&quill, &only).await;
    world
        .site
        .register(&quill, &quill.manifest(&[&only]))
        .await
        .assert_status(StatusCode::CREATED);
    world.set_clock(START + TERM / 2).await;

    world.gate.arm();
    let renew = {
        let site = world.site.clone();
        tokio::spawn(async move { site.renew().await })
    };
    world.gate.reached().await;
    renew.abort();
    assert!(renew.await.err().is_some_and(|err| err.is_cancelled()));
    world.site.delete_account(quill.account).await;
    world.site.run_outbox().await;
    assert!(!world.site.erasure_pending(quill.account).await);
    assert!(!world.served(only_id).await);

    assert_eq!(
        world.gate.release().await,
        Ok(LeaseAnswer::Refused("account_not_served"))
    );
    assert_eq!(provider_rows(&world, quill.account).await, 0);
    assert_eq!(media_rows(&world, quill.account).await, 0);
    assert!(!world.served(only_id).await);
    world.sweep().await;
    assert!(!world.served(only_id).await);
}

/// How the module treats `account_not_served` for a lease: the account
/// was ended at the hosted provider. Here the provider ends it while the
/// hub still keeps its rows, which no real erasure does, to reach both
/// paths. A renewal stops the lease, without a failure to retry and
/// without marking an object lost; a registration is refused with
/// `account_deleted`, not `objects_missing`.
#[sqlx::test(migrations = false)]
async fn a_lease_refused_for_an_ended_account_stops_without_a_loss(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let wren = world.site.creator(account(2), 2).await;
    let only = object(1, 2000);
    world.upload(&quill, &only).await;
    let manifest = quill.manifest(&[&only]);
    world
        .site
        .register(&quill, &manifest)
        .await
        .assert_status(StatusCode::CREATED);
    // An object another account keeps served, for the registration below.
    let shared = object(2, 1000);
    world.upload(&wren, &shared).await;
    world
        .site
        .register(&wren, &wren.manifest(&[&shared]))
        .await
        .assert_status(StatusCode::CREATED);
    ws_storage::end_account(&world.provider_pool, quill.account, &[])
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    world.set_clock(START + TERM / 2).await;
    let report = world.site.renew().await;
    assert_eq!((report.stopped, report.failed), (1, 0), "{report:?}");
    let (renew, lost): (bool, i64) = sqlx::query_as(
        "SELECT l.renew, (SELECT count(*) FROM media.manifest_objects o
                          WHERE o.manifest_id = l.manifest_id AND o.lost_at IS NOT NULL)
         FROM media.leases l JOIN media.manifests m USING (manifest_id)
         WHERE m.account = $1",
    )
    .bind(quill.account.as_bytes().as_slice())
    .fetch_one(&world.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!((renew, lost), (false, 0));
    // A later pass does not try the stopped lease again.
    world.set_clock(START + TERM).await;
    let later = world.site.renew().await;
    assert_eq!((later.stopped, later.failed), (0, 0), "{later:?}");

    world
        .site
        .register(&quill, &quill.manifest(&[&shared]))
        .await
        .assert_refused(StatusCode::GONE, "account_deleted");
}

// Scanning, step 3 of the publish gate, with the real scanner.

/// An entry for `bytes` of `media_type` and `role`, with no location.
fn image(bytes: &[u8], media_type: MediaType, role: ObjectRole) -> Item {
    Item {
        media_type,
        role,
        ..Item::of(bytes)
    }
}

/// How many verdicts the hub keeps, and how many of them refuse.
async fn verdicts(pool: &PgPool) -> (i64, i64) {
    sqlx::query_as(
        "SELECT count(*), count(*) FILTER (WHERE verdict <> 'accepted')
         FROM media.scanned_objects",
    )
    .fetch_one(pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"))
}

#[sqlx::test(migrations = false)]
async fn a_manifest_of_images_the_scan_accepts_registers(pool: PgPool) {
    let world = World::scanning(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let photo = images::jpeg(1);
    let still = images::png(1);
    let preview = images::png(2);
    for bytes in [&photo, &still, &preview] {
        world.upload(&quill, bytes).await;
    }
    let items = [
        image(&photo, MediaType::Jpeg, ObjectRole::Original),
        image(&still, MediaType::Png, ObjectRole::Original),
        image(&preview, MediaType::Png, ObjectRole::Preview),
    ];
    let manifest = quill.manifest_with(&items, START, None);
    world
        .site
        .register(&quill, &manifest)
        .await
        .assert_status(StatusCode::CREATED);
    assert_eq!(verdicts(&world.pool).await, (3, 0));
}

#[sqlx::test(migrations = false)]
async fn each_refusal_of_the_scan_refuses_the_manifest_with_its_code(pool: PgPool) {
    let world = World::scanning(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let good = images::png(9);
    let mut cut = images::png(3);
    cut.truncate(cut.len() / 2);
    let mut trailing = images::png(4);
    trailing.extend_from_slice(b"more");
    let cases: Vec<(Vec<u8>, MediaType, &str)> = vec![
        (
            b"not an image at all".to_vec(),
            MediaType::Png,
            "image_type_mismatch",
        ),
        (images::png(5), MediaType::Jpeg, "image_type_mismatch"),
        (
            images::jpeg_with_location(),
            MediaType::Jpeg,
            "image_location_metadata",
        ),
        (
            images::png_with_author(),
            MediaType::Png,
            "image_personal_metadata",
        ),
        (cut, MediaType::Png, "image_truncated"),
        (trailing, MediaType::Png, "image_trailing_data"),
        (
            images::PROGRESSIVE_JPEG.to_vec(),
            MediaType::Jpeg,
            "image_malformed",
        ),
    ];
    world.upload(&quill, &good).await;
    for (bytes, media_type, code) in &cases {
        let id = world.upload(&quill, bytes).await;
        // The refused image after one the scan accepts: the manifest is
        // refused, and names only the refused object.
        let items = [
            image(&good, MediaType::Png, ObjectRole::Original),
            image(bytes, *media_type, ObjectRole::Original),
        ];
        world
            .site
            .register(&quill, &quill.manifest_with(&items, START, None))
            .await
            .assert_refused_objects(StatusCode::UNPROCESSABLE_ENTITY, code, &[id]);
    }
    let refused = i64::try_from(cases.len()).unwrap_or(0);
    assert_eq!(verdicts(&world.pool).await, (refused + 1, refused));
    assert_eq!(world.site.rows().await, 0, "no manifest was accepted");
}

#[sqlx::test(migrations = false)]
async fn the_first_refused_object_sets_the_code_and_names_its_kind(pool: PgPool) {
    let world = World::scanning(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let animated = images::apng();
    let named = images::png_with_author();
    let wide = images::png_too_wide();
    for bytes in [&animated, &named, &wide] {
        world.upload(&quill, bytes).await;
    }
    let items = [
        image(&animated, MediaType::Png, ObjectRole::Original),
        image(&named, MediaType::Png, ObjectRole::Original),
        image(&wide, MediaType::Png, ObjectRole::Original),
    ];
    // Every object is scanned. The answer has the code of the first one
    // refused and names every object refused with that code.
    world
        .site
        .register(&quill, &quill.manifest_with(&items, START, None))
        .await
        .assert_refused_objects(
            StatusCode::UNPROCESSABLE_ENTITY,
            "image_over_limit",
            &[ContentId::of(&animated), ContentId::of(&wide)],
        );
    assert_eq!(verdicts(&world.pool).await, (3, 3));
}

#[sqlx::test(migrations = false)]
async fn a_media_type_the_hub_does_not_scan_is_refused_before_any_fetch(pool: PgPool) {
    let world = World::scanning(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let still = images::png(1);
    world.upload(&quill, &still).await;
    // Neither is uploaded: the refusal comes before the hub asks the
    // provider, so it is not objects_missing.
    let video = object(2, 1000);
    let avif = object(3, 1000);
    let items = [
        image(&still, MediaType::Png, ObjectRole::Original),
        image(&video, MediaType::QuickTime, ObjectRole::Original),
        image(&avif, MediaType::Avif, ObjectRole::Original),
    ];
    world
        .site
        .register(&quill, &quill.manifest_with(&items, START, None))
        .await
        .assert_refused_objects(
            StatusCode::UNPROCESSABLE_ENTITY,
            "media_type_not_supported",
            &[ContentId::of(&video), ContentId::of(&avif)],
        );
    assert_eq!(verdicts(&world.pool).await, (0, 0), "nothing was scanned");
}

#[sqlx::test(migrations = false)]
async fn an_object_the_provider_does_not_serve_as_named_is_refused_unscanned(pool: PgPool) {
    let world = World::scanning(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let still = images::png(1);
    world.upload(&quill, &still).await;
    let never_uploaded = images::png(2);
    // The content id of the uploaded bytes with another size.
    let wrong_size = Item {
        size: u64::try_from(still.len() + 1).unwrap_or(0),
        ..image(&still, MediaType::Png, ObjectRole::Preview)
    };
    let missing = [image(&never_uploaded, MediaType::Png, ObjectRole::Original)];
    world
        .site
        .register(&quill, &quill.manifest_with(&missing, START, None))
        .await
        .assert_refused_objects(
            StatusCode::CONFLICT,
            "objects_missing",
            &[ContentId::of(&never_uploaded)],
        );
    world
        .site
        .register(&quill, &quill.manifest_with(&[wrong_size], START, None))
        .await
        .assert_refused_objects(
            StatusCode::UNPROCESSABLE_ENTITY,
            "size_mismatch",
            &[ContentId::of(&still)],
        );
    assert_eq!(verdicts(&world.pool).await, (0, 0), "nothing was scanned");
}

#[sqlx::test(migrations = false)]
async fn an_image_larger_than_the_scanner_reads_and_never_uploaded_is_missing(pool: PgPool) {
    let world = World::scanning(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    // Above the scanner's input limit, but the provider does not serve
    // it: the answer is the one for any id nobody uploaded.
    let huge = Item {
        size: (64 << 20) + 1,
        ..image(b"never uploaded", MediaType::Jpeg, ObjectRole::Original)
    };
    let id = huge.id;
    world
        .site
        .register(&quill, &quill.manifest_with(&[huge], START, None))
        .await
        .assert_refused_objects(StatusCode::CONFLICT, "objects_missing", &[id]);
    assert_eq!(verdicts(&world.pool).await, (0, 0));
}

#[sqlx::test(migrations = false)]
async fn a_verdict_holds_for_the_same_bytes_in_another_account(pool: PgPool) {
    let world = World::scanning(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let wren = world.site.creator(account(2), 2).await;
    let photo = images::jpeg(1);
    let located = images::jpeg_with_location();
    for creator in [&quill, &wren] {
        world.upload(creator, &photo).await;
        world.upload(creator, &located).await;
    }
    for creator in [&quill, &wren] {
        world
            .site
            .register(creator, &creator.manifest(&[&photo]))
            .await
            .assert_status(StatusCode::CREATED);
        world
            .site
            .register(creator, &creator.manifest(&[&located]))
            .await
            .assert_refused_objects(
                StatusCode::UNPROCESSABLE_ENTITY,
                "image_location_metadata",
                &[ContentId::of(&located)],
            );
    }
    // One verdict for each content id, size and type, naming no account.
    assert_eq!(verdicts(&world.pool).await, (2, 1));
    // The same bytes declared as another type are scanned again.
    let as_png = image(&photo, MediaType::Png, ObjectRole::Original);
    world
        .site
        .register(&quill, &quill.manifest_with(&[as_png], START, None))
        .await
        .assert_refused_objects(
            StatusCode::UNPROCESSABLE_ENTITY,
            "image_type_mismatch",
            &[ContentId::of(&photo)],
        );
    assert_eq!(verdicts(&world.pool).await, (3, 2));
}

// Derived objects.

impl World {
    /// Stores `bytes` as an object derived from `source` for `creator`, as
    /// the job does.
    async fn derive(
        &self,
        creator: &Creator,
        source: ContentId,
        bytes: &[u8],
    ) -> Result<ObjectEntry, DerivationError> {
        let (state, account, bytes) = (self.site.state.clone(), creator.account, bytes.to_vec());
        tokio::task::spawn_blocking(move || {
            store_derived(
                &state,
                account,
                &source,
                ObjectRole::HlsSegment,
                MediaType::Mp4,
                &|out| out.write_all(&bytes),
            )
        })
        .await
        .unwrap_or_else(|err| panic!("{err}"))
    }

    /// Stores each of `segments` for `creator` and attaches them to its
    /// manifest `envelope` as derived from `source`.
    async fn attach(
        &self,
        creator: &Creator,
        envelope: &[u8],
        source: ContentId,
        segments: &[&[u8]],
    ) {
        let mut entries = Vec::new();
        for segment in segments {
            let entry = self.derive(creator, source, segment).await;
            entries.push(entry.unwrap_or_else(|err| panic!("{err}")));
        }
        attach_derivation(&self.site.state, &ContentId::of(envelope), &source, entries)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    /// Uploads `original` as `creator` and registers a manifest of it that
    /// was created `n` seconds before [`START`] and ends at `expires_at`.
    async fn publish(
        &self,
        creator: &Creator,
        original: &[u8],
        n: u64,
        expires_at: Option<u64>,
    ) -> Vec<u8> {
        self.upload(creator, original).await;
        let envelope = creator.manifest_with(&[Item::of(original)], START - n, expires_at);
        self.site
            .register(creator, &envelope)
            .await
            .assert_status(StatusCode::CREATED);
        envelope
    }

    /// The only derivation of the manifest `envelope`, as its creator reads
    /// it.
    async fn derivation(&self, envelope: &[u8]) -> Value {
        let read = self.site.read(&manifest_id(envelope)).await;
        let derivations = &read.assert_status(StatusCode::OK)["derivations"];
        assert_eq!(derivations.as_array().map(Vec::len), Some(1));
        derivations[0].clone()
    }

    /// The objects of that derivation, whose signatures hold.
    async fn derived(&self, creator: &Creator, envelope: &[u8]) -> Vec<ObjectEntry> {
        let served = self.derivation(envelope).await;
        let now = UnixTime::from_secs(START);
        let manifest = SignedManifest::from_bytes(envelope)
            .and_then(|signed| signed.verify(creator.key.verifying_key(), now))
            .unwrap_or_else(|err| panic!("{err}"));
        let signed = unb64(served["derivation"].as_str().unwrap_or_default());
        let derivation = SignedDerivation::from_bytes(&signed)
            .and_then(|signed| signed.verify(media_key().verifying_key(), &manifest, now))
            .unwrap_or_else(|err| panic!("{err}"));
        derivation.contents().objects().to_vec()
    }

    /// Where the hub stands with the only original of the manifest
    /// `envelope`, as another module asks.
    async fn recording(&self, envelope: &[u8]) -> Recording {
        let mut conn = self.pool.acquire().await.unwrap_or_else(|e| panic!("{e}"));
        let id = ContentId::of(envelope);
        let found = MediaRecords.recordings(&mut conn, &id).await;
        match found.as_deref() {
            Ok([(_, recording)]) => *recording,
            other => panic!("{other:?}"),
        }
    }

    /// Moves both clocks to `at`, then renews and sweeps, as the hub and
    /// the provider do all the time.
    async fn pass(&self, at: u64) {
        self.set_clock(at).await;
        self.site.renew().await;
        self.sweep().await;
    }
}

/// What `size` bytes of a segment look like, unlike every original.
fn segment(seed: u8, size: usize) -> Vec<u8> {
    object(100 + seed, size)
}

/// A derivation verifies with the hub media key and names the objects in
/// their order. A job that ran twice leaves what one run leaves, and the
/// poster pays for each object once. What it stored and never attached
/// goes with the upload hold.
#[sqlx::test(migrations = false)]
async fn a_manifest_is_served_with_the_derivation_the_hub_signed(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let original = object(1, 2500);
    let source = ContentId::of(&original);
    let envelope = world.publish(&quill, &original, 0, None).await;
    let read = world.site.read(&manifest_id(&envelope)).await;
    assert_eq!(
        read.assert_status(StatusCode::OK).get("derivations"),
        None,
        "a manifest without a derivation answers as it did before"
    );

    // Longer than several pieces on the way to the provider.
    let (long, short, unused) = (segment(1, 200_000), segment(2, 700), segment(3, 900));
    world
        .derive(&quill, source, &unused)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    for _ in 0..2 {
        world
            .attach(&quill, &envelope, source, &[&long, &short])
            .await;
    }
    assert_eq!(
        world.usage(quill.account).await.stored_bytes,
        2500 + 200_000 + 700 + 900
    );

    let served = world.derivation(&envelope).await;
    assert_eq!(served["source"], source.to_text());
    assert_eq!(served["locations"][0]["base_url"], BASE_URL);
    assert_eq!(
        (&served["lost"], &served["delisted"]),
        (&json!([]), &json!([]))
    );
    let objects = world.derived(&quill, &envelope).await;
    let ids: Vec<ContentId> = objects.iter().map(ObjectEntry::id).collect();
    assert_eq!(ids, [ContentId::of(&long), ContentId::of(&short)]);
    assert_eq!(bytes_of(&world.provider, ids[0]).await, long);

    world.pass(HOLD_ENDS).await;
    assert!(world.served(ids[0]).await && world.served(ids[1]).await);
    assert!(!world.served(ContentId::of(&unused)).await);
}

/// Renewal keeps derived objects while a manifest of the original names
/// them. Each goes once the last lease of the last such manifest ended.
#[sqlx::test(migrations = false)]
async fn derived_objects_end_with_the_last_manifest_that_names_them(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let original = object(1, 2500);
    let source = ContentId::of(&original);
    let (shared, own) = (segment(1, 700), segment(2, 800));
    let (shared_id, own_id) = (ContentId::of(&shared), ContentId::of(&own));
    let first = world.publish(&quill, &original, 0, None).await;
    let second = world.publish(&quill, &original, 1, None).await;
    world.attach(&quill, &first, source, &[&shared, &own]).await;
    world.attach(&quill, &second, source, &[&shared]).await;

    world.pass(START + TERM / 2).await;
    world
        .site
        .delete(quill.account, &manifest_id(&first))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    let late = attach_derivation(&world.site.state, &ContentId::of(&first), &source, vec![]).await;
    assert_eq!(late, Err(DerivationError::Refused(Code::ManifestNotFound)));
    let first_ends = START + TERM / 2 + TERM + MAX_CLOCK_SKEW_SECS;
    world.pass(START + TERM).await;
    world.pass(first_ends - 1).await;
    assert!(world.served(own_id).await);
    world.pass(first_ends).await;
    assert!(!world.served(own_id).await);
    assert!(world.served(shared_id).await);

    world
        .site
        .delete(quill.account, &manifest_id(&second))
        .await
        .assert_status(StatusCode::NO_CONTENT);
    world.pass(first_ends + TERM + MAX_CLOCK_SKEW_SECS).await;
    assert!(!world.served(shared_id).await);
    assert_eq!(world.usage(quill.account).await.stored_bytes, 0);
}

#[sqlx::test(migrations = false)]
async fn derived_objects_of_a_story_end_with_the_story(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let original = object(1, 2500);
    let expires = START + 86_400;
    let envelope = world.publish(&quill, &original, 0, Some(expires)).await;
    let clip = segment(1, 700);
    world
        .attach(&quill, &envelope, ContentId::of(&original), &[&clip])
        .await;
    world.pass(expires + MAX_CLOCK_SKEW_SECS - 1).await;
    assert!(world.served(ContentId::of(&clip)).await);
    world.pass(expires + MAX_CLOCK_SKEW_SECS).await;
    assert!(!world.served(ContentId::of(&clip)).await);
}

/// A deleted account's derived objects are gone at once, apart from one
/// that another account's manifest of the same original names, and the job
/// stores nothing more for the account.
#[sqlx::test(migrations = false)]
async fn a_deleted_accounts_derived_objects_leave_with_it(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let wren = world.site.creator(account(2), 2).await;
    let original = object(1, 2500);
    let source = ContentId::of(&original);
    let (shared, own) = (segment(1, 700), segment(2, 800));
    let mine = world.publish(&quill, &original, 0, None).await;
    let theirs = world.publish(&wren, &original, 0, None).await;
    world.attach(&quill, &mine, source, &[&shared, &own]).await;
    world.attach(&wren, &theirs, source, &[&shared]).await;

    world.site.delete_account(quill.account).await;
    assert_eq!(
        world.derive(&quill, source, &segment(3, 900)).await,
        Err(DerivationError::Refused(Code::AccountDeleted))
    );
    world.site.run_outbox().await;
    assert!(!world.served(ContentId::of(&own)).await);
    assert!(world.served(ContentId::of(&shared)).await);
    assert_eq!(world.usage(wren.account).await.stored_bytes, 2500 + 700);
}

/// The hub signs no derivation that names an object it did not store as
/// derived from this original or that the provider no longer holds, and the
/// manifest keeps the one it had. A newer derivation of the
/// original takes the place of the older, whose objects then go. An object
/// over the poster's limit is not stored.
#[sqlx::test(migrations = false)]
async fn a_derivation_names_only_objects_the_provider_holds(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let original = object(1, 2500);
    let (older, newer) = (segment(1, 700), segment(2, 800));
    let source = ContentId::of(&original);
    let envelope = world.publish(&quill, &original, 0, None).await;
    world.attach(&quill, &envelope, source, &[&older]).await;
    let before = world.derivation(&envelope).await;

    let refused = async |object: &[u8]| {
        let (manifest, objects) = (
            ContentId::of(&envelope),
            vec![Item::segment(object).entry()],
        );
        let attached = attach_derivation(&world.site.state, &manifest, &source, objects).await;
        assert_eq!(
            attached,
            Err(DerivationError::Refused(Code::ObjectsMissing))
        );
    };
    let of_another = segment(4, 600);
    world
        .derive(&quill, ContentId::of(b"another original"), &of_another)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    refused(&of_another).await;
    assert_eq!(world.derivation(&envelope).await, before);

    world.attach(&quill, &envelope, source, &[&newer]).await;
    assert_ne!(world.derivation(&envelope).await, before);

    assert_eq!(
        world.derive(&quill, source, &segment(3, 1_000_000)).await,
        Err(DerivationError::Refused(Code::StorageFull))
    );

    for at in [TERM / 2, TERM, TERM + MAX_CLOCK_SKEW_SECS] {
        world.pass(START + at).await;
    }
    assert!(!world.served(ContentId::of(&older)).await);
    refused(&older).await;
    assert!(world.served(ContentId::of(&newer)).await);
}

/// Delisting an original takes everything the hub derived from it off the
/// provider: what any manifest names, what a newer derivation replaced, and
/// what no derivation names yet. Then the hub derives nothing from it.
#[sqlx::test(migrations = false)]
async fn delisting_an_original_reaches_what_was_derived_from_it(pool: PgPool) {
    use ws_core::MediaDelisting as _;

    let world = World::new(pool).await;
    // As for a provider the hub does not run, which hears of the same.
    let list = "INSERT INTO media.delist_feeds VALUES ($1)";
    let list = sqlx::query(list).bind(&PROVIDER.as_bytes()[..]);
    list.execute(&world.pool)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let quill = world.site.creator(account(1), 1).await;
    let wren = world.site.creator(account(2), 2).await;
    let original = object(1, 2500);
    let source = ContentId::of(&original);
    let (mine, replaced, theirs) = (segment(1, 700), segment(2, 600), segment(3, 800));
    let waiting = segment(4, 900);
    let posted = world.publish(&quill, &original, 0, None).await;
    let other = world.publish(&wren, &original, 0, None).await;
    world.attach(&quill, &posted, source, &[&mine]).await;
    for clip in [&replaced, &theirs] {
        world.attach(&wren, &other, source, &[clip]).await;
    }
    let stored = world.derive(&wren, source, &waiting).await;
    let stored = stored.unwrap_or_else(|err| panic!("{err}"));
    let post = world
        .site
        .post_naming(b"a post", &ContentId::of(&posted))
        .await;

    removal(&world, post, true).await;
    let mut decision = world.pool.begin().await.unwrap_or_else(|e| panic!("{e}"));
    Delister(TestPosts)
        .delist_media(&mut decision, &post)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    decision.commit().await.unwrap_or_else(|e| panic!("{e}"));

    // Before the provider hears of it.
    let delisted = Err(DerivationError::Refused(Code::Delisted));
    let manifest = ContentId::of(&other);
    let attached = attach_derivation(&world.site.state, &manifest, &source, vec![stored]).await;
    assert_eq!(attached, delisted);
    let late = world.derive(&wren, source, &segment(5, 500)).await;
    assert_eq!(late.map(drop), delisted);
    world
        .site
        .grant(wren.account, ContentId::of(&replaced), 600, 16, 5)
        .await
        .assert_refused(StatusCode::FORBIDDEN, "delisted");

    world.site.run_outbox().await;
    for clip in [&mine, &replaced, &theirs, &waiting] {
        assert!(!world.served(ContentId::of(clip)).await);
    }
    let listed = "SELECT count(delist_seq) FROM media.provider_objects";
    let listed: i64 = sqlx::query_scalar(listed)
        .fetch_one(&world.pool)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(listed, 5, "the original and what was derived from it");
    assert_eq!(
        world.derivation(&other).await["delisted"],
        json!([ContentId::of(&theirs).to_text()])
    );
    // The list holds the original and all four.
    let granted = "SELECT count(*) FROM media.provider_objects";
    let granted = sqlx::query_scalar::<_, i64>(granted).fetch_one(&world.pool);
    assert_eq!(granted.await.unwrap_or_else(|e| panic!("{e}")), 5);
}

/// The clean copy of a fixture of `ws-video`, which is what the app uploads.
fn clean_copy(fixture: &str) -> Vec<u8> {
    let (file, mut copy) = (recording(fixture), Vec::new());
    let written = if fixture.ends_with(".m4a") {
        ws_video::audio::clean_copy(&file, &mut copy).map(drop)
    } else {
        ws_video::clean_copy(&file, 60, &mut copy).map(drop)
    };
    written.unwrap_or_else(|err| panic!("{err}"));
    copy
}

fn recording(fixture: &str) -> Vec<u8> {
    let fixtures = concat!(env!("CARGO_MANIFEST_DIR"), "/../../ws-video/tests/fixtures");
    std::fs::read(format!("{fixtures}/{fixture}")).unwrap_or_else(|err| panic!("{err}"))
}

/// An original of the media type `media_type`.
fn original(bytes: &[u8], media_type: MediaType) -> Item {
    Item {
        media_type,
        ..Item::of(bytes)
    }
}

impl World {
    /// Reports (`PUT`) or reads (`GET`) the scan of the video `id`, and gives
    /// its state and code.
    async fn video(&self, creator: &Creator, method: &str, id: ContentId) -> Value {
        let path = format!("/media/scans/16/{}", id.to_text());
        let reply = self.site.call(method, &path, Some(creator.account)).await;
        let view = reply.assert_status(StatusCode::OK);
        json!([view["state"], view["code"]])
    }

    /// Uploads `video` as `creator` and reports it.
    async fn report(&self, creator: &Creator, video: &[u8]) -> ContentId {
        let id = self.upload(creator, video).await;
        assert_eq!(
            self.video(creator, "PUT", id).await,
            json!(["waiting", null])
        );
        id
    }

    /// Lets a task of the hub take one scan, and says whether it found one.
    /// The peaks of a sound are there then.
    async fn scan(&self) -> bool {
        let scanned = scan_next_video(&self.site.state).await;
        let Some(peaks) = scanned.unwrap_or_else(|err| panic!("{err}")) else {
            return false;
        };
        peaks.await.unwrap_or_else(|err| panic!("{err}"));
        true
    }

    async fn sql(&self, sql: &'static str) {
        sqlx::query(sql)
            .execute(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }

    async fn count(&self, sql: &'static str) -> i64 {
        sqlx::query_scalar(sql)
            .fetch_one(&self.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }
}

/// The whole way of an original: no manifest names it before the hub scanned
/// it, and the manifest is accepted with everything a player streams. The
/// verdict keeps what a post needs to know and names nobody.
#[sqlx::test(migrations = false)]
async fn a_scanned_video_registers_with_its_segments(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    for (file, media_type, facts) in [
        ("rotated.mp4", MediaType::Mp4, (Some(320), Some(240), true)),
        (
            "no_audio.mp4",
            MediaType::Mp4,
            (Some(320), Some(240), false),
        ),
        ("sound.m4a", MediaType::AudioMp4, (None, None, true)),
    ] {
        let bytes = clean_copy(file);
        let id = world.upload(&quill, &bytes).await;
        let envelope = quill.manifest_with(&[original(&bytes, media_type)], START, None);
        // Nobody reported it: the registration does.
        let early = world.site.register(&quill, &envelope).await;
        early.assert_refused_objects(StatusCode::CONFLICT, "scan_pending", &[id]);
        assert!(early.header("retry-after").is_some());

        assert!(world.scan().await);
        let row: (i64, Option<i32>, Option<i32>, bool, Option<Vec<u8>>) = sqlx::query_as(
            "SELECT duration_ms, width, height, sound, account FROM media.video_scans
             WHERE content_id = $1",
        )
        .bind(&id.to_bytes()[..])
        .fetch_one(&world.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!((row.1, row.2, row.3), facts, "{file}");
        assert!((1000..1100).contains(&row.0), "{file}: {} ms", row.0);
        assert_eq!(row.4, None);

        world
            .site
            .register(&quill, &envelope)
            .await
            .assert_status(StatusCode::CREATED);
        let objects = world.derived(&quill, &envelope).await;
        let types: Vec<MediaType> = objects.iter().map(ObjectEntry::media_type).collect();
        let list = MediaType::HlsPlaylist;
        assert_eq!(types, [media_type, media_type, list, list], "{file}");
        // The last playlist, where a player starts, names the one before it.
        let start = bytes_of(&world.provider, objects[3].id()).await;
        assert!(String::from_utf8_lossy(&start).contains(&objects[2].id().to_text()));
        let playable = Recording::Playable {
            duration_ms: row.0.unsigned_abs(),
            size: row
                .1
                .zip(row.2)
                .map(|(w, h)| (w.unsigned_abs(), h.unsigned_abs())),
        };
        assert_eq!(world.recording(&envelope).await, playable, "{file}");
        world
            .sql("UPDATE media.manifest_objects SET derivation = NULL")
            .await;
        assert_eq!(world.recording(&envelope).await, Recording::Pending);
        world.sql(DELIST).await;
        assert_eq!(world.recording(&envelope).await, Recording::Refused);
    }
    assert!(!world.scan().await);
}

/// A file with a name or a place in it is refused, for the report and for the
/// manifest, and the hub makes nothing from it.
#[sqlx::test(migrations = false)]
async fn a_video_that_is_no_clean_copy_is_refused(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let bytes = recording("with_udta.mp4");
    let id = world.report(&quill, &bytes).await;
    assert!(world.scan().await);
    let refused = json!(["refused", "video_not_clean_copy"]);
    assert_eq!(world.video(&quill, "GET", id).await, refused);
    // A verdict stays, whoever reports the bytes again.
    assert_eq!(world.video(&quill, "PUT", id).await, refused);
    let envelope = quill.manifest_with(&[original(&bytes, MediaType::Mp4)], START, None);
    let reply = world.site.register(&quill, &envelope).await;
    reply.assert_refused_objects(
        StatusCode::UNPROCESSABLE_ENTITY,
        "video_not_clean_copy",
        &[id],
    );
    assert_eq!(world.stored_files(), 1);
}

/// An account that does not hold the bytes, never did or no longer does, gets
/// the answers for bytes nobody uploaded.
#[sqlx::test(migrations = false)]
async fn a_verdict_is_only_for_an_account_that_holds_the_video(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let wren = world.site.creator(account(2), 2).await;
    let bytes = clean_copy("good.mp4");
    let id = world.report(&quill, &bytes).await;
    assert!(world.scan().await);

    let unknown = clean_copy("no_audio.mp4");
    for known in [&bytes, &unknown] {
        let id = ContentId::of(known);
        let path = format!("/media/scans/16/{}", id.to_text());
        let read = world.site.call("GET", &path, Some(wren.account)).await;
        read.assert_refused(StatusCode::NOT_FOUND, "scan_not_found");
        let report = world.site.call("PUT", &path, Some(wren.account)).await;
        report.assert_refused_objects(StatusCode::CONFLICT, "objects_missing", &[id]);
        let envelope = wren.manifest_with(&[original(known, MediaType::Mp4)], START, None);
        let manifest = world.site.register(&wren, &envelope).await;
        manifest.assert_refused_objects(StatusCode::CONFLICT, "objects_missing", &[id]);
    }

    world.set_clock(START + 3600).await;
    world.upload(&wren, &bytes).await;
    let accepted = json!(["accepted", null]);
    assert_eq!(world.video(&wren, "PUT", id).await, accepted);
    world.set_clock(HOLD_ENDS).await;
    assert_eq!(world.video(&wren, "GET", id).await, accepted);
    let path = format!("/media/scans/16/{}", id.to_text());
    let read = world.site.call("GET", &path, Some(quill.account)).await;
    read.assert_refused(StatusCode::NOT_FOUND, "scan_not_found");
}

/// No two processes work on one scan, one account's files take one slot, a
/// scan whose process stopped runs again, and one that never ends well is
/// given up until somebody reports it again.
#[sqlx::test(migrations = false)]
async fn a_scan_belongs_to_one_process_until_that_stops(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let wren = world.site.creator(account(2), 2).await;
    let first = world.report(&quill, &clean_copy("good.mp4")).await;
    // Another process has the first.
    world
        .sql("UPDATE media.video_scans SET attempts = 1, free_at = now() + interval '1 hour'")
        .await;
    let second = world.report(&quill, &clean_copy("no_audio.mp4")).await;
    assert!(!world.scan().await);
    let theirs = world.report(&wren, &clean_copy("rotated.mp4")).await;
    assert!(world.scan().await);
    assert!(!world.scan().await);
    let (waiting, accepted) = (json!(["waiting", null]), json!(["accepted", null]));
    assert_eq!(world.video(&wren, "GET", theirs).await, accepted);
    assert_eq!(world.video(&quill, "GET", second).await, waiting);

    // That process stopped, and the first is one that takes each down.
    world
        .sql("UPDATE media.video_scans SET free_at = now(), attempts = attempts * 5 WHERE account IS NOT NULL")
        .await;
    assert!(world.scan().await);
    assert!(!world.scan().await);
    assert_eq!(world.video(&quill, "GET", second).await, accepted);
    let given_up = json!(["stopped", "scan_failed"]);
    assert_eq!(world.video(&quill, "GET", first).await, given_up);
    assert_eq!(world.video(&quill, "PUT", first).await, waiting);
    assert!(world.scan().await);
    assert_eq!(world.video(&quill, "GET", first).await, accepted);
}

/// A scan stores nothing for an account that was deleted, or from an original
/// that was delisted, after the report. The erasure removes what names the
/// account, and the renewal a scan without a verdict that nobody asks for.
#[sqlx::test(migrations = false)]
async fn a_scan_stores_nothing_after_a_deletion_or_a_delisting(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let wren = world.site.creator(account(2), 2).await;
    let id = world.report(&wren, &clean_copy("no_audio.mp4")).await;
    world.upload(&quill, &clean_copy("no_audio.mp4")).await;
    sqlx::query("INSERT INTO media.delisted (content_id) VALUES ($1)")
        .bind(&id.to_bytes()[..])
        .execute(&world.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert!(world.scan().await);
    let delisted = json!(["stopped", "delisted"]);
    assert_eq!(world.video(&wren, "GET", id).await, delisted);
    // Why it stopped is nobody else's to know.
    let path = format!("/media/scans/16/{}", id.to_text());
    let other = world.site.call("GET", &path, Some(quill.account)).await;
    other.assert_refused(StatusCode::NOT_FOUND, "scan_not_found");

    world.report(&quill, &clean_copy("good.mp4")).await;
    world.site.delete_account(quill.account).await;
    assert!(world.scan().await);
    assert_eq!(world.stored_files(), 2);
    let scans = "SELECT count(*) FROM media.video_scans";
    assert_eq!(world.count(scans).await, 2);
    world.site.run_outbox().await;
    assert_eq!(world.count(scans).await, 1);

    world
        .sql("UPDATE media.video_scans SET queued_at = now() - interval '2 days'")
        .await;
    world.site.renew().await;
    assert_eq!(world.count(scans).await, 0);
}

/// The registration says once why a scan stopped, and the next one starts it
/// again. One that stopped because the bytes were gone starts at once, since
/// they are there now. A delisted video is not scanned.
#[sqlx::test(migrations = false)]
async fn a_registration_starts_a_stopped_scan_again(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let bytes = clean_copy("good.mp4");
    let id = world.report(&quill, &bytes).await;
    let envelope = quill.manifest_with(&[original(&bytes, MediaType::Mp4)], START, None);

    world
        .sql("UPDATE media.video_scans SET state = 'stopped', code = 'storage_full'")
        .await;
    let full = world.site.register(&quill, &envelope).await;
    full.assert_refused_objects(StatusCode::CONFLICT, "storage_full", &[id]);
    let again = world.site.register(&quill, &envelope).await;
    again.assert_refused_objects(StatusCode::CONFLICT, "scan_pending", &[id]);

    world
        .sql("UPDATE media.video_scans SET state = 'stopped', code = 'objects_missing'")
        .await;
    let back = world.site.register(&quill, &envelope).await;
    back.assert_refused_objects(StatusCode::CONFLICT, "scan_pending", &[id]);
    assert!(world.scan().await);

    world.sql(DELIST).await;
    let delisted = world.site.register(&quill, &envelope).await;
    delisted.assert_refused(StatusCode::FORBIDDEN, "delisted");
}

/// The answer about a sound says how loud each part of it is, as the hub hears
/// it, until the hub delists it. A sound the hub cannot decode is accepted
/// without that.
#[sqlx::test(migrations = false)]
async fn a_sound_says_how_loud_its_parts_are(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let copy = clean_copy("loud_quiet.m4a");
    let mut noise = copy.clone();
    let (_, frames) = ws_video::audio::frames(&copy).unwrap_or_else(|err| panic!("{err}"));
    for frame in frames {
        // The scan reads which element a frame begins with, and no further.
        noise[frame.start as usize + 1..frame.end as usize].fill(0xff);
    }
    let mut peaks = Vec::new();
    for bytes in [copy, noise] {
        world.upload(&quill, &bytes).await;
        let envelope = quill.manifest_with(&[original(&bytes, MediaType::AudioMp4)], START, None);
        world.site.register(&quill, &envelope).await;
        assert!(world.scan().await);
        let registered = world.site.register(&quill, &envelope).await;
        registered.assert_status(StatusCode::CREATED);
        peaks.push(world.derivation(&envelope).await["peaks"].clone());
        world.sql(DELIST).await;
        assert_eq!(world.derivation(&envelope).await["peaks"], Value::Null);
        world.sql("DELETE FROM media.delisted").await;
    }
    let values = unb64(peaks[0].as_str().unwrap_or_default());
    assert_eq!(values.len(), 200);
    // A second each: loud, silent, a tenth and a half of the full height.
    for (at, range) in [
        (25, 220..=255),
        (75, 0..=2),
        (125, 20..=35),
        (175, 115..=145),
    ] {
        assert!(range.contains(&values[at]), "{at}: {}", values[at]);
    }
    assert_eq!(peaks[1], Value::Null);
}

/// While the hub looks for the peaks of a sound, its account has no slot any
/// more: the next scan is free for the account and for everybody else.
#[sqlx::test(migrations = false)]
async fn a_search_for_peaks_holds_up_no_scan(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    // Peaks wait for this transaction before they are kept.
    world
        .sql(
            "CREATE FUNCTION media.hold() RETURNS trigger LANGUAGE plpgsql AS
             'BEGIN PERFORM pg_advisory_xact_lock_shared(7); RETURN new; END'",
        )
        .await;
    world
        .sql(
            "CREATE TRIGGER hold BEFORE UPDATE OF peaks ON media.video_scans
             FOR EACH ROW WHEN (new.peaks IS NOT NULL) EXECUTE FUNCTION media.hold()",
        )
        .await;
    let mut held = world
        .pool
        .begin()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("SELECT pg_advisory_xact_lock(7)")
        .execute(&mut *held)
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    let mut searches = Vec::new();
    for fixture in ["loud_quiet.m4a", "sound.m4a"] {
        let bytes = clean_copy(fixture);
        world.upload(&quill, &bytes).await;
        let envelope = quill.manifest_with(&[original(&bytes, MediaType::AudioMp4)], START, None);
        let pending = world.site.register(&quill, &envelope).await;
        pending.assert_refused_objects(
            StatusCode::CONFLICT,
            "scan_pending",
            &[ContentId::of(&bytes)],
        );
        let scanned = tokio::time::timeout(WAIT_LIMIT, scan_next_video(&world.site.state)).await;
        let Ok(Ok(Some(search))) = scanned else {
            panic!("the scan of {fixture} waits for peaks");
        };
        searches.push(search);
    }
    held.rollback().await.unwrap_or_else(|err| panic!("{err}"));
    for search in searches {
        search.await.unwrap_or_else(|err| panic!("{err}"));
    }
    assert_eq!(world.count(PEAKS).await, 2);
}

/// The peaks of a sound go with the last live manifest that names it, and
/// those of a sound that never got one with its upload.
#[sqlx::test(migrations = false)]
async fn the_peaks_of_a_sound_go_with_its_last_manifest(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let wren = world.site.creator(account(2), 2).await;
    let bytes = clean_copy("sound.m4a");
    let sound = [original(&bytes, MediaType::AudioMp4)];
    for creator in [&quill, &wren] {
        world.upload(creator, &bytes).await;
    }
    let mine = quill.manifest_with(&sound, START, None);
    let theirs = wren.manifest_with(&sound, START, None);
    world.site.register(&quill, &mine).await;
    assert!(world.scan().await);
    for (creator, envelope) in [(&quill, &mine), (&wren, &theirs)] {
        let registered = world.site.register(creator, envelope).await;
        registered.assert_status(StatusCode::CREATED);
    }
    world.sql(HOURS_PASS).await;

    let gone = world.site.delete(quill.account, &manifest_id(&mine)).await;
    gone.assert_status(StatusCode::NO_CONTENT);
    world.site.renew().await;
    assert_eq!(world.count(PEAKS).await, 1, "another post plays it");
    let gone = world.site.delete(wren.account, &manifest_id(&theirs)).await;
    gone.assert_status(StatusCode::NO_CONTENT);
    world.site.renew().await;
    assert_eq!(world.count(PEAKS).await, 0);

    let unposted = clean_copy("loud_quiet.m4a");
    world.upload(&quill, &unposted).await;
    let never = quill.manifest_with(&[original(&unposted, MediaType::AudioMp4)], START, None);
    world.site.register(&quill, &never).await;
    assert!(world.scan().await);
    world.site.renew().await;
    assert_eq!(world.count(PEAKS).await, 1, "its manifest may still come");
    world.sql(HOURS_PASS).await;
    world.site.renew().await;
    assert_eq!(world.count(PEAKS).await, 0);
}

const PEAKS: &str = "SELECT count(*) FROM media.video_scans WHERE peaks IS NOT NULL";

/// Lets more time go by for each scan than an upload waits for its manifest.
const HOURS_PASS: &str = "UPDATE media.video_scans SET queued_at = queued_at - interval '7 hours'";

/// Delists every video a scan names, before the provider hears of it.
const DELIST: &str =
    "INSERT INTO media.delisted (content_id) SELECT content_id FROM media.video_scans
     ON CONFLICT DO NOTHING";

/// A story holds a video of at most a minute. Its segments may be gone when
/// it registers: the hub makes them again, and the same story, by then too old
/// to be a new one, gets them. Delisted meanwhile, it gets its receipt alone.
#[sqlx::test(migrations = false)]
async fn a_story_gets_the_segments_that_were_gone(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let bytes = clean_copy("good.mp4");
    let id = world.report(&quill, &bytes).await;
    assert!(world.scan().await);
    let later = START + 3600;
    world.set_clock(later).await;
    world.upload(&quill, &bytes).await;
    world.pass(HOLD_ENDS).await;
    assert_eq!(world.stored_files(), 1);

    let video = [original(&bytes, MediaType::Mp4)];
    let story = quill.manifest_with(&video, HOLD_ENDS, Some(HOLD_ENDS + 86_400));
    world
        .sql("UPDATE media.video_scans SET duration_ms = duration_ms + 60000")
        .await;
    let long = world.site.register(&quill, &story).await;
    long.assert_refused_objects(StatusCode::UNPROCESSABLE_ENTITY, "video_too_long", &[id]);
    world
        .sql("UPDATE media.video_scans SET duration_ms = duration_ms - 60000")
        .await;

    let gone = world.site.register(&quill, &story).await;
    gone.assert_refused_objects(StatusCode::CONFLICT, "scan_pending", &[id]);
    assert_eq!(
        world.video(&quill, "GET", id).await,
        json!(["waiting", null])
    );
    world.sql(DELIST).await;
    let delisted = world.site.register(&quill, &story).await;
    delisted.assert_status(StatusCode::OK);
    world.sql("DELETE FROM media.delisted").await;

    assert!(world.scan().await);
    world.set_clock(HOLD_ENDS + 400).await;
    world
        .site
        .register(&quill, &story)
        .await
        .assert_status(StatusCode::OK);
    assert_eq!(world.derivation(&story).await["source"], id.to_text());
}

/// What the scan of the photo `bytes` would give as its preview.
/// The preview the test scanner gives the photo of `seed`.
fn preview(seed: u8) -> Vec<u8> {
    test_shown(&object(seed, 2500)).preview.bytes
}

impl World {
    /// Connects the node to the account of `creator`.
    async fn connect_node(&self, creator: &Creator) {
        // The codes of one node are newer one after the other.
        let at = START + u64::from(creator.account.as_bytes()[0]);
        let code = connect_code(&hub_root(), 1, creator.account, NODE_URL, at);
        let body = json!({ "code": code }).to_string().into_bytes();
        self.site
            .call_with("POST", "/media/nodes", Some(creator.account), body)
            .await
            .assert_status(StatusCode::OK);
    }

    /// Uploads the photo of `seed` to the node, and returns a manifest that
    /// names it there.
    fn photo_on_node(&self, creator: &Creator, seed: u8, ends: Option<u64>) -> Vec<u8> {
        let photo = object(seed, 2500);
        self.site.storage.put(&photo);
        creator.manifest_with(&[Item::of(&photo).at(vec![node_id(1)])], START, ends)
    }

    async fn publish_on_node(&self, creator: &Creator, seed: u8, ends: Option<u64>) -> ContentId {
        let envelope = self.photo_on_node(creator, seed, ends);
        let registered = self.site.register(creator, &envelope).await;
        registered.assert_status(StatusCode::CREATED);
        ContentId::of(&envelope)
    }

    async fn renew_at_nodes(&self) {
        ws_media::renew_node_leases(&self.site.state).await.unwrap();
    }

    /// What a moderator gets as the preview of the photo of `seed`.
    async fn preview_for_case(&self, manifest: ContentId, seed: u8) -> Option<Vec<u8>> {
        let original = ContentId::of(&object(seed, 2500));
        ws_media::MediaRecords
            .preview_for_case(&self.site.state, manifest, original)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    }

    /// Whether the provider still has the bytes of the preview of `seed`.
    async fn holds_preview(&self, seed: u8) -> bool {
        let preview = preview(seed);
        let size = u64::try_from(preview.len()).unwrap_or(0);
        let bytes = self.provider.read_unserved(ContentId::of(&preview), size);
        bytes.await.unwrap_or_else(|err| panic!("{err}")).is_some()
    }
}

/// The preview of a photo on a node stays past every hold while the photo is
/// published or a case needs it. It is served to nobody, moderators alone read
/// it, and the person does not pay for it.
#[sqlx::test(migrations = false)]
async fn moderators_alone_see_the_preview_of_a_photo_on_a_node(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    world.connect_node(&quill).await;
    let manifest = world.publish_on_node(&quill, 1, None).await;
    assert!(!world.served(ContentId::of(&preview(1))).await);
    assert_eq!(world.usage(quill.account).await.stored_bytes, 0);

    for (at, need) in [
        (HOLD_ENDS, ManifestUse::Served),
        (HOLD_ENDS + 1, ManifestUse::Withheld),
        (HOLD_ENDS + 2, ManifestUse::Kept),
    ] {
        world.site.need_manifest(&manifest, need).await;
        world.site.release(quill.account, &manifest).await;
        world.pass(at).await;
        let seen = world.preview_for_case(manifest, 1).await;
        assert_eq!(seen, Some(preview(1)), "{need:?}");
    }
    world.site.name_manifest(&manifest, false).await;
    world.site.release(quill.account, &manifest).await;
    world.pass(HOLD_ENDS + 3).await;
    assert_eq!(world.preview_for_case(manifest, 1).await, None);
    assert!(!world.holds_preview(1).await);
}

/// What ends a photo ends its preview with the next pass: the deletion of its
/// post or its account, a delisting, and the end of its story. A preview whose
/// photo was never published, or has its lease at the hub's own provider, goes
/// with the upload hold. One that a removal keeps stays until its release.
#[sqlx::test(migrations = false)]
async fn what_ends_a_photo_ends_its_preview(pool: PgPool) {
    use ws_core::MediaDelisting as _;
    const ENDS: u64 = START + 30_000;
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let wren = world.site.creator(account(2), 2).await;
    let lark = world.site.creator(account(3), 3).await;
    world.connect_node(&quill).await;
    world.connect_node(&wren).await;
    let held = async |at: u64| {
        world.pass(at).await;
        let mut held = Vec::new();
        for seed in 1..=7 {
            if world.holds_preview(seed).await {
                held.push(seed);
            }
        }
        held
    };
    world.publish_on_node(&quill, 1, None).await;
    let deleted = world.publish_on_node(&quill, 2, None).await;
    world.publish_on_node(&wren, 3, None).await;
    let removed = world.publish_on_node(&quill, 4, None).await;
    world.publish_on_node(&quill, 5, Some(ENDS)).await;
    for seed in [6, 7] {
        let envelope = world.photo_on_node(&quill, seed, None);
        let failing = ContentId::of(&envelope);
        world.site.storage.state().failing.push(failing);
        let refused = world.site.register(&quill, &envelope).await;
        refused.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "node_unreachable");
    }
    let hosted = world.publish(&lark, &object(7, 2500), 0, None).await;
    assert_eq!(held(START + 1).await, [1, 2, 3, 4, 5, 6, 7]);
    // The author of this one chose no node.
    assert_eq!(
        world.preview_for_case(ContentId::of(&hosted), 7).await,
        None
    );

    world.site.release(quill.account, &deleted).await;
    world.site.delete_account(wren.account).await;
    let post = world.site.post_naming(b"a post", &removed).await;
    let mut conn = world.pool.acquire().await.unwrap();
    let kept = Delister(TestPosts).keep_media(&mut conn, &post, [9; 16]);
    assert!(kept.await.is_ok());
    removal(&world, post, true).await;
    world.site.run_outbox().await;
    // The delisting refuses it before the pass.
    assert_eq!(world.preview_for_case(removed, 4).await, None);
    let again = world.photo_on_node(&quill, 4, Some(ENDS));
    let again = world.site.register(&quill, &again).await;
    again.assert_refused(StatusCode::FORBIDDEN, "delisted");
    assert_eq!(held(START + 2).await, [1, 4, 5, 6, 7]);
    assert!(!world.served(ContentId::of(&preview(4))).await);
    let released = Delister(TestPosts).release_media(&mut conn, [9; 16]);
    assert!(released.await.is_ok());

    assert_eq!(held(START + UPLOAD_HOLD_SECS).await, [1, 5]);
    assert_eq!(held(ENDS + 2 * 86_400).await, [1]);
}

/// A person with a node publishes there: the hub names the node, fetches,
/// scans and leases, first for an hour and then for the term. The switch does
/// nothing to an account without a node.
#[sqlx::test(migrations = false)]
async fn a_photo_goes_to_the_node_of_its_account(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let wren = world.site.creator(account(2), 2).await;
    world.connect_node(&quill).await;
    let grant = async |creator: &Creator, media_type| {
        let id = ContentId::of(&object(1, 2500));
        world
            .site
            .grant(creator.account, id, 2500, media_type, 1)
            .await
    };
    let node = hex(node_id(1).as_bytes());
    for (creator, provider, url) in [
        (&quill, node.clone(), NODE_URL),
        (&wren, hex(PROVIDER.as_bytes()), BASE_URL),
    ] {
        let reply = grant(creator, 1).await;
        assert_eq!(reply.text("provider_id"), Some(provider));
        assert_eq!(reply.text("base_url").as_deref(), Some(url));
        let view = reply.assert_status(StatusCode::OK);
        assert_eq!(view["own_node"], url == NODE_URL);
        assert_eq!(view["parts"], url != NODE_URL);
    }

    let envelope = world.photo_on_node(&quill, 1, None);
    let manifest = ContentId::of(&envelope);
    let first = world.site.register(&quill, &envelope).await;
    first.assert_status(StatusCode::CREATED);
    let leases = [(START, START + 3600), (START, START + TERM)];
    assert_eq!(world.site.storage.leases_for(manifest), leases);
    let read = world.site.read(&manifest_id(&envelope)).await;
    let place = json!([{ "provider_id": node, "base_url": NODE_URL }]);
    assert_eq!(read.body["objects"][0]["locations"], place);
    // The first answer was lost: the same manifest again asks nobody.
    world.node.hold(0);
    let again = world.site.register(&quill, &envelope).await;
    assert_eq!(again.assert_status(StatusCode::OK), &first.body);
    assert_eq!(world.node.asked.load(Ordering::SeqCst), 0);

    // No video without smaller versions, which sound does not need, and nothing
    // without the node's name.
    grant(&quill, 20).await.assert_status(StatusCode::OK);
    let refused = grant(&quill, 16).await;
    refused.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "node_photos_only");
    let photo = object(1, 2500);
    let here = Item::of(&photo).at(vec![node_id(1)]);
    let video = Item {
        media_type: MediaType::Mp4,
        ..Item::of(&object(2, 2500)).at(vec![node_id(1)])
    };
    let refused = quill.manifest_with(&[here, video], START, None);
    let refused = world.site.register(&quill, &refused).await;
    refused.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "node_photos_only");
    let unnamed = world
        .site
        .register(&quill, &quill.manifest(&[&photo]))
        .await;
    let status = StatusCode::UNPROCESSABLE_ENTITY;
    unnamed.assert_refused_objects(status, "unsupported_location", &[ContentId::of(&photo)]);
}

/// Each failure of a node has its code, publishes nothing, and passes once the
/// node does its part.
#[sqlx::test(migrations = false)]
async fn a_node_that_fails_publishes_nothing_until_it_is_well(pool: PgPool) {
    const UNPROCESSABLE: StatusCode = StatusCode::UNPROCESSABLE_ENTITY;
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    world.connect_node(&quill).await;
    let photo = object(1, 2500);
    let id = ContentId::of(&photo);
    let envelope = world.photo_on_node(&quill, 1, None);
    let mut other = photo.clone();
    other[0] ^= 1;

    type Fault<'a> = &'a dyn Fn(&mut FakeState);
    let faults: [(Fault<'_>, StatusCode, &str, &[ContentId]); 7] = [
        (
            &|node| node.unavailable = true,
            UNPROCESSABLE,
            "node_unreachable",
            &[],
        ),
        (
            &|node| drop(node.objects.insert(id, photo[1..].to_vec())),
            UNPROCESSABLE,
            "size_mismatch",
            &[id],
        ),
        (
            &|node| drop(node.objects.insert(id, other.clone())),
            UNPROCESSABLE,
            "hash_mismatch",
            &[id],
        ),
        (
            &|node| drop(node.objects.remove(&id)),
            StatusCode::CONFLICT,
            "objects_missing",
            &[id],
        ),
        (
            &|node| node.refusing = Some("storage_full"),
            UNPROCESSABLE,
            "node_full",
            &[],
        ),
        (
            &|node| node.refusing = Some("account_not_served"),
            UNPROCESSABLE,
            "node_refused",
            &[],
        ),
        // Scanned before, and dropped since.
        (
            &|node| drop(node.objects.remove(&id)),
            StatusCode::CONFLICT,
            "objects_missing",
            &[id],
        ),
    ];
    for (break_it, status, code, objects) in faults {
        break_it(&mut world.site.storage.state());
        let refused = world.site.register(&quill, &envelope).await;
        if objects.is_empty() {
            refused.assert_refused(status, code);
        } else {
            refused.assert_refused_objects(status, code, objects);
        }
        let mut node = world.site.storage.state();
        (node.unavailable, node.refusing) = (false, None);
        node.objects.insert(id, photo.clone());
    }
    let rows = "SELECT count(*) FROM media.manifests";
    let rows: i64 = sqlx::query_scalar(rows)
        .fetch_one(&world.pool)
        .await
        .unwrap();
    assert_eq!(rows, 0);
    let registered = world.site.register(&quill, &envelope).await;
    registered.assert_status(StatusCode::CREATED);
}

/// A node slower than a request: the app is told to wait, the work goes on
/// without it and holds no scan slot, and the next request finds it done.
#[sqlx::test(migrations = false)]
async fn a_slow_node_makes_its_own_account_wait_and_nobody_else(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let wren = world.site.creator(account(2), 2).await;
    world.connect_node(&quill).await;
    let envelope = world.photo_on_node(&quill, 1, None);
    let registration = world.site.register(&quill, &envelope);
    let waits = world.node.during(1, registration, async {
        // The request is the only one that waits for the clock.
        tokio::time::pause();
        tokio::time::advance(PATIENCE).await;
        tokio::time::resume();
    });
    let waits = waits.await;
    waits.assert_refused(StatusCode::CONFLICT, "scan_pending");
    assert_eq!(waits.header("retry-after"), Some("10"));
    // One at a time for an account; the only scan slot is free for others.
    let second = world.photo_on_node(&quill, 2, None);
    let second = world.site.register(&quill, &second).await;
    second.assert_refused(StatusCode::CONFLICT, "scan_pending");
    world.publish(&wren, &object(3, 2500), 0, None).await;

    world.node.may_end.notify_one();
    let done = world.site.register(&quill, &envelope).await;
    done.assert_status(StatusCode::CREATED);
    // A fetch and the two leases.
    assert_eq!(world.node.asked.load(Ordering::SeqCst), 3);
}

/// What changed while the node answered the last lease decides.
#[sqlx::test(migrations = false)]
async fn a_node_that_goes_before_the_publication_gets_none(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    world.connect_node(&quill).await;
    let photo = ContentId::of(&object(1, 2500));
    let envelope = world.photo_on_node(&quill, 1, None);
    let suspended = "UPDATE media.nodes SET suspended = true";
    let well = "UPDATE media.nodes SET suspended = false";
    // The pass that drops previews took one just before.
    let dropped = "DELETE FROM media.previews";
    let gone = "UPDATE media.node_accounts SET provider_id = NULL";
    let register_while = async |last_lease, sql: &'static str| {
        let registration = world.site.register(&quill, &envelope);
        let reply = world.node.during(last_lease, registration, async {
            sqlx::query(sql).execute(&world.pool).await.unwrap();
            world.node.may_end.notify_one();
        });
        reply.await
    };
    let reply = register_while(3, dropped).await;
    reply.assert_refused(StatusCode::CONFLICT, "scan_pending");
    // The verdict is kept, but not the preview: the hub fetches again.
    let reply = register_while(3, suspended).await;
    reply.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "node_unreachable");
    let grant = world.site.grant(quill.account, photo, 2500, 1, 1).await;
    grant.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "node_unreachable");
    sqlx::query(well).execute(&world.pool).await.unwrap();

    let reply = register_while(2, gone).await;
    let status = StatusCode::UNPROCESSABLE_ENTITY;
    reply.assert_refused_objects(status, "unsupported_location", &[photo]);
    // The app uploads again, to hosted storage.
    world.publish(&quill, &object(1, 2500), 0, None).await;
}

/// A node that is away for three days keeps its posts: the hub asks it for one
/// lease a pass, and renews them all once it is back. Until its lease ends a
/// post names the node, and a suspended node is named nowhere.
#[sqlx::test(migrations = false)]
async fn a_node_that_was_away_keeps_its_posts(pool: PgPool) {
    const DAY: u64 = 86_400;
    let term = 7 * DAY;
    let limits = Limits {
        lease_term_secs: term,
        ..WORLD_LIMITS
    };
    let world = World::with_limits(pool, limits).await;
    let quill = world.site.creator(account(1), 1).await;
    world.connect_node(&quill).await;
    let mut posts = Vec::new();
    for seed in [1, 2, 3] {
        posts.push(world.publish_on_node(&quill, seed, None).await);
    }
    let pass = async |at: u64| {
        world.set_clock(at).await;
        world.node.hold(0);
        // The hosted pass leaves them alone.
        assert_eq!(world.site.renew().await.failed, 0);
        world.renew_at_nodes().await;
        world.node.asked.load(Ordering::SeqCst)
    };
    let named = async |post: &ContentId| {
        let read = world.site.read(&post.to_text()).await;
        let places = read.assert_status(StatusCode::OK)["objects"][0]["locations"].clone();
        places.as_array().map_or(0, Vec::len)
    };
    let due = START + term / 2 - 3600;
    assert_eq!(pass(due - 1).await, 0);
    world.site.storage.state().unavailable = true;
    assert_eq!(pass(due).await, 1);
    assert_eq!(pass(due + 3 * DAY).await, 1);
    assert_eq!(named(&posts[0]).await, 1);

    world.site.storage.state().unavailable = false;
    let back = due + 3 * DAY + 3600;
    sqlx::query("UPDATE media.nodes SET suspended = true")
        .execute(&world.pool)
        .await
        .unwrap();
    assert_eq!((pass(back).await, named(&posts[0]).await), (0, 0));
    sqlx::query("UPDATE media.nodes SET suspended = false")
        .execute(&world.pool)
        .await
        .unwrap();

    // One of them is deleted while the node answers.
    let mut deleted = 0;
    let renewal = world.node.during(3, world.renew_at_nodes(), async {
        let last = "SELECT manifest_id FROM media.leases ORDER BY next_attempt_at LIMIT 1";
        let last: Vec<u8> = sqlx::query_scalar(last)
            .fetch_one(&world.pool)
            .await
            .unwrap();
        let last = ContentId::from_bytes(&last).unwrap();
        world.site.release(quill.account, &last).await;
        deleted = posts.iter().position(|post| *post == last).unwrap();
        posts.remove(deleted);
        world.node.may_end.notify_one();
    });
    renewal.await;
    world.set_clock(START + term).await;
    for post in &posts {
        assert_eq!(
            world.site.storage.leases_for(*post).last(),
            Some(&(back, back + term))
        );
        assert_eq!(named(post).await, 1);
    }
    assert_eq!(pass(START + term).await, 0);
    // Nothing keeps its preview as if the renewal came after the deletion.
    world.sweep().await;
    let mut previews = Vec::new();
    for seed in 1..=3 {
        previews.push(world.holds_preview(seed).await);
    }
    assert!(!previews.remove(deleted));
    assert_eq!(previews, [true, true]);
}

/// Two photos, five minutes apart: the node refuses to renew the first, and the
/// person reads when the last one ends. A renewal that works, or a new code,
/// ends that.
#[sqlx::test(migrations = false)]
async fn a_node_that_refuses_the_account_says_until_when_its_photos_last(pool: PgPool) {
    const DAY: u64 = 86_400;
    let term = 7 * DAY;
    let limits = Limits {
        lease_term_secs: term,
        ..WORLD_LIMITS
    };
    let world = World::with_limits(pool, limits).await;
    let quill = world.site.creator(account(1), 1).await;
    let wren = world.site.creator(account(2), 2).await;
    for creator in [&quill, &wren] {
        world.connect_node(creator).await;
    }
    let first = world.publish_on_node(&quill, 1, None).await;
    world.set_clock(START + 300).await;
    world.publish_on_node(&quill, 2, None).await;
    let until = async |creator: &Creator| {
        let own = world
            .site
            .call("GET", "/media/nodes", Some(creator.account));
        own.await.assert_status(StatusCode::OK)["node"]["refused_until"].clone()
    };
    let pass = async |at: u64, refusing: Option<&'static str>| {
        world.site.storage.state().refusing = refusing;
        world.set_clock(at).await;
        world.renew_at_nodes().await;
    };

    let due = START + term / 2 - 3600;
    pass(due, Some("account_not_served")).await;
    assert_eq!(until(&quill).await, json!(START + 300 + term));
    assert_eq!(until(&wren).await, Value::Null);
    pass(due + 600, None).await;
    assert_eq!(until(&quill).await, Value::Null);

    let again = due + term / 2;
    pass(again, Some("wrong_signer")).await;
    assert_ne!(until(&quill).await, Value::Null);
    world.site.storage.state().refusing = None;
    let code = connect_code(&hub_root(), 1, quill.account, NODE_URL, again);
    let body = json!({ "code": code }).to_string().into_bytes();
    let connected = world
        .site
        .call_with("POST", "/media/nodes", Some(quill.account), body)
        .await;
    let node = connected.assert_status(StatusCode::OK).clone();
    assert_eq!(node["refused_until"], Value::Null);
    world.renew_at_nodes().await;
    let leases = world.site.storage.leases_for(first);
    assert_eq!(leases.last(), Some(&(again, again + term)));
}

/// The end of a post on hosted storage ends its holds there, also of a photo
/// that a post on the node names too.
#[sqlx::test(migrations = false)]
async fn a_photo_on_the_node_keeps_nothing_on_hosted_storage(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let photo = object(1, 2500);
    let hosted = world.publish(&quill, &photo, 1, None).await;
    world.connect_node(&quill).await;
    world.publish_on_node(&quill, 1, None).await;
    world
        .site
        .release(quill.account, &ContentId::of(&hosted))
        .await;
    assert!(!world.served(ContentId::of(&photo)).await);
}
