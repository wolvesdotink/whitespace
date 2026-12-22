//! The reference provider passes, and each fault fails its check.

#![cfg(unix)]

use std::sync::Arc;
use std::time::Duration;

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use sqlx::PgPool;
use tokio::net::TcpListener;
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::{ProviderId, UnixTime};
use ws_storage::{
    FsBackend, HubKeys, ManualClock, PgStateStore, Provider, ProviderOptions, UploadPolicy,
    WatchTimings,
};
use ws_storage_http::{Config, Limits, StorageHttp};

struct TempDir(std::path::PathBuf);
impl TempDir {
    fn new() -> Self {
        let n: [u8; 16] = ws_crypto::random_bytes().unwrap();
        let hex: String = n.iter().map(|b| format!("{b:02x}")).collect();
        let p = std::env::temp_dir().join(format!("ws-conf-test-{hex}"));
        std::fs::create_dir_all(&p).unwrap();
        Self(p)
    }
}
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const NOW: UnixTime = UnixTime::from_secs(1_700_000_000);

async fn start_provider(
    pool: PgPool,
    hub_key: &SigningKey,
) -> (String, TempDir, tokio::sync::oneshot::Sender<()>) {
    let dir = TempDir::new();
    let pid = ProviderId::from_bytes([7; 32]);
    let clock = ManualClock::new(NOW);
    PgStateStore::new(pool.clone()).migrate().await.unwrap();
    let backend = FsBackend::open(&dir.0).await.unwrap();
    let prov = Provider::with_options(
        pid,
        backend,
        PgStateStore::new(pool),
        HubKeys::new(hub_key.verifying_key().clone()),
        clock,
        ProviderOptions {
            uploads: UploadPolicy::new(),
            watch: WatchTimings {
                tick: Duration::from_millis(50),
                recheck: Duration::from_millis(200),
            },
            ..ProviderOptions::default()
        },
    )
    .unwrap();
    prov.recover().await.unwrap();
    let limits = Limits::default();
    let api = StorageHttp::new(
        prov,
        Config {
            limits,
            ..Config::new()
        },
    )
    .unwrap();
    let _bg = api.start();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop_tx, stop_rx) = tokio::sync::oneshot::channel::<()>();
    let router = api.router();
    tokio::spawn(ws_storage_http::serve(
        listener,
        router,
        limits,
        async move {
            let _ = stop_rx.await;
        },
    ));
    (format!("http://127.0.0.1:{}", addr.port()), dir, stop_tx)
}

#[sqlx::test(migrations = false)]
async fn the_reference_provider_passes(pool: PgPool) {
    let key = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let (url, _d, _s) = start_provider(pool, &key).await;
    let results = ws_conformance::run(&url, &key, NOW).await.unwrap();
    let failed: Vec<_> = results
        .iter()
        .filter_map(|r| match &r.outcome {
            ws_conformance::Outcome::Failed { reason } => {
                Some(format!("{} ({}): {reason}", r.name, r.section))
            }
            ws_conformance::Outcome::Passed => None,
        })
        .collect();
    assert!(
        failed.is_empty(),
        "conformance failures:\n{}",
        failed.join("\n")
    );
}

// A forwarding proxy that alters one response per fault.
type Alter = Box<
    dyn Fn(
            &Method,
            &str,
            StatusCode,
            &hyper::HeaderMap,
            Vec<u8>,
        ) -> Option<(StatusCode, hyper::HeaderMap, Option<Vec<u8>>)>
        + Send
        + Sync,
>;

fn proxy_alter(fault: &str) -> Alter {
    match fault {
        "lease-absent" => Box::new(|_, path, st, hdrs, mut body| {
            if path != "/v1/leases" || st != StatusCode::OK {
                return None;
            }
            if let Some(b) = body.get_mut(42)
                && *b == 1
            {
                *b = 2;
            }
            Some((st, hdrs.clone(), Some(body)))
        }),
        "lease-wrong-id" => Box::new(|_, path, st, hdrs, mut body| {
            if path != "/v1/leases" || st != StatusCode::OK {
                return None;
            }
            if let Some(b) = body.get_mut(8) {
                *b ^= 0xff;
            }
            Some((st, hdrs.clone(), Some(body)))
        }),
        "no-ct-download" => Box::new(|method, path, st, hdrs, body| {
            if !path.starts_with("/v1/objects/")
                || st != StatusCode::OK
                || (*method != Method::GET && *method != Method::HEAD)
            {
                return None;
            }
            let mut h = hdrs.clone();
            h.remove(hyper::header::CONTENT_TYPE);
            Some((st, h, Some(body)))
        }),
        "preflight-200" => Box::new(|method, path, _, hdrs, _| {
            if *method != Method::OPTIONS || path != "/v1/uploads" {
                return None;
            }
            Some((StatusCode::OK, hdrs.clone(), Some(vec![])))
        }),
        "refusal-text" => {
            let done = std::sync::atomic::AtomicBool::new(false);
            Box::new(move |_, path, st, hdrs, body| {
                if st != StatusCode::FORBIDDEN
                    || path != "/v1/uploads"
                    || done.swap(true, std::sync::atomic::Ordering::Relaxed)
                {
                    return None;
                }
                let mut h = hdrs.clone();
                h.insert(hyper::header::CONTENT_TYPE, "text/plain".parse().unwrap());
                Some((st, h, Some(body)))
            })
        }
        "no-cc-404" => Box::new(|_, _, st, hdrs, body| {
            if st != StatusCode::NOT_FOUND {
                return None;
            }
            let mut h = hdrs.clone();
            h.remove(hyper::header::CACHE_CONTROL);
            Some((st, h, Some(body)))
        }),
        "expired-ok" => Box::new(|_, path, st, _, body| {
            if path != "/v1/uploads" || st != StatusCode::FORBIDDEN {
                return None;
            }
            let is_expired = serde_json::from_slice::<serde_json::Value>(&body)
                .ok()
                .and_then(|v| v.get("code")?.as_str().map(|s| s == "expired"))
                .unwrap_or(false);
            if !is_expired {
                return None;
            }
            Some((
                StatusCode::NO_CONTENT,
                hyper::HeaderMap::new(),
                Some(vec![]),
            ))
        }),
        "pass-repeated" => Box::new(|method, path, st, hdrs, _| {
            if !path.starts_with("/v1/objects/")
                || st != StatusCode::OK
                || (*method != Method::GET && *method != Method::HEAD)
            {
                return None;
            }
            let mut h = hdrs.clone();
            h.remove("access-control-expose-headers");
            h.append(
                "access-control-expose-headers",
                "Content-Range, Accept-Ranges".parse().unwrap(),
            );
            h.append(
                "access-control-expose-headers",
                "ETag, Retry-After".parse().unwrap(),
            );
            Some((st, h, None))
        }),
        "pass-upper" => Box::new(|method, path, st, hdrs, _| {
            if !path.starts_with("/v1/objects/")
                || st != StatusCode::OK
                || (*method != Method::GET && *method != Method::HEAD)
            {
                return None;
            }
            let mut h = hdrs.clone();
            h.insert("cache-control", "NO-STORE".parse().unwrap());
            h.insert("accept-ranges", "BYTES".parse().unwrap());
            h.insert("x-content-type-options", "NOSNIFF".parse().unwrap());
            h.insert(hyper::header::CONTENT_TYPE, "IMAGE/JPEG".parse().unwrap());
            Some((st, h, None))
        }),
        "pass-problem-charset" => Box::new(|_, path, st, hdrs, body| {
            if st.as_u16() < 400 || path == "/provider" || path == "/v1/leases" {
                return None;
            }
            let ct = hdrs.get(hyper::header::CONTENT_TYPE)?;
            if !ct.to_str().ok()?.starts_with("application/problem+json") {
                return None;
            }
            let mut h = hdrs.clone();
            h.insert(
                hyper::header::CONTENT_TYPE,
                "application/problem+json; charset=utf-8".parse().unwrap(),
            );
            Some((st, h, Some(body)))
        }),
        "no-cc-206" => Box::new(|_, path, st, hdrs, body| {
            if !path.starts_with("/v1/objects/") || st != StatusCode::PARTIAL_CONTENT {
                return None;
            }
            let mut h = hdrs.clone();
            h.remove(hyper::header::CACHE_CONTROL);
            Some((st, h, Some(body)))
        }),
        "no-cors-upload-2nd" => {
            let count = std::sync::atomic::AtomicU32::new(0);
            Box::new(move |method, path, st, hdrs, body| {
                if path != "/v1/uploads" || st != StatusCode::NO_CONTENT || *method != Method::POST
                {
                    return None;
                }
                let n = count.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                if n < 1 {
                    return None;
                }
                let mut h = hdrs.clone();
                h.remove(hyper::header::ACCESS_CONTROL_ALLOW_ORIGIN);
                Some((st, h, Some(body)))
            })
        }
        "no-cc-304" => Box::new(|_, path, st, hdrs, body| {
            if !path.starts_with("/v1/objects/") || st != StatusCode::NOT_MODIFIED {
                return None;
            }
            let mut h = hdrs.clone();
            h.remove(hyper::header::CACHE_CONTROL);
            Some((st, h, Some(body)))
        }),
        _ => Box::new(|_, _, _, _, _| None),
    }
}

async fn start_proxy(upstream: &str, alter: Alter) -> (String, tokio::sync::oneshot::Sender<()>) {
    let upstream = upstream.to_owned();
    let alter = Arc::new(alter);
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let (stop_tx, mut stop_rx) = tokio::sync::oneshot::channel::<()>();
    tokio::spawn(async move {
        loop {
            tokio::select! {
                r = listener.accept() => {
                    let (stream, _) = r.unwrap();
                    let up = upstream.clone();
                    let alt = Arc::clone(&alter);
                    tokio::spawn(async move {
                        let _ = http1::Builder::new().serve_connection(TokioIo::new(stream), service_fn(move |req: Request<Incoming>| {
                            let up = up.clone(); let alt = Arc::clone(&alt);
                            async move { forward(req, &up, &alt).await }
                        })).await;
                    });
                }
                _ = &mut stop_rx => break,
            }
        }
    });
    (format!("http://127.0.0.1:{}", addr.port()), stop_tx)
}

async fn forward(
    req: Request<Incoming>,
    upstream: &str,
    alter: &Alter,
) -> Result<Response<Full<Bytes>>, hyper::Error> {
    let (parts, body) = req.into_parts();
    let body_bytes = body.collect().await?.to_bytes().to_vec();
    let addr = upstream.strip_prefix("http://").unwrap_or(upstream);
    let stream = tokio::net::TcpStream::connect(addr).await.unwrap();
    let (mut sender, conn) = hyper::client::conn::http1::handshake(TokioIo::new(stream))
        .await
        .unwrap();
    tokio::spawn(conn);
    let mut builder = Request::builder()
        .method(parts.method.clone())
        .uri(parts.uri.clone());
    for (n, v) in &parts.headers {
        builder = builder.header(n, v);
    }
    let up_resp = sender
        .send_request(builder.body(Full::new(Bytes::from(body_bytes))).unwrap())
        .await
        .unwrap();
    let st = up_resp.status();
    let hdrs = up_resp.headers().clone();
    let rbody = up_resp
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec();
    if let Some((new_st, new_hdrs, new_body)) =
        alter(&parts.method, parts.uri.path(), st, &hdrs, rbody.clone())
    {
        let use_body = new_body.unwrap_or(rbody);
        let mut resp = Response::new(Full::new(Bytes::from(use_body)));
        *resp.status_mut() = new_st;
        *resp.headers_mut() = new_hdrs;
        Ok(resp)
    } else {
        let mut resp = Response::new(Full::new(Bytes::from(rbody)));
        *resp.status_mut() = st;
        for (n, v) in &hdrs {
            resp.headers_mut().append(n.clone(), v.clone());
        }
        Ok(resp)
    }
}

#[sqlx::test(migrations = false)]
async fn faults_fail_the_right_checks(pool: PgPool) {
    let key = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let (url, _d, _s) = start_provider(pool, &key).await;
    let cases: &[(&str, &[&str])] = &[
        ("lease-absent", &["lease batch for uploaded object"]),
        (
            "lease-wrong-id",
            &[
                "lease batch for uploaded object",
                "lease batch for absent object",
            ],
        ),
        ("no-ct-download", &["download headers"]),
        ("preflight-200", &["CORS preflight on upload"]),
        ("refusal-text", &["upload refused: wrong signer"]),
        ("no-cc-404", &["not found: never uploaded"]),
        ("expired-ok", &["upload refused: expired grant"]),
        ("pass-problem-charset", &[]),
        (
            "no-cc-206",
            &[
                "range: bytes=first-last",
                "range: bytes=first-",
                "range: suffix bytes=-N",
            ],
        ),
        (
            "no-cors-upload-2nd",
            &["second upload of the same bytes converges"],
        ),
        ("no-cc-304", &["conditional: If-None-Match"]),
        ("pass-repeated", &[]),
        ("pass-upper", &[]),
    ];
    for &(fault, expected) in cases {
        let (proxy_url, _ps) = start_proxy(&url, proxy_alter(fault)).await;
        let results = ws_conformance::run(&proxy_url, &key, NOW).await.unwrap();
        let mut failed: Vec<&str> = results
            .iter()
            .filter(|r| matches!(r.outcome, ws_conformance::Outcome::Failed { .. }))
            .map(|r| r.name.as_str())
            .collect();
        failed.sort_unstable();
        let mut want: Vec<&str> = expected.to_vec();
        want.sort_unstable();
        assert_eq!(
            failed, want,
            "fault {fault}: expected failures {want:?}, got {failed:?}"
        );
    }
}
