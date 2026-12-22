//! Cross-origin access to the API for web pages on other origins.
//!
//! The policy: every answer of the API carries
//! `Access-Control-Allow-Origin: *` and [`EXPOSE_HEADERS`], whatever the
//! request's `Origin`, and none carries `Access-Control-Allow-Credentials`.
//! The section "Cross-origin requests" of the root README gives the reasons
//! and the alternatives it rejected. In short: the hub authenticates a
//! request by a signature made with keys that live in the calling page's
//! own storage, never by cookies or other ambient credentials, so no origin
//! can act for a user of another origin, and a list of origins would
//! protect nothing.
//!
//! Two layers carry it:
//!
//! - [`headers`] is the outermost layer of the API, so it covers every
//!   answer the API's middleware sees: the routes', the problems, the
//!   rate limiter's 429, the body limit's 413, the timeout's 503, and the
//!   framework's 404 and 405.
//! - [`preflight`] answers CORS preflights, inside the rate limiter, which
//!   counts one for a route's path in
//!   [`LimitClass::Preflight`](ws_core::LimitClass), never in the class of
//!   the route it asks about, and one for a path no route matches in
//!   [`LimitClass::Other`](ws_core::LimitClass). A preflight for a
//!   method of the path gets 204 with the path's methods, the request
//!   headers of [`allow_headers`] and [`MAX_AGE_SECS`]. A preflight for a
//!   method the path does not have gets the 405 problem a request with that
//!   method would get, and one for a path no route matches gets the 404.
//!
//! The hosted storage routes under `/hosted-storage` are mounted outside
//! these layers and keep the CORS rules of section 3.4 of
//! `docs/protocol/storage-http.md`.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use axum::extract::{MatchedPath, Request, State};
use axum::http::{HeaderValue, Method, StatusCode, header};
use axum::middleware::Next;
use axum::response::{IntoResponse, Response};
use utoipa::openapi::OpenApi as OpenApiDocument;
use ws_core::{Problem, READING_PASS_HEADER, SIGNED_REQUEST_HEADERS};

use crate::middleware::REQUEST_ID;

/// The value of `Access-Control-Allow-Origin` on every answer.
pub const ALLOW_ORIGIN: &str = "*";

/// The response headers a page on another origin may read besides the
/// ones the Fetch standard always lets it read (`Cache-Control`,
/// `Content-Language`, `Content-Length`, `Content-Type`, `Expires`,
/// `Last-Modified` and `Pragma`):
///
/// - `Date`, against which a client corrects its clock before it signs
///   (section 13 of `docs/protocol/identity.md`);
/// - `Location`, of a route that creates a record;
/// - `Retry-After`, of a 429 and of the module refusals that say when to
///   try again;
/// - `WWW-Authenticate`, of a 401 for a refused signature;
/// - `Allow`, of a 405;
/// - `X-Request-Id`, which ties an answer to the hub's log line.
pub const EXPOSE_HEADERS: &str =
    "Date, Location, Retry-After, WWW-Authenticate, Allow, X-Request-Id";

/// How long a browser may keep a preflight answer, in seconds: two hours,
/// the most Chromium keeps one (Firefox keeps one up to a day). The
/// methods of a path and the allowed request headers change only when the
/// hub is upgraded, and a browser keeps a preflight answer per URL, so a
/// shorter time would mostly add preflights for the same URL. After an
/// upgrade that adds a method or a header, a browser may take up to two
/// hours to ask again for a URL it asked about before.
pub const MAX_AGE_SECS: u32 = 7200;

/// The request headers a preflight allows: those a signed request carries
/// beyond the ones a page may always send ([`SIGNED_REQUEST_HEADERS`]),
/// the reading pass of a public read ([`READING_PASS_HEADER`]), and `X-Request-Id`, which the hub keeps when it is valid.
pub fn allow_headers() -> String {
    let request_id = REQUEST_ID;
    let mut names: Vec<&str> = SIGNED_REQUEST_HEADERS.to_vec();
    names.push(READING_PASS_HEADER);
    names.push(request_id.as_str());
    names.join(", ")
}

/// Whether `request` is a CORS preflight: `OPTIONS` with
/// `Access-Control-Request-Method`. A plain `OPTIONS` is not one.
pub fn is_preflight<B>(request: &axum::http::Request<B>) -> bool {
    request.method() == Method::OPTIONS
        && request
            .headers()
            .contains_key(header::ACCESS_CONTROL_REQUEST_METHOD)
}

/// The methods of each path template of the API, for preflight answers.
#[derive(Debug, Clone, Default)]
pub struct PathMethods {
    paths: BTreeMap<String, BTreeSet<MethodName>>,
}

/// A method in a stable order for the answer: `GET`, `HEAD`, `POST`,
/// `PUT`, `PATCH`, `DELETE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum MethodName {
    Get,
    Head,
    Post,
    Put,
    Patch,
    Delete,
}

impl MethodName {
    fn of(name: &str) -> Option<Self> {
        Some(match name {
            "GET" => Self::Get,
            "HEAD" => Self::Head,
            "POST" => Self::Post,
            "PUT" => Self::Put,
            "PATCH" => Self::Patch,
            "DELETE" => Self::Delete,
            _ => return None,
        })
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Get => "GET",
            Self::Head => "HEAD",
            Self::Post => "POST",
            Self::Put => "PUT",
            Self::Patch => "PATCH",
            Self::Delete => "DELETE",
        }
    }
}

impl PathMethods {
    /// The methods of every operation of `openapi`, and `GET` of each path
    /// in `extra`, the routes the document does not describe, such as the
    /// document itself. A path with `GET` also takes `HEAD`, which the
    /// router answers with the `GET` route.
    pub fn new(openapi: &OpenApiDocument, extra: &[&str]) -> Self {
        let mut paths: BTreeMap<String, BTreeSet<MethodName>> = BTreeMap::new();
        for (path, item) in &openapi.paths.paths {
            let methods = paths.entry(path.clone()).or_default();
            for (method, _) in ws_core::operations(item) {
                if let Some(method) = MethodName::of(&method.to_ascii_uppercase()) {
                    methods.insert(method);
                }
            }
        }
        for path in extra {
            paths
                .entry((*path).to_owned())
                .or_default()
                .insert(MethodName::Get);
        }
        for methods in paths.values_mut() {
            if methods.contains(&MethodName::Get) {
                methods.insert(MethodName::Head);
            }
        }
        Self { paths }
    }

    /// The methods of `path`, a route template, such as `GET, HEAD`, or
    /// `None` for a path the API does not have.
    pub fn methods(&self, path: &str) -> Option<String> {
        let methods = self.paths.get(path)?;
        Some(
            methods
                .iter()
                .map(|method| method.as_str())
                .collect::<Vec<_>>()
                .join(", "),
        )
    }

    /// Whether `path` takes `method`, given as the bytes of
    /// `Access-Control-Request-Method`. Method names are case-sensitive,
    /// and the Fetch standard sends the standard ones in upper case.
    fn allows(&self, path: &str, method: &[u8]) -> bool {
        let Some(method) = std::str::from_utf8(method).ok().and_then(MethodName::of) else {
            return false;
        };
        self.paths
            .get(path)
            .is_some_and(|methods| methods.contains(&method))
    }
}

/// Puts `Access-Control-Allow-Origin: *` and `Access-Control-Expose-Headers`
/// on every answer, whether the request names an `Origin` or not. The
/// answer is the same for every origin, so it needs no `Vary: Origin`, and
/// a cache that keeps an answer serves every origin correctly.
pub async fn headers(request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    let headers = response.headers_mut();
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_ORIGIN,
        HeaderValue::from_static(ALLOW_ORIGIN),
    );
    headers.insert(
        header::ACCESS_CONTROL_EXPOSE_HEADERS,
        HeaderValue::from_static(EXPOSE_HEADERS),
    );
    headers.remove(header::ACCESS_CONTROL_ALLOW_CREDENTIALS);
    response
}

/// Answers a CORS preflight for a route of the API, see the module docs.
/// Every other request, a plain `OPTIONS` included, passes on unchanged,
/// and so does a preflight for a path no route matches, which gets the
/// router's 404.
pub async fn preflight(
    State(paths): State<Arc<PathMethods>>,
    request: Request,
    next: Next,
) -> Response {
    if !is_preflight(&request) {
        return next.run(request).await;
    }
    let Some(path) = request
        .extensions()
        .get::<MatchedPath>()
        .map(|matched| matched.as_str().to_owned())
    else {
        return next.run(request).await;
    };
    let Some(methods) = paths.methods(&path) else {
        return next.run(request).await;
    };
    let asked = request
        .headers()
        .get(header::ACCESS_CONTROL_REQUEST_METHOD)
        .map(HeaderValue::as_bytes)
        .unwrap_or_default();
    let methods = HeaderValue::from_str(&methods).unwrap_or_else(|_| HeaderValue::from_static(""));
    if !paths.allows(&path, asked) {
        let mut response = Problem::new(StatusCode::METHOD_NOT_ALLOWED).into_response();
        response.headers_mut().insert(header::ALLOW, methods);
        return response;
    }
    let mut response = StatusCode::NO_CONTENT.into_response();
    let headers = response.headers_mut();
    headers.insert(header::ACCESS_CONTROL_ALLOW_METHODS, methods);
    headers.insert(
        header::ACCESS_CONTROL_ALLOW_HEADERS,
        HeaderValue::from_str(&allow_headers()).unwrap_or_else(|_| HeaderValue::from_static("")),
    );
    headers.insert(
        header::ACCESS_CONTROL_MAX_AGE,
        HeaderValue::from(MAX_AGE_SECS),
    );
    response
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowed_headers_are_the_signed_ones_the_pass_and_the_request_id() {
        assert_eq!(
            allow_headers(),
            "whitespace-signature, content-type, whitespace-reading-pass, x-request-id"
        );
    }

    #[test]
    fn a_path_with_get_takes_head_and_methods_are_case_sensitive() {
        let paths = PathMethods::new(&OpenApiDocument::default(), &["/openapi.json"]);
        assert_eq!(paths.methods("/openapi.json").as_deref(), Some("GET, HEAD"));
        assert!(paths.allows("/openapi.json", b"HEAD"));
        assert!(!paths.allows("/openapi.json", b"get"));
        assert!(!paths.allows("/openapi.json", b"POST"));
        assert!(!paths.allows("/openapi.json", b"\xff"));
        assert_eq!(paths.methods("/nowhere"), None);
    }
}
