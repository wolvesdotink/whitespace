//! Middleware that every request passes through.

use std::time::Duration;

use axum::body::Body;
use axum::extract::{MatchedPath, Request, State};
use axum::http::{HeaderName, HeaderValue, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use tracing::Span;
use uuid::Uuid;
use ws_core::{PROBLEM_JSON, Problem};

/// The header that carries the request id, in both directions.
pub const REQUEST_ID: HeaderName = HeaderName::from_static("x-request-id");

/// The longest incoming request id that is kept.
const MAX_REQUEST_ID_LEN: usize = 64;

/// Headers that describe a response body rather than the response. The
/// problem details layer drops them when it replaces the body, since they
/// would be wrong for the new one. For example, a `Content-Encoding: gzip`
/// left in place would make clients try to decompress plain JSON.
const REPRESENTATION_HEADERS: [HeaderName; 14] = [
    header::ACCEPT_RANGES,
    header::CONTENT_DISPOSITION,
    header::CONTENT_ENCODING,
    header::CONTENT_LANGUAGE,
    header::CONTENT_LENGTH,
    header::CONTENT_LOCATION,
    header::CONTENT_RANGE,
    header::CONTENT_TYPE,
    header::ETAG,
    header::LAST_MODIFIED,
    header::TRANSFER_ENCODING,
    HeaderName::from_static("content-digest"),
    HeaderName::from_static("digest"),
    HeaderName::from_static("repr-digest"),
];

/// Whether an incoming request id is safe to log and echo.
///
/// Ids come from clients and proxies, so only short ids made of ASCII
/// letters, digits, `-`, `_` and `.` are kept. That rules out anything that
/// could forge log lines or smuggle headers.
pub fn is_valid_request_id(id: &[u8]) -> bool {
    !id.is_empty()
        && id.len() <= MAX_REQUEST_ID_LEN
        && id
            .iter()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
}

/// Gives each request an id and echoes it in the response.
///
/// Keeps a valid incoming `x-request-id` and replaces anything else with a
/// new UUIDv7. The id is written back into the request headers, so later
/// layers and handlers see only the sanitized value.
pub async fn request_id(mut request: Request, next: Next) -> Response {
    let incoming = request
        .headers()
        .get(&REQUEST_ID)
        .filter(|value| is_valid_request_id(value.as_bytes()))
        .cloned();
    let id = match incoming {
        Some(id) => id,
        None => HeaderValue::from_str(&Uuid::now_v7().to_string())
            .unwrap_or_else(|_| HeaderValue::from_static("invalid")),
    };
    request.headers_mut().insert(REQUEST_ID, id.clone());
    let mut response = next.run(request).await;
    response.headers_mut().insert(REQUEST_ID, id);
    response
}

/// The tracing span of a request. It records the method, the route
/// template that matched (see [`logged_path`]) and the request id.
/// Concrete paths, query strings, headers and bodies are never recorded.
pub fn request_span(request: &Request<Body>) -> Span {
    let id = request
        .headers()
        .get(&REQUEST_ID)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default();
    tracing::info_span!(
        "request",
        method = %request.method(),
        path = %logged_path(request),
        request_id = %id,
    )
}

/// What the logs record as a request's path: the route template that
/// matched, such as `/identity/accounts/{account}/export`, or
/// `<unmatched>` when no route did. A concrete path can name an account,
/// a handle or a post, and logs outlive a deletion, so the logs never
/// record one.
pub fn logged_path<B>(request: &axum::http::Request<B>) -> &str {
    request
        .extensions()
        .get::<MatchedPath>()
        .map_or("<unmatched>", MatchedPath::as_str)
}

/// The `Cache-Control` value of every response that does not set its own.
pub const DEFAULT_CACHE_CONTROL: &str = "no-store";

/// Sets `Cache-Control: no-store` on every response that has no
/// `Cache-Control` header.
///
/// It is the outermost layer, so it also covers the responses that the
/// other layers build themselves, such as 413 for a body over the limit
/// and 503 at the timeout, and the framework's 404 and 405. A route that
/// may be cached sets its own header, and this layer leaves it alone. A
/// shared cache then never keeps an answer that nobody chose to share.
pub async fn default_cache_control(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    response
        .headers_mut()
        .entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static(DEFAULT_CACHE_CONTROL));
    response
}

/// Reserves text and data mining on every response, in the form of the TDM
/// Reservation Protocol.
pub async fn reserve_mining(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    response
        .headers_mut()
        .insert("tdm-reservation", HeaderValue::from_static("1"));
    response
}

/// Ends a request that runs longer than the limit with 503.
///
/// The handler's future is dropped at the limit, which cancels it at its
/// next await point.
pub async fn timeout(State(limit): State<Duration>, request: Request, next: Next) -> Response {
    match tokio::time::timeout(limit, next.run(request)).await {
        Ok(response) => response,
        Err(_) => Problem::new(StatusCode::SERVICE_UNAVAILABLE)
            .with_detail("The request took too long and was cancelled.")
            .into_response(),
    }
}

/// Turns every error response that is not already problem details into
/// problem details, so the whole API has one error shape.
///
/// This covers the framework's own errors, such as unknown routes, wrong
/// methods, bodies over the limit and rejected extractor input, and any
/// module error that is not a [`Problem`]. The layer never reads the old
/// body. It drops it and sends a problem with only the status and its
/// standard title. Reading the body could hang on a stream that never ends,
/// and the text could describe internals. A module that wants clients to
/// see a detail returns a [`Problem`], which passes through unchanged.
///
/// The response keeps its other headers, such as `Allow`, `Retry-After`
/// and `WWW-Authenticate`. Headers that describe the old body, such as
/// `Content-Encoding` and `Content-Length`, are dropped.
pub async fn problem_details(request: Request, next: Next) -> Response {
    let response = next.run(request).await;
    let status = response.status();
    if !(status.is_client_error() || status.is_server_error()) || is_problem(&response) {
        return response;
    }

    let (mut parts, _body) = response.into_parts();
    for name in &REPRESENTATION_HEADERS {
        parts.headers.remove(name);
    }
    let mut problem = Problem::new(status).into_response();
    for (name, value) in problem.headers() {
        parts.headers.insert(name, value.clone());
    }
    *problem.headers_mut() = parts.headers;
    problem
}

fn is_problem(response: &Response) -> bool {
    response
        .headers()
        .get(header::CONTENT_TYPE)
        .is_some_and(|value| value.as_bytes() == PROBLEM_JSON.as_bytes())
}

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use axum::Router;
    use axum::routing::get;
    use tower::ServiceExt;

    use super::*;

    /// The logs name the route template of a nested route, never the
    /// account id in the concrete path.
    #[tokio::test]
    async fn logs_name_the_route_template_and_not_the_path() {
        let seen = Arc::new(Mutex::new(Vec::new()));
        let module: Router = Router::new().route("/accounts/{account}/export", get(|| async {}));
        let app = Router::new()
            .nest("/identity", module)
            .layer(axum::middleware::from_fn({
                let seen = Arc::clone(&seen);
                move |request: Request, next: Next| {
                    seen.lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .push(logged_path(&request).to_owned());
                    next.run(request)
                }
            }));
        let account = "00112233445566778899aabbccddeeff";
        for path in [
            format!("/identity/accounts/{account}/export"),
            format!("/{account}"),
        ] {
            let request = axum::http::Request::get(path)
                .body(Body::empty())
                .unwrap_or_else(|err| panic!("{err}"));
            let _ = app.clone().oneshot(request).await;
        }
        let seen = seen
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clone();
        assert_eq!(seen, ["/identity/accounts/{account}/export", "<unmatched>"]);
    }

    #[test]
    fn request_id_rules() {
        let max = "a".repeat(MAX_REQUEST_ID_LEN);
        for id in [
            "abc",
            "0190f6c2-7d1b-7c3e-9b8a-1f2e3d4c5b6a",
            "a.b_c-D9",
            &max,
        ] {
            assert!(is_valid_request_id(id.as_bytes()), "{id:?} should be kept");
        }
        let long = "a".repeat(MAX_REQUEST_ID_LEN + 1);
        for id in [
            "", "a b", "a\nb", "a\"b", "<script>", "ä", "a/b", "a=b", &long,
        ] {
            assert!(
                !is_valid_request_id(id.as_bytes()),
                "{id:?} should be replaced"
            );
        }
    }
}
