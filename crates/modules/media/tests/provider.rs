//! The module with a real hosted provider: a `ws_storage::Provider` over a
//! filesystem backend in a temporary directory, its state in the schema
//! `storage` of the test database on a pool of its own, and a manual
//! provider clock that the test moves with the hub clock.
//!
//! An object goes through the whole path: a grant from the hub, an upload
//! to the provider, a registration, a deletion, and the provider's sweep
//! once the last lease ended.

mod common;

use std::path::PathBuf;
use std::sync::Arc;

use axum::http::StatusCode;
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use ws_media::{GrantKey, HostedMedia, Limits, ProviderStorage};
use ws_protocol::limits::{MAX_CLOCK_SKEW_SECS, UPLOAD_HOLD_SECS};
use ws_protocol::{ContentId, UnixTime};
use ws_storage::{
    FsBackend, HubKeys, ManualClock, PgStateStore, Provider, ProviderError, ProviderOptions,
    Refusal, UploadPolicy,
};

use common::*;

type TestProvider = Provider<FsBackend, PgStateStore, HubKeys, ManualClock>;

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
    provider: TestProvider,
    clock: ManualClock,
    pool: PgPool,
    provider_pool: PgPool,
    backend: FsBackend,
    limits: Limits,
    dir: TempDir,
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
        let (site, provider) =
            Self::assemble(&pool, &provider_pool, &backend, &clock, limits).await;
        Self {
            site,
            provider,
            clock,
            pool,
            provider_pool,
            backend,
            limits,
            dir,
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
    ) -> (Site, TestProvider) {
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
            PgStateStore::new(provider_pool.clone()),
            HubKeys::new(grant_key.verifying_key().clone()),
            clock.clone(),
            options,
        )
        .unwrap_or_else(|err| panic!("{err}"));
        provider
            .recover()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let hosted = HostedMedia::new(
            Arc::new(ProviderStorage::new(provider.clone())),
            grant_key,
            BASE_URL,
            limits,
        )
        .unwrap_or_else(|err| panic!("{err}"));
        let site = Site::build_with(
            pool.clone(),
            |media| media,
            Some(hosted),
            Arc::new(FakeStorage::new()),
        )
        .await;
        (site, provider)
    }

    /// Stops the hub and its provider and starts both again on the same
    /// database and directory. The new provider runs restart recovery
    /// before anything is served.
    async fn restart(self) -> Self {
        let Self {
            site,
            provider,
            clock,
            pool,
            provider_pool,
            backend,
            limits,
            dir,
        } = self;
        drop(site);
        tokio::time::timeout(WAIT_LIMIT, provider.close())
            .await
            .unwrap_or_else(|_| panic!("a clone of the provider still lives"));
        let (site, provider) =
            Self::assemble(&pool, &provider_pool, &backend, &clock, limits).await;
        Self {
            site,
            provider,
            clock,
            pool,
            provider_pool,
            backend,
            limits,
            dir,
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
        match self.provider.open(id, None).await {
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

#[sqlx::test(migrations = false)]
async fn a_deleted_manifest_leaves_hosted_storage_once_its_lease_ends(pool: PgPool) {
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
    let read = world.site.read(&manifest).await;
    assert_eq!(
        read.assert_status(StatusCode::OK)["objects"][0]["locations"][0]["base_url"],
        BASE_URL
    );

    // The lease, not the upload hold, keeps the object.
    world.set_clock(HOLD_ENDS).await;
    world.sweep().await;
    assert!(world.served(id).await);

    world
        .site
        .delete(quill.account, &manifest)
        .await
        .assert_status(StatusCode::NO_CONTENT);
    // Still live by the last lease: one second before its end plus the
    // skew, the object is served; at that point it is not.
    let ends = START + TERM + MAX_CLOCK_SKEW_SECS;
    world.set_clock(ends - 1).await;
    let report = world.site.renew().await;
    assert_eq!(
        report,
        ws_media::RenewReport {
            grants_reclaimed: report.grants_reclaimed,
            ..ws_media::RenewReport::default()
        }
    );
    world.sweep().await;
    assert!(world.served(id).await);
    world.set_clock(ends).await;
    world.sweep().await;
    assert!(!world.served(id).await);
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

/// Registers a manifest of one uploaded object at [`START`], lets the
/// renewal loop miss the whole term, moves the clock to `late` seconds
/// after the lease's end, optionally restarts hub and provider, and runs
/// one renewal pass.
async fn renew_late(
    pool: PgPool,
    late: u64,
    restart: bool,
) -> (World, String, ContentId, ws_media::RenewReport) {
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
    world.set_clock(START + TERM + late).await;
    let world = if restart {
        world.restart().await
    } else {
        world
    };
    let report = world.site.renew().await;
    (world, manifest, id, report)
}

#[sqlx::test(migrations = false)]
async fn a_renewal_at_the_old_term_plus_299_seconds_keeps_the_object(pool: PgPool) {
    let (world, manifest, id, report) = renew_late(pool, 299, true).await;
    assert_eq!((report.renewed, report.incomplete), (1, 0));
    assert!(world.served(id).await);
    assert!(world.site.lost(&manifest).await.is_empty());
    let now = START + TERM + 299;
    assert_eq!(
        world.site.schedule(&manifest).await,
        Some((now + TERM - TERM / 2 - ws_media::RENEW_MARGIN_SECS, 0))
    );
    let view = world.site.read(&manifest).await;
    assert_eq!(
        view.assert_status(StatusCode::OK)["objects"][0]["locations"][0]["base_url"],
        BASE_URL
    );
}

/// At the old term plus the skew the object has ended. The provider does
/// not bring it back, and the hub records the loss instead of a healthy
/// lease: it marks the object lost, names no location for it, and tries
/// again after a backoff.
async fn check_lost_at_300(world: &World, manifest: &str, id: ContentId) {
    let now = START + TERM + 300;
    assert!(!world.served(id).await);
    assert_eq!(world.site.lost(manifest).await, vec![id]);
    assert_eq!(
        world.site.schedule(manifest).await,
        Some((now + ws_media::RENEW_RETRY_MIN_SECS, 1))
    );
    assert_eq!(
        world.site.lease(manifest).await,
        Some((now, now + TERM, true))
    );
    let view = world.site.read(manifest).await;
    let object_view = &view.assert_status(StatusCode::OK)["objects"][0];
    assert_eq!(object_view["lost"], true);
    assert_eq!(object_view["locations"], serde_json::json!([]));
}

#[sqlx::test(migrations = false)]
async fn a_renewal_at_the_old_term_plus_300_seconds_after_a_restart_reports_the_loss(pool: PgPool) {
    let (world, manifest, id, report) = renew_late(pool, 300, true).await;
    assert_eq!((report.renewed, report.incomplete), (0, 1));
    // Recovery removed the bytes before the provider served anything.
    assert_eq!(world.stored_files(), 0);
    check_lost_at_300(&world, &manifest, id).await;

    // The creator uploads the object again under a new grant, and the
    // next attempt after the backoff finds it present.
    let quill = world.site.creator(account(1), 9).await;
    world.upload(&quill, &object(1, 2500)).await;
    world
        .set_clock(START + TERM + 300 + ws_media::RENEW_RETRY_MIN_SECS)
        .await;
    let report = world.site.renew().await;
    assert_eq!((report.renewed, report.incomplete), (1, 0));
    assert!(world.site.lost(&manifest).await.is_empty());
    assert!(world.served(id).await);
}

#[sqlx::test(migrations = false)]
async fn a_renewal_at_the_old_term_plus_300_seconds_without_a_restart_reports_the_loss(
    pool: PgPool,
) {
    let (world, manifest, id, report) = renew_late(pool, 300, false).await;
    assert_eq!((report.renewed, report.incomplete), (0, 1));
    check_lost_at_300(&world, &manifest, id).await;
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

/// A registration that finds a recorded verification for each object
/// skips the fetch, so only the provider's lease decision sees the file.
/// A file shorter than its recorded length counts as missing there: the
/// registration is refused with `objects_missing` and charges nothing.
#[sqlx::test(migrations = false)]
async fn a_registration_with_cached_verification_refuses_a_file_cut_short(pool: PgPool) {
    let world = World::new(pool).await;
    let quill = world.site.creator(account(1), 1).await;
    let wren = world.site.creator(account(2), 2).await;
    let short = object(3, 1800);
    let short_id = world.upload(&wren, &short).await;
    world
        .site
        .register(&wren, &wren.manifest(&[&short]))
        .await
        .assert_status(StatusCode::CREATED);
    let generation: Vec<u8> =
        sqlx::query_scalar("SELECT generation FROM storage.objects WHERE content_id = $1")
            .bind(&short_id.to_bytes()[..])
            .fetch_one(&world.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    let name = ws_storage::GenerationId::from_slice(&generation)
        .unwrap_or_else(|err| panic!("{err}"))
        .to_text();
    std::fs::OpenOptions::new()
        .write(true)
        .open(world.dir.0.join("objects").join(name))
        .and_then(|file| file.set_len(1799))
        .unwrap_or_else(|err| panic!("{err}"));

    let envelope = quill.manifest(&[&short]);
    world
        .site
        .register(&quill, &envelope)
        .await
        .assert_refused_objects(StatusCode::CONFLICT, "objects_missing", &[short_id]);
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
