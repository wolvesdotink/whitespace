//! The HTTP routes of the profiles module, mounted under `/profiles`.

use axum::extract::path::ErrorKind;
use axum::extract::rejection::PathRejection;
use axum::extract::{DefaultBodyLimit, Path, RawQuery, Request, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::{Next, from_fn, map_response};
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use serde::{Deserialize, Deserializer, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::text::{LINKS_RULE, parse_links};
use ws_core::{
    AccountStanding, AppState, LISTED_ACCOUNTS, LimitClass, Problem, ProfileField,
    READING_PASS_HEADER, Reader, SignedRequest, limited, listed_accounts, open_to_closed,
    shown_pictures,
};
use ws_protocol::AccountId;

use crate::env::Env;
use crate::error::{Code, Failure, Refused};
use crate::fields::{Bio, DisplayName, Field, FieldError, Handle, parse_legal_notice, parse_title};
use crate::store::{self, NewProfile, OwnProfile, Profile, Saved, lookup_failure};
use crate::text;

mod search;

pub use search::SearchPage;

/// The largest body the module reads: 256 KiB. The largest valid profile
/// is below 254 KiB as JSON when every character is written as a `\u`
/// escape, so every valid profile fits in any encoding without padding.
/// The server-wide limit of `ws-api` is larger, and this one applies first.
pub const BODY_LIMIT_BYTES: usize = 256 * 1024;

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
/// database, or that carried a reading pass.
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
        .routes(open_to_closed(limited(
            LimitClass::AccountRead,
            routes!(get_own),
        )))
        .layer(DefaultBodyLimit::max(BODY_LIMIT_BYTES))
        .layer(map_response(private_cache));
    let public = OpenApiRouter::default()
        .routes(limited(LimitClass::HandleLookup, routes!(by_handle)))
        .routes(limited(LimitClass::HandleLookup, routes!(by_account)))
        .routes(limited(LimitClass::HandleLookup, routes!(by_accounts)))
        .routes(limited(
            LimitClass::ProfileSearch,
            routes!(search::search_profiles),
        ))
        .layer(from_fn(public_cache));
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
///
/// What a reading pass opened is never kept, and `Vary` keeps a cache from
/// answering a request with a pass from what it kept for one without.
async fn public_cache(request: Request, next: Next) -> Response {
    let with_pass = request.headers().contains_key(READING_PASS_HEADER);
    let mut response = next.run(request).await;
    let value = if with_pass {
        NO_STORE
    } else {
        cache_control(&response)
    };
    let headers = response.headers_mut();
    headers.insert(header::CACHE_CONTROL, HeaderValue::from_static(value));
    headers.append(header::VARY, HeaderValue::from_static(READING_PASS_HEADER));
    response
}

fn cache_control(response: &Response) -> &'static str {
    let refused = response.extensions().get::<Refused>().is_some();
    match response.status() {
        StatusCode::OK => PROFILE_CACHE,
        StatusCode::BAD_REQUEST | StatusCode::NOT_FOUND if refused => PUBLIC_CACHE,
        _ => NO_STORE,
    }
}

// Request and response bodies.

/// A profile, as the caller wants it to be.
///
/// `PUT /profiles/me` changes the members it holds and keeps the others as
/// they are. A first profile needs a handle and a display name. Other
/// members are refused.
#[derive(Debug, Clone, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct ProfileInput {
    /// The handle, in any case. ASCII letters, digits, `_` and `.`, 3 to 30
    /// characters, starting and ending with a letter or digit, and no two
    /// full stops in a row. Stored in lowercase.
    #[serde(default, deserialize_with = "present")]
    #[schema(example = "quill.fern", nullable = false)]
    pub handle: Option<String>,
    /// The display name: 1 to 60 characters as a reader counts them
    /// (grapheme clusters), after trimming spaces, and at most 960 code
    /// points as sent. At least one letter, number or emoji. No control
    /// characters, no white space other than spaces, no bidirectional
    /// controls, and no invisible characters outside emoji sequences,
    /// variation sequences and the joiners some scripts need.
    #[serde(default, deserialize_with = "present")]
    #[schema(example = "Quill Fern", nullable = false)]
    pub display_name: Option<String>,
    /// The bio: at most 300 characters as a reader counts them, after
    /// trimming spaces and line breaks, with at most 5 line breaks, and at
    /// most 4,800 code points as sent, where a CR LF pair counts as one.
    /// CR LF and CR become LF. The characters follow the rules of
    /// the display name, except that line breaks are allowed and no letter
    /// is needed. Null, empty, or spaces and line breaks alone, means no
    /// bio.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<String>)]
    pub bio: Option<Option<String>>,
    /// The links: at most 5, each an https address of at most 200 characters
    /// with a host name and no user name or password. The hub stores the ASCII
    /// form of each and never asks for what it names. An empty list means no
    /// links.
    #[serde(default, deserialize_with = "present")]
    #[schema(example = json!(["https://example.org/"]), nullable = false)]
    pub links: Option<Vec<String>>,
    /// What the person says they are, such as their work, under the rules of
    /// `display_name`. The hub does not check whether it is true. Null, an
    /// empty title, or one of only spaces means no title.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<String>, example = "Baker")]
    pub title: Option<Option<String>>,
    /// The legal notice: who answers for what the person publishes and
    /// receives money for, and how to reach them. Plain text of at most 900
    /// characters and 15 line breaks. The hub does not ask for one and checks
    /// nothing of it. Null or empty means none.
    #[serde(default, deserialize_with = "present")]
    #[schema(value_type = Option<String>)]
    pub legal_notice: Option<Option<String>>,
}

/// Reads a member that is there, so that only a missing one is `None`.
fn present<'de, D: Deserializer<'de>, T: Deserialize<'de>>(from: D) -> Result<Option<T>, D::Error> {
    T::deserialize(from).map(Some)
}

/// A profile as anyone sees it.
///
/// It names no counts of any kind: counts are visible only to the account
/// they belong to, and no other module's data is part of a profile.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProfileView {
    /// The account, 32 lowercase hex digits.
    #[schema(example = "8f14e45fceea167a5a36dedd4bea2543")]
    pub account: String,
    /// The handle, in lowercase.
    #[schema(example = "quill.fern")]
    pub handle: String,
    /// The display name, in NFC, or the handle once a moderation decision
    /// removed the display name. It may be in a right-to-left script and
    /// holds no bidirectional control characters. Isolate it when you
    /// show it inside other text, for example with `<bdi>` in HTML or
    /// with U+2068 before it and U+2069 after it in plain text.
    pub display_name: String,
    /// The bio, in NFC with LF line breaks, or null. Isolate it like the
    /// display name when you show it inside other text. In plain text,
    /// wrap each LF-delimited line of a bio separately with U+2068 before
    /// the line and U+2069 after it.
    pub bio: Option<String>,
    /// The links, in the order of their owner. Absent when there are none.
    /// Show each address itself, so that a reader knows where it leads.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<String>,
    /// What the person says they are. Absent when they say nothing. Nobody
    /// checked it, so show it as the person's own word, also beside a member
    /// on the page of an organisation, and isolate it as a display name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The legal notice as the person wrote it, in NFC with LF line breaks.
    /// Nobody checked it. Absent when there is none, and in a search, which
    /// would otherwise list the addresses of many people at once.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legal_notice: Option<String>,
    /// The content id of the picture, whose bytes are at
    /// `GET /media/pictures/{account}/{picture}`. Absent without one, and
    /// while a decision removes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub picture: Option<String>,
    /// When the profile was created, in seconds since the Unix epoch.
    pub created_at: u64,
}

/// The profiles of the accounts that a request named. Each account is in one of
/// the three lists.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProfilesView {
    /// The profiles, in no particular order.
    pub profiles: Vec<ProfileView>,
    /// The accounts without a profile to show, for which
    /// `GET /profiles/by-account/{account}` answers `profile_not_found`.
    pub not_found: Vec<String>,
    /// The accounts that show their profile only to people who are signed in,
    /// for which it answers `sign_in_required`.
    pub sign_in_required: Vec<String>,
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

/// A field of the caller's profile that a moderation decision removed.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RemovedFieldView {
    /// The field.
    pub field: ProfileField,
    /// The case of the decision, 32 lowercase hex digits.
    pub case_id: String,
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
    /// The links, in the order of their owner. Absent when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub links: Vec<String>,
    /// What the person says they are. Absent when they say nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// The legal notice. Absent when there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub legal_notice: Option<String>,
    /// The content id of the picture, whose bytes are at
    /// `GET /media/pictures/{account}/{picture}`. Absent without one, and
    /// while a decision removes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[schema(nullable = false)]
    pub picture: Option<String>,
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
    /// The fields whose value a moderation decision removed, in the order
    /// `handle`, `display_name`, `bio`, `goal`, `links`, `title`, `legal_notice`, `picture`.
    /// Only this account reads such a value, and with a removed handle the whole profile. Another
    /// value saved in its place is shown at once. The words of a goal are no
    /// member here: `/payments/goal` answers and replaces them. A removed
    /// picture is no longer answered to anybody. Another one takes its place at
    /// `PUT /media/pictures/{account}`.
    pub removed_fields: Vec<RemovedFieldView>,
}

fn profile_view(profile: Profile, picture: Option<String>) -> ProfileView {
    ProfileView {
        picture,
        account: text::hex(profile.account.as_bytes()),
        links: profile.links(),
        title: profile.title,
        legal_notice: profile.legal_notice,
        handle: profile.handle,
        display_name: profile.display_name,
        bio: profile.bio,
        created_at: profile.created_at,
    }
}

/// `profiles` as a read answers them, with their pictures.
async fn with_pictures(
    state: &AppState,
    profiles: Vec<Profile>,
) -> Result<Vec<ProfileView>, Failure> {
    if profiles.is_empty() {
        return Ok(Vec::new());
    }
    let accounts: Vec<_> = profiles.iter().map(|profile| profile.account).collect();
    let mut conn = state.pool().acquire().await?;
    let pictures = shown_pictures(state, &mut conn, &accounts).await;
    let mut pictures = pictures.map_err(lookup_failure)?;
    let view = |profile: Profile| {
        let picture = pictures.remove(&profile.account);
        profile_view(profile, picture)
    };
    Ok(profiles.into_iter().map(view).collect())
}

/// The answer to a read of one profile, if there is one.
async fn shown(state: &AppState, profile: Option<Profile>) -> Result<Json<ProfileView>, Failure> {
    let mut shown = with_pictures(state, profile.into_iter().collect()).await?;
    shown.pop().map(Json).ok_or_else(Failure::not_found)
}

async fn own_view(state: &AppState, own: OwnProfile) -> Result<OwnProfileView, Failure> {
    let OwnProfile {
        profile,
        next_handle_change_at,
        held,
        mut removed,
    } = own;
    let mut picture = None;
    if let Some(pictures) = state.page_pictures() {
        let mut conn = state.pool().acquire().await?;
        let of_page = pictures.held(&mut conn, &[profile.account]).await;
        for of_page in of_page.map_err(lookup_failure)? {
            match of_page.removed_by {
                // `GET /moderation/held` tells of one that waits for a decision.
                Some(case_id) => {
                    let told = match state.content_cases() {
                        Some(cases) => cases.told(&mut conn, case_id).await,
                        None => Ok(true),
                    };
                    if told.map_err(lookup_failure)? {
                        removed.push((ProfileField::Picture, case_id.to_vec()));
                    }
                }
                None => picture = Some(of_page.picture.to_text()),
            }
        }
    }
    Ok(OwnProfileView {
        picture,
        account: text::hex(profile.account.as_bytes()),
        links: profile.links(),
        title: profile.title,
        legal_notice: profile.legal_notice,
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
        removed_fields: removed
            .into_iter()
            .map(|(field, case_id)| RemovedFieldView {
                field,
                case_id: text::hex(&case_id),
            })
            .collect(),
    })
}

fn field_refusal(error: FieldError) -> Failure {
    Failure::refuse(error.code(), error.detail()).at(error.field().pointer())
}

/// Parses and checks a profile body. The first field that breaks a rule,
/// in the order handle, display name, bio, links, title, legal notice, decides
/// the refusal.
fn new_profile(body: &[u8]) -> Result<NewProfile, Failure> {
    let input: ProfileInput =
        serde_json::from_slice(body).map_err(|_| Failure::malformed_body())?;
    let handle = input.handle.as_deref().map(Handle::parse);
    let display_name = input.display_name.as_deref().map(DisplayName::parse);
    let bio = input
        .bio
        .map(|bio| bio.as_deref().map_or(Ok(None), Bio::parse));
    let links = input.links.map(|links| {
        let refused = Failure::refuse(Code::InvalidFormat, LINKS_RULE);
        parse_links(&links).ok_or_else(|| refused.at(Field::Links.pointer()))
    });
    let title = input
        .title
        .map(|title| title.as_deref().map_or(Ok(None), parse_title));
    let legal_notice = input
        .legal_notice
        .map(|notice| notice.as_deref().map_or(Ok(None), parse_legal_notice));
    Ok(NewProfile {
        handle: handle.transpose().map_err(field_refusal)?,
        display_name: display_name.transpose().map_err(field_refusal)?,
        bio: bio.transpose().map_err(field_refusal)?,
        links: links.transpose()?,
        title: title.transpose().map_err(field_refusal)?,
        legal_notice: legal_notice.transpose().map_err(field_refusal)?,
    })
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

/// Create or change your profile.
///
/// The account is the one that signed the request, never one named in the
/// body or the path. The first call creates the profile and answers 201,
/// later calls change the members they hold and answer 200. A call that
/// changes nothing answers 200 and records nothing.
///
/// A handle other than the current one is a handle change. The old handle
/// is then held for this account for 30 days: nobody else can take it, and
/// this account can take it back. After a change, the next one is possible
/// after 14 days. The first handle of an account is not a change.
///
/// A value that a moderation decision removed is refused when a call holds
/// it, also while the profile still has it, and any other is shown at once.
/// Leave the member out to change another one. A removed handle can change
/// however recent the last change is.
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
        (status = 200, description = "The profile was changed.", body = OwnProfileView),
        (
            status = 400,
            description = "`malformed`: the body is not JSON with the members of \
                           ProfileInput alone, or a first profile lacks its handle or \
                           display name. Or the signature header does not parse.",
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
                           ago, and `Retry-After` says when it can change again. \
                           `handle_removed`: a moderation decision removed the caller's \
                           profile with this handle. `value_removed`: a moderation \
                           decision removed this display name, bio, title or legal notice, or these links, \
                           from the caller's profile. The `pointer` member names the \
                           field: `/handle`, `/display_name`, `/bio`, `/links`, `/title` or `/legal_notice`.",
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
                           `too_long`, `invalid_characters`, `check_mark`, `invalid_format`, \
                           `too_many_line_breaks`, `cluster_too_long` or `handle_reserved`. \
                           `pointer` names the field: `/handle`, `/display_name`, `/bio`, \
                           `/links`, `/title` or `/legal_notice`.",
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
    let (standing, cases) = (standing(&state)?, state.content_cases());
    let (saved, own) =
        store::put(state.pool(), standing, cases, &account, &new, &shared.env).await?;
    let view = own_view(&state, own).await?;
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
/// when the handle can change again, the handles held for the account, and
/// the fields a moderation decision removed, each with its case. What a
/// decision removed of which nobody may tell the account yet reads as for
/// everybody: not at all.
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
    let (standing, cases) = (standing(&state)?, state.content_cases());
    let own = store::own(state.pool(), standing, cases, &account, &shared.env)
        .await?
        .ok_or_else(Failure::not_found)?;
    Ok(Json(own_view(&state, own).await?))
}

/// Delete your profile.
///
/// The handle is then held for this account for 30 days, as after a
/// handle change. A new profile of this account may take it back. Creating
/// a profile again is a handle change, so the 14 days between changes
/// apply. A handle that a moderation decision removed stays removed.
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
    if store::delete(&state, standing(&state)?, &account, &shared.env).await? {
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
    security((), ("whitespace_reading_pass" = [])),
    responses(
        (
            status = 200,
            description = "The profile.",
            body = ProfileView,
            headers(
                ("Cache-Control" = String, description = "`public, no-cache`, or `no-store` with a reading pass"),
                ("Vary" = String, description = "`whitespace-reading-pass`"),
            ),
        ),
        (status = 401, description = ws_core::SIGN_IN_REQUIRED, body = Problem, content_type = "application/problem+json"),
        (
            status = 404,
            description = "`profile_not_found`: no profile has this handle.",
            body = Problem,
            content_type = "application/problem+json",
            headers(
                ("Cache-Control" = String, description = "`public, max-age=60`, or `no-store` with a reading pass"),
                ("Vary" = String, description = "`whitespace-reading-pass`"),
            ),
        ),
    ),
)]
async fn by_handle(
    State(state): State<AppState>,
    reader: Reader,
    handle: PathParam,
) -> Result<Json<ProfileView>, Failure> {
    let handle = path_text(handle, Failure::not_found)?;
    let Ok(handle) = Handle::parse(&handle) else {
        return Err(Failure::not_found());
    };
    let profile = store::by_handle(state.pool(), standing(&state)?, &reader, &handle).await?;
    shown(&state, profile).await
}

/// Read a profile by account.
///
/// Public, no signature.
#[utoipa::path(
    get,
    path = "/by-account/{account}",
    tag = "profiles",
    params(("account" = String, Path, description = "The account id, 32 lowercase hex digits.")),
    security((), ("whitespace_reading_pass" = [])),
    responses(
        (
            status = 200,
            description = "The profile.",
            body = ProfileView,
            headers(
                ("Cache-Control" = String, description = "`public, no-cache`, or `no-store` with a reading pass"),
                ("Vary" = String, description = "`whitespace-reading-pass`"),
            ),
        ),
        (
            status = 400,
            description = "`malformed`: the account id is not 32 lowercase hex digits.",
            body = Problem,
            content_type = "application/problem+json",
            headers(
                ("Cache-Control" = String, description = "`public, max-age=60`, or `no-store` with a reading pass"),
                ("Vary" = String, description = "`whitespace-reading-pass`"),
            ),
        ),
        (status = 401, description = ws_core::SIGN_IN_REQUIRED, body = Problem, content_type = "application/problem+json"),
        (
            status = 404,
            description = "`profile_not_found`: the account has no profile.",
            body = Problem,
            content_type = "application/problem+json",
            headers(
                ("Cache-Control" = String, description = "`public, max-age=60`, or `no-store` with a reading pass"),
                ("Vary" = String, description = "`whitespace-reading-pass`"),
            ),
        ),
    ),
)]
async fn by_account(
    State(state): State<AppState>,
    reader: Reader,
    account: PathParam,
) -> Result<Json<ProfileView>, Failure> {
    let refused = || Failure::refuse(Code::Malformed, "An account id is 32 lowercase hex digits.");
    let account = path_text(account, refused)?;
    let account = text::parse_account(&account).ok_or_else(refused)?;
    let profile = store::by_account(state.pool(), standing(&state)?, &reader, &account).await?;
    shown(&state, profile).await
}

/// Read the profiles of several accounts.
///
/// Public, no signature. For the authors of a page: each account gets what
/// `GET /profiles/by-account/{account}` answers the same reader. The rate
/// limit counts the request as one for each account.
#[utoipa::path(
    get,
    path = "/by-account",
    tag = "profiles",
    params(("account" = Vec<String>, Query, description = LISTED_ACCOUNTS, min_items = 1, max_items = 32)),
    security((), ("whitespace_reading_pass" = [])),
    responses(
        (
            status = 200,
            description = "What each account shows this reader.",
            body = ProfilesView,
            headers(
                ("Cache-Control" = String, description = "`public, no-cache`, or `no-store` with a reading pass"),
                ("Vary" = String, description = "`whitespace-reading-pass`"),
            ),
        ),
        (
            status = 400,
            description = "`malformed`: the query is not a list of 1 to 32 different account ids.",
            body = Problem,
            content_type = "application/problem+json",
            headers(
                ("Cache-Control" = String, description = "`public, max-age=60`, or `no-store` with a reading pass"),
                ("Vary" = String, description = "`whitespace-reading-pass`"),
            ),
        ),
        (status = 401, description = ws_core::READING_PASS_REFUSED, body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn by_accounts(
    State(state): State<AppState>,
    reader: Reader,
    query: RawQuery,
) -> Result<Json<ProfilesView>, Failure> {
    let mut left = listed_accounts(query.0.as_deref())
        .ok_or_else(|| Failure::refuse(Code::Malformed, LISTED_ACCOUNTS))?;
    let found = store::by_accounts(state.pool(), standing(&state)?, &reader, &left).await?;
    left.retain(|account| {
        let is_shown = found.shown.iter().any(|one| one.account == *account);
        !is_shown && !found.closed.contains(account)
    });
    let ids = |accounts: &[AccountId]| accounts.iter().map(|id| text::hex(id.as_bytes())).collect();
    Ok(Json(ProfilesView {
        not_found: ids(&left),
        sign_in_required: ids(&found.closed),
        profiles: with_pictures(&state, found.shown).await?,
    }))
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

    #[test]
    fn only_the_modules_own_refusals_are_public() {
        assert_eq!(
            cache_control(&StatusCode::OK.into_response()),
            PROFILE_CACHE
        );
        assert_eq!(
            cache_control(&Failure::not_found().into_response()),
            PUBLIC_CACHE
        );
        assert_eq!(
            cache_control(&Failure::malformed_body().into_response()),
            PUBLIC_CACHE
        );
        // Errors that something other than the module built.
        for status in [StatusCode::BAD_REQUEST, StatusCode::NOT_FOUND] {
            assert_eq!(cache_control(&status.into_response()), NO_STORE);
        }
        assert_eq!(
            cache_control(&StatusCode::SERVICE_UNAVAILABLE.into_response()),
            NO_STORE
        );
    }
}
