//! The rate limit layer writes no client address and no account to the
//! logs, and no layer writes the page a request came from. A test binary
//! of its own, so that its log subscriber is the
//! process's global one and sees every log line of every thread.

mod common;

use std::io::Write;
use std::net::{IpAddr, SocketAddr};
use std::sync::{Arc, Mutex, PoisonError};

use axum::body::Body;
use axum::extract::ConnectInfo;
use axum::http::{Request, StatusCode, header};
use common::devices::{Setup, hex, request};
use serde_json::json;
use sqlx::PgPool;
use ws_api::config::{ClassLimits, Limits, Quota, RateLimits};
use ws_api::rate_limit::ManualClock;
use ws_core::LimitClass;

/// A writer that keeps every log line in memory.
#[derive(Clone, Default)]
struct Captured(Arc<Mutex<Vec<u8>>>);

impl Write for Captured {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn quota(requests: u32, per_secs: u32) -> Option<Quota> {
    Some(Quota::new(requests, per_secs).unwrap_or_else(|err| panic!("{err}")))
}

/// `request` as if it came over a connection from `peer`, sent by a page
/// of another origin.
fn from(peer: &str, mut request: Request<Body>) -> Request<Body> {
    let ip: IpAddr = peer.parse().unwrap_or_else(|err| panic!("{peer}: {err}"));
    for (name, value) in [
        (header::ORIGIN, "https://page.example"),
        (header::REFERER, "https://page.example/reading/this"),
    ] {
        request
            .headers_mut()
            .insert(name, header::HeaderValue::from_static(value));
    }
    request
        .extensions_mut()
        .insert(ConnectInfo(SocketAddr::new(ip, 40_000)));
    request
}

fn get(path: &str) -> Request<Body> {
    request("GET", path, String::new(), None)
}

#[sqlx::test(migrations = false)]
async fn limited_requests_leave_no_address_account_or_origin_in_the_logs(pool: PgPool) {
    let captured = Captured::default();
    let writer = captured.clone();
    let subscriber = tracing_subscriber::fmt()
        .with_max_level(tracing::Level::TRACE)
        .with_ansi(false)
        .with_writer(move || writer.clone())
        .finish();
    tracing::subscriber::set_global_default(subscriber).unwrap_or_else(|err| panic!("{err}"));

    let client = |requests, per| ClassLimits {
        client: quota(requests, per),
        account: None,
    };
    let rate = RateLimits::off()
        .with_class(LimitClass::HandleLookup, client(1, 60))
        .with_class(LimitClass::Other, client(1, 60))
        .with_class(
            LimitClass::ProfileWrite,
            ClassLimits {
                client: quota(10, 60),
                account: quota(1, 60),
            },
        );
    let mut limits = Limits {
        rate,
        ..Limits::default()
    };
    limits.rate.trusted_proxy_hops = 1;
    let setup = Setup::start_limited(pool, limits, Arc::new(ManualClock::new())).await;
    let fern = setup.device().await;
    let profile = json!({"handle": "fern.logs", "display_name": "Fern"}).to_string();
    let forwarded = |mut request: Request<Body>| {
        request.headers_mut().insert(
            "x-forwarded-for",
            "192.0.2.211".parse().unwrap_or_else(|err| panic!("{err}")),
        );
        request
    };
    let mut refused = 0;
    for _ in 0..3 {
        for request in [
            from("203.0.113.77", get("/profiles/nobody.here")),
            from("2001:db8:77:1::5", get("/nowhere")),
            forwarded(from("10.9.8.7", get("/profiles/nobody.here"))),
            from(
                "203.0.113.77",
                setup.signed(&fern, "PUT", "/profiles/me", &profile),
            ),
        ] {
            if setup.send(request).await.status == StatusCode::TOO_MANY_REQUESTS {
                refused += 1;
            }
        }
    }
    // A CORS preflight and its answer, from the same page.
    let mut preflight = request("OPTIONS", "/profiles/me", String::new(), None);
    preflight.headers_mut().insert(
        header::ACCESS_CONTROL_REQUEST_METHOD,
        header::HeaderValue::from_static("PUT"),
    );
    let reply = setup.send(from("203.0.113.77", preflight)).await;
    assert_eq!(reply.status, StatusCode::NO_CONTENT);
    // Two of three refused for each of the four.
    assert_eq!(refused, 8);

    let logs = String::from_utf8_lossy(&captured.0.lock().unwrap_or_else(PoisonError::into_inner))
        .into_owned();
    // The capture works: the request spans and the refusals are there.
    assert!(logs.contains("/profiles/{handle}"), "{logs}");
    assert!(logs.contains("rate limited"), "{logs}");
    assert!(logs.contains("handle_lookup"), "{logs}");
    assert!(logs.contains("profile_write"), "{logs}");
    let account = hex(fern.account.as_bytes());
    for secret in [
        "203.0.113.77",
        "203.0.113",
        "2001:db8:77",
        "10.9.8.7",
        "192.0.2.211",
        account.as_str(),
        "page.example",
    ] {
        assert!(!logs.contains(secret), "the logs name {secret}: {logs}");
    }
}
