//! Helpers shared by the adapter's tests: the storage fixture of
//! `ws-storage`, a router over its provider, requests through tower and
//! through a real socket, and a fake hub.

#![allow(dead_code, reason = "each test target uses part of these helpers")]

#[path = "../../../ws-storage/tests/common/mod.rs"]
mod storage;

pub mod gate;
pub mod hub;
pub mod stall;
pub mod wire;

use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use tower::ServiceExt;
use ws_protocol::ContentId;
use ws_protocol::http::{GRANT_HEADER, encode_grant_header};
use ws_storage::{FsBackend, HubKeys, ManualClock, PgStateStore, Provider, ProviderOptions};
use ws_storage::{UploadPolicy, WatchTimings};
use ws_storage_http::{Config, DelistSource, Limits, StorageHttp};

pub use storage::*;

pub type Api = StorageHttp<FsBackend, PgStateStore, HubKeys, ManualClock>;

/// How downloads watch their object in tests: often, so that a test that
/// waits for a download to stop waits briefly.
pub const WATCH: WatchTimings = WatchTimings {
    tick: Duration::from_millis(10),
    recheck: Duration::from_millis(50),
};

/// Providers with `policy` and the test watch timings.
pub fn with_policy(policy: UploadPolicy) -> Setup {
    Arc::new(move |p: Parts| {
        Provider::with_options(
            p.id,
            p.backend,
            p.store,
            p.keys,
            p.clock,
            ProviderOptions {
                uploads: policy.clone(),
                watch: WATCH,
                ..ProviderOptions::default()
            },
        )
        .expect("the backend is free")
    })
}

/// A fixture whose providers serve every account, with the test watch
/// timings.
pub async fn fixture(pool: sqlx::PgPool) -> Fixture {
    Fixture::with_setup(pool, with_policy(UploadPolicy::new())).await
}

/// The limits of the tests: the defaults, with timeouts that a test which
/// does not wait for them never reaches.
pub fn limits() -> Limits {
    Limits {
        upload_idle_timeout: WAIT_LIMIT,
        header_read_timeout: WAIT_LIMIT,
        ..Limits::default()
    }
}

/// The API of the fixture's provider with `limits` and no hub.
pub fn api(f: &Fixture, limits: Limits) -> Api {
    StorageHttp::new(f.provider.clone(), config(limits)).unwrap()
}

/// The API of the fixture's provider with `limits`, polling `source`.
pub fn api_with_source(f: &Fixture, limits: Limits, source: Arc<dyn DelistSource>) -> Api {
    StorageHttp::with_source(f.provider.clone(), config(limits), source).unwrap()
}

pub fn config(limits: Limits) -> Config {
    Config {
        limits,
        ..Config::new()
    }
}

/// An answer, read whole.
#[derive(Debug)]
pub struct Answer {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: Vec<u8>,
    /// Whether the body ended with an error instead of its end.
    pub cut: bool,
}

impl Answer {
    /// The `code` of a problem body.
    pub fn code(&self) -> String {
        assert_eq!(
            self.headers.get(header::CONTENT_TYPE).unwrap(),
            "application/problem+json",
            "{self:?}"
        );
        let problem: serde_json::Value = serde_json::from_slice(&self.body).unwrap();
        assert_eq!(problem["type"], "about:blank");
        assert_eq!(problem["status"], self.status.as_u16());
        assert_eq!(
            problem["title"],
            self.status.canonical_reason().unwrap(),
            "{problem}"
        );
        problem["code"].as_str().unwrap().to_owned()
    }

    pub fn header(&self, name: impl header::AsHeaderName) -> Option<&str> {
        self.headers.get(name).map(|v| v.to_str().unwrap())
    }

    /// Expects a problem with `status` and `code`.
    #[track_caller]
    pub fn expect(&self, status: u16, code: &str) {
        assert_eq!(self.status.as_u16(), status, "{self:?}");
        assert_eq!(self.code(), code, "{self:?}");
    }
}

/// Sends `request` through the router with tower, and reads the answer
/// whole.
pub async fn call(router: &Router, request: Request<Body>) -> Answer {
    let response = tokio::time::timeout(WAIT_LIMIT, router.clone().oneshot(request))
        .await
        .expect("no answer")
        .unwrap();
    let (parts, body) = response.into_parts();
    let mut body = body;
    let mut bytes = Vec::new();
    let mut cut = false;
    loop {
        match tokio::time::timeout(WAIT_LIMIT, body.frame())
            .await
            .expect("the body stalled")
        {
            None => break,
            Some(Err(_)) => {
                cut = true;
                break;
            }
            Some(Ok(frame)) => {
                if let Ok(data) = frame.into_data() {
                    bytes.extend_from_slice(&data);
                }
            }
        }
    }
    Answer {
        status: parts.status,
        headers: parts.headers,
        body: bytes,
        cut,
    }
}

/// The value of the grant header for `grant`.
pub fn grant_header(grant: &[u8]) -> String {
    encode_grant_header(grant).unwrap()
}

/// An upload of `bytes` under `grant`.
pub fn upload_request(grant: &[u8], bytes: Vec<u8>) -> Request<Body> {
    Request::post("/v1/uploads")
        .header(GRANT_HEADER, grant_header(grant))
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CONTENT_LENGTH, bytes.len())
        .body(Body::from(bytes))
        .unwrap()
}

pub fn object_path(id: ContentId) -> String {
    format!("/v1/objects/{}", id.to_text())
}

pub fn get(path: &str) -> Request<Body> {
    request(Method::GET, path)
}

pub fn request(method: Method, path: &str) -> Request<Body> {
    Request::builder()
        .method(method)
        .uri(path)
        .body(Body::empty())
        .unwrap()
}

/// A GET of `id` with a `Range` header.
pub fn get_range(id: ContentId, range: &str) -> Request<Body> {
    Request::get(object_path(id))
        .header(header::RANGE, range)
        .body(Body::empty())
        .unwrap()
}

/// A lease batch request with `body`.
pub fn leases_request(body: Vec<u8>) -> Request<Body> {
    Request::post("/v1/leases")
        .header(
            header::CONTENT_TYPE,
            "application/vnd.whitespace.lease-batch",
        )
        .header(header::CONTENT_LENGTH, body.len())
        .body(Body::from(body))
        .unwrap()
}

/// Uploads `bytes` straight to the provider in large pieces, for objects
/// too large to upload a thousand bytes at a time.
pub async fn put_large(f: &Fixture, bytes: &[u8]) -> ContentId {
    let grant = f.grant(bytes);
    let mut upload = f
        .provider
        .start_upload(&grant, Some(bytes.len() as u64))
        .await
        .unwrap();
    for piece in bytes.chunks(1 << 16) {
        upload.write(piece).await.unwrap();
    }
    upload.finish().await.unwrap().content_id
}

/// Waits until `check` holds, checking again after each yield, for at most
/// [`WAIT_LIMIT`].
pub async fn wait_until<F, Fut>(what: &str, mut check: F)
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = bool>,
{
    let wait = async {
        while !check().await {
            tokio::time::sleep(Duration::from_millis(5)).await;
        }
    };
    tokio::time::timeout(WAIT_LIMIT, wait)
        .await
        .unwrap_or_else(|_| panic!("timed out waiting until {what}"));
}

/// The stored delist cursor.
pub async fn cursor(f: &Fixture) -> u64 {
    f.provider.delist_status().await.unwrap().cursor
}

/// A body that sends what the test puts into the channel, and ends with an
/// error if the test sends one, or when the sender is dropped.
pub fn channel_body() -> (
    tokio::sync::mpsc::UnboundedSender<Result<bytes::Bytes, std::io::Error>>,
    Body,
) {
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let stream = futures_util::stream::unfold(receiver, |mut receiver| async move {
        receiver.recv().await.map(|item| (item, receiver))
    });
    (sender, Body::from_stream(stream))
}

/// A body that sends what the test puts into the channel, as
/// [`channel_body`] does, and tells the test when the server first asks it
/// for data.
pub fn watched_body() -> (
    tokio::sync::mpsc::UnboundedSender<Result<bytes::Bytes, std::io::Error>>,
    tokio::sync::oneshot::Receiver<()>,
    Body,
) {
    let (sender, receiver) = tokio::sync::mpsc::unbounded_channel();
    let (polled, first_poll) = tokio::sync::oneshot::channel();
    let stream = futures_util::stream::unfold(
        (receiver, Some(polled)),
        |(mut receiver, mut polled)| async move {
            if let Some(polled) = polled.take() {
                let _ = polled.send(());
            }
            receiver.recv().await.map(|item| (item, (receiver, None)))
        },
    );
    (sender, first_poll, Body::from_stream(stream))
}

/// An upload request under `grant` that declares `len` bytes and sends
/// `body`.
pub fn upload_with_body(grant: &[u8], len: usize, body: Body) -> Request<Body> {
    Request::post("/v1/uploads")
        .header(GRANT_HEADER, grant_header(grant))
        .header(header::CONTENT_TYPE, "application/octet-stream")
        .header(header::CONTENT_LENGTH, len)
        .body(body)
        .unwrap()
}

/// Waits until the grant's record is in `state`, or has none for `None`.
pub async fn wait_for_record(f: &Fixture, grant: &[u8], state: Option<&str>) {
    wait_until(&format!("the grant record is {state:?}"), || async {
        f.record_state(grant).await.as_deref() == state
    })
    .await;
}

/// Re-signs `grant` with `key` after `patch` changed its payload. The
/// envelope layout is that of storage section 6.
pub fn resign_grant(
    grant: &[u8],
    key: &ws_crypto::SigningKey,
    patch: impl FnOnce(&mut [u8]),
) -> Vec<u8> {
    let header = ws_protocol::ENVELOPE_HEADER_LEN;
    let payload_len = u32::from_be_bytes(grant[header - 4..header].try_into().unwrap()) as usize;
    let mut signed = grant[..header + payload_len].to_vec();
    patch(&mut signed[header..]);
    let signature = key
        .sign(&ws_protocol::StructureType::UploadGrant.context(), &signed)
        .unwrap();
    signed.extend_from_slice(signature.as_bytes());
    signed
}

/// Where the media type code sits in a grant payload: after the version,
/// the grant id, the account, the device key, the provider, the content
/// id and the size.
pub const GRANT_MEDIA_TYPE_AT: usize = 1 + 16 + 16 + 32 + 32 + 33 + 8;
