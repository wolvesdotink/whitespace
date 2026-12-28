//! Hosted storage for the tests that need the hub's own provider: a start
//! of the app with it, a grant, an upload and a registration.

use std::path::PathBuf;

use axum::body::Body;
use axum::http::{Request, StatusCode, header};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde_json::json;
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use ws_api::config::{HostedConfig, Limits, STORAGE_PATH};
use ws_api::hosted::Hosted;
use ws_media::GrantKey;
use ws_protocol::http::{GRANT_HEADER, encode_grant_header};
use ws_protocol::post::{AspectRatio, Block, ImageBlock, Post};
use ws_protocol::{ContentId, Manifest, MediaType, ObjectEntry, ObjectRole, ProviderId, UnixTime};

use super::Reply;
use super::devices::{Device, Setup, hex, now};

/// The provider id of the test provider. A test value.
pub const PROVIDER: [u8; 32] = [0x70; 32];
/// The seed of the test hub grant key. A test value.
pub const GRANT_SEED: [u8; 32] = [0x67; 32];

/// A directory under the system temp directory, removed on drop.
pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new() -> Self {
        let name: [u8; 16] = ws_crypto::random_bytes().unwrap_or_else(|err| panic!("{err}"));
        let path = std::env::temp_dir().join(format!("ws-api-storage-{}", hex(&name)));
        std::fs::create_dir_all(&path).unwrap_or_else(|err| panic!("{err}"));
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The hosted provider the tests run, with its objects in `dir`.
pub fn config(dir: &TempDir) -> HostedConfig {
    HostedConfig {
        dir: dir.0.clone(),
        provider_id: ProviderId::from_bytes(PROVIDER),
        base_url: "https://hub.example/hosted-storage".to_owned(),
        grant_key: GrantKey::from_seed(&GRANT_SEED),
        retired_grant_key: None,
        limits: ws_media::Limits::default(),
        sweep_interval: std::time::Duration::from_secs(1),
        meter_interval: std::time::Duration::from_secs(3600),
        meter_lock_timeout: ws_api::config::DEFAULT_METER_LOCK_TIMEOUT,
        meter_read_timeout: ws_storage::DEFAULT_METER_READ_TIMEOUT,
    }
}

/// The app with hosted storage on, its state on a pool of its own, as
/// `run` starts it, and with `WS_STAFF_FIRST_OWNER_KEY` set to `owner`,
/// if given.
pub async fn start_hosted(
    pool: &PgPool,
    owner: Option<&ws_crypto::VerifyingKey>,
) -> (Setup, Hosted, TempDir) {
    let dir = TempDir::new();
    let config = config(&dir);
    let provider_pool = PgPoolOptions::new()
        .max_connections(2)
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let (setup, hosted) = match owner {
        None => Setup::start_hosted(pool.clone(), Limits::default(), &config, provider_pool).await,
        Some(owner) => {
            Setup::start_hosted_with_owner(pool.clone(), &config, provider_pool, owner).await
        }
    };
    (setup, hosted, dir)
}

/// Asks for a grant for `bytes` as `device`, and returns the grant's
/// envelope in base64url and its id in hex.
pub async fn grant(setup: &Setup, device: &Device, bytes: &[u8]) -> (String, String) {
    grant_of(setup, device, (bytes, MediaType::Png)).await
}

/// As [`grant`], for a file of any type.
pub async fn grant_of(
    setup: &Setup,
    device: &Device,
    file: (&[u8], MediaType),
) -> (String, String) {
    let body = grant_body(file);
    let reply = setup
        .send(setup.signed(device, "POST", "/media/grants", &body))
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    let json = reply.json();
    (
        json["grant"].as_str().unwrap_or_default().to_owned(),
        json["grant_id"].as_str().unwrap_or_default().to_owned(),
    )
}

/// What a device sends to ask for a grant for a file.
pub fn grant_body((bytes, media_type): (&[u8], MediaType)) -> String {
    json!({
        "content_id": ContentId::of(bytes).to_text(),
        "size": bytes.len(),
        "media_type": media_type.code(),
        "role": ObjectRole::Original.code(),
    })
    .to_string()
}

/// Uploads `bytes` under `grant`, and registers a manifest of `device`'s
/// account that names them. Returns the manifest id.
pub async fn upload_and_register(
    setup: &Setup,
    device: &Device,
    grant: &str,
    bytes: &[u8],
) -> String {
    upload(setup, grant, bytes).await;
    register(setup, device, &[bytes], now(), None)
        .await
        .to_text()
}

/// Has the hub ask now who needs each manifest, and returns how many it deleted
/// because nobody does.
pub async fn delete_unposted(setup: &Setup) -> u32 {
    sqlx::query("UPDATE media.manifests SET ask_at = 0")
        .execute(setup.state.pool())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let report = ws_media::renew_leases(&setup.state).await;
    report.unwrap_or_else(|err| panic!("{err}")).unposted
}

/// Uploads `bytes` under `grant`.
pub async fn upload(setup: &Setup, grant: &str, bytes: &[u8]) {
    let envelope = URL_SAFE_NO_PAD
        .decode(grant)
        .unwrap_or_else(|err| panic!("{err}"));
    let upload = Request::post(format!("{STORAGE_PATH}/v1/uploads"))
        .header(
            GRANT_HEADER,
            encode_grant_header(&envelope).unwrap_or_else(|err| panic!("{err}")),
        )
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CONTENT_LENGTH, bytes.len())
        .body(Body::from(bytes.to_vec()))
        .unwrap_or_else(|err| panic!("{err}"));
    let reply = setup.send(upload).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT, "{:?}", reply.body);
}

/// Sets `picture` as the picture of `page` as `device`.
pub async fn set_picture(setup: &Setup, device: &Device, page: &str, picture: &[u8]) -> Reply {
    let path = format!("/media/pictures/{page}");
    let signature = setup.sign_at(device, device.account, "PUT", &path, picture, setup.now());
    let put = Request::put(path)
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header("whitespace-signature", signature)
        .body(Body::from(picture.to_vec()))
        .unwrap_or_else(|err| panic!("{err}"));
    setup.send(put).await
}

/// Registers a manifest of `device`'s account, made at `created_at`, that
/// lists `originals` and expires at `expiry`, if given.
pub async fn register(
    setup: &Setup,
    device: &Device,
    originals: &[&[u8]],
    created_at: UnixTime,
    expiry: Option<UnixTime>,
) -> ContentId {
    let photos: Vec<_> = originals.iter().map(|b| (*b, MediaType::Png)).collect();
    register_files(setup, device, &photos, created_at, expiry).await
}

/// As [`register`], for files of any type.
pub async fn register_files(
    setup: &Setup,
    device: &Device,
    originals: &[(&[u8], MediaType)],
    created_at: UnixTime,
    expiry: Option<UnixTime>,
) -> ContentId {
    let (id, body) = manifest(device, originals, created_at, expiry);
    let path = format!("/media/manifests/{}", id.to_text());
    let reply = setup.send(setup.signed(device, "PUT", &path, &body)).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    id
}

/// A manifest of `device`'s account as [`register_files`] registers it: its id
/// and the body of the request.
pub fn manifest(
    device: &Device,
    originals: &[(&[u8], MediaType)],
    created_at: UnixTime,
    expiry: Option<UnixTime>,
) -> (ContentId, String) {
    let entries = originals.iter().map(|(bytes, media_type)| {
        ObjectEntry::new(
            ContentId::of(bytes),
            u64::try_from(bytes.len()).unwrap_or(0),
            *media_type,
            ObjectRole::Original,
            vec![ProviderId::from_bytes(PROVIDER)],
        )
        .unwrap_or_else(|err| panic!("{err}"))
    });
    let manifest = Manifest::new(device.account, created_at, entries.collect())
        .and_then(|manifest| match expiry {
            Some(at) => manifest.with_expiry(at),
            None => Ok(manifest),
        })
        .and_then(|manifest| manifest.sign(&device.key))
        .unwrap_or_else(|err| panic!("{err}"));
    let id = ContentId::of(manifest.as_bytes());
    let body = json!({ "manifest": URL_SAFE_NO_PAD.encode(manifest.as_bytes()) }).to_string();
    (id, body)
}

/// Stores `photo` at the hub's provider for `device`, registers a
/// manifest of it and publishes a post that shows it. Returns the post id.
pub async fn photo_post(setup: &Setup, device: &Device, photo: &[u8]) -> String {
    let (grant, _) = grant(setup, device, photo).await;
    let manifest = upload_and_register(setup, device, &grant, photo).await;
    let block = ImageBlock::new(ContentId::of(photo), AspectRatio::Square, "A photo.")
        .unwrap_or_else(|err| panic!("{err}"));
    publish_blocks(setup, device, &manifest, vec![Block::Image(block)]).await
}

/// Publishes a post of `blocks` with the media of `manifest`. Returns the
/// post id.
pub async fn publish_blocks(
    setup: &Setup,
    device: &Device,
    manifest: &str,
    blocks: Vec<Block>,
) -> String {
    let envelope = Post::new(
        device.account,
        now(),
        ContentId::from_text(manifest).ok(),
        blocks,
    )
    .and_then(|post| post.sign(&device.key))
    .unwrap_or_else(|err| panic!("{err}"))
    .as_bytes()
    .to_vec();
    let post_id = ContentId::of(&envelope).to_text();
    let body = json!({ "post": URL_SAFE_NO_PAD.encode(&envelope) }).to_string();
    let reply = setup
        .send(setup.signed(device, "PUT", &format!("/posts/{post_id}"), &body))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    post_id
}
