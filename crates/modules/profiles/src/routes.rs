//! The HTTP routes of the profiles module, mounted under `/profiles`.

use axum::extract::path::ErrorKind;
use axum::extract::rejection::PathRejection;
use axum::extract::{DefaultBodyLimit, Path, RawQuery, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::map_response;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{AccountStanding, AppState, LimitClass, Problem, SignedRequest, limited};

use crate::env::Env;
use crate::error::{Code, Failure, Refused};
use crate::fields::{Bio, DisplayName, FieldError, Handle};
use crate::store::{self, NewProfile, OwnProfile, Profile, Saved, SearchSort};
use crate::text;

/// The largest body the module reads: 96 KiB. The largest valid profile
/// is about 70 KiB as JSON when every character is written as a `\u`
/// escape, so every valid profile fits in any encoding without padding.
/// The server-wide limit of `ws-api` is larger, and this one applies first.
pub const BODY_LIMIT_BYTES: usize = 96 * 1024;

/// `Cache-Control` of a public read that found a profile. A cache may keep
/// it but must ask the hub again before each use, so a profile that its
/// account changed, deleted, or lost with an account deletion is not served
/// from a cache after the hub stops returning it.
pub const PROFILE_CACHE: &str = "public, no-cache";

/// `Cache-Control` of public reads that found nothing or could never find
/// anything. One minute: a shared cache may answer "not found" for a handle
/// or account for at most that long after a profile appears.
pub const PUBLIC_CACHE: &str = "public, max-age=60";

/// `Cache-Control` of every answer to a signed route, and of public reads
/// that failed for a reason that may pass, such as an unreachable
/// database.
pub const NO_STORE: &str = "no-store";

/// What every handler needs besides the app state.
#[derive(Clone)]
struct Shared {
    env: Env,
}

/// The routes, with the clock the handlers read.
pub(crate) fn router(env: Env) -> OpenApiRouter<AppState> {
    let own = OpenApiRouter::default()
        // Rate limit classes, see the README.
        .routes(limited(
            LimitClass::ProfileWrite,
            routes!(put_own, delete_own),
        ))
        .routes(limited(LimitClass::AccountRead, routes!(get_own)))
        .layer(DefaultBodyLimit::max(BODY_LIMIT_BYTES))
        .layer(map_response(private_cache));
    let public = OpenApiRouter::default()
        .routes(limited(LimitClass::HandleLookup, routes!(by_handle)))
        .routes(limited(LimitClass::HandleLookup, routes!(by_account)))
        .routes(limited(LimitClass::HandleLookup, routes!(search_profiles)))
        .layer(map_response(public_cache));
    own.merge(public).layer(Extension(Shared { env }))
}

/// The account standing of the app. A missing one is a wiring mistake,
/// and the route fails closed.
fn standing(state: &AppState) -> Result<&dyn AccountStanding, Failure> {
    state
        .account_standing()
        .ok_or(Failure::Internal("the app has no account standing"))
}

async fn private_cache(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(NO_STORE));
    response
}

/// Sets `Cache-Control` on a public read. A 400 or 404 is public only
/// when the module built it as a refusal, so an error that axum or another
/// layer builds inside the module, such as an extractor rejection, is
/// never kept by a shared cache.
async fn public_cache(mut response: Response) -> Response {
    let refused = response.extensions().get::<Refused>().is_some();
    let value = match response.status() {
        StatusCode::OK => PROFILE_CACHE,
        StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND if refused => PUBLIC_CACHE,
        _ => NO_STORE,
    };
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(value));
    response
}

// Request and response bodies.

/// A profile, as the caller wants it to be.
///
/// `PUT /profiles/me` replaces the whole profile, so a missing or null
/// `bio` removes the bio. Members other than these three are refused.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProfileInput {
    /// The handle, in any case. ASCII letters, digits, `_` and `.`, 3 to 30
    /// characters, starting and ending with a letter or digit, and no two
    /// full stops in a row. Stored in lowercase.
    #[schema(example = "quill.fern")]
    pub handle: String,
    /// The display name: 1 to 60 characters as a reader counts them
    /// (grapheme clusters), after trimming spaces, and at most 960 code
    /// points as sent. At least one letter, number or emoji. No control
    /// characters, no white space other than spaces, no bidirectional
    /// controls, and no invisible characters outside emoji sequences,
    /// variation sequences and the joiners some scripts need.
    #[schema(example = "Quill Fern")]
    pub display_name: String,
    /// The bio: at most 300 characters as a reader counts them, after
    /// trimming spaces and line breaks, with at most 5 line breaks, and at
    /// most 4,800 code points as sent, where a CR LF pair counts as one.
    /// CR LF and CR become LF. The characters follow the rules of
    /// the display name, except that line breaks are allowed and no letter
    /// is needed. Empty, or spaces and line breaks alone, means no bio.
    #[serde(default)]
    pub bio: Option<String>,
}

/// A profile as anyone sees it.
///
/// It names no counts of any kind: counts are visible only to the account
/// they belong to, and no other module's data is part of a profile.
/// There is no avatar yet. It arrives with hosted storage, as a new member
/// here.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProfileView {
    /// The account, 32 lowercase hex digits.
    #[schema(example = "8f14e45fceea167a5a36dedd4bea2543")]
    pub account: String,
    /// The handle, in lowercase.
    #[schema(example = "quill.fern")]
    pub handle: String,
    /// The display name, in NFC. It may be in a right-to-left script and
    /// holds no bidirectional control characters. Isolate it when you
    /// show it inside other text, for example with `<bdi>` in HTML or
    /// with U+2068 before it and U+2069 after it in plain text.
    pub display_name: String,
    /// The bio, in NFC with LF line breaks, or null. Isolate it like the
    /// display name when you show it inside other text. In plain text,
    /// wrap each LF-delimited line of a bio separately with U+2068 before
    /// the line and U+2069 after it.
    pub bio: Option<String>,
    /// When the profile was created, in seconds since the Unix epoch.
    pub created_at: u64,
}

/// A handle held for the caller's account.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct HeldHandleView {
    /// The handle.
    pub handle: String,
    /// When the hold ends, in seconds since the Unix epoch. Until then
    /// only this account can take the handle.
    pub held_until: u64,
}

/// A profile as its own account sees it: the public profile and what only
/// the account needs.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OwnProfileView {
    /// The account, 32 lowercase hex digits.
    pub account: String,
    /// The handle, in lowercase.
    pub handle: String,
    /// The display name, in NFC. Isolate it when you show it inside other
    /// text, as [`ProfileView`] says.
    pub display_name: String,
    /// The bio, in NFC with LF line breaks, or null. Isolate it like the
    /// display name. In plain text, wrap each LF-delimited line of a bio
    /// separately with U+2068 before the line and U+2069 after it.
    pub bio: Option<String>,
    /// When the profile was created, in seconds since the Unix epoch.
    pub created_at: u64,
    /// When the profile last changed, in seconds since the Unix epoch.
    pub updated_at: u64,
    /// When the handle can change again, in seconds since the Unix epoch,
    /// or null if it can change now.
    pub next_handle_change_at: Option<u64>,
    /// The handles held for this account, which it can take back, by the
    /// end of their hold.
    pub held_handles: Vec<HeldHandleView>,
}

fn profile_view(profile: Profile) -> ProfileView {
    ProfileView {
        account: text::hex(profile.account.as_bytes()),
        handle: profile.handle,
        display_name: profile.display_name,
        bio: profile.bio,
        created_at: profile.created_at,
    }
}

fn own_view(own: OwnProfile) -> OwnProfileView {
    let OwnProfile {
        profile,
        next_handle_change_at,
        held,
    } = own;
    OwnProfileView {
        account: text::hex(profile.account.as_bytes()),
        handle: profile.handle,
        display_name: profile.display_name,
        bio: profile.bio,
        created_at: profile.created_at,
        updated_at: profile.updated_at,
        next_handle_change_at,
        held_handles: held
            .into_iter()
            .map(|held| HeldHandleView {
                handle: held.handle,
                held_until: held.held_until,
            })
            .collect(),
    }
}

fn field_refusal(error: FieldError) -> Failure {
    Failure::refuse(error.code(), error.detail()).at(error.field().pointer())
}

/// Parses and checks a profile body. The first field that breaks a rule,
/// in the order handle, display name, bio, decides the refusal.
fn new_profile(body: &[u8]) -> Result<NewProfile, Failure> {
    let input: ProfileInput =
        serde_json::from_slice(body).map_err(|_| Failure::malformed_body())?;
    Ok(NewProfile {
        handle: Handle::parse(&input.handle).map_err(field_refusal)?,
        display_name: DisplayName::parse(&input.display_name).map_err(field_refusal)?,
        bio: match input.bio.as_deref() {
            Some(bio) => Bio::parse(bio).map_err(field_refusal)?,
            None => None,
        },
    })
}

/// A page of search results.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SearchPage {
    /// The profiles that match, in the requested order.
    pub profiles: Vec<ProfileView>,
    /// The cursor of the next page, or null on the last page. Treat it as
    /// opaque.
    pub next_cursor: Option<String>,
    /// How the results are sorted, as a sentence a person can read.
    pub rule: &'static str,
}

/// A path parameter, as axum extracted it or failed to.
///
/// A public handler takes it as a `Result`, so that the extraction itself
/// never refuses a request. A parameter that axum cannot extract, such as
/// one that is not UTF-8 once its percent escapes are decoded, then gets
/// the module's own answer for a value that can never match: `malformed`
/// for an account id, and `profile_not_found` for a handle.
type PathParam = Result<Path<String>, PathRejection>;

// Handlers.

/// Create or replace your profile.
///
/// The account is the one that signed the request, never one named in the
/// body or the path. The first call creates the profile and answers 201,
/// later calls replace it and answer 200. A call that changes nothing
/// answers 200 and records nothing.
///
/// A handle other than the current one is a handle change. The old handle
/// is then held for this account for 30 days: nobody else can take it, and
/// this account can take it back. After a change, the next one is possible
/// after 14 days. The first handle of an account is not a change.
#[utoipa::path(
    put,
    path = "/me",
    tag = "profiles",
    request_body = ProfileInput,
    security(("whitespace_signature" = [])),
    responses(
        (
            status = 201,
            description = "The profile was created.",
            body = OwnProfileView,
            headers(("Location" = String, description = "The public path of the profile.")),
        ),
        (status = 200, description = "The profile was replaced.", body = OwnProfileView),
        (
            status = 400,
            description = "`malformed`: the body is not JSON with exactly the members of \
                           ProfileInput. Or the signature header does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 409,
            description = "`handle_taken`: another profile uses the handle. `handle_held`: \
                           another account gave the handle up less than 30 days ago. \
                           `handle_change_too_soon`: the handle changed less than 14 days \
                           ago, and `Retry-After` says when it can change again. The \
                           `pointer` member is `/handle`.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Retry-After" = String, description = "With `handle_change_too_soon` \
                      only: the time the handle can change again, as an HTTP-date.")),
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted the caller's account.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The body is larger than 96 KiB.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 422,
            description = "A field breaks a rule. `code` says which rule: `too_short`, \
                           `too_long`, `invalid_characters`, `invalid_format`, \
                           `too_many_line_breaks`, `cluster_too_long` or `handle_reserved`. \
                           `pointer` names the field: `/handle`, `/display_name` or `/bio`.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn put_own(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    let new = new_profile(signed.body())?;
    let account = signed.caller().account();
    let (saved, own) =
        store::put(state.pool(), standing(&state)?, &account, &new, &shared.env).await?;
    let view = own_view(own);
    Ok(match saved {
        Saved::Created => {
            let location = HeaderValue::from_str(&format!("/profiles/{}", view.handle))
                .map_err(|_| Failure::Internal("a handle is not a header value"))?;
            (
                StatusCode::CREATED,
                [(header::LOCATION, location)],
                Json(view),
            )
                .into_response()
        }
        Saved::Updated | Saved::Unchanged => (StatusCode::OK, Json(view)).into_response(),
    })
}

/// Read your profile.
///
/// The profile with what only its account sees: when it last changed,
/// when the handle can change again, and the handles held for the account.
#[utoipa::path(
    get,
    path = "/me",
    tag = "profiles",
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The caller's profile.", body = OwnProfileView),
        (
            status = 400,
            description = "The signature header does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`profile_not_found`: the caller's account has no profile.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn get_own(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    signed: SignedRequest,
) -> Result<Json<OwnProfileView>, Failure> {
    let account = signed.caller().account();
    store::own(state.pool(), standing(&state)?, &account, &shared.env)
        .await?
        .map(|own| Json(own_view(own)))
        .ok_or_else(Failure::not_found)
}

/// Delete your profile.
///
/// The handle is then held for this account for 30 days, as after a
/// handle change. A new profile of this account may take it back. Creating
/// a profile again is a handle change, so the 14 days between changes
/// apply.
#[utoipa::path(
    delete,
    path = "/me",
    tag = "profiles",
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The profile was deleted."),
        (
            status = 400,
            description = "The signature header does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request is not signed, or the signature was refused.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`profile_not_found`: the caller's account has no profile.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted the caller's account.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn delete_own(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let account = signed.caller().account();
    if store::delete(state.pool(), standing(&state)?, &account, &shared.env).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(Failure::not_found())
    }
}

/// Read a profile by handle.
///
/// Public, no signature. The handle is matched in any case. A handle that
/// is held after a change or a deletion finds nothing, exactly like a
/// handle that was never used or could never be one: the same status, the
/// same body, the same headers. So nobody learns from this route that a
/// handle was used, or which handle an account had before.
#[utoipa::path(
    get,
    path = "/{handle}",
    tag = "profiles",
    params(("handle" = String, Path, description = "The handle, in any case.")),
    responses(
        (
            status = 200,
            description = "The profile.",
            body = ProfileView,
            headers(("Cache-Control" = String, description = "`public, no-cache`")),
        ),
        (
            status = 404,
            description = "`profile_not_found`: no profile has this handle.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Cache-Control" = String, description = "`public, max-age=60`")),
        ),
    ),
)]
async fn by_handle(
    State(state): State<AppState>,
    handle: PathParam,
) -> Result<Json<ProfileView>, Failure> {
    let handle = path_text(handle, Failure::not_found)?;
    let Ok(handle) = Handle::parse(&handle) else {
        return Err(Failure::not_found());
    };
    store::by_handle(state.pool(), standing(&state)?, &handle)
        .await?
        .map(|profile| Json(profile_view(profile)))
        .ok_or_else(Failure::not_found)
}

/// Read a profile by account.
///
/// Public, no signature.
#[utoipa::path(
    get,
    path = "/by-account/{account}",
    tag = "profiles",
    params(("account" = String, Path, description = "The account id, 32 lowercase hex digits.")),
    responses(
        (
            status = 200,
            description = "The profile.",
            body = ProfileView,
            headers(("Cache-Control" = String, description = "`public, no-cache`")),
        ),
        (
            status = 400,
            description = "`malformed`: the account id is not 32 lowercase hex digits.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Cache-Control" = String, description = "`public, max-age=60`")),
        ),
        (
            status = 404,
            description = "`profile_not_found`: the account has no profile.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Cache-Control" = String, description = "`public, max-age=60`")),
        ),
    ),
)]
async fn by_account(
    State(state): State<AppState>,
    account: PathParam,
) -> Result<Json<ProfileView>, Failure> {
    let refused = || Failure::refuse(Code::Malformed, "An account id is 32 lowercase hex digits.");
    let account = path_text(account, refused)?;
    let account = text::parse_account(&account).ok_or_else(refused)?;
    store::by_account(state.pool(), standing(&state)?, &account)
        .await?
        .map(|profile| Json(profile_view(profile)))
        .ok_or_else(Failure::not_found)
}

/// The rule sentences for each sort order.
const RULE_NEWEST: &str = "Newest profile first.";
const RULE_HANDLE: &str = "By handle, A to Z.";

fn sort_rule(sort: SearchSort) -> &'static str {
    match sort {
        SearchSort::Newest => RULE_NEWEST,
        SearchSort::HandleAsc => RULE_HANDLE,
    }
}

fn parse_sort(value: Option<&str>) -> Result<SearchSort, Failure> {
    match value {
        None | Some("newest") => Ok(SearchSort::Newest),
        Some("handle") => Ok(SearchSort::HandleAsc),
        _ => Err(Failure::refuse(
            Code::InvalidSort,
            "sort is \"newest\" or \"handle\".",
        )),
    }
}

fn parse_search_limit(value: Option<&str>) -> Result<u32, Failure> {
    let Some(value) = value else {
        return Ok(store::DEFAULT_SEARCH_PAGE);
    };
    let refused = || {
        Failure::refuse(
            Code::InvalidLimit,
            format!("limit is a whole number from 1 to {}.", store::MAX_SEARCH_PAGE),
        )
    };
    if value.is_empty() || value.len() > 3 || !value.bytes().all(|b| b.is_ascii_digit()) {
        return Err(refused());
    }
    let limit: u32 = value.parse().map_err(|_| refused())?;
    if (1..=store::MAX_SEARCH_PAGE).contains(&limit) {
        Ok(limit)
    } else {
        Err(refused())
    }
}

/// Parses query string pairs from a raw query. Returns at most 4 pairs.
fn parse_query_pairs(raw: Option<&str>) -> Vec<(&str, &str)> {
    let Some(raw) = raw else {
        return Vec::new();
    };
    raw.split('&')
        .filter(|pair| !pair.is_empty())
        .map(|pair| {
            let (name, value) = pair.split_once('=').unwrap_or((pair, ""));
            (name, value)
        })
        .collect()
}

/// Search profiles by handle or display name.
///
/// A profile matches when its handle starts with the query or every word
/// of the query starts a word of the display name, without regard to
/// case. The query is at least 2 characters. A deleted account's profile
/// is never in the results.
///
/// The route is unsigned: the hub does not learn who searched. It writes
/// nothing: no search history, no count. The request log records only
/// the route template `/profiles/search`, not the query string.
#[utoipa::path(
    get,
    path = "/search",
    tag = "profiles",
    params(
        ("q" = String, Query, description = "The search query, 2 to 100 characters."),
        ("sort" = Option<String>, Query, description = "The sort order: `newest` (default) or `handle`."),
        ("cursor" = Option<String>, Query, description = "The cursor of the next page, from a previous answer."),
        ("limit" = Option<u32>, Query, description = "How many profiles per page, 1 to 50, default 20."),
    ),
    responses(
        (
            status = 200,
            description = "The matching profiles.",
            body = SearchPage,
            headers(("Cache-Control" = String, description = "`public, no-cache`")),
        ),
        (
            status = 400,
            description = "`query_too_short`: the query has fewer than 2 characters. \
                           `invalid_sort`: the sort parameter is not `newest` or `handle`. \
                           `invalid_cursor`: the cursor does not parse or belongs to another sort. \
                           `invalid_limit`: limit is not a whole number from 1 to 50. \
                           `malformed`: the query string has a parameter this endpoint does not \
                           take, or one twice, or `q` is missing.",
            body = Problem,
            content_type = "application/problem+json",
            headers(("Cache-Control" = String, description = "`public, max-age=60`")),
        ),
    ),
)]
async fn search_profiles(
    State(state): State<AppState>,
    raw_query: RawQuery,
) -> Result<Json<SearchPage>, Failure> {
    let pairs = parse_query_pairs(raw_query.0.as_deref());

    let mut q_val = None;
    let mut sort_val = None;
    let mut cursor_val = None;
    let mut limit_val = None;

    for (name, value) in &pairs {
        match *name {
            "q" => {
                if q_val.replace(*value).is_some() {
                    return Err(Failure::refuse(
                        Code::Malformed,
                        "The query string has a parameter twice.",
                    ));
                }
            }
            "sort" => {
                if sort_val.replace(*value).is_some() {
                    return Err(Failure::refuse(
                        Code::Malformed,
                        "The query string has a parameter twice.",
                    ));
                }
            }
            "cursor" => {
                if cursor_val.replace(*value).is_some() {
                    return Err(Failure::refuse(
                        Code::Malformed,
                        "The query string has a parameter twice.",
                    ));
                }
            }
            "limit" => {
                if limit_val.replace(*value).is_some() {
                    return Err(Failure::refuse(
                        Code::Malformed,
                        "The query string has a parameter twice.",
                    ));
                }
            }
            _ => {
                return Err(Failure::refuse(
                    Code::Malformed,
                    "The query string has a parameter this endpoint does not take.",
                ));
            }
        }
    }

    let q_raw = q_val.ok_or_else(|| {
        Failure::refuse(Code::Malformed, "The q parameter is required.")
    })?;

    let q = percent_decode(q_raw);
    let q = q.trim();
    let char_len = q.chars().fold(0usize, |n, _| n.saturating_add(1));
    if char_len < store::MIN_QUERY_LEN {
        return Err(Failure::refuse(
            Code::QueryTooShort,
            format!(
                "The query must be at least {} characters.",
                store::MIN_QUERY_LEN
            ),
        ));
    }
    if char_len > store::MAX_QUERY_LEN {
        return Err(Failure::refuse(
            Code::Malformed,
            format!(
                "The query must be at most {} characters.",
                store::MAX_QUERY_LEN
            ),
        ));
    }

    let sort = parse_sort(sort_val)?;
    let limit = parse_search_limit(limit_val)?;

    let cursor = match cursor_val {
        Some(raw) => {
            Some(store::SearchCursor::decode(raw.as_bytes(), sort).ok_or_else(|| {
                Failure::refuse(
                    Code::InvalidCursor,
                    "The cursor is malformed or belongs to another sort.",
                )
            })?)
        }
        None => None,
    };

    let page = store::search(
        state.pool(),
        standing(&state)?,
        q,
        sort,
        cursor,
        limit,
    )
    .await?;

    Ok(Json(SearchPage {
        profiles: page.profiles.into_iter().map(profile_view).collect(),
        next_cursor: page.next.map(|c| c.encode()),
        rule: sort_rule(sort),
    }))
}

/// Percent-decodes a query parameter value.
fn percent_decode(input: &str) -> String {
    let mut out = Vec::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let (Some(high), Some(low)) = (hex_digit(bytes[i + 1]), hex_digit(bytes[i + 2])) {
                out.push((high << 4) | low);
                i += 3;
                continue;
            }
        }
        if bytes[i] == b'+' {
            out.push(b' ');
        } else {
            out.push(bytes[i]);
        }
        i += 1;
    }
    String::from_utf8(out).unwrap_or_default()
}

fn hex_digit(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

/// The text of a path parameter. A parameter that is not UTF-8 is the
/// client's input, so the route refuses it with `refuse`, as it refuses
/// any other text it cannot use. Any other rejection means the route is
/// mounted in a way the handler does not expect, which is a fault of the
/// server and answers 500.
fn path_text(param: PathParam, refuse: impl FnOnce() -> Failure) -> Result<String, Failure> {
    match param {
        Ok(Path(text)) => Ok(text),
        Err(PathRejection::FailedToDeserializePathParams(err))
            if matches!(err.kind(), ErrorKind::InvalidUtf8InPathParam { .. }) =>
        {
            Err(refuse())
        }
        Err(_) => Err(Failure::Internal("a path parameter could not be extracted")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_parameter_that_is_not_utf8_is_the_clients_fault() {
        use axum::extract::rejection::MissingPathParams;

        let refused = path_text(Ok(Path("quill".to_owned())), Failure::not_found);
        assert_eq!(refused.ok().as_deref(), Some("quill"));
        // A route mounted without its parameter is a fault of the server.
        let missing = PathRejection::MissingPathParams(MissingPathParams::default());
        let failure = path_text(Err(missing), Failure::not_found).err();
        assert!(matches!(failure, Some(Failure::Internal(_))), "{failure:?}");
    }

    async fn cache_of(response: Response) -> String {
        let response = public_cache(response).await;
        response.headers()[header::CACHE_CONTROL]
            .to_str()
            .unwrap_or_default()
            .to_owned()
    }

    #[tokio::test]
    async fn only_the_modules_own_refusals_are_public() {
        assert_eq!(
            cache_of(StatusCode::OK.into_response()).await,
            PROFILE_CACHE
        );
        assert_eq!(
            cache_of(Failure::not_found().into_response()).await,
            PUBLIC_CACHE
        );
        assert_eq!(
            cache_of(Failure::malformed_body().into_response()).await,
            PUBLIC_CACHE
        );
        // Errors that something other than the module built.
        for status in [StatusCode::BAD_REQUEST, StatusCode::NOT_FOUND] {
            assert_eq!(cache_of(status.into_response()).await, NO_STORE);
        }
        assert_eq!(
            cache_of(StatusCode::SERVICE_UNAVAILABLE.into_response()).await,
            NO_STORE
        );
    }
}
