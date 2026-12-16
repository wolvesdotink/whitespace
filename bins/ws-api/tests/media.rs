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

mod common;

use std::path::PathBuf;
use std::time::{Duration, Instant};

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Device, Setup, hex, now, request};
use common::{Reply, get};
use serde_json::json;
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use ws_api::config::{HostedConfig, Limits, STORAGE_PATH};
use ws_api::hosted::Hosted;
use ws_core::{Dispatcher, DispatcherConfig};
use ws_media::GrantKey;
use ws_protocol::http::{GRANT_HEADER, encode_grant_header};
use ws_protocol::identity::AccountDeletion;
use ws_protocol::{AccountId, ContentId, Manifest, MediaType, ObjectEntry, ObjectRole, ProviderId};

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
        let envelope = AccountDeletion::new(device.account, self.setup.audience, now())
            .sign(&device.root)
            .unwrap_or_else(|err| panic!("{err}"));
        let body = json!({ "deletion": URL_SAFE_NO_PAD.encode(envelope.as_bytes()) }).to_string();
        let reply = self
            .setup
            .send(request("POST", &deletion_path(device), body, None))
            .await;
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
            "media_type": MediaType::Jpeg.code(),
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
                MediaType::Jpeg,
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
    let bytes = b"an image of the lake at dawn".to_vec();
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
        "media_type": MediaType::Jpeg.code(),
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
    let only = b"a photo only the deleted account keeps".to_vec();
    let shared = b"a photo both accounts keep".to_vec();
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
    let bytes = b"a photo of a deleted account".to_vec();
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
