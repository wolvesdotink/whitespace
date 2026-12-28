//! The media module in the complete application with a real hosted
//! provider: the production registry, real signatures through the
//! identity module, the hub keys checked with a certificate for the grant
//! key, `ws_api::hosted::start_on` with a filesystem backend in a
//! temporary directory, and the provider's router mounted under
//! `/hosted-storage` as `run` mounts it.
//!
//! The provider runs on the operating system clock, like the identity
//! module's hub clock, so manifests are created at the current time. The
//! media module's own tests cover the boundaries with a manual clock.
//!
//! The deletion tests delete an account through the identity route and
//! work off the outbox as the worker does, with an app state that has no
//! hosted storage, and check the hub's rows and the provider's.

use crate::common;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Device, Setup, hex, now};
use common::hub::Viewer;
use common::{Reply, get};
use serde_json::json;
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use ws_api::config::{HostedConfig, Limits, STORAGE_PATH};
use ws_api::hosted::Hosted;
use ws_core::{Dispatcher, DispatcherConfig};
use ws_crypto::{DecapsulationKey, KemAlgorithm};
use ws_imaging::MediaProcessor;
use ws_media::GrantKey;
use ws_protocol::http::{GRANT_HEADER, encode_grant_header};
use ws_protocol::post::{AspectRatio, Block, ImageBlock, Post};
use ws_protocol::{
    AccountId, ContentId, KeyId, Manifest, MediaType, ObjectEntry, ObjectRole, ProviderId,
};

/// The provider id of the test provider. A test value.
const PROVIDER: [u8; 32] = [0x70; 32];
/// The seed of the test hub grant key. A test value.
const GRANT_SEED: [u8; 32] = [0x67; 32];
const BASE_URL: &str = "https://hub.example/hosted-storage";

/// A directory under the system temp directory, removed on drop. Its name
/// only keeps parallel tests apart; no assertion depends on it.
struct TempDir(PathBuf);

impl TempDir {
    fn new() -> Self {
        let name: [u8; 16] = ws_crypto::random_bytes().unwrap_or_else(|err| panic!("{err}"));
        let path = std::env::temp_dir().join(format!("ws-api-media-{}", hex(&name)));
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
    setup: Setup,
    hosted: Hosted,
    pool: PgPool,
    config: HostedConfig,
    dir: TempDir,
}

impl World {
    /// The app with hosted storage on and `limits` for the API's own
    /// routes.
    async fn start(pool: PgPool, limits: Limits) -> Self {
        Self::start_sweeping(pool, limits, Duration::from_secs(60)).await
    }

    /// As [`start`](Self::start), with the provider sweeping every
    /// `sweep_interval`.
    async fn start_sweeping(pool: PgPool, limits: Limits, sweep_interval: Duration) -> Self {
        let dir = TempDir::new();
        let config = HostedConfig {
            dir: dir.0.clone(),
            provider_id: ProviderId::from_bytes(PROVIDER),
            base_url: BASE_URL.to_owned(),
            grant_key: GrantKey::from_seed(&GRANT_SEED),
            retired_grant_key: None,
            limits: ws_media::Limits::default(),
            sweep_interval,
            meter_interval: std::time::Duration::from_secs(3600),
            meter_lock_timeout: ws_api::config::DEFAULT_METER_LOCK_TIMEOUT,
            meter_read_timeout: ws_storage::DEFAULT_METER_READ_TIMEOUT,
        };
        let (setup, hosted) = Self::start_app(&pool, limits, &config).await;
        Self {
            setup,
            hosted,
            pool,
            config,
            dir,
        }
    }

    async fn start_app(pool: &PgPool, limits: Limits, config: &HostedConfig) -> (Setup, Hosted) {
        // The provider's own pool on the test database, as in `run`.
        let provider_pool = PgPoolOptions::new()
            .max_connections(2)
            .connect_with((*pool.connect_options()).clone())
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        // The hub keys first, with a certificate for the grant key, then
        // hosted storage, as `run` starts them.
        Setup::start_hosted(pool.clone(), limits, config, provider_pool).await
    }

    /// Stops the app and its hosted storage, as a shutdown of `ws-api`
    /// does, and returns what a later start needs.
    async fn stop(self) -> (PgPool, HostedConfig, TempDir) {
        let Self {
            setup,
            hosted,
            pool,
            config,
            dir,
        } = self;
        drop(setup);
        hosted.shut_down(WAIT_LIMIT).await;
        (pool, config, dir)
    }

    /// Starts the app again on the same database and directory.
    async fn restart(pool: PgPool, config: HostedConfig, dir: TempDir) -> Self {
        let (setup, hosted) = Self::start_app(&pool, Limits::default(), &config).await;
        Self {
            setup,
            hosted,
            pool,
            config,
            dir,
        }
    }

    /// Deletes `device`'s account with its root key, through the route.
    async fn delete_account(&self, device: &Device) {
        let reply = self.setup.send(self.setup.deletion(device)).await;
        assert_eq!(reply.status, StatusCode::ACCEPTED, "{:?}", reply.body);
    }

    /// Whether the deletion of `device`'s account is complete, by the
    /// status route.
    async fn deletion_complete(&self, device: &Device) -> bool {
        let status = self.setup.send(get(&deletion_path(device))).await;
        assert_eq!(status.status, StatusCode::OK, "{:?}", status.body);
        status.json()["complete"] == true
    }

    async fn usage(&self, account: AccountId) -> ws_storage::AccountUsage {
        self.hosted
            .media
            .storage()
            .account_usage(account)
            .await
            .unwrap_or_else(|err| panic!("{err:?}"))
    }

    /// The files of storage generations in the provider's directory.
    fn stored_files(&self) -> usize {
        std::fs::read_dir(self.dir.0.join("objects"))
            .map(|entries| entries.count())
            .unwrap_or(0)
    }

    /// Waits until the provider's sweep left `files` files.
    async fn wait_for_files(&self, files: usize) {
        let deadline = Instant::now() + WAIT_LIMIT;
        while self.stored_files() != files {
            assert!(
                Instant::now() < deadline,
                "the sweep left {} files, not {files}",
                self.stored_files()
            );
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }

    async fn grant(&self, device: &Device, bytes: &[u8]) -> Reply {
        let body = json!({
            "content_id": ContentId::of(bytes).to_text(),
            "size": bytes.len(),
            "media_type": MediaType::Png.code(),
            "role": ObjectRole::Original.code(),
        })
        .to_string();
        self.setup
            .send(self.setup.signed(device, "POST", "/media/grants", &body))
            .await
    }

    /// Uploads `bytes` to the provider through the app under `grant`, the
    /// base64url grant envelope from the grant route.
    async fn upload(&self, grant: &str, bytes: &[u8]) -> Reply {
        let envelope = URL_SAFE_NO_PAD
            .decode(grant)
            .unwrap_or_else(|err| panic!("{err}"));
        let request = Request::post(format!("{STORAGE_PATH}/v1/uploads"))
            .header(
                GRANT_HEADER,
                encode_grant_header(&envelope).unwrap_or_else(|err| panic!("{err}")),
            )
            .header(header::CONTENT_TYPE, "application/octet-stream")
            .header(header::CONTENT_LENGTH, bytes.len())
            .body(Body::from(bytes.to_vec()))
            .unwrap_or_else(|err| panic!("{err}"));
        self.setup.send(request).await
    }

    async fn register(&self, device: &Device, envelope: &[u8]) -> Reply {
        let id = ContentId::of(envelope).to_text();
        let body = json!({ "manifest": URL_SAFE_NO_PAD.encode(envelope) }).to_string();
        self.setup
            .send(
                self.setup
                    .signed(device, "PUT", &format!("/media/manifests/{id}"), &body),
            )
            .await
    }

    async fn download(&self, id: ContentId) -> Reply {
        self.setup
            .send(get(&format!("{STORAGE_PATH}/v1/objects/{}", id.to_text())))
            .await
    }
}

/// How long a test waits for something that happens in the background.
const WAIT_LIMIT: Duration = Duration::from_secs(30);

fn deletion_path(device: &Device) -> String {
    format!(
        "/identity/accounts/{}/deletion",
        hex(device.account.as_bytes())
    )
}

/// Works off the outbox as the worker does: the production registry, and
/// an app state with the pool only, so no hosted storage.
async fn run_outbox(pool: &PgPool) {
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    let dispatcher = Dispatcher::new(
        ws_app::handler_state(pool.clone()),
        &registry,
        DispatcherConfig::default(),
    )
    .unwrap_or_else(|err| panic!("{err}"));
    dispatcher
        .run_until_idle()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
}

/// The rows of the media module and of the provider that name `account`.
async fn rows_naming(pool: &PgPool, account: AccountId) -> i64 {
    sqlx::query_scalar(
        "SELECT (SELECT count(*) FROM media.manifests WHERE account = $1)
              + (SELECT count(*) FROM media.grants WHERE account = $1)
              + (SELECT count(*) FROM storage.account_holds WHERE account = $1)
              + (SELECT count(*) FROM storage.objects WHERE account = $1)
              + (SELECT count(*) FROM storage.grant_records WHERE account = $1)",
    )
    .bind(&account.as_bytes()[..])
    .fetch_one(pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"))
}

/// A manifest of `device`'s account, created now, naming `bytes` as an
/// original JPEG stored at the test provider.
fn manifest(device: &Device, bytes: &[u8]) -> Vec<u8> {
    manifest_of(device, &[bytes])
}

/// A manifest of `device`'s account, created now, naming each of
/// `objects` as an original JPEG stored at the test provider.
fn manifest_of(device: &Device, objects: &[&[u8]]) -> Vec<u8> {
    let entries = objects
        .iter()
        .map(|bytes| {
            ObjectEntry::new(
                ContentId::of(bytes),
                u64::try_from(bytes.len()).unwrap_or(0),
                MediaType::Png,
                ObjectRole::Original,
                vec![ProviderId::from_bytes(PROVIDER)],
            )
            .unwrap_or_else(|err| panic!("{err}"))
        })
        .collect();
    Manifest::new(device.account, now(), entries)
        .and_then(|manifest| manifest.sign(&device.key))
        .unwrap_or_else(|err| panic!("{err}"))
        .as_bytes()
        .to_vec()
}

#[track_caller]
fn assert_refused(reply: &Reply, status: StatusCode, code: &str) {
    let problem = reply.assert_problem(status);
    assert_eq!(problem["code"], code, "{problem}");
}

#[sqlx::test(migrations = false)]
async fn an_image_is_granted_uploaded_registered_read_and_deleted(pool: PgPool) {
    let world = World::start(pool, Limits::default()).await;
    let quill = world.setup.device().await;
    let bytes = common::images::png(1000, 1);
    let object = ContentId::of(&bytes);

    let reply = world.grant(&quill, &bytes).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    let grant = reply.json();
    assert_eq!(grant["provider_id"], hex(&PROVIDER));
    assert_eq!(grant["base_url"], BASE_URL);
    let upload = world
        .upload(grant["grant"].as_str().unwrap_or_default(), &bytes)
        .await;
    assert_eq!(upload.status, StatusCode::NO_CONTENT, "{:?}", upload.body);

    let envelope = manifest(&quill, &bytes);
    let id = ContentId::of(&envelope).to_text();
    let reply = world.register(&quill, &envelope).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    let receipt = reply.json();
    let again = world.register(&quill, &envelope).await;
    assert_eq!(again.status, StatusCode::OK, "{:?}", again.body);
    assert_eq!(again.json(), receipt);

    // Only the creator reads the registration: anonymous and another
    // account learn nothing.
    let anonymous = world
        .setup
        .send(get(&format!("/media/manifests/{id}")))
        .await;
    assert_eq!(anonymous.status, StatusCode::UNAUTHORIZED);
    let wren = world.setup.device().await;
    assert_refused(
        &world
            .setup
            .call(&wren, "GET", &format!("/media/manifests/{id}"))
            .await,
        StatusCode::NOT_FOUND,
        "manifest_not_found",
    );
    let read = world
        .setup
        .call(&quill, "GET", &format!("/media/manifests/{id}"))
        .await;
    assert_eq!(read.status, StatusCode::OK, "{:?}", read.body);
    let view = read.json();
    assert_eq!(view["received_at"], receipt["received_at"]);
    assert_eq!(view["objects"][0]["content_id"], object.to_text());
    assert_eq!(
        view["objects"][0]["locations"],
        json!([{ "provider_id": hex(&PROVIDER), "base_url": BASE_URL }])
    );
    let download = world.download(object).await;
    assert_eq!(download.status, StatusCode::OK);
    assert_eq!(download.body.as_ref(), bytes.as_slice());

    let reply = world
        .setup
        .call(&quill, "DELETE", &format!("/media/manifests/{id}"))
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{:?}", reply.body);
    assert_refused(
        &world
            .setup
            .call(&quill, "GET", &format!("/media/manifests/{id}"))
            .await,
        StatusCode::NOT_FOUND,
        "manifest_not_found",
    );
    assert!(!world.hosted.stopped());
}

#[sqlx::test(migrations = false)]
async fn an_attachment_is_uploaded_and_read_and_goes_with_its_account(pool: PgPool) {
    let world = World::start(pool, Limits::default()).await;
    let [quill, wren] = [world.setup.device().await, world.setup.device().await];
    let group = [0x77; 32];
    sqlx::query("INSERT INTO messaging.groups (group_id, epoch, state) VALUES ($1, 1, '')")
        .bind(&group[..])
        .execute(&world.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let member =
        "INSERT INTO messaging.members (group_id, device_key_id, account) VALUES ($1, $2, $3)";
    sqlx::query(member)
        .bind(&group[..])
        .bind(&KeyId::of(quill.key.verifying_key()).as_bytes()[..])
        .bind(&quill.account.as_bytes()[..])
        .execute(&world.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    let sealed = vec![0x5a; 5000];
    let object = ContentId::of(&sealed);
    let body = json!({"group_id": hex(&group), "content_id": object.to_text(), "size": 5000});
    let ask = async |device: &Device| {
        let body = body.to_string();
        let request = world
            .setup
            .signed(device, "POST", "/media/attachments", &body);
        world.setup.send(request).await
    };
    assert_refused(&ask(&wren).await, StatusCode::FORBIDDEN, "not_a_member");
    let reply = ask(&quill).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    let grant = reply.json();
    let grant = grant["grant"].as_str().unwrap_or_default();
    let upload = world.upload(grant, &sealed).await;
    assert_eq!(upload.status, StatusCode::NO_CONTENT, "{:?}", upload.body);
    assert_eq!(world.usage(quill.account).await.stored_bytes, 5000);
    assert_eq!(world.download(object).await.body.as_ref(), sealed);

    // Its lease goes on after an ending, and ends with the account.
    let path = format!("/media/attachments/{}", object.to_text());
    let ended = world.setup.call(&quill, "DELETE", &path).await;
    assert_eq!(ended.status, StatusCode::NO_CONTENT, "{:?}", ended.body);
    assert_eq!(world.download(object).await.status, StatusCode::OK);
    world.delete_account(&quill).await;
    run_outbox(&world.pool).await;
    assert_eq!(world.download(object).await.status, StatusCode::NOT_FOUND);
}

/// The provider's router is mounted outside the API's middleware, so the
/// API's body limit does not apply to an upload.
#[sqlx::test(migrations = false)]
async fn an_upload_is_not_held_to_the_api_body_limit(pool: PgPool) {
    let limits = Limits {
        body_limit: 65_536,
        ..Limits::default()
    };
    let world = World::start(pool, limits).await;
    let quill = world.setup.device().await;
    let bytes = vec![0x5a; 65_537];

    let reply = world.grant(&quill, &bytes).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    let grant = reply.json();
    let upload = world
        .upload(grant["grant"].as_str().unwrap_or_default(), &bytes)
        .await;
    assert_eq!(upload.status, StatusCode::NO_CONTENT, "{:?}", upload.body);
}

#[sqlx::test(migrations = false)]
async fn a_hub_without_hosted_storage_refuses_grants_and_serves_no_storage(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let quill = setup.device().await;
    let body = json!({
        "content_id": ContentId::of(b"x").to_text(),
        "size": 1,
        "media_type": MediaType::Png.code(),
        "role": ObjectRole::Original.code(),
    })
    .to_string();
    let reply = setup
        .send(setup.signed(&quill, "POST", "/media/grants", &body))
        .await;
    assert_refused(
        &reply,
        StatusCode::SERVICE_UNAVAILABLE,
        "hosted_storage_off",
    );
    let reply = setup
        .send(get(&format!(
            "{STORAGE_PATH}/v1/objects/{}",
            ContentId::of(b"x").to_text()
        )))
        .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
}

/// Uploads `bytes` as `device` and checks that the provider took them.
async fn upload_as(world: &World, device: &Device, bytes: &[u8]) {
    let reply = world.grant(device, bytes).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    let upload = world
        .upload(reply.json()["grant"].as_str().unwrap_or_default(), bytes)
        .await;
    assert_eq!(upload.status, StatusCode::NO_CONTENT, "{:?}", upload.body);
}

#[sqlx::test(migrations = false)]
async fn a_deleted_accounts_media_leaves_the_hub_and_its_provider(pool: PgPool) {
    let world = World::start_sweeping(pool, Limits::default(), Duration::from_secs(1)).await;
    let quill = world.setup.device().await;
    let wren = world.setup.device().await;
    let only = common::images::png(1000, 3);
    let shared = common::images::png(1000, 4);
    upload_as(&world, &quill, &only).await;
    upload_as(&world, &quill, &shared).await;
    let reply = world
        .register(&quill, &manifest_of(&quill, &[&only, &shared]))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    let reply = world.register(&wren, &manifest(&wren, &shared)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    // A grant the account holds and has not used.
    let unused = b"a photo never uploaded".to_vec();
    let open = world.grant(&quill, &unused).await;
    assert_eq!(open.status, StatusCode::OK, "{:?}", open.body);
    let size = |bytes: &[u8]| u64::try_from(bytes.len()).unwrap_or(0);
    assert_eq!(
        world.usage(quill.account).await.stored_bytes,
        size(&only) + size(&shared)
    );
    assert_eq!(world.usage(wren.account).await.stored_bytes, size(&shared));
    assert_eq!(world.stored_files(), 2);

    world.delete_account(&quill).await;
    assert!(!world.deletion_complete(&quill).await);
    run_outbox(&world.pool).await;
    assert!(world.deletion_complete(&quill).await);

    // No row of the hub or of its provider names the account, and the
    // provider charges it nothing.
    assert_eq!(rows_naming(&world.pool, quill.account).await, 0);
    let usage = world.usage(quill.account).await;
    assert_eq!(
        (usage.stored_bytes, usage.pending_bytes, usage.uploads),
        (0, 0, 0)
    );
    // The provider stops serving the account's own object at once, and
    // keeps the other account's, served and charged.
    assert_eq!(
        world.download(ContentId::of(&only)).await.status,
        StatusCode::NOT_FOUND
    );
    let download = world.download(ContentId::of(&shared)).await;
    assert_eq!(download.status, StatusCode::OK);
    assert_eq!(download.body.as_ref(), shared.as_slice());
    assert_eq!(world.usage(wren.account).await.stored_bytes, size(&shared));
    // The grant the account still held lets nothing through.
    let upload = world
        .upload(open.json()["grant"].as_str().unwrap_or_default(), &unused)
        .await;
    assert_refused(&upload, StatusCode::FORBIDDEN, "account_not_served");
    // The sweep removes the bytes of the account's object, and only those.
    world.wait_for_files(1).await;
    assert_eq!(
        world.download(ContentId::of(&shared)).await.status,
        StatusCode::OK
    );
    assert!(!world.hosted.stopped());
}

#[sqlx::test(migrations = false)]
async fn a_deletion_while_hosted_storage_is_down_completes_and_the_next_start_sweeps(pool: PgPool) {
    let world = World::start_sweeping(pool, Limits::default(), Duration::from_secs(1)).await;
    let quill = world.setup.device().await;
    let bytes = common::images::png(1000, 2);
    upload_as(&world, &quill, &bytes).await;
    let reply = world.register(&quill, &manifest(&quill, &bytes)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    world.delete_account(&quill).await;

    // `ws-api` stops, and the worker runs the erasure without it.
    let (pool, config, dir) = world.stop().await;
    run_outbox(&pool).await;
    assert_eq!(rows_naming(&pool, quill.account).await, 0);
    let world = World::restart(pool, config, dir).await;
    assert!(world.deletion_complete(&quill).await);
    // The bytes are still on disk until the provider sweeps, and are not
    // served meanwhile.
    assert_eq!(
        world.download(ContentId::of(&bytes)).await.status,
        StatusCode::NOT_FOUND
    );
    world.wait_for_files(0).await;
}

/// The length of a PNG of [`common::images::png`] that is 64 by 64
/// pixels: 64 rows of 193 bytes in one stored block, and the fixed parts.
const SQUARE_PNG: usize = 83 + 64 * 193 + 5;

/// A post of `device`'s account, created now, naming `manifest` and
/// holding `blocks`, as envelope bytes.
fn image_post(device: &Device, manifest: &[u8], blocks: Vec<Block>) -> Vec<u8> {
    Post::new(device.account, now(), Some(ContentId::of(manifest)), blocks)
        .and_then(|post| post.sign(&device.key))
        .unwrap_or_else(|err| panic!("{err}"))
        .as_bytes()
        .to_vec()
}

fn image_block(original: &[u8], ratio: AspectRatio) -> Block {
    Block::Image(
        ImageBlock::new(ContentId::of(original), ratio, "A test pattern.")
            .unwrap_or_else(|err| panic!("{err}")),
    )
}

async fn publish(world: &World, device: &Device, envelope: &[u8]) -> Reply {
    let id = ContentId::of(envelope).to_text();
    let body = json!({ "post": URL_SAFE_NO_PAD.encode(envelope) }).to_string();
    world
        .setup
        .send(
            world
                .setup
                .signed(device, "PUT", &format!("/posts/{id}"), &body),
        )
        .await
}

/// Grants and uploads `bytes` for `device`.
async fn store(world: &World, device: &Device, bytes: &[u8]) {
    let reply = world.grant(device, bytes).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    let upload = world
        .upload(reply.json()["grant"].as_str().unwrap_or_default(), bytes)
        .await;
    assert_eq!(upload.status, StatusCode::NO_CONTENT, "{:?}", upload.body);
}

/// An image goes through the whole path: upload, registration with the
/// real scan, publication with the real checks, and a read on every route
/// that serves posts, verified by a viewer with the manifest. The hints
/// served are those `ws-imaging` derives from the bytes.
#[sqlx::test(migrations = false)]
async fn an_image_post_is_published_and_served_with_the_hints_the_scan_derives(pool: PgPool) {
    let world = World::start(pool, Limits::default()).await;
    let quill = world.setup.device().await;
    let wren = world.setup.device().await;
    let bytes = common::images::png(SQUARE_PNG, 1);
    store(&world, &quill, &bytes).await;
    let manifest = manifest(&quill, &bytes);
    let manifest_id = ContentId::of(&manifest).to_text();

    // Before the registration the hub holds no manifest of that id.
    let square = image_post(
        &quill,
        &manifest,
        vec![image_block(&bytes, AspectRatio::Square)],
    );
    assert_refused(
        &publish(&world, &quill, &square).await,
        StatusCode::CONFLICT,
        "manifest_mismatch",
    );
    let reply = world.register(&quill, &manifest).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);

    // The image is 64 by 64: a 16:9 block is refused, a square one taken.
    let wide = image_post(
        &quill,
        &manifest,
        vec![image_block(&bytes, AspectRatio::Landscape16x9)],
    );
    let refused = publish(&world, &quill, &wide).await;
    assert_refused(
        &refused,
        StatusCode::UNPROCESSABLE_ENTITY,
        "aspect_mismatch",
    );
    assert_eq!(refused.json()["block"], 0);
    let reply = publish(&world, &quill, &square).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);

    // The read, verified as a viewer does, with the manifest it serves.
    let post_id = ContentId::of(&square).to_text();
    let read = world.setup.send(get(&format!("/posts/{post_id}"))).await;
    assert_eq!(read.status, StatusCode::OK, "{:?}", read.body);
    let body = read.json();
    assert_eq!(body["manifest"], json!(URL_SAFE_NO_PAD.encode(&manifest)));
    let account = hex(quill.account.as_bytes());
    let statement = world
        .setup
        .send(get(&format!("/directory/accounts/{account}/root-key")))
        .await;
    let mut viewer = Viewer::of_test_root();
    viewer
        .learn(
            &world.setup.send(get("/directory/hub-keys")).await.json(),
            now(),
        )
        .unwrap_or_else(|err| panic!("{err}"));
    viewer
        .pin(&quill.account, &statement.json(), now())
        .unwrap_or_else(|err| panic!("{err}"));
    let verified = viewer
        .verify(&body, now())
        .unwrap_or_else(|err| panic!("the image post does not verify: {err}"));
    assert!(verified.manifest().is_some());

    // The hints are what ws-imaging derives from the bytes.
    let derived = ws_imaging::RustProcessor::new(ws_imaging::Limits::DEFAULT)
        .derive(&bytes, ws_imaging::ImageType::Png)
        .unwrap_or_else(|err| panic!("{err:?}"))
        .hints;
    let [r, g, b] = derived.dominant_colour;
    assert_eq!(
        body["display_hints"],
        json!([{
            "original": ContentId::of(&bytes).to_text(),
            "width": derived.width,
            "height": derived.height,
            "blurhash": derived.blurhash,
            "dominant_colour": format!("#{r:02x}{g:02x}{b:02x}"),
            "luminance": derived.luminance,
        }])
    );
    assert_eq!((derived.width, derived.height), (64, 64));

    // Every list serves the post in the same shape.
    let mut view = body.clone();
    if let Some(object) = view.as_object_mut() {
        object.remove("directory");
    }
    let list = world
        .setup
        .send(get(&format!("/posts/by-account/{account}")))
        .await;
    assert_eq!(list.status, StatusCode::OK, "{:?}", list.body);
    assert_eq!(list.json()["posts"][0], view);
    let follow = world
        .setup
        .call(&wren, "PUT", &format!("/social/following/{account}"))
        .await;
    assert_eq!(follow.status, StatusCode::CREATED, "{:?}", follow.body);
    let feed = world.setup.call(&wren, "GET", "/posts/feed").await;
    assert_eq!(feed.status, StatusCode::OK, "{:?}", feed.body);
    assert_eq!(feed.json()["posts"][0], view);

    // The manifest stays while the post names it, and goes after it.
    let path = format!("/media/manifests/{manifest_id}");
    assert_refused(
        &world.setup.call(&quill, "DELETE", &path).await,
        StatusCode::CONFLICT,
        "manifest_in_use",
    );
    let deleted = world
        .setup
        .call(&quill, "DELETE", &format!("/posts/{post_id}"))
        .await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{:?}", deleted.body);
    let deleted = world.setup.call(&quill, "DELETE", &path).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT, "{:?}", deleted.body);
}

/// Somebody who found the 24 words signs in on a new device.
#[sqlx::test(migrations = false)]
async fn a_new_device_deletes_no_backup_but_its_own(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let owner = setup.device().await;
    let new = setup.second_device(&owner).await;
    let key = DecapsulationKey::from_random_seed(KemAlgorithm::MlKem1024, &[7; 64]);
    let (ciphertext, _) = key.encapsulation_key().encapsulate().unwrap();
    let index = [&b"wsbi\x01"[..], &[7; 32], ciphertext.as_bytes(), &[7; 50]];
    let index = URL_SAFE_NO_PAD.encode(index.concat());
    let body = json!({"index": index, "parts": []}).to_string();
    for device in [&owner, &new] {
        let put = setup.signed(device, "PUT", "/media/backups", &body);
        let put = setup.send(put).await;
        assert_eq!(put.status, StatusCode::OK, "{:?}", put.body);
    }
    let backup = |device: &Device| {
        let id = KeyId::of(device.key.verifying_key());
        format!("/media/backups/{}", hex(id.as_bytes()))
    };
    let resealed = json!({"index": index, "written_at": setup.now().as_secs()}).to_string();
    let requests = [("DELETE", ""), ("PUT", &resealed)];
    for (method, body) in requests {
        let request = setup.signed(&new, method, &backup(&owner), body);
        let refused = setup.send(request).await;
        let refused = refused.assert_problem(StatusCode::FORBIDDEN);
        assert_eq!(refused["code"], "device_too_new", "{method}");
    }
    let kept = setup.call(&owner, "GET", &backup(&owner)).await;
    assert_eq!(kept.status, StatusCode::OK);
    let own = setup.call(&new, "DELETE", &backup(&new)).await;
    assert_eq!(own.status, StatusCode::NO_CONTENT);
    // The device that made the account is never new.
    let put = setup.signed(&new, "PUT", "/media/backups", &body);
    assert_eq!(setup.send(put).await.status, StatusCode::OK);
    let other = setup.call(&owner, "DELETE", &backup(&new)).await;
    assert_eq!(other.status, StatusCode::NO_CONTENT);
    let gone = setup.call(&owner, "GET", &backup(&new)).await;
    assert_eq!(gone.status, StatusCode::NOT_FOUND);
}

/// Without its answer the hub would delete a photo that the module still shows.
#[sqlx::test(migrations = false)]
async fn every_module_that_keeps_a_manifest_id_says_who_needs_it(pool: PgPool) {
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    common::template::migrate(&registry, &pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let kept: Vec<String> = sqlx::query_scalar(
        "SELECT table_schema || '.' || table_name FROM information_schema.columns
         WHERE column_name LIKE '%manifest%' AND table_schema <> 'media' ORDER BY 1",
    )
    .fetch_all(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    // Each has its answer in `ManifestUsers::manifest_use`, and a test that calls
    // `delete_unposted`, for the shared drafts in `shared_drafts.rs`.
    let answered = [
        "collaborations.drafts",
        "organisations.drafts",
        "posts.posts",
        "stories.stories",
    ];
    assert_eq!(kept, answered);
}
