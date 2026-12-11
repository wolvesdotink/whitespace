//! Signed requests: how a route requires an authenticated device.
//!
//! The app signs every API request with its device key, as section 10 of
//! `docs/protocol/identity.md` describes. A route that acts for an account
//! takes a [`SignedRequest`] as its last extractor. The extractor reads the
//! whole body, hands it with the method, path, query and headers to the
//! [`RequestVerifier`] in [`AppState`], and gives the handler the verified
//! [`Caller`] and the exact body bytes that were verified. A request that
//! is unsigned or badly signed gets the verifier's problem response, and
//! the handler never runs.
//!
//! The interface lives here and the implementation in the identity module,
//! so that every module can require a signed request without depending on
//! the identity crate. The binary that serves HTTP puts the verifier into
//! the state with [`AppState::with_request_verifier`].
//!
//! ```
//! use axum::Json;
//! use ws_core::{Problem, SignedRequest};
//!
//! #[derive(serde::Deserialize)]
//! struct NewPost {
//!     text: String,
//! }
//!
//! async fn create_post(signed: SignedRequest) -> Result<Json<String>, Problem> {
//!     // The body is the one the signature covers.
//!     let post: NewPost = signed.json()?;
//!     let account = signed.caller().account();
//!     Ok(Json(format!("{account:?} wrote {}", post.text)))
//! }
//! ```

use std::fmt;
use std::future::Future;
use std::pin::Pin;

use axum::body::Bytes;
use axum::extract::{FromRequest, OriginalUri, Request};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::de::DeserializeOwned;
use sqlx::PgPool;
use tracing::error;
use ws_protocol::{AccountId, KeyId};

use crate::{AppState, Problem};

/// The authentication scheme named in the `WWW-Authenticate` header of a
/// 401 response to a request that needed a signature.
pub const SIGNATURE_AUTH_SCHEME: &str = "Whitespace-Signature";

/// The name of the OpenAPI security scheme for signed requests. A route
/// that takes a [`SignedRequest`] lists it in the `security` of its
/// `#[utoipa::path]`, and the API server defines it.
pub const SIGNATURE_SECURITY_SCHEME: &str = "whitespace_signature";

/// The device that signed a request: the account it acts for and the key
/// id of its device key.
///
/// A handler gets one only from a [`SignedRequest`], after the signature,
/// the replay check and the key's standing were verified.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Caller {
    account: AccountId,
    key_id: KeyId,
}

impl Caller {
    /// A caller. Only a [`RequestVerifier`] should create one.
    pub fn new(account: AccountId, key_id: KeyId) -> Self {
        Self { account, key_id }
    }

    /// The account the request acts for.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// The key id of the device key that signed the request.
    pub fn key_id(&self) -> KeyId {
        self.key_id
    }
}

/// The parts of an HTTP request that a [`RequestVerifier`] checks.
#[derive(Debug, Clone, Copy)]
pub struct UnverifiedRequest<'a> {
    /// The method, such as `GET`.
    pub method: &'a str,
    /// The path as received, before any router stripped a prefix.
    pub path: &'a str,
    /// The raw query without the `?`, empty if there is none.
    pub query: &'a str,
    /// All request headers.
    pub headers: &'a HeaderMap,
    /// The whole body.
    pub body: &'a [u8],
}

/// A future returned by [`RequestVerifier::verify`].
pub type VerifyFuture<'a> = Pin<Box<dyn Future<Output = Result<Caller, Problem>> + Send + 'a>>;

/// Checks the signature of a request and accepts it at most once.
///
/// The identity module implements it. An implementation must perform every
/// check of sections 10.6 and 11 of `docs/protocol/identity.md`, including
/// the atomic replay step, before it returns a [`Caller`]. Once it returns
/// `Ok`, the request has been accepted and a copy of it never will be.
pub trait RequestVerifier: Send + Sync + 'static {
    /// Verifies `request` and returns who signed it, or the problem to
    /// answer with.
    fn verify<'a>(&'a self, pool: &'a PgPool, request: UnverifiedRequest<'a>) -> VerifyFuture<'a>;
}

/// The extractor for routes that require a signed request.
///
/// It must be the last extractor of a handler, because it reads the body.
/// It gives the handler the verified [`Caller`] and the body bytes that the
/// signature covers. Parse the body from [`SignedRequest::body`] or
/// [`SignedRequest::json`], never from a second extractor.
///
/// The body is limited like every other body: the limit layer of the server
/// applies while the extractor reads it, and a body over the limit gets 413.
///
/// If the request is unsigned or the signature does not verify, the
/// extractor answers with the verifier's problem, and with a
/// `WWW-Authenticate: Whitespace-Signature` header when the status is 401.
/// If the state has no verifier, it answers 500 and logs an error: that is
/// a wiring mistake, and it must not let unsigned requests through.
#[derive(Clone)]
pub struct SignedRequest {
    caller: Caller,
    body: Bytes,
}

impl SignedRequest {
    /// The device that signed the request.
    pub fn caller(&self) -> Caller {
        self.caller
    }

    /// The body, exactly the bytes whose hash the signature covers.
    pub fn body(&self) -> &Bytes {
        &self.body
    }

    /// The body parsed as JSON. The `Content-Type` header is not signed, so
    /// it is not consulted.
    ///
    /// # Errors
    ///
    /// A 400 problem with the code `malformed` if the body is not JSON of
    /// the expected shape.
    pub fn json<T: DeserializeOwned>(&self) -> Result<T, Problem> {
        serde_json::from_slice(&self.body).map_err(|_| {
            Problem::new(StatusCode::BAD_REQUEST)
                .with_code("malformed")
                .with_detail("The body is not JSON of the shape this endpoint accepts.")
        })
    }

    /// The caller and the body.
    pub fn into_parts(self) -> (Caller, Bytes) {
        (self.caller, self.body)
    }
}

impl fmt::Debug for SignedRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignedRequest")
            .field("caller", &self.caller)
            .field("body_len", &self.body.len())
            .finish()
    }
}

impl FromRequest<AppState> for SignedRequest {
    type Rejection = Response;

    async fn from_request(request: Request, state: &AppState) -> Result<Self, Self::Rejection> {
        let Some(verifier) = state.request_verifier() else {
            error!("a route requires a signed request, but the app has no request verifier");
            return Err(Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response());
        };
        let method = request.method().as_str().to_owned();
        // A nested router strips its prefix from the URI. The signature
        // covers the path as the client sent it.
        let uri = request
            .extensions()
            .get::<OriginalUri>()
            .map_or_else(|| request.uri().clone(), |original| original.0.clone());
        let headers = request.headers().clone();
        // Reads the whole body under the server's body limit, and answers
        // 413 above it.
        let body = Bytes::from_request(request, state)
            .await
            .map_err(IntoResponse::into_response)?;
        let unverified = UnverifiedRequest {
            method: &method,
            path: uri.path(),
            query: uri.query().unwrap_or_default(),
            headers: &headers,
            body: &body,
        };
        match verifier.verify(state.pool(), unverified).await {
            Ok(caller) => Ok(Self { caller, body }),
            Err(problem) => Err(rejection(problem)),
        }
    }
}

/// The response to a request whose signature was refused.
fn rejection(problem: Problem) -> Response {
    let unauthorized = problem.status() == StatusCode::UNAUTHORIZED;
    let mut response = problem.into_response();
    if unauthorized {
        response.headers_mut().insert(
            header::WWW_AUTHENTICATE,
            HeaderValue::from_static(SIGNATURE_AUTH_SCHEME),
        );
    }
    response
}
