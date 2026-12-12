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
    _dir: TempDir,
}

impl World {
    async fn new(pool: PgPool) -> Self {
        let dir = TempDir::new();
        // The provider's own pool, as in the binary: a registration holds
        // a connection of the hub's pool while the provider takes its own.
        let provider_pool = PgPoolOptions::new()
            .max_connections(2)
            .connect_with((*pool.connect_options()).clone())
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let state = PgStateStore::new(provider_pool);
        state.migrate().await.unwrap_or_else(|err| panic!("{err}"));
        let backend = FsBackend::open(&dir.0)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let grant_key = GrantKey::from_seed(&GRANT_SEED);
        let clock = ManualClock::new(UnixTime::from_secs(START));
        let limits = Limits {
            max_stored_bytes: 1_000_000,
            max_uploads: 4,
            lease_term_secs: TERM,
        };
        let options = ProviderOptions {
            uploads: UploadPolicy::new()
                .max_stored_bytes(limits.max_stored_bytes)
                .max_concurrent_uploads(limits.max_uploads),
            ..ProviderOptions::default()
        };
        let provider = Provider::with_options(
            PROVIDER,
            backend,
            state,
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
            pool,
            |media| media,
            Some(hosted),
            Arc::new(FakeStorage::new()),
        )
        .await;
        Self {
            site,
            provider,
            clock,
            _dir: dir,
        }
    }

    async fn set_clock(&self, at: u64) {
        self.site.set_clock(at).await;
        self.clock.set(UnixTime::from_secs(at));
    }

    /// Asks the hub for a grant as `creator` and uploads `bytes` with it.
    async fn upload(&self, creator: &Creator, bytes: &[u8]) -> ContentId {
        let id = ContentId::of(bytes);
        let size = u64::try_from(bytes.len()).unwrap_or(0);
        let reply = self.site.grant(creator.account, id, size, 1, 1).await;
        let grant = unb64(
            reply.assert_status(StatusCode::OK)["grant"]
                .as_str()
                .unwrap_or_default(),
        );
        let mut upload = self
            .provider
            .start_upload(&grant, Some(size))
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
    assert_eq!(world.site.renew().await, ws_media::RenewReport::default());
    world.sweep().await;
    assert!(world.served(id).await);
    world.set_clock(ends).await;
    world.sweep().await;
    assert!(!world.served(id).await);
}

#[sqlx::test(migrations = false)]
async fn an_object_another_account_still_names_stays(pool: PgPool) {
    let world = World::new(pool).await;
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
