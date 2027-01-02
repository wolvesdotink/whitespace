//! The HTTP routes of the directory module, mounted under `/directory`.
//!
//! No route is signed. Answers are not secret (section 4 of
//! `docs/protocol/directory.md`), and storage providers and `ws-node`,
//! which hold no device key, must be able to ask. Every answer is a signed
//! envelope that the verifier checks itself, or the hub root key, which it
//! checks against the key id it knows. So nothing here depends on TLS or
//! on who asked.

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, RawQuery, State};
use axum::http::{HeaderValue, header};
use axum::middleware::map_response;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{AppState, LISTED_ACCOUNTS, LimitClass, Problem, limited, listed_accounts};

use crate::error::{Code, Failure};
use crate::keys::HubKeys;
use crate::service::{Class, SignedDirectory};
use crate::store::{self, Keys, StatedRoot};
use crate::text;

/// How long a cache may keep the hub root key and the list of hub key
/// certificates: one hour. The list changes only when the hub starts with
/// other certificates, and a verifier fetches it at least once a day
/// (section 6.3).
pub const HUB_KEYS_MAX_AGE_SECS: u64 = 3600;

/// `Cache-Control` of every answer that sets none: refusals, and the
/// answer that the hub has no record of something, which can change at
/// any moment.
pub const NO_STORE: &str = "no-store";

/// The routes.
pub(crate) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        // Every route is one rate limit class, see the README.
        .routes(limited(LimitClass::KeyDirectory, routes!(hub_keys)))
        .routes(limited(LimitClass::KeyDirectory, routes!(hub_root_key)))
        .routes(limited(LimitClass::KeyDirectory, routes!(key_standing)))
        .routes(limited(
            LimitClass::KeyDirectory,
            routes!(account_key_standings),
        ))
        .routes(limited(LimitClass::KeyDirectory, routes!(root_key)))
        .routes(limited(LimitClass::KeyDirectory, routes!(root_keys)))
        .routes(limited(LimitClass::KeyDirectory, routes!(provider)))
        .layer(map_response(no_store_by_default))
}

async fn no_store_by_default(mut response: Response) -> Response {
    response
        .headers_mut()
        .entry(header::CACHE_CONTROL)
        .or_insert(HeaderValue::from_static(NO_STORE));
    response
}

// Bodies.

/// Every hub key certificate the hub holds.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct HubKeysView {
    /// Hub key certificate envelopes (structure type 48 of
    /// docs/protocol/directory.md), each exactly as the hub root key signed
    /// it, in base64url without padding: for every working key of every
    /// role, active, retired or revoked, that the hub has certificates
    /// for. A verifier adds each to its keyring.
    pub certificates: Vec<String>,
}

/// The hub root key.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct HubRootKeyView {
    /// The encoded ML-DSA-87 verifying key, algorithm tag included, in
    /// base64url without padding. Nothing signs it: a reader takes it only
    /// if its key id is the one it knows.
    pub root_key: String,
}

/// The key standing answer of one device key.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct KeyStandingView {
    /// The key standing envelope (structure type 49), signed by the hub
    /// directory key, in base64url without padding.
    pub answer: String,
}

/// The key standing answers of every device key of an account.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct KeyStandingsView {
    /// One key standing envelope (structure type 49) for each device key
    /// the hub recorded for the account, revoked ones included, in
    /// ascending order of key id, in base64url without padding. A key that
    /// the root key changes of the account leave out has none.
    pub answers: Vec<String>,
}

/// The root key statement of an account.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RootKeyView {
    /// The root key statement envelope (structure type 50), signed by the
    /// hub directory key, in base64url without padding.
    pub statement: String,
    /// Every root key change the hub recorded for the account, oldest
    /// first: the envelopes (structure type 20 of docs/protocol/identity.md)
    /// exactly as received, in base64url without padding. The last one leads
    /// to the root key of `statement`. Empty if the root key never changed.
    pub changes: Vec<String>,
}

/// The root key statement of one account of a list.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ListedRootKeyView {
    /// The account, 32 lowercase hex digits.
    pub account: String,
    /// As `GET /directory/accounts/{account}/root-key` answers.
    pub statement: String,
    /// As `GET /directory/accounts/{account}/root-key` answers.
    pub changes: Vec<String>,
}

/// The root key statements of the accounts that a request named.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RootKeysView {
    /// One for each account that exists, in no particular order.
    pub root_keys: Vec<ListedRootKeyView>,
}

/// The provider entry of a storage provider.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProviderView {
    /// The provider entry envelope (structure type 51), signed by the hub
    /// directory key, in base64url without padding.
    pub entry: String,
}

// Parsing.

type PathParam = Result<Path<String>, PathRejection>;

fn malformed(detail: &'static str) -> Failure {
    Failure::refuse(Code::Malformed, detail)
}

/// Refuses any query, also an empty one: a bare `?` is a query too.
fn no_query(query: &RawQuery) -> Result<(), Failure> {
    match query.0 {
        None => Ok(()),
        Some(_) => Err(malformed("This route takes no query.")),
    }
}

fn path_text(path: PathParam) -> Option<String> {
    path.ok().map(|Path(text)| text)
}

/// For how many seconds a shared cache may keep a root key statement or a
/// provider entry. A reader who asks again past their own cache, because the
/// root key changed or a node moved, gets the answer from before the change
/// for no longer, and nobody new gets the address of a node suspended since.
const SHARED_CACHE_SECS: u64 = 300;

/// `Cache-Control` for answers a cache may keep `seconds` more: see
/// [`crate::fresh::cache_seconds`]. The smallest of the answers of a
/// response, and `no-store` for 0.
fn cached(seconds: u64) -> HeaderValue {
    let value = if seconds == 0 {
        NO_STORE.to_owned()
    } else {
        format!("public, max-age={seconds}")
    };
    HeaderValue::from_str(&value).unwrap_or(HeaderValue::from_static(NO_STORE))
}

/// [`cached`], for [`SHARED_CACHE_SECS`] at most in a shared cache.
fn cached_shared(seconds: u64) -> HeaderValue {
    if seconds <= SHARED_CACHE_SECS {
        return cached(seconds);
    }
    let value = format!("public, max-age={seconds}, s-maxage={SHARED_CACHE_SECS}");
    HeaderValue::from_str(&value).unwrap_or(HeaderValue::from_static(NO_STORE))
}

// Handlers.

/// Every hub key certificate.
///
/// The certificates the offline hub root key signed for the hub's grant,
/// media and directory keys, of every state (section 6 of
/// docs/protocol/directory.md). Returns retained hub certificates in
/// first-acceptance order, followed by newly configured certificates in
/// file order, with duplicate envelopes omitted. A verifier starts with the
/// hub root public key, learns the hub key certificates, and authenticates
/// and pins the account root before verifying a key standing. It verifies
/// every other answer of the directory and every publication record with
/// the working keys they certify. A cache may keep the list for an hour.
#[utoipa::path(
    get,
    path = "/hub-keys",
    tag = "directory",
    responses(
        (
            status = 200,
            description = "Every hub key certificate. `Cache-Control: public, max-age=3600`.",
            body = HubKeysView,
        ),
        (
            status = 400,
            description = "`malformed`: the request has a query.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`hub_key_unusable`: the process cannot serve with its current \
                           directory configuration or key. `busy`: the lookup reached its work \
                           limit. Retry after the number of seconds in `Retry-After`. A database \
                           failure can also return 503.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only.")),
        ),
    ),
)]
async fn hub_keys(State(state): State<AppState>, query: RawQuery) -> Result<Response, Failure> {
    kept_an_hour(&state, &query, |keys| HubKeysView {
        certificates: keys.certificates().map(text::base64).collect(),
    })
    .await
}

/// The hub root key.
///
/// The public half of the offline key that signs the hub key certificates
/// of `GET /directory/hub-keys`. It is for a verifier that was not built
/// with the key but knows its key id, such as a storage node: the verifier
/// computes the key id of the answer and refuses any other key (section 3
/// of docs/protocol/directory.md). A cache may keep it for an hour.
#[utoipa::path(
    get,
    path = "/hub-root-key",
    tag = "directory",
    responses(
        (
            status = 200,
            description = "The hub root key. `Cache-Control: public, max-age=3600`.",
            body = HubRootKeyView,
        ),
        (
            status = 400,
            description = "`malformed`: the request has a query.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`hub_key_unusable`: the process cannot serve with its current \
                           directory configuration or key. `busy`: the lookup reached its work \
                           limit. Retry after the number of seconds in `Retry-After`. A database \
                           failure can also return 503.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only.")),
        ),
    ),
)]
async fn hub_root_key(State(state): State<AppState>, query: RawQuery) -> Result<Response, Failure> {
    kept_an_hour(&state, &query, |keys| HubRootKeyView {
        root_key: text::base64(keys.root_key().as_bytes()),
    })
    .await
}

/// What `view` takes from the active hub keys, as an answer a cache may
/// keep for [`HUB_KEYS_MAX_AGE_SECS`].
async fn kept_an_hour<V: Serialize>(
    state: &AppState,
    query: &RawQuery,
    view: impl FnOnce(&HubKeys) -> V,
) -> Result<Response, Failure> {
    no_query(query)?;
    let directory = SignedDirectory::of(state)?;
    let _admitted = directory.admit().await?;
    store::check_active(&directory.context(state, Class::Route)?).await?;
    let cache = cached(HUB_KEYS_MAX_AGE_SECS);
    Ok((
        [(header::CACHE_CONTROL, cache)],
        Json(view(directory.keys())),
    )
        .into_response())
}

/// The key standing answer of one device key.
///
/// The hub directory key states that the device key acts for an account,
/// with its certificate exactly as the hub recorded it and, if a
/// revocation, a sign-out or a root key change ended the key, that envelope
/// with R, the first time the hub recorded one (section 7 of
/// docs/protocol/directory.md). The hub serves a stored answer younger than
/// 21600 seconds whose facts match the current records, and signs a new one
/// otherwise. A lookup that starts after a revocation committed sees it.
/// The oldest answer and the remaining signing window determine `max-age`
/// at the final clock reading. A key the hub has no record of gets 404 and
/// no signed answer, and so does one that a root key change of its account
/// left out (section 13), also if it was revoked before: a verifier treats
/// that as no answer (section 7.1).
#[utoipa::path(
    get,
    path = "/key-standings/{key_id}",
    tag = "directory",
    params(("key_id" = String, Path, description = "The device key id, 64 lowercase hex digits.")),
    responses(
        (
            status = 200,
            description = "The answer. `Cache-Control: public, max-age=N`: N is the smaller of the \
                           rest of the directory signing window and 43200 minus the age of the \
                           answer, or `no-store` if that is 0.",
            body = KeyStandingView,
        ),
        (
            status = 400,
            description = "`malformed`: the key id is not 64 lowercase hex digits, or the request \
                           has a query.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`unknown_key`: the hub has no record of the key, or a root key change \
                           of its account left it out.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 500,
            description = "Internal error. The hub also answers 500 when a recorded device \
                           certificate, revocation, sign-out or root key change of a key does not \
                           verify at the time the hub recorded it: it signs no key standing for \
                           that key and logs the evidence failure.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`hub_key_unusable`: the process cannot serve with its current \
                           directory configuration or key. `busy`: the lookup reached its work \
                           limit. Retry after the number of seconds in `Retry-After`. A database \
                           failure can also return 503.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only.")),
        ),
    ),
)]
async fn key_standing(
    State(state): State<AppState>,
    key_id: PathParam,
    query: RawQuery,
) -> Result<Response, Failure> {
    let key_id = path_text(key_id)
        .and_then(|text| text::parse_key_id(&text))
        .ok_or_else(|| malformed("A key id is 64 lowercase hex digits."))?;
    no_query(&query)?;
    let directory = SignedDirectory::of(&state)?;
    let _admitted = directory.admit().await?;
    let served = store::key_standings(
        &directory.context(&state, Class::Route)?,
        Keys::Listed(&[key_id]),
    )
    .await?
    .ok_or(Failure::Internal("a key list without an answer"))?;
    let Some(standing) = served.answers.first() else {
        return Err(Failure::refuse(
            Code::UnknownKey,
            "The hub answers for no device key with this id.",
        ));
    };
    let cache = cached(served.cache_seconds);
    let view = KeyStandingView {
        answer: text::base64(&standing.answer.envelope),
    };
    Ok(([(header::CACHE_CONTROL, cache)], Json(view)).into_response())
}

/// The key standing answers of every device key of an account.
///
/// One answer per device key the hub recorded for the account, revoked
/// ones included, each as `GET /directory/key-standings/{key_id}` gives
/// it. The account's own devices use it to find device keys the user did
/// not add (section 8.3 of docs/protocol/directory.md). `max-age` follows
/// the oldest answer. The keys, their revocations and the account's list
/// of keys are read at one moment, so an answer never leaves out a key the
/// account had when another key's revocation was recorded.
#[utoipa::path(
    get,
    path = "/accounts/{account}/key-standings",
    tag = "directory",
    params(("account" = String, Path, description = "The account id, 32 lowercase hex digits.")),
    responses(
        (
            status = 200,
            description = "The answers. `Cache-Control: public, max-age=N`: N is the smaller of \
                           the rest of the directory signing window and 43200 minus the age of \
                           the oldest answer, or `no-store` for an empty list or if that is 0.",
            body = KeyStandingsView,
        ),
        (
            status = 400,
            description = "`malformed`: the account id is not 32 lowercase hex digits, or the \
                           request has a query.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`unknown_account`: the account does not exist.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 500,
            description = "Internal error. The hub also answers 500 when a recorded device \
                           certificate, revocation, sign-out or root key change of a key does not \
                           verify at the time the hub recorded it: it signs no key standing for \
                           that key and logs the evidence failure.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`hub_key_unusable`: the process cannot serve with its current \
                           directory configuration or key. `busy`: the lookup reached its work \
                           limit. Retry after the number of seconds in `Retry-After`. A database \
                           failure can also return 503.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only.")),
        ),
    ),
)]
async fn account_key_standings(
    State(state): State<AppState>,
    account: PathParam,
    query: RawQuery,
) -> Result<Response, Failure> {
    let account = path_text(account)
        .and_then(|text| text::parse_account(&text))
        .ok_or_else(|| malformed("An account id is 32 lowercase hex digits."))?;
    no_query(&query)?;
    let directory = SignedDirectory::of(&state)?;
    let _admitted = directory.admit().await?;
    let served = store::key_standings(
        &directory.context(&state, Class::Route)?,
        Keys::Account(&account),
    )
    .await?
    .ok_or_else(|| Failure::refuse(Code::UnknownAccount, "The account does not exist."))?;
    let cache = cached(served.cache_seconds);
    let view = KeyStandingsView {
        answers: served
            .answers
            .iter()
            .map(|standing| text::base64(&standing.answer.envelope))
            .collect(),
    };
    Ok(([(header::CACHE_CONTROL, cache)], Json(view)).into_response())
}

/// The root key statement of an account.
///
/// The hub directory key states which root key the hub recorded for the
/// account, and when (section 8 of docs/protocol/directory.md). A
/// verifier pins it on first use and refuses a later statement that names
/// another key, unless `changes` lead there from the pinned one (section
/// 8.6). The statement and the changes are of one moment. The hub signs
/// nothing about the changes: the account's root keys signed them. Signed
/// and cached as the key standing answers are.
#[utoipa::path(
    get,
    path = "/accounts/{account}/root-key",
    tag = "directory",
    params(("account" = String, Path, description = "The account id, 32 lowercase hex digits.")),
    responses(
        (
            status = 200,
            description = "The statement. `Cache-Control: public, max-age=N, s-maxage=300`: N is the \
                           smaller of the rest of the directory signing window and 43200 minus the \
                           age of the answer. Without `s-maxage` if N is at most 300, and \
                           `no-store` if it is 0.",
            body = RootKeyView,
        ),
        (
            status = 400,
            description = "`malformed`: the account id is not 32 lowercase hex digits, or the \
                           request has a query.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`unknown_account`: the account does not exist.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`hub_key_unusable`: the process cannot serve with its current \
                           directory configuration or key. `busy`: the lookup reached its work \
                           limit. Retry after the number of seconds in `Retry-After`. A database \
                           failure can also return 503.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only.")),
        ),
    ),
)]
async fn root_key(
    State(state): State<AppState>,
    account: PathParam,
    query: RawQuery,
) -> Result<Response, Failure> {
    let account = path_text(account)
        .and_then(|text| text::parse_account(&text))
        .ok_or_else(|| malformed("An account id is 32 lowercase hex digits."))?;
    no_query(&query)?;
    let directory = SignedDirectory::of(&state)?;
    let _admitted = directory.admit().await?;
    let served =
        store::root_key_statements(&directory.context(&state, Class::Route)?, &[account]).await?;
    let cache = cached_shared(served.as_ref().map_or(0, |served| served.cache_seconds));
    let root = served
        .and_then(|mut served| served.answers.pop())
        .ok_or_else(|| Failure::refuse(Code::UnknownAccount, "The account does not exist."))?;
    let (statement, changes) = encoded(&root);
    let view = RootKeyView { statement, changes };
    Ok(([(header::CACHE_CONTROL, cache)], Json(view)).into_response())
}

/// The statement and the changes of `root` in base64url.
fn encoded(root: &StatedRoot) -> (String, Vec<String>) {
    let changes = root.changes.iter().map(|change| text::base64(change));
    (text::base64(&root.answer.envelope), changes.collect())
}

/// The root key statements of several accounts.
///
/// For the authors of a page: each account gets what
/// `GET /directory/accounts/{account}/root-key` answers, all of one moment.
/// One that does not exist is left out. The rate limit counts the request as
/// one for each account.
#[utoipa::path(
    get,
    path = "/root-keys",
    tag = "directory",
    params(("account" = Vec<String>, Query, description = LISTED_ACCOUNTS, min_items = 1, max_items = 32)),
    responses(
        (
            status = 200,
            description = "The statements. `Cache-Control` as for one account, by the oldest \
                           statement, and `no-store` when an account was left out.",
            body = RootKeysView,
        ),
        (
            status = 400,
            description = "`malformed`: the query is not a list of 1 to 32 different account ids.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`hub_key_unusable`: the process cannot serve with its current \
                           directory configuration or key. `busy`: the lookup reached its work \
                           limit. Retry after the number of seconds in `Retry-After`. A database \
                           failure can also return 503.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only.")),
        ),
    ),
)]
async fn root_keys(State(state): State<AppState>, query: RawQuery) -> Result<Response, Failure> {
    let accounts = listed_accounts(query.0.as_deref()).ok_or_else(|| malformed(LISTED_ACCOUNTS))?;
    let directory = SignedDirectory::of(&state)?;
    let _admitted = directory.admit().await?;
    let served =
        store::root_key_statements(&directory.context(&state, Class::Route)?, &accounts).await?;
    let (roots, seconds) = served.map_or_else(Default::default, |served| {
        (served.answers, served.cache_seconds)
    });
    let is_whole = roots.len() == accounts.len();
    let cache = cached_shared(if is_whole { seconds } else { 0 });
    let root_keys = roots.iter().map(|root| {
        let (statement, changes) = encoded(root);
        let account = text::hex(root.account.as_bytes());
        ListedRootKeyView {
            account,
            statement,
            changes,
        }
    });
    let view = RootKeysView {
        root_keys: root_keys.collect(),
    };
    Ok(([(header::CACHE_CONTROL, cache)], Json(view)).into_response())
}

/// The provider entry of a storage provider.
///
/// The hub directory key states the provider's identity key and its
/// addresses, in order of preference (section 9 of
/// docs/protocol/directory.md). The hub answers for the providers in its
/// settings and for the storage nodes people connected, except a suspended
/// one. The entry of a node does not say whose it is. Signed and cached as
/// the key standing answers are.
#[utoipa::path(
    get,
    path = "/providers/{provider_id}",
    tag = "directory",
    params(("provider_id" = String, Path, description = "The provider id, the key id of its identity key: 64 lowercase hex digits.")),
    responses(
        (
            status = 200,
            description = "The entry. `Cache-Control: public, max-age=N, s-maxage=300`: N is the \
                           smaller of the rest of the directory signing window and 43200 minus the \
                           age of the answer. Without `s-maxage` if N is at most 300, and \
                           `no-store` if it is 0.",
            body = ProviderView,
        ),
        (
            status = 400,
            description = "`malformed`: the provider id is not 64 lowercase hex digits, or the \
                           request has a query.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`unknown_provider`: the hub answers for no provider with this id. A \
                           suspended node gets the same answer.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 503,
            description = "`hub_key_unusable`: the process cannot serve with its current \
                           directory configuration or key. `busy`: the lookup reached its work \
                           limit. Retry after the number of seconds in `Retry-After`. A database \
                           failure can also return 503.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = u32, description = "Seconds to wait before asking again. Sent with `busy` only.")),
        ),
    ),
)]
async fn provider(
    State(state): State<AppState>,
    provider_id: PathParam,
    query: RawQuery,
) -> Result<Response, Failure> {
    let provider_id = path_text(provider_id)
        .and_then(|text| text::parse_provider(&text))
        .ok_or_else(|| malformed("A provider id is 64 lowercase hex digits."))?;
    no_query(&query)?;
    let directory = SignedDirectory::of(&state)?;
    let _admitted = directory.admit().await?;
    let cx = directory.context(&state, Class::Route)?;
    let served = store::provider_entry(&cx, &provider_id, directory.provider(&provider_id))
        .await?
        .ok_or_else(|| {
            Failure::refuse(
                Code::UnknownProvider,
                "The hub answers for no provider with this id.",
            )
        })?;
    let cache = cached_shared(served.cache_seconds);
    let view = ProviderView {
        entry: text::base64(&served.answers.envelope),
    };
    Ok(([(header::CACHE_CONTROL, cache)], Json(view)).into_response())
}
