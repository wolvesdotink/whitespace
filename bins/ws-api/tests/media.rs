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

mod common;

use std::path::PathBuf;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::devices::{Device, Setup, hex, now};
use common::{Reply, get};
use serde_json::json;
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use ws_api::config::{HostedConfig, Limits, STORAGE_PATH};
use ws_api::hosted::Hosted;
use ws_media::GrantKey;
use ws_protocol::http::{GRANT_HEADER, encode_grant_header};
use ws_protocol::{ContentId, Manifest, MediaType, ObjectEntry, ObjectRole, ProviderId};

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
    _dir: TempDir,
}

impl World {
    /// The app with hosted storage on and `limits` for the API's own
    /// routes.
    async fn start(pool: PgPool, limits: Limits) -> Self {
        let dir = TempDir::new();
        let config = HostedConfig {
            dir: dir.0.clone(),
            provider_id: ProviderId::from_bytes(PROVIDER),
            base_url: BASE_URL.to_owned(),
            grant_key: GrantKey::from_seed(&GRANT_SEED),
            retired_grant_key: None,
            limits: ws_media::Limits::default(),
            sweep_interval: std::time::Duration::from_secs(60),
        };
        // The provider's own pool on the test database, as in `run`.
        let provider_pool = PgPoolOptions::new()
            .max_connections(2)
            .connect_with((*pool.connect_options()).clone())
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        // The hub keys first, with a certificate for the grant key, then
        // hosted storage, as `run` starts them.
        let (setup, hosted) = Setup::start_hosted(pool, limits, &config, provider_pool).await;
        Self {
            setup,
            hosted,
            _dir: dir,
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

/// A manifest of `device`'s account, created now, naming `bytes` as an
/// original JPEG stored at the test provider.
fn manifest(device: &Device, bytes: &[u8]) -> Vec<u8> {
    let entry = ObjectEntry::new(
        ContentId::of(bytes),
        u64::try_from(bytes.len()).unwrap_or(0),
        MediaType::Jpeg,
        ObjectRole::Original,
        vec![ProviderId::from_bytes(PROVIDER)],
    )
    .unwrap_or_else(|err| panic!("{err}"));
    Manifest::new(device.account, now(), vec![entry])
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
