//! The reference provider passes, and a provider that breaks the rule of a
//! check fails that check and no other.

#![cfg(unix)]

use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use bytes::Bytes;
use http_body_util::{BodyExt, Full};
use hyper::body::Incoming;
use hyper::header::{self, HeaderMap, HeaderName};
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::TokioIo;
use sqlx::PgPool;
use tokio::net::{TcpListener, TcpStream};
use ws_conformance::{CheckResult, Outcome};
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_protocol::{ProviderId, UnixTime};
use ws_storage::{FsBackend, HubKeys, ManualClock, PgStateStore, Provider, SystemClock};
use ws_storage_http::{Config, Limits, StorageHttp};

struct TempDir(std::path::PathBuf);

impl TempDir {
    fn new() -> Self {
        let name: [u8; 16] = ws_crypto::random_bytes().unwrap();
        let hex: String = name.iter().map(|b| format!("{b:02x}")).collect();
        let path = std::env::temp_dir().join(format!("ws-conf-test-{hex}"));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

const NOW: UnixTime = UnixTime::from_secs(1_700_000_000);

/// Serves the reference provider until the test ends. Returns its address
/// and its clock.
async fn start_provider(
    pool: PgPool,
    hub_key: &SigningKey,
    dir: &TempDir,
) -> (String, ManualClock) {
    let clock = ManualClock::new(NOW);
    let state = PgStateStore::new(pool);
    state.migrate().await.unwrap();
    let provider = Provider::new(
        ProviderId::from_bytes([7; 32]),
        FsBackend::open(&dir.0).await.unwrap(),
        state,
        HubKeys::new(hub_key.verifying_key().clone()),
        clock.clone(),
    )
    .unwrap();
    provider.recover().await.unwrap();
    let router = StorageHttp::new(provider, Config::new()).unwrap().router();
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap().to_string();
    let forever = std::future::pending();
    tokio::spawn(ws_storage_http::serve(
        listener,
        router,
        Limits::default(),
        forever,
    ));
    (addr, clock)
}

/// One answer of the provider and the request it answers.
struct Exchange {
    method: Method,
    path: String,
    asked: HeaderMap,
    /// How many answers with this method, path and status came before.
    nth: usize,
    status: StatusCode,
    headers: HeaderMap,
    body: Vec<u8>,
}

impl Exchange {
    /// Whether this answers `method` on a path that starts with `path`, with
    /// `status`.
    fn is(&self, method: Method, path: &str, status: u16) -> bool {
        self.method == method && self.path.starts_with(path) && self.status == status
    }

    fn is_object(&self, status: u16) -> bool {
        self.is(Method::GET, "/v1/objects/", status)
            || self.is(Method::HEAD, "/v1/objects/", status)
    }

    /// Whether this refuses with `code`.
    fn refuses(&self, code: &str) -> bool {
        self.problem()
            .is_some_and(|problem| problem["code"] == code)
    }

    fn problem(&self) -> Option<serde_json::Value> {
        (self.status.as_u16() >= 400)
            .then(|| serde_json::from_slice(&self.body).ok())
            .flatten()
    }

    fn recode(&mut self, code: &str) {
        let mut problem = self.problem().unwrap();
        problem["code"] = code.into();
        self.body = serde_json::to_vec(&problem).unwrap();
    }

    /// Takes the upload the provider refused.
    fn accept(&mut self) {
        self.status = StatusCode::NO_CONTENT;
        self.body.clear();
    }

    fn set(&mut self, name: &'static str, value: &str) {
        let name = HeaderName::from_static(name);
        self.headers.insert(name, value.parse().unwrap());
    }

    fn asked_len(&self, len: &str) -> bool {
        self.asked
            .get(header::CONTENT_LENGTH)
            .is_some_and(|v| v == len)
    }
}

/// How a provider differs from the reference, and the checks that fail
/// for it.
type Fault = (&'static str, fn(&mut Exchange), &'static [&'static str]);

/// The offset of the first object's state in the answer to a batch of one
/// lease.
const FIRST_STATE: usize = 42;

const FAULTS: &[Fault] = &[
    // Differences the binding or RFC 9110 allows.
    (
        "a list header in two lines",
        |x| {
            if x.is_object(200) {
                x.set(
                    "access-control-expose-headers",
                    "Content-Range, Accept-Ranges",
                );
                let rest = "ETag, Retry-After".parse().unwrap();
                x.headers
                    .append(header::ACCESS_CONTROL_EXPOSE_HEADERS, rest);
            }
        },
        &[],
    ),
    (
        "tokens in upper case",
        |x| {
            if x.is_object(200) {
                x.set("cache-control", "NO-STORE");
                x.set("accept-ranges", "BYTES");
                x.set("x-content-type-options", "NOSNIFF");
                x.set("content-type", "IMAGE/JPEG");
            }
        },
        &[],
    ),
    (
        "a charset on problem bodies",
        |x| {
            if x.problem().is_some() {
                x.set("content-type", "application/problem+json; charset=utf-8");
            }
        },
        &[],
    ),
    // Broken rules.
    (
        "the description has another media type",
        |x| {
            if x.path == "/provider" {
                x.set("content-type", "text/plain");
            }
        },
        &["provider description"],
    ),
    (
        "an upload answers 200",
        |x| {
            if x.is(Method::POST, "/v1/uploads", 204) {
                x.status = StatusCode::OK;
            }
        },
        // Every check that needs the object does not run, and fails.
        &[
            "upload under a valid grant",
            "second upload of the same bytes converges",
            "upload in parts",
            "download returns the uploaded bytes",
            "download headers",
            "HEAD gives the headers of the GET",
            "range: bytes=first-last",
            "range: bytes=first-",
            "range: suffix bytes=-N",
            "range: unsatisfiable",
            "conditional: If-None-Match",
            "conditional: If-Match",
            "lease batch for uploaded object",
        ],
    ),
    (
        "the second upload has no CORS header",
        |x| {
            if x.is(Method::POST, "/v1/uploads", 204) && x.nth == 1 {
                x.headers.remove(header::ACCESS_CONTROL_ALLOW_ORIGIN);
            }
        },
        &["second upload of the same bytes converges"],
    ),
    (
        "a refusal is text",
        |x| {
            if x.refuses("wrong_signer") {
                x.set("content-type", "text/plain");
            }
        },
        &["upload refused: wrong signer"],
    ),
    (
        "takes an expired grant",
        |x| {
            if x.refuses("expired") {
                x.accept();
            }
        },
        &["upload refused: expired grant"],
    ),
    (
        "takes a body longer than the grant's size",
        |x| {
            if x.refuses("size_mismatch") && x.asked_len("200") {
                x.accept();
            }
        },
        &["upload refused: body longer than grant size"],
    ),
    (
        "takes a body shorter than the grant's size",
        |x| {
            if x.refuses("size_mismatch") && x.asked_len("100") {
                x.accept();
            }
        },
        &["upload refused: body shorter than grant size"],
    ),
    (
        "takes a part at another offset",
        |x| {
            if x.refuses("offset_mismatch") {
                x.accept();
            }
        },
        &["upload in parts"],
    ),
    (
        "takes no uploads in parts, and says so",
        |x| {
            if x.is(Method::OPTIONS, "/v1/uploads", 204) {
                x.set(
                    "access-control-allow-headers",
                    "Whitespace-Grant, Content-Type",
                );
            } else if x.asked.contains_key("whitespace-upload-offset") {
                x.status = StatusCode::UNPROCESSABLE_ENTITY;
            }
        },
        &[],
    ),
    (
        "takes other bytes than the grant names",
        |x| {
            if x.refuses("hash_mismatch") {
                x.accept();
            }
        },
        &["upload refused: hash mismatch"],
    ),
    (
        "another code for another provider's grant",
        |x| {
            if x.refuses("wrong_provider") {
                x.recode("wrong_signer");
            }
        },
        &["upload refused: wrong provider"],
    ),
    (
        "serves other bytes",
        |x| {
            if x.is(Method::GET, "/v1/objects/", 200) {
                x.body[0] ^= 1;
            }
        },
        &[
            "download returns the uploaded bytes",
            "conditional: If-Match",
        ],
    ),
    (
        "an object without its media type",
        |x| {
            if x.is_object(200) {
                x.headers.remove(header::CONTENT_TYPE);
            }
        },
        &["download headers"],
    ),
    (
        "HEAD without the media type of a refusal",
        |x| {
            if x.method == Method::HEAD && x.status.as_u16() >= 400 {
                x.headers.remove(header::CONTENT_TYPE);
            }
        },
        &["not found: never uploaded", "malformed content id in path"],
    ),
    (
        "HEAD without an entity tag",
        |x| {
            if x.is(Method::HEAD, "/v1/objects/", 200) {
                x.headers.remove(header::ETAG);
            }
        },
        &["HEAD gives the headers of the GET"],
    ),
    (
        "loses the object it took",
        |x| {
            if x.is_object(200) && x.asked.get(header::IF_MATCH).is_none() {
                x.status = StatusCode::NOT_FOUND;
            }
        },
        &[
            "upload in parts",
            "download returns the uploaded bytes",
            "download headers",
            "HEAD gives the headers of the GET",
            "conditional: If-None-Match",
        ],
    ),
    (
        "a range that caches keep",
        |x| {
            if x.is_object(206) {
                x.headers.remove(header::CACHE_CONTROL);
            }
        },
        &[
            "range: bytes=first-last",
            "range: bytes=first-",
            "range: suffix bytes=-N",
        ],
    ),
    (
        "416 without the size",
        |x| {
            if x.is_object(416) {
                x.headers.remove(header::CONTENT_RANGE);
            }
        },
        &["range: unsatisfiable"],
    ),
    (
        "304 that caches keep",
        |x| {
            if x.is_object(304) {
                x.headers.remove(header::CACHE_CONTROL);
            }
        },
        &["conditional: If-None-Match"],
    ),
    (
        "ignores If-Match",
        |x| {
            if x.is_object(412) {
                x.status = StatusCode::OK;
            }
        },
        &["conditional: If-Match"],
    ),
    (
        "404 that caches keep",
        |x| {
            if x.is_object(404) {
                x.headers.remove(header::CACHE_CONTROL);
            }
        },
        &["not found: never uploaded"],
    ),
    (
        "404 for a malformed content id",
        |x| {
            if x.is_object(400) {
                x.status = StatusCode::NOT_FOUND;
            }
        },
        &["malformed content id in path"],
    ),
    (
        "every object is absent",
        |x| {
            if x.is(Method::POST, "/v1/leases", 200) {
                x.body[FIRST_STATE] = 2;
            }
        },
        &["lease batch for uploaded object"],
    ),
    (
        "every object is present",
        |x| {
            if x.is(Method::POST, "/v1/leases", 200) {
                x.body[FIRST_STATE] = 1;
            }
        },
        &["lease batch for absent object"],
    ),
    (
        "acknowledges another lease",
        |x| {
            if x.is(Method::POST, "/v1/leases", 200) {
                x.body[8] ^= 0xff;
            }
        },
        &[
            "lease batch for uploaded object",
            "lease batch for absent object",
        ],
    ),
    (
        "an upload preflight answers 200",
        |x| {
            if x.is(Method::OPTIONS, "/v1/uploads", 204) {
                x.status = StatusCode::OK;
            }
        },
        &["CORS preflight on upload"],
    ),
    (
        "an object preflight without HEAD",
        |x| {
            if x.is(Method::OPTIONS, "/v1/objects/", 204) {
                x.set("access-control-allow-methods", "GET");
            }
        },
        &["CORS preflight on object"],
    ),
    (
        "a description other origins cannot read",
        |x| {
            if x.path == "/provider" {
                x.headers.remove(header::ACCESS_CONTROL_ALLOW_ORIGIN);
            }
        },
        &["CORS headers on answers"],
    ),
    (
        "another status for an unknown path",
        |x| {
            if x.path == "/v1/nonexistent" {
                x.status = StatusCode::BAD_REQUEST;
            }
        },
        &["unknown path"],
    ),
    (
        "one code for unknown versions and paths",
        |x| {
            if x.refuses("unknown_protocol_version") {
                x.recode("not_found");
            }
        },
        &["unknown protocol version"],
    ),
];

/// The same for the checks that move the provider's clock.
const FAULTS_OF_TIME: &[Fault] = &[
    (
        "serves what ended",
        |x| {
            if x.is_object(404) {
                x.status = StatusCode::OK;
            }
        },
        &[
            "an upload nobody leases ends with its hold",
            "a story is served until its expiry and not after",
            "a lease brings back nothing that ended",
        ],
    ),
    (
        "ends a story before its expiry",
        |x| {
            if x.is_object(200) && x.nth == 1 {
                x.status = StatusCode::NOT_FOUND;
            }
        },
        &["a story is served until its expiry and not after"],
    ),
    (
        "brings back what ended",
        |x| {
            if x.is(Method::POST, "/v1/leases", 200) {
                x.body[FIRST_STATE] = 1;
            }
        },
        &["a lease brings back nothing that ended"],
    ),
];

/// Forwards to `upstream` and lets `alter` change each answer. Returns the
/// base URL.
async fn start_proxy(upstream: &str, alter: fn(&mut Exchange)) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    let upstream = upstream.to_owned();
    let seen = Arc::new(Mutex::new(HashMap::new()));
    tokio::spawn(async move {
        loop {
            let (stream, _) = listener.accept().await.unwrap();
            let (upstream, seen) = (upstream.clone(), Arc::clone(&seen));
            let service = service_fn(move |request| {
                let (upstream, seen) = (upstream.clone(), Arc::clone(&seen));
                async move {
                    let mut exchange = forward(request, &upstream).await?;
                    let key = (
                        exchange.method.clone(),
                        exchange.path.clone(),
                        exchange.status,
                    );
                    exchange.nth = {
                        let mut seen = seen.lock().unwrap();
                        let count = seen.entry(key).or_insert(0);
                        *count += 1;
                        *count - 1
                    };
                    Ok::<_, hyper::Error>(answer(exchange, alter))
                }
            });
            tokio::spawn(http1::Builder::new().serve_connection(TokioIo::new(stream), service));
        }
    });
    url
}

async fn forward(request: Request<Incoming>, upstream: &str) -> Result<Exchange, hyper::Error> {
    let (parts, body) = request.into_parts();
    let (method, path) = (parts.method.clone(), parts.uri.path().to_owned());
    let asked = parts.headers.clone();
    let body = Full::new(body.collect().await?.to_bytes());
    let stream = TcpStream::connect(upstream).await.unwrap();
    let (mut sender, connection) =
        hyper::client::conn::http1::handshake(TokioIo::new(stream)).await?;
    tokio::spawn(connection);
    let (parts, body) = sender
        .send_request(Request::from_parts(parts, body))
        .await?
        .into_parts();
    Ok(Exchange {
        method,
        path,
        asked,
        nth: 0,
        status: parts.status,
        headers: parts.headers,
        body: body.collect().await?.to_bytes().to_vec(),
    })
}

fn answer(mut exchange: Exchange, alter: fn(&mut Exchange)) -> Response<Full<Bytes>> {
    let len = exchange.body.len();
    alter(&mut exchange);
    if exchange.body.len() != len {
        exchange.headers.remove(header::CONTENT_LENGTH);
    }
    let mut response = Response::new(Full::new(Bytes::from(exchange.body)));
    *response.status_mut() = exchange.status;
    *response.headers_mut() = exchange.headers;
    response
}

/// Runs the checks of `run`, which gets a base URL: every one passes at
/// `provider`, and fails for the faults that name it and no other.
async fn check(provider: &str, faults: &[Fault], run: impl AsyncFn(&str) -> Vec<CheckResult>) {
    let results = run(&format!("http://{provider}")).await;
    let failed: Vec<String> = results
        .iter()
        .filter(|r| !matches!(r.outcome, Outcome::Passed))
        .map(ws_conformance::format_result)
        .collect();
    assert_eq!(failed, [""; 0], "the reference provider");
    let checks: BTreeSet<&str> = results.iter().map(|r| r.name).collect();

    let mut covered = BTreeSet::new();
    for &(fault, alter, expected) in faults {
        let results = run(&start_proxy(provider, alter).await).await;
        let failed: BTreeSet<&str> = results
            .iter()
            .filter(|r| !matches!(r.outcome, Outcome::Passed))
            .map(|r| r.name)
            .collect();
        let expected: BTreeSet<&str> = expected.iter().copied().collect();
        assert_eq!(failed, expected, "{fault}");
        covered.extend(expected);
    }
    assert_eq!(covered, checks, "a check that no fault makes fail");
}

#[sqlx::test(migrations = false)]
async fn the_reference_passes_and_every_check_fails_for_a_broken_rule(pool: PgPool) {
    let key = SigningKey::generate(SignatureAlgorithm::MlDsa65).unwrap();
    let dir = TempDir::new();
    let (provider, clock) = start_provider(pool, &key, &dir).await;
    let run = async |url: &str| ws_conformance::run(url, &key, NOW).await.unwrap();
    check(&provider, FAULTS, run).await;

    let set_clock = async |to| {
        clock.set(to);
        Ok(())
    };
    let run = async |url: &str| {
        let checked = ws_conformance::run_with_clock(url, &key, clock.now(), set_clock);
        checked.await.unwrap()
    };
    check(&provider, FAULTS_OF_TIME, run).await;

    // A provider in use does not trust the suite's key, and keeps its clock.
    let (stranger, before) = (SigningKey::generate(key.algorithm()).unwrap(), clock.now());
    let url = format!("http://{provider}");
    let refused = ws_conformance::run_with_clock(&url, &stranger, before, set_clock).await;
    let passed = |r: &CheckResult| matches!(r.outcome, Outcome::Passed);
    assert!(!refused.unwrap().iter().any(passed));
    assert_eq!(clock.now(), before);
}
