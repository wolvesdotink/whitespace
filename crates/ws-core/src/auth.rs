//! Signed requests: how a route requires an authenticated device.
//!
//! The app signs every API request with its device key, as section 10 of
//! `docs/protocol/identity.md` describes. A route that acts for an account
//! takes a [`SignedRequest`] as its last extractor. The extractor reads the
//! whole body, hands it with the method, path, query and headers to the
//! [`RequestVerifier`] in [`AppState`], and gives the handler the verified
//! [`Caller`], the exact body bytes that were verified and the canonical
//! query pairs the signature covers. A request that is unsigned or badly
//! signed gets the verifier's problem response, and the handler never runs.
//!
//! A signed handler reads the body and the query only through its
//! `SignedRequest`, never through another extractor such as `Json` or
//! `Query`. Another extractor may decode them differently from the
//! signature: a lossy query decoder can merge two parameter names that the
//! signature keeps apart, and then the order of the parameters would matter
//! to the handler although the signature ignores it.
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
//!     // So are the query pairs, decoded and ordered by name.
//!     let draft = signed.query_values(b"draft").next() == Some(&b"1"[..]);
//!     let account = signed.caller().account();
//!     Ok(Json(format!("{account:?} wrote {} (draft: {draft})", post.text)))
//! }
//! ```
//!
//! # The request target
//!
//! The signature covers the path and the query of an origin-form request
//! target (section 10.3). [`SignableRequest`] takes them from the URI the
//! HTTP server parsed. For HTTP/1.1, a request target in absolute form,
//! such as `http://host/path`, keeps its scheme and authority in that URI,
//! and the path handed to the verifier is the whole target up to the query.
//! It does not start with `/`, so the verifier refuses it with `malformed`.
//! A fragment never reaches the server: the HTTP parser drops `#` and
//! everything after it before any handler or verifier runs, so the server
//! verifies and acts on the same path and query. Section 10.3 states this
//! rule.

use std::any::Any;
use std::fmt;
use std::future::Future;
use std::pin::Pin;

use axum::body::Bytes;
use axum::extract::{FromRequest, OriginalUri, Request};
use axum::http::{HeaderMap, HeaderValue, StatusCode, Uri, Version, header};
use axum::response::{IntoResponse, Response};
use serde::de::DeserializeOwned;
use sqlx::PgPool;
use tracing::error;
use ws_protocol::identity::{CanonicalQuery, SIGNATURE_HEADER};
use ws_protocol::{AccountId, KeyId, UnixTime};

use crate::{
    AccountLimit, AppState, OpenToClosed, OpenToPaused, OpenToSuspended, Problem, RateLimited,
};

/// The authentication scheme named in the `WWW-Authenticate` header of a
/// 401 response to a request that needed a signature.
pub const SIGNATURE_AUTH_SCHEME: &str = "Whitespace-Signature";

/// The request headers of a signed request that a web page may send to
/// another origin only after a CORS preflight: the signature header of
/// section 10.5 of `docs/protocol/identity.md`, and `Content-Type`, which
/// names `application/json` for a request with a body. Every other header
/// a client sends with a signed request is one the Fetch standard lets a
/// page send without asking, such as `Accept`. A server that answers
/// preflights for signed routes allows each of these, and a test of the
/// API server checks that a signed request carries no other.
pub const SIGNED_REQUEST_HEADERS: [&str; 2] = [SIGNATURE_HEADER, "content-type"];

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
    suspended: Option<Suspended>,
}

impl Caller {
    /// A caller. Only a [`RequestVerifier`] should create one.
    pub fn new(account: AccountId, key_id: KeyId) -> Self {
        Self {
            account,
            key_id,
            suspended: None,
        }
    }

    /// The same caller, whose account is `suspended`, if given.
    pub fn with_suspension(mut self, suspended: Option<Suspended>) -> Self {
        self.suspended = suspended;
        self
    }

    /// Refuses a suspended or closed account. For a handler whose route is open to
    /// one ([`LimitClass::open_to_suspended`](crate::LimitClass::open_to_suspended))
    /// and of which some requests reach others.
    pub fn refuse_suspended(&self) -> Result<(), Suspended> {
        self.suspended.map_or(Ok(()), Err)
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

/// What a moderator's decision did to an account, and the refusal of a
/// request the account may not send for it: 403 `account_suspended`, with
/// the end of the suspension as `until`, or 403 `account_closed`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Suspended {
    /// Suspended until this time.
    Until(UnixTime),
    /// Closed, which does not end by itself.
    Closed,
}

impl From<Suspended> for Problem {
    fn from(suspended: Suspended) -> Self {
        let problem = Problem::new(StatusCode::FORBIDDEN);
        match suspended {
            Suspended::Until(until) => problem
                .with_code("account_suspended")
                .with_detail(
                    "A moderator suspended the account until the time in until. The statement \
                     of reasons is at GET /moderation/statements.",
                )
                .with_until(until),
            Suspended::Closed => problem.with_code("account_closed").with_detail(
                "A moderator closed the account. The statement of reasons is at \
                 GET /moderation/statements. The account can contest it, export its data and \
                 be deleted.",
            ),
        }
    }
}

/// The parts of an HTTP request that a [`RequestVerifier`] checks.
#[derive(Debug, Clone, Copy)]
pub struct UnverifiedRequest<'a> {
    /// The method, such as `GET`.
    pub method: &'a str,
    /// The request target up to the query, before any router stripped a
    /// prefix. For an origin-form target this is the path. For any other
    /// form it does not start with `/`, and verification refuses it.
    pub path: &'a str,
    /// The raw query without the `?`, empty if there is none.
    pub query: &'a str,
    /// All request headers.
    pub headers: &'a HeaderMap,
    /// The whole body.
    pub body: &'a [u8],
    /// Whether the route takes the request from a suspended account too.
    pub open_to_suspended: bool,
    /// Whether the route takes the request from a paused device key too.
    pub open_to_paused: bool,
    /// Whether the route takes the request from a closed account too.
    pub open_to_closed: bool,
}

/// A future returned by [`RequestVerifier::verify`].
pub type VerifyFuture<'a> = Pin<Box<dyn Future<Output = Result<Caller, Problem>> + Send + 'a>>;

/// Checks the signature of a request and accepts it at most once.
///
/// The identity module implements it. An implementation must perform every
/// check of sections 10.6 and 11 of `docs/protocol/identity.md`, including
/// the atomic replay step, before it returns a [`Caller`]. Once it returns
/// `Ok`, the request has been accepted and a copy of it never will be.
///
/// It also refuses a request of a suspended account that is not
/// [`open_to_suspended`](UnverifiedRequest::open_to_suspended), and one of a
/// closed account that is not
/// [`open_to_closed`](UnverifiedRequest::open_to_closed), once the
/// signature verified. This is the only place that does, so every route
/// that takes a [`SignedRequest`] is covered.
///
/// The trait extends [`Any`], so the module that implements it can find
/// its own verifier in the [`AppState`] by downcasting.
pub trait RequestVerifier: Any + Send + Sync + 'static {
    /// Verifies `request` and returns who signed it, or the problem to
    /// answer with.
    fn verify<'a>(&'a self, pool: &'a PgPool, request: UnverifiedRequest<'a>) -> VerifyFuture<'a>;
}

/// A request read in full, with the parts a request signature covers, but
/// not verified.
///
/// It is the extractor beneath [`SignedRequest`]. A route that verifies a
/// request signature in its own way takes it as its last extractor, for
/// example a route of the identity module that checks the signature with a
/// device key the hub has not recorded yet. Every other route that acts for
/// an account takes a [`SignedRequest`] instead.
///
/// The path is the request target up to the query, as the module docs
/// describe: an absolute-form target keeps its scheme and authority, so it
/// fails verification.
#[derive(Clone)]
pub struct SignableRequest {
    method: String,
    path: String,
    /// The request's URI, which already owns the query. The query can be
    /// long, and it is not copied before the verifier has refused an
    /// unknown key.
    uri: Uri,
    headers: HeaderMap,
    body: Bytes,
    /// The account budget of the route's rate limit class, if the server
    /// limits accounts for it.
    account_limit: Option<AccountLimit>,
    open_to_suspended: bool,
    open_to_paused: bool,
    open_to_closed: bool,
}

impl SignableRequest {
    /// Spends one request of `account`'s rate limit budget for this
    /// route, or refuses. Call it only once the signature verified for
    /// `account` with its key `device`, so that nobody can spend the budget of
    /// an account they cannot sign for. [`SignedRequest`] does this by itself. Without an
    /// account limit for the route, it admits every request.
    ///
    /// # Errors
    ///
    /// [`RateLimited`] when the account has no budget left.
    pub fn admit_account(&self, account: AccountId, device: KeyId) -> Result<(), RateLimited> {
        match &self.account_limit {
            Some(limit) => limit.admit(account, device, self.body.len()),
            None => Ok(()),
        }
    }

    /// The parts a verifier checks.
    pub fn unverified(&self) -> UnverifiedRequest<'_> {
        UnverifiedRequest {
            method: &self.method,
            path: &self.path,
            query: self.query(),
            headers: &self.headers,
            body: &self.body,
            open_to_suspended: self.open_to_suspended,
            open_to_paused: self.open_to_paused,
            open_to_closed: self.open_to_closed,
        }
    }

    /// The raw query without the `?`, empty if there is none.
    fn query(&self) -> &str {
        self.uri.query().unwrap_or_default()
    }

    /// The body, exactly the bytes whose hash a signature covers.
    pub fn body(&self) -> &Bytes {
        &self.body
    }

    /// The request headers.
    pub fn headers(&self) -> &HeaderMap {
        &self.headers
    }
}

impl fmt::Debug for SignableRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SignableRequest")
            .field("method", &self.method)
            .field("path", &self.path)
            .field("query", &self.query())
            .field("body_len", &self.body.len())
            .finish_non_exhaustive()
    }
}

/// The request target up to the query, as section 10.3 defines it.
///
/// For HTTP/1.1 and earlier, the server's URI is the request target as
/// parsed. An origin-form target has neither a scheme nor an authority, and
/// the result is its path. An absolute-form or authority-form target keeps
/// them, and the result starts with them, so it does not start with `/`.
/// In HTTP/2 and later the URI always carries the scheme and authority
/// from pseudo-headers, and the `:path` pseudo-header is the origin-form
/// target, so the result is the path.
fn signed_path(version: Version, uri: &Uri) -> String {
    let path = uri.path();
    if version <= Version::HTTP_11 {
        match (uri.scheme_str(), uri.authority()) {
            (Some(scheme), Some(authority)) => return format!("{scheme}://{authority}{path}"),
            (None, Some(authority)) => return format!("{authority}{path}"),
            _ => {}
        }
    }
    path.to_owned()
}

impl<S: Send + Sync> FromRequest<S> for SignableRequest {
    type Rejection = Response;

    async fn from_request(request: Request, state: &S) -> Result<Self, Self::Rejection> {
        let method = request.method().as_str().to_owned();
        // A nested router strips its prefix from the URI. The signature
        // covers the target as the client sent it.
        let uri = request
            .extensions()
            .get::<OriginalUri>()
            .map_or_else(|| request.uri().clone(), |original| original.0.clone());
        let path = signed_path(request.version(), &uri);
        let headers = request.headers().clone();
        let account_limit = request.extensions().get::<AccountLimit>().cloned();
        let open_to_suspended = request.extensions().get::<OpenToSuspended>().is_some();
        let open_to_paused = request.extensions().get::<OpenToPaused>().is_some();
        let open_to_closed = request.extensions().get::<OpenToClosed>().is_some();
        // Reads the whole body under the server's body limit, and answers
        // 413 above it.
        let body = Bytes::from_request(request, state)
            .await
            .map_err(IntoResponse::into_response)?;
        Ok(Self {
            method,
            path,
            uri,
            headers,
            body,
            account_limit,
            open_to_suspended,
            open_to_paused,
            open_to_closed,
        })
    }
}

/// A signed request as it arrived: the parts that section 10.1 of
/// `docs/protocol/identity.md` says the signature covers, besides the
/// audience, which never travels, and the signature itself. With the
/// audience, they are enough to verify the signature again later with
/// `RequestSignature::verify` of `ws-protocol`, for a module that must
/// keep the request that asked for something, as the posts module keeps
/// the publication request (section 12.2 of `docs/protocol/posts.md`).
///
/// [`SignedRequest::signed_parts`] returns it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SignedParts<'a> {
    /// The method, such as `PUT`.
    pub method: &'a str,
    /// The request target up to the query, as the verifier checked it.
    pub path: &'a str,
    /// The raw query without the `?`, empty if there is none.
    pub query: &'a str,
    /// The body, exactly the bytes whose hash the signature covers.
    pub body: &'a [u8],
    /// The value of the `Whitespace-Signature` header: the block of
    /// section 10.5 in base64url, with the account, the key id, the time,
    /// the nonce and the signature. The verifier refuses a request with
    /// more than one such header, so this is the value it verified. Empty
    /// for a request without the header, which only a verifier that reads
    /// the signature from elsewhere accepts.
    pub signature: &'a [u8],
}

/// The extractor for routes that require a signed request.
///
/// It must be the last extractor of a handler, because it reads the body.
/// It gives the handler the verified [`Caller`], the body bytes that the
/// signature covers and the canonical query pairs it covers. Parse the body
/// from [`SignedRequest::body`] or [`SignedRequest::json`], and read the
/// query from [`SignedRequest::query_pairs`] or
/// [`SignedRequest::query_values`], never from a second extractor such as
/// `Json` or `Query`. The module docs say why.
///
/// The body is limited like every other body: the limit layer of the server
/// applies while the extractor reads it, and a body over the limit gets 413.
///
/// Once the signature verified, it spends one request of the account's
/// rate limit budget for the route, see [`SignableRequest::admit_account`],
/// and answers 429 when none is left.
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
    query: CanonicalQuery,
    method: String,
    path: String,
    raw_query: String,
    signature: Option<HeaderValue>,
    account_limit: Option<AccountLimit>,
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
        json_body(&self.body)
    }

    /// The query as the signature covers it: name and value pairs as bytes,
    /// decoded as section 10.4 of `docs/protocol/identity.md` says, ordered
    /// by name, with repeated names in the order they were sent.
    ///
    /// Names and values are bytes, not text. Decoding them as UTF-8 lossily
    /// could make two names the signature keeps apart look the same.
    pub fn query_pairs(&self) -> &[(Vec<u8>, Vec<u8>)] {
        self.query.pairs()
    }

    /// The values of every pair named `name`, in the order they were sent.
    pub fn query_values<'a>(&'a self, name: &'a [u8]) -> impl Iterator<Item = &'a [u8]> + 'a {
        self.query_pairs()
            .iter()
            .filter(move |(n, _)| n == name)
            .map(|(_, value)| value.as_slice())
    }

    /// The request as it arrived, with its signature, so that it can be
    /// stored and verified again later. See [`SignedParts`].
    pub fn signed_parts(&self) -> SignedParts<'_> {
        SignedParts {
            method: &self.method,
            path: &self.path,
            query: &self.raw_query,
            body: &self.body,
            signature: self.signature.as_ref().map_or(&[], HeaderValue::as_bytes),
        }
    }

    /// Spends one request of the budget that `organisation` has for this route,
    /// beside the caller's own, so that several members send no more in its
    /// name than one. Call it only once the caller proved their role, or a
    /// stranger could spend it.
    ///
    /// # Errors
    ///
    /// [`RateLimited`] when the organisation has no budget left.
    pub fn admit_organisation(&self, organisation: AccountId) -> Result<(), RateLimited> {
        match &self.account_limit {
            Some(limit) => limit.admit(organisation, self.caller.key_id(), self.body.len()),
            None => Ok(()),
        }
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
            .field("query_pairs", &self.query.pairs().len())
            .finish()
    }
}

impl FromRequest<AppState> for SignedRequest {
    type Rejection = Response;

    async fn from_request(request: Request, state: &AppState) -> Result<Self, Self::Rejection> {
        let unspent = UnspentSignedRequest::from_request(request, state).await?;
        // Only now, with the signature verified, may the request spend its
        // account's budget.
        unspent
            .admit_account()
            .map_err(IntoResponse::into_response)?;
        Ok(unspent.request)
    }
}

/// A [`SignedRequest`] that has not spent its account's rate limit budget
/// yet.
///
/// For a route that refuses some verified requests for reasons of its own,
/// such as a busy resource, and must not charge the account for those. It
/// verifies the signature as [`SignedRequest`] does. The route calls
/// [`UnspentSignedRequest::check_account`] before any costly work of its
/// own, so that an account without budget is refused for the price of its
/// verification and a table lookup, and
/// [`UnspentSignedRequest::admit_account`] once it knows it serves the
/// request. A route that never calls `admit_account` lets every verified
/// request through without a budget; a test in
/// `bins/ws-api/tests/rate_limit.rs` sends two requests to every route
/// whose 429 names the account and expects the second to be refused.
#[derive(Clone)]
pub struct UnspentSignedRequest {
    request: SignedRequest,
}

impl UnspentSignedRequest {
    /// The verified request.
    pub fn request(&self) -> &SignedRequest {
        &self.request
    }

    /// Spends one request of the caller's account budget for this route,
    /// or refuses. Without an account limit for the route, it admits.
    ///
    /// # Errors
    ///
    /// [`RateLimited`] when the account has no budget left.
    pub fn admit_account(&self) -> Result<(), RateLimited> {
        match &self.request.account_limit {
            Some(limit) => {
                let caller = self.request.caller;
                limit.admit(caller.account(), caller.key_id(), self.request.body.len())
            }
            None => Ok(()),
        }
    }

    /// Whether the caller's account has a request of its budget left for
    /// this route, without spending it. Without an account limit for the
    /// route, it admits. Two requests of one account can both pass the
    /// check, so the route still calls
    /// [`UnspentSignedRequest::admit_account`] before it serves.
    ///
    /// # Errors
    ///
    /// [`RateLimited`] when the account has no budget left.
    pub fn check_account(&self) -> Result<(), RateLimited> {
        match &self.request.account_limit {
            Some(limit) => limit.check(self.request.caller.account(), self.request.caller.key_id()),
            None => Ok(()),
        }
    }
}

impl fmt::Debug for UnspentSignedRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("UnspentSignedRequest")
            .field("request", &self.request)
            .finish_non_exhaustive()
    }
}

impl FromRequest<AppState> for UnspentSignedRequest {
    type Rejection = Response;

    async fn from_request(request: Request, state: &AppState) -> Result<Self, Self::Rejection> {
        let Some(verifier) = state.request_verifier() else {
            error!("a route requires a signed request, but the app has no request verifier");
            return Err(Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response());
        };
        let signable = SignableRequest::from_request(request, state).await?;
        let caller = verifier
            .verify(state.pool(), signable.unverified())
            .await
            .map_err(signature_rejection)?;
        // The verifier built the canonical form from this same raw query,
        // so it parses, and these are the pairs that were signed.
        let query = CanonicalQuery::parse(signable.query()).map_err(|_| {
            error!("a verified request has a query that does not parse");
            Problem::new(StatusCode::INTERNAL_SERVER_ERROR).into_response()
        })?;
        let raw_query = signable.query().to_owned();
        let signature = signable.headers.get(SIGNATURE_HEADER).cloned();
        Ok(Self {
            request: SignedRequest {
                caller,
                body: signable.body,
                query,
                method: signable.method,
                path: signable.path,
                raw_query,
                signature,
                account_limit: signable.account_limit,
            },
        })
    }
}

/// `body` parsed as JSON, or a 400 problem with the code `malformed`.
pub(crate) fn json_body<T: DeserializeOwned>(body: &[u8]) -> Result<T, Problem> {
    serde_json::from_slice(body).map_err(|_| {
        Problem::new(StatusCode::BAD_REQUEST)
            .with_code("malformed")
            .with_detail("The body is not JSON of the shape this endpoint accepts.")
    })
}

/// The response to a request whose signature was refused: the problem,
/// with a `WWW-Authenticate: Whitespace-Signature` header when its status
/// is 401.
pub fn signature_rejection(problem: Problem) -> Response {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_signed_path_of_an_origin_form_target_is_its_path() {
        let uri: Uri = "/identity/accounts?x=1".parse().unwrap_or_default();
        assert_eq!(signed_path(Version::HTTP_11, &uri), "/identity/accounts");
    }

    #[test]
    fn other_target_forms_keep_what_makes_verification_refuse_them() {
        let absolute: Uri = "http://hub.example/identity/accounts?x=1"
            .parse()
            .unwrap_or_default();
        assert_eq!(
            signed_path(Version::HTTP_11, &absolute),
            "http://hub.example/identity/accounts"
        );
        let authority: Uri = "hub.example:443".parse().unwrap_or_default();
        assert!(!signed_path(Version::HTTP_11, &authority).starts_with('/'));
        let asterisk: Uri = "*".parse().unwrap_or_default();
        assert_eq!(signed_path(Version::HTTP_11, &asterisk), "*");
        // In HTTP/2 the scheme and authority come from pseudo-headers.
        assert_eq!(
            signed_path(Version::HTTP_2, &absolute),
            "/identity/accounts"
        );
    }
}
