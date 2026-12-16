//! Cross-origin requests to the hub's API, checked by the rules a browser
//! applies under the Fetch standard (https://fetch.spec.whatwg.org/), in
//! the complete application: the production registry, real signatures and
//! the API's middleware.
//!
//! The rules these tests apply, with the Fetch section that states each:
//!
//! - CORS check (4.9): a response to a request with credentials mode
//!   `omit` or `same-origin` passes if `Access-Control-Allow-Origin` is
//!   one value, `*` or the request's origin. The app's client sends
//!   `credentials: "omit"`.
//! - CORS-preflight fetch (4.8): a preflight passes if its status is an ok
//!   status (200 to 299) and it passes the CORS check. Then the request's
//!   method must be a CORS-safelisted method (`GET`, `HEAD`, `POST`) or
//!   listed in `Access-Control-Allow-Methods`, and every request header
//!   that is not CORS-safelisted must be listed, case-insensitively, in
//!   `Access-Control-Allow-Headers`. `Access-Control-Max-Age` is the time
//!   in seconds a browser may keep the answer.
//! - CORS-filtered response (2.2.6): a page reads only the CORS-safelisted
//!   response headers and the ones `Access-Control-Expose-Headers` names.
//! - `Access-Control-Allow-Credentials` (3.2.3) matters only for requests
//!   with credentials, and the hub never sends it.

mod common;

use std::collections::BTreeSet;
use std::net::{IpAddr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode, header};
use common::Reply;
use common::devices::{Setup, hex, request};
use serde_json::json;
use sqlx::PgPool;
use sqlx::postgres::PgPoolOptions;
use ws_api::config::{ClassLimits, HostedConfig, Limits, Quota, RateLimits};
use ws_api::rate_limit::ManualClock;
use ws_core::LimitClass;

/// The origin of the page in these tests, another origin than the hub's.
const ORIGIN: &str = "https://client.example";

/// The response headers a page may always read (Fetch 2.2.6).
const SAFELISTED_RESPONSE: [&str; 7] = [
    "cache-control",
    "content-language",
    "content-length",
    "content-type",
    "expires",
    "last-modified",
    "pragma",
];

/// Every response header the app's code reads from the hub, and where:
///
/// - `content-type`: `mediaType` in `packages/api-client/src/client.ts`;
/// - `date`: a caller corrects its clock against it before it signs
///   (`Clock` in `packages/crypto/src/core.ts`, section 13 of the identity
///   protocol), and the client hands the headers on for that;
/// - `retry-after`: the app's notice of when a refused request may be sent
///   again, after a 429 or a refused handle change;
/// - `location`: the record a write created.
const APP_READS: [&str; 4] = ["content-type", "date", "retry-after", "location"];

fn quota(requests: u32, per_secs: u32) -> Option<Quota> {
    Some(Quota::new(requests, per_secs).unwrap_or_else(|err| panic!("{err}")))
}

/// Limits with every budget off but those of `classes`.
fn limits(classes: &[(LimitClass, ClassLimits)]) -> Limits {
    let rate = classes
        .iter()
        .fold(RateLimits::off(), |rate, &(class, limits)| {
            rate.with_class(class, limits)
        });
    Limits {
        rate,
        ..Limits::default()
    }
}

fn client(requests: u32, per_secs: u32) -> ClassLimits {
    ClassLimits {
        client: quota(requests, per_secs),
        account: None,
    }
}

/// `request` from a page of [`ORIGIN`], over a connection from `peer`.
fn cross_origin(mut request: Request<Body>, peer: &str) -> Request<Body> {
    request
        .headers_mut()
        .insert(header::ORIGIN, header::HeaderValue::from_static(ORIGIN));
    let ip: IpAddr = peer.parse().unwrap_or_else(|err| panic!("{peer}: {err}"));
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::new(ip, 40_000)));
    request
}

/// A preflight a browser would send for `method` on `path` with the
/// request headers `headers`.
fn preflight(method: &str, path: &str, headers: &str) -> Request<Body> {
    let mut builder = Request::builder()
        .method("OPTIONS")
        .uri(path)
        .header(header::ORIGIN, ORIGIN)
        .header(header::ACCESS_CONTROL_REQUEST_METHOD, method);
    if !headers.is_empty() {
        builder = builder.header(header::ACCESS_CONTROL_REQUEST_HEADERS, headers);
    }
    builder
        .body(Body::empty())
        .unwrap_or_else(|err| panic!("{err}"))
}

/// The comma-separated names of a header, trimmed and in lower case.
fn names(reply: &Reply, name: header::HeaderName) -> BTreeSet<String> {
    reply
        .headers
        .get_all(name)
        .iter()
        .flat_map(|value| {
            value
                .to_str()
                .unwrap_or_default()
                .split(',')
                .map(|item| item.trim().to_ascii_lowercase())
                .filter(|item| !item.is_empty())
                .collect::<Vec<_>>()
        })
        .collect()
}

/// The CORS check of Fetch 4.9 for a request without credentials.
#[track_caller]
fn assert_cors_check_passes(reply: &Reply) {
    let values: Vec<_> = reply
        .headers
        .get_all(header::ACCESS_CONTROL_ALLOW_ORIGIN)
        .iter()
        .collect();
    assert_eq!(
        values.len(),
        1,
        "one Access-Control-Allow-Origin: {values:?}"
    );
    assert!(
        values[0] == "*" || values[0] == ORIGIN,
        "Access-Control-Allow-Origin: {values:?}"
    );
    assert!(
        !reply
            .headers
            .contains_key(header::ACCESS_CONTROL_ALLOW_CREDENTIALS),
        "Access-Control-Allow-Credentials is never sent"
    );
}

/// Whether a page on another origin can read the response header `name`
/// (Fetch 2.2.6).
fn page_can_read(reply: &Reply, name: &str) -> bool {
    let name = name.to_ascii_lowercase();
    SAFELISTED_RESPONSE.contains(&name.as_str())
        || names(reply, header::ACCESS_CONTROL_EXPOSE_HEADERS).contains(&name)
}

/// The checks of a CORS-preflight fetch (Fetch 4.8) for `method` with the
/// request headers `headers`, none of them safelisted.
#[track_caller]
fn assert_preflight_passes(reply: &Reply, method: &str, headers: &[&str]) {
    assert!(
        reply.status.is_success(),
        "a preflight needs an ok status: {} {:?}",
        reply.status,
        reply.body
    );
    assert_cors_check_passes(reply);
    let methods = names(reply, header::ACCESS_CONTROL_ALLOW_METHODS);
    // Method names are case-sensitive; the answer lists upper case.
    let listed = reply
        .headers
        .get_all(header::ACCESS_CONTROL_ALLOW_METHODS)
        .iter()
        .flat_map(|value| value.to_str().unwrap_or_default().split(','))
        .any(|item| item.trim() == method);
    assert!(
        listed || ["GET", "HEAD", "POST"].contains(&method),
        "{method} not in {methods:?}"
    );
    let allowed = names(reply, header::ACCESS_CONTROL_ALLOW_HEADERS);
    for name in headers {
        assert!(
            allowed.contains(&name.to_ascii_lowercase()),
            "{name} not in {allowed:?}"
        );
    }
    let max_age: u32 = reply
        .header("access-control-max-age")
        .parse()
        .unwrap_or_else(|err| panic!("Access-Control-Max-Age: {err}"));
    assert_eq!(max_age, ws_api::cors::MAX_AGE_SECS);
}

/// What every answer of the API carries for a page on another origin.
#[track_caller]
fn assert_readable(reply: &Reply) {
    assert_cors_check_passes(reply);
    for name in APP_READS {
        assert!(page_can_read(reply, name), "{name} is not exposed");
    }
    // No `Vary: Origin`: the answer is the same for every origin.
    assert!(!names(reply, header::VARY).contains("origin"));
}

/// A concrete path for an OpenAPI path template: every parameter becomes
/// `x`, which matches the template whatever the route does with it.
fn concrete(template: &str) -> String {
    template
        .split('/')
        .map(|segment| {
            if segment.starts_with('{') && segment.ends_with('}') {
                "x"
            } else {
                segment
            }
        })
        .collect::<Vec<_>>()
        .join("/")
}

fn production_doc() -> utoipa::openapi::OpenApi {
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    ws_api::openapi(&registry).unwrap_or_else(|err| panic!("{err}"))
}

/// The request headers a signed request carries that a page may not send
/// to another origin without a preflight: those of `ws_core` and nothing
/// else. A new header in a signed request that is missing from
/// `SIGNED_REQUEST_HEADERS` fails here, and every one of them must be in
/// the answer of every preflight.
#[sqlx::test(migrations = false)]
async fn a_signed_request_carries_only_headers_a_preflight_allows(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let device = setup.device().await;
    let body = json!({"handle": "fern.one", "display_name": "Fern"}).to_string();
    let signed = setup.signed(&device, "PUT", "/profiles/me", &body);
    // Fetch 2.2.2: these request headers need no preflight, `Content-Type`
    // only with one of three values that a JSON body never has.
    let safelisted = ["accept", "accept-language", "content-language"];
    let needs_preflight: Vec<String> = signed
        .headers()
        .keys()
        .map(|name| name.as_str().to_owned())
        .filter(|name| !safelisted.contains(&name.as_str()))
        .collect();
    for name in &needs_preflight {
        assert!(
            ws_core::SIGNED_REQUEST_HEADERS.contains(&name.as_str()),
            "a signed request carries {name}, which ws_core::SIGNED_REQUEST_HEADERS lacks"
        );
    }
    let names: Vec<&str> = needs_preflight.iter().map(String::as_str).collect();
    let reply = setup
        .send(cross_origin(
            preflight("PUT", "/profiles/me", &names.join(", ")),
            "198.51.100.1",
        ))
        .await;
    assert_preflight_passes(&reply, "PUT", &ws_core::SIGNED_REQUEST_HEADERS);
    assert_preflight_passes(&reply, "PUT", &names);
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
}

/// A preflight for every documented path and method, and `GET` of the
/// API document, walked from the OpenAPI document so a new route is
/// covered without a new test. The answer lists exactly the path's
/// methods, `HEAD` with `GET`. A method the path does not have gets the
/// 405 a request with it would get, which fails the preflight.
#[sqlx::test(migrations = false)]
async fn every_documented_route_answers_its_preflight(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let doc = production_doc();
    let signed: Vec<&str> = ws_core::SIGNED_REQUEST_HEADERS.to_vec();
    let mut checked = 0;
    let mut templates: Vec<(String, Vec<String>)> = doc
        .paths
        .paths
        .iter()
        .map(|(template, item)| {
            let methods = ws_core::operations(item)
                .map(|(method, _)| method.to_ascii_uppercase())
                .collect();
            (template.clone(), methods)
        })
        .collect();
    templates.push(("/openapi.json".to_owned(), vec!["GET".to_owned()]));
    for (template, methods) in &templates {
        let path = concrete(template);
        let mut expected: BTreeSet<String> = methods.iter().cloned().collect();
        if expected.contains("GET") {
            expected.insert("HEAD".to_owned());
        }
        for method in methods {
            let reply = setup
                .send(cross_origin(
                    preflight(method, &path, &signed.join(", ")),
                    "198.51.100.1",
                ))
                .await;
            assert_preflight_passes(&reply, method, &signed);
            assert_eq!(reply.status, StatusCode::NO_CONTENT, "{method} {template}");
            let listed: BTreeSet<String> = names(&reply, header::ACCESS_CONTROL_ALLOW_METHODS)
                .into_iter()
                .map(|name| name.to_ascii_uppercase())
                .collect();
            assert_eq!(listed, expected, "{method} {template}");
            checked += 1;
        }
        // A method no route of the API has.
        let reply = setup
            .send(cross_origin(preflight("PATCH", &path, ""), "198.51.100.1"))
            .await;
        reply.assert_problem(StatusCode::METHOD_NOT_ALLOWED);
        assert_cors_check_passes(&reply);
        let allow: BTreeSet<String> = names(&reply, header::ALLOW)
            .into_iter()
            .map(|name| name.to_ascii_uppercase())
            .collect();
        assert_eq!(allow, expected, "Allow of {template}");
        assert!(
            !reply
                .headers
                .contains_key(header::ACCESS_CONTROL_ALLOW_METHODS)
        );
    }
    assert!(checked >= 35, "only {checked} operations");
}

/// A preflight for a path no route matches gets the 404 problem, which
/// fails it, and a method name in the wrong case is not the method.
#[sqlx::test(migrations = false)]
async fn a_preflight_for_an_unknown_path_or_method_fails(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let reply = setup
        .send(cross_origin(
            preflight("GET", "/nowhere/at/all", ""),
            "198.51.100.1",
        ))
        .await;
    reply.assert_problem(StatusCode::NOT_FOUND);
    assert_cors_check_passes(&reply);
    assert!(
        !reply
            .headers
            .contains_key(header::ACCESS_CONTROL_ALLOW_METHODS)
    );
    let reply = setup
        .send(cross_origin(
            preflight("put", "/profiles/me", ""),
            "198.51.100.1",
        ))
        .await;
    reply.assert_problem(StatusCode::METHOD_NOT_ALLOWED);
}

/// A plain `OPTIONS`, without `Access-Control-Request-Method`, keeps its
/// behaviour: the router's 405 with `Allow`, now with the CORS headers
/// every answer carries.
#[sqlx::test(migrations = false)]
async fn a_plain_options_is_not_a_preflight(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let request = Request::builder()
        .method("OPTIONS")
        .uri("/profiles/me")
        .header(header::ORIGIN, ORIGIN)
        .body(Body::empty())
        .unwrap_or_else(|err| panic!("{err}"));
    let reply = setup.send(request).await;
    reply.assert_problem(StatusCode::METHOD_NOT_ALLOWED);
    assert!(reply.headers.contains_key(header::ALLOW));
    assert!(
        !reply
            .headers
            .contains_key(header::ACCESS_CONTROL_ALLOW_METHODS)
    );
    assert_readable(&reply);
}

/// Real cross-origin requests of each kind: what a browser needs to hand
/// the answer to the page, and the headers the app reads.
#[sqlx::test(migrations = false)]
async fn every_kind_of_answer_is_readable_from_another_origin(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let peer = "198.51.100.1";
    let device = setup.device().await;
    let account = hex(device.account.as_bytes());

    // An unsigned read.
    let reply = setup
        .send(cross_origin(common::get("/directory/hub-keys"), peer))
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_readable(&reply);

    // The probes and the API document, which no module serves.
    for path in ["/healthz", "/readyz", "/openapi.json"] {
        let reply = setup.send(cross_origin(common::get(path), peer)).await;
        assert_eq!(reply.status, StatusCode::OK, "{path}");
        assert_readable(&reply);
    }

    // A signed read.
    let keys = format!("/identity/accounts/{account}/keys");
    let reply = setup
        .send(cross_origin(setup.signed(&device, "GET", &keys, ""), peer))
        .await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_readable(&reply);

    // A signed write that creates a record and names it in `Location`.
    let body = json!({"handle": "fern.one", "display_name": "Fern"}).to_string();
    let reply = setup
        .send(cross_origin(
            setup.signed(&device, "PUT", "/profiles/me", &body),
            peer,
        ))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    assert_readable(&reply);
    assert_eq!(reply.header("location"), "/profiles/fern.one");

    // A problem from a module, and a refused signature with its
    // `WWW-Authenticate`.
    let reply = setup
        .send(cross_origin(common::get("/profiles/nobody.here"), peer))
        .await;
    reply.assert_problem(StatusCode::NOT_FOUND);
    assert_readable(&reply);
    let reply = setup
        .send(cross_origin(
            request("GET", "/profiles/me", String::new(), None),
            peer,
        ))
        .await;
    reply.assert_problem(StatusCode::UNAUTHORIZED);
    assert_readable(&reply);
    assert!(page_can_read(&reply, "www-authenticate"));

    // The framework's 404 and 405.
    let reply = setup
        .send(cross_origin(common::get("/nowhere"), peer))
        .await;
    reply.assert_problem(StatusCode::NOT_FOUND);
    assert_readable(&reply);
    let reply = setup
        .send(cross_origin(
            request("PATCH", "/healthz", String::new(), None),
            peer,
        ))
        .await;
    reply.assert_problem(StatusCode::METHOD_NOT_ALLOWED);
    assert_readable(&reply);
    assert!(page_can_read(&reply, "allow"));
}

/// A request without `Origin`, as a native app or a server sends it, gets
/// the same headers: the answer does not depend on the origin, so a cache
/// can serve it to anyone.
#[sqlx::test(migrations = false)]
async fn an_answer_without_origin_is_the_same(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let with = setup
        .send(cross_origin(
            common::get("/profiles/nobody.here"),
            "198.51.100.1",
        ))
        .await;
    let without = setup.send(common::get("/profiles/nobody.here")).await;
    for name in [
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        header::CACHE_CONTROL,
    ] {
        assert_eq!(
            with.headers.get(&name),
            without.headers.get(&name),
            "{name}"
        );
    }
    assert_readable(&without);
    // Any origin, even one that looks hostile or is `null`, gets the same
    // answer: there is no origin this policy refuses.
    for origin in ["null", "https://evil.example", "http://localhost:8081"] {
        let mut request = common::get("/profiles/nobody.here");
        request
            .headers_mut()
            .insert(header::ORIGIN, header::HeaderValue::from_static(origin));
        let reply = setup.send(request).await;
        assert_eq!(reply.header("access-control-allow-origin"), "*", "{origin}");
    }
}

/// A public page that asks to reach a hub on a private address gets no
/// `Access-Control-Allow-Private-Network`, so browsers that enforce
/// private network access keep it out.
#[sqlx::test(migrations = false)]
async fn a_preflight_never_allows_private_network_access(pool: PgPool) {
    let setup = Setup::start(pool).await;
    let mut request = preflight("GET", "/profiles/me", "whitespace-signature");
    request.headers_mut().insert(
        "access-control-request-private-network",
        header::HeaderValue::from_static("true"),
    );
    let reply = setup.send(cross_origin(request, "198.51.100.1")).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    assert!(
        !reply
            .headers
            .contains_key("access-control-allow-private-network")
    );
}

/// The rate limiter's 429 is readable, with its `Retry-After`.
#[sqlx::test(migrations = false)]
async fn a_429_is_readable_with_its_retry_after(pool: PgPool) {
    let clock = ManualClock::new();
    let setup = Setup::start_limited(
        pool,
        limits(&[(LimitClass::Other, client(1, 60))]),
        Arc::new(clock),
    )
    .await;
    let _ = setup
        .send(cross_origin(common::get("/nowhere"), "198.51.100.1"))
        .await;
    let reply = setup
        .send(cross_origin(common::get("/nowhere"), "198.51.100.1"))
        .await;
    reply.assert_problem(StatusCode::TOO_MANY_REQUESTS);
    assert_readable(&reply);
    assert_eq!(reply.header("retry-after"), "60");
}

/// The body limit's 413, before the handler and while it reads, and the
/// timeout's 503 are readable too.
#[sqlx::test(migrations = false)]
async fn the_limits_answers_are_readable(pool: PgPool) {
    let app = common::app(
        pool.clone(),
        Limits {
            body_limit: 16,
            request_timeout: Duration::from_secs(30),
            rate: RateLimits::off(),
        },
    );
    // A Content-Length over the limit gets 413 before the handler runs.
    let request = Request::post("/probe/echo")
        .header(header::ORIGIN, ORIGIN)
        .header(header::CONTENT_LENGTH, "17")
        .body(Body::from(vec![0u8; 17]))
        .unwrap_or_else(|err| panic!("{err}"));
    let reply = common::send(&app, request).await;
    reply.assert_problem(StatusCode::PAYLOAD_TOO_LARGE);
    assert_readable(&reply);
    // Without Content-Length, the handler's read fails at the limit.
    let chunks = futures_util::stream::iter([Ok::<_, std::io::Error>(vec![0u8; 17])]);
    let request = Request::post("/probe/echo")
        .header(header::ORIGIN, ORIGIN)
        .body(Body::from_stream(chunks))
        .unwrap_or_else(|err| panic!("{err}"));
    let reply = common::send(&app, request).await;
    reply.assert_problem(StatusCode::PAYLOAD_TOO_LARGE);
    assert_readable(&reply);
    // A handler that never answers is cut off at the timeout. Its own app
    // has a short one, so the body checks above never meet it.
    let app = common::app(
        pool,
        Limits {
            body_limit: 16,
            request_timeout: Duration::from_millis(50),
            rate: RateLimits::off(),
        },
    );
    let mut request = common::get("/probe/slow");
    request
        .headers_mut()
        .insert(header::ORIGIN, header::HeaderValue::from_static(ORIGIN));
    let reply = common::send(&app, request).await;
    reply.assert_problem(StatusCode::SERVICE_UNAVAILABLE);
    assert_readable(&reply);
}

/// A preflight counts in its own class: not in the class of the route it
/// asks about, not in `other`, and never against an account.
#[sqlx::test(migrations = false)]
async fn a_preflight_spends_only_the_preflight_budget(pool: PgPool) {
    let clock = ManualClock::new();
    let setup = Setup::start_limited(
        pool,
        limits(&[
            (LimitClass::Preflight, client(2, 60)),
            (LimitClass::Other, client(1, 60)),
            (
                LimitClass::ProfileWrite,
                ClassLimits {
                    client: quota(1, 60),
                    account: quota(1, 3600),
                },
            ),
        ]),
        Arc::new(clock),
    )
    .await;
    let peer = "198.51.100.1";
    let ask = || {
        cross_origin(
            preflight("PUT", "/profiles/me", "whitespace-signature"),
            peer,
        )
    };
    assert_eq!(setup.send(ask()).await.status, StatusCode::NO_CONTENT);
    // A preflight for a path no route matches counts as a preflight too.
    let reply = setup
        .send(cross_origin(preflight("GET", "/nowhere", ""), peer))
        .await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    let reply = setup.send(ask()).await;
    reply.assert_problem(StatusCode::TOO_MANY_REQUESTS);
    assert_readable(&reply);
    // The route's own client budget, its account budget and `other` are
    // untouched: the real request and a plain `OPTIONS` still pass.
    let device = setup.device().await;
    let body = json!({"handle": "fern.one", "display_name": "Fern"}).to_string();
    let reply = setup
        .send(cross_origin(
            setup.signed(&device, "PUT", "/profiles/me", &body),
            peer,
        ))
        .await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    let plain = Request::builder()
        .method("OPTIONS")
        .uri("/profiles/me")
        .body(Body::empty())
        .unwrap_or_else(|err| panic!("{err}"));
    let reply = setup.send(cross_origin(plain, peer)).await;
    reply.assert_problem(StatusCode::METHOD_NOT_ALLOWED);
    // Another client has its own preflight budget.
    assert_eq!(
        setup
            .send(cross_origin(
                preflight("PUT", "/profiles/me", "whitespace-signature"),
                "198.51.100.2"
            ))
            .await
            .status,
        StatusCode::NO_CONTENT
    );
}

/// Every documented route's preflight is counted as a preflight, and only
/// as one: with every other budget off and one preflight a client, the
/// second preflight of a client to any route is refused.
#[sqlx::test(migrations = false)]
async fn every_routes_preflight_counts_as_a_preflight(pool: PgPool) {
    let clock = ManualClock::new();
    let setup = Setup::start_limited(
        pool,
        limits(&[(LimitClass::Preflight, client(1, 1234))]),
        Arc::new(clock),
    )
    .await;
    let doc = production_doc();
    let mut peers = (0u32..).map(|n| format!("10.{}.{}.{}", n >> 16, (n >> 8) & 0xff, n & 0xff));
    for (template, item) in &doc.paths.paths {
        for (method, _) in ws_core::operations(item) {
            let peer = peers.next().unwrap_or_default();
            let path = concrete(template);
            let first = setup
                .send(cross_origin(preflight(method, &path, ""), &peer))
                .await;
            assert_eq!(first.status, StatusCode::NO_CONTENT, "{method} {template}");
            let second = setup
                .send(cross_origin(preflight(method, &path, ""), &peer))
                .await;
            second.assert_problem(StatusCode::TOO_MANY_REQUESTS);
            assert_eq!(second.header("retry-after"), "1234", "{method} {template}");
        }
    }
}

/// The hosted storage routes keep the CORS headers of section 3.4 of the
/// storage HTTP binding, and the API's layer adds nothing to them: one
/// `Access-Control-Allow-Origin`, the binding's own exposed headers and
/// preflight answer, and no CORS header where the binding sends none.
#[sqlx::test(migrations = false)]
async fn the_storage_routes_keep_their_own_cors(pool: PgPool) {
    let dir = common::hub::TempDir::new();
    let config = HostedConfig {
        dir: dir.path().to_path_buf(),
        provider_id: ws_protocol::ProviderId::from_bytes([0x70; 32]),
        base_url: "https://hub.example/hosted-storage".to_owned(),
        grant_key: ws_media::GrantKey::from_seed(&[0x67; 32]),
        retired_grant_key: None,
        limits: ws_media::Limits::default(),
        sweep_interval: Duration::from_secs(60),
        meter_interval: Duration::from_secs(3600),
        meter_lock_timeout: ws_api::config::DEFAULT_METER_LOCK_TIMEOUT,
        meter_read_timeout: ws_storage::DEFAULT_METER_READ_TIMEOUT,
    };
    let provider_pool = PgPoolOptions::new()
        .max_connections(2)
        .connect_with((*pool.connect_options()).clone())
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let (setup, hosted) =
        Setup::start_hosted(pool, Limits::default(), &config, provider_pool).await;

    // The upload preflight of section 3.4.
    let reply = setup
        .send(preflight(
            "POST",
            "/hosted-storage/v1/uploads",
            "whitespace-grant, content-type",
        ))
        .await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    assert_cors_check_passes(&reply);
    assert_eq!(reply.header("access-control-allow-methods"), "POST");
    assert_eq!(
        reply.header("access-control-allow-headers"),
        "Whitespace-Grant, Content-Type"
    );
    assert_eq!(reply.header("access-control-max-age"), "600");
    assert_eq!(reply.header("access-control-expose-headers"), "Retry-After");

    // An object answer exposes the binding's headers, not the API's.
    let object = format!("/hosted-storage/v1/objects/{}", "a".repeat(52));
    let mut request = common::get(&object);
    request
        .headers_mut()
        .insert(header::ORIGIN, header::HeaderValue::from_static(ORIGIN));
    let reply = setup.send(request).await;
    assert_cors_check_passes(&reply);
    let exposed: Vec<_> = reply
        .headers
        .get_all(header::ACCESS_CONTROL_EXPOSE_HEADERS)
        .iter()
        .collect();
    assert_eq!(
        exposed,
        ["Content-Range, Accept-Ranges, ETag, Retry-After"],
        "{:?} {:?}",
        reply.status,
        reply.body
    );

    // The description: the binding's origin header and nothing exposed.
    let reply = setup.send(common::get("/hosted-storage/provider")).await;
    assert_eq!(reply.status, StatusCode::OK, "{:?}", reply.body);
    assert_cors_check_passes(&reply);
    assert!(
        !reply
            .headers
            .contains_key(header::ACCESS_CONTROL_EXPOSE_HEADERS)
    );

    // A path the binding does not have gets no CORS header from it, and
    // none from the API either.
    let reply = setup.send(common::get("/hosted-storage/elsewhere")).await;
    assert_eq!(reply.status, StatusCode::NOT_FOUND);
    assert!(
        !reply
            .headers
            .contains_key(header::ACCESS_CONTROL_ALLOW_ORIGIN)
    );
    drop(setup);
    hosted.shut_down(Duration::from_secs(30)).await;
}

/// The API description states the policy with the values the layers use,
/// so the text cannot drift from the code.
#[test]
fn the_api_description_states_the_policy() {
    let doc = production_doc();
    let text = doc.info.description.unwrap_or_default();
    assert!(text.contains("`Access-Control-Allow-Origin: *`"), "{text}");
    assert!(
        text.contains(&format!(
            "`Access-Control-Allow-Headers: {}`",
            ws_api::cors::allow_headers()
        )),
        "{text}"
    );
    assert!(
        text.contains(&format!(
            "`Access-Control-Max-Age: {}`",
            ws_api::cors::MAX_AGE_SECS
        )),
        "{text}"
    );
    for name in ws_api::cors::EXPOSE_HEADERS.split(", ") {
        assert!(text.contains(&format!("`{name}`")), "{name}: {text}");
    }
    assert!(text.contains("`preflight`"), "{text}");
}
