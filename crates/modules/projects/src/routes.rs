//! The HTTP routes of the projects module, mounted under `/projects`.
//!
//! Every route is signed. A member reads a project it belongs to;
//! anyone else gets 404, the same as for an id that does not exist.

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{DefaultBodyLimit, Path, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::map_response;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{AccountStanding, AppState, BlockCheck, LimitClass, Problem, SignedRequest, limited};
use ws_protocol::AccountId;

use crate::error::{Code, Failure};
use crate::invitations;
use crate::store;
use crate::text;

/// The largest body a route that takes one reads. The create route sets it: a JSON object with a name
/// (up to 60 * 16 * 4 bytes), a description (up to 300 * 16 * 4 bytes)
/// and a creation key (32 hex digits). With the keys and punctuation,
/// 24,000 bytes is well above any valid request.
pub const CREATE_BODY_LIMIT: usize = 24_000;

/// `Cache-Control` of every answer of the module.
pub const NO_STORE: &str = "no-store";

/// How many entries a page holds when the request names no `limit`.
pub const DEFAULT_PAGE_LIMIT: u32 = 50;

/// How many entries a page holds at most.
pub const MAX_PAGE_LIMIT: u32 = 100;

/// The largest body the other routes accept: none. A body of one byte
/// or more gets 413 before the signature is checked.
pub const READ_BODY_LIMIT: usize = 0;

/// The routes.
pub(crate) fn router() -> OpenApiRouter<AppState> {
    let with_body = OpenApiRouter::default()
        .routes(limited(LimitClass::ProjectWrite, routes!(create_project)))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(invite_to_project),
        ))
        .layer(DefaultBodyLimit::max(CREATE_BODY_LIMIT));
    let without_body = OpenApiRouter::default()
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(accept_project_invitation),
        ))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(remove_project_invitation),
        ))
        .routes(limited(LimitClass::AccountRead, routes!(get_project)))
        .routes(limited(LimitClass::AccountRead, routes!(list_my_projects)))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(list_my_project_invitations),
        ))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(list_project_invitations),
        ))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(list_project_members),
        ))
        .layer(DefaultBodyLimit::max(READ_BODY_LIMIT));
    with_body.merge(without_body).layer(map_response(no_store))
}

/// The account standing of the app.
fn standing(state: &AppState) -> Result<&dyn AccountStanding, Failure> {
    state
        .account_standing()
        .ok_or(Failure::Internal("the app has no account standing"))
}

/// The block check of the app.
fn block_check(state: &AppState) -> Result<&dyn BlockCheck, Failure> {
    state
        .block_check()
        .ok_or(Failure::Internal("the app has no block check"))
}

async fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static(NO_STORE));
    response
}

// Request and response bodies.

/// The body of `POST /projects`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CreateProjectInput {
    /// The name: 1 to 60 grapheme clusters, at least one letter, number
    /// or emoji, same character rules as a display name.
    pub name: String,
    /// The description: 0 to 300 grapheme clusters, at most 5 line
    /// breaks, same character rules as a bio.
    #[serde(default)]
    pub description: String,
    /// 32 lowercase hex digits the client drew at random. A retry with
    /// the same key returns the existing project.
    pub creation_key: String,
}

/// One project as a member sees it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProjectViewResponse {
    /// The id, 32 lowercase hex digits.
    #[schema(example = "8f14e45fceea167a5a36dedd4bea2543")]
    pub id: String,
    /// The name.
    pub name: String,
    /// The description.
    pub description: String,
    /// Seconds since the Unix epoch.
    pub created_at: i64,
    /// Whether the project is private.
    pub is_private: bool,
    /// The caller's role: `owner`, `admin` or `contributor`.
    pub role: String,
}

/// One project in a list.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProjectEntry {
    /// The id, 32 lowercase hex digits.
    #[schema(example = "8f14e45fceea167a5a36dedd4bea2543")]
    pub id: String,
    /// The name.
    pub name: String,
    /// The caller's role.
    pub role: String,
}

/// One page of the caller's projects.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProjectPage {
    /// The projects of this page, newest membership first.
    pub projects: Vec<ProjectEntry>,
    /// The cursor of the next page, or null on the last page.
    pub next_cursor: Option<String>,
}

/// The body of `POST /projects/{id}/invitations`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct ProjectInviteInput {
    /// The account to invite, 32 lowercase hex digits.
    pub account: String,
    /// The role: `contributor` or `admin`.
    pub role: String,
}

/// One open invitation as the invited person sees it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProjectInvitationView {
    /// The invitation, 32 lowercase hex digits.
    pub id: String,
    /// The project, 32 lowercase hex digits.
    pub project: String,
    /// The project's name.
    pub name: String,
    /// The offered role.
    pub role: String,
    /// Who invited, or null when the hub deleted that account.
    pub invited_by: Option<String>,
    /// Seconds since the Unix epoch.
    pub invited_at: i64,
}

/// One page of the caller's own open invitations.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProjectOwnInvitationPage {
    /// The invitations of this page, newest first.
    pub invitations: Vec<ProjectInvitationView>,
    /// The cursor of the next page, or null on the last page.
    pub next_cursor: Option<String>,
}

/// One open invitation as the owner and the admins see it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProjectInvitationEntry {
    /// The invitation, 32 lowercase hex digits.
    pub id: String,
    /// The invited account, 32 lowercase hex digits.
    pub account: String,
    /// The offered role.
    pub role: String,
    /// Who invited, or null when the hub deleted that account.
    pub invited_by: Option<String>,
    /// Seconds since the Unix epoch.
    pub invited_at: i64,
}

/// One page of a project's open invitations.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProjectInvitationPage {
    /// The invitations of this page, newest first.
    pub invitations: Vec<ProjectInvitationEntry>,
    /// The cursor of the next page, or null on the last page.
    pub next_cursor: Option<String>,
}

/// The membership of a person who accepted an invitation.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProjectAcceptView {
    /// The project, 32 lowercase hex digits.
    pub project: String,
    /// The project's name.
    pub name: String,
    /// The caller's role.
    pub role: String,
    /// When the caller joined, in seconds since the Unix epoch.
    pub joined_at: i64,
}

/// One member of a project.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProjectMemberEntry {
    /// The account, 32 lowercase hex digits.
    pub account: String,
    /// The role.
    pub role: String,
    /// When the person joined, in seconds since the Unix epoch.
    pub joined_at: i64,
}

/// One page of a project's members.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ProjectMemberPage {
    /// The members of this page, newest first.
    pub members: Vec<ProjectMemberEntry>,
    /// The cursor of the next page, or null on the last page.
    pub next_cursor: Option<String>,
}

fn invitation_view(inv: &invitations::Invitation) -> ProjectInvitationView {
    ProjectInvitationView {
        id: text::hex(&inv.id),
        project: text::hex(&inv.project),
        name: inv.project_name.clone(),
        role: store::role_name(inv.role).to_owned(),
        invited_by: inv.invited_by.map(|by| text::hex(&by)),
        invited_at: inv.created_at.unix_timestamp(),
    }
}

// Parsing.

fn malformed(detail: &'static str) -> Failure {
    Failure::refuse(Code::Malformed, detail)
}

/// The project id parameter of a path.
type ProjPath = Result<Path<String>, PathRejection>;

/// The project id of a path: exactly 32 lowercase hex digits.
fn path_project_id(path: ProjPath) -> Result<[u8; 16], Failure> {
    let refused = || malformed("A project id is 32 lowercase hex digits.");
    let Ok(Path(id_text)) = path else {
        return Err(refused());
    };
    text::parse_hex::<16>(id_text.as_bytes()).ok_or_else(refused)
}

/// The project id and the invitation id parameters of a path.
type TwoPath = Result<Path<(String, String)>, PathRejection>;

fn path_two_ids(path: TwoPath) -> Result<([u8; 16], [u8; 16]), Failure> {
    let refused = || malformed("An id is 32 lowercase hex digits.");
    let Ok(Path((project, invitation))) = path else {
        return Err(refused());
    };
    text::parse_hex(project.as_bytes())
        .zip(text::parse_hex(invitation.as_bytes()))
        .ok_or_else(refused)
}

/// The query of a request, checked to have no name but `allowed`.
fn query<'a, const N: usize>(
    signed: &'a SignedRequest,
    allowed: [&'static [u8]; N],
) -> Result<[Option<&'a [u8]>; N], Failure> {
    let pairs = signed.query_pairs();
    let refused =
        || malformed("The query has a parameter this endpoint does not take, or one twice.");
    if pairs.len() > N {
        return Err(refused());
    }
    let mut values = [None; N];
    for (name, value) in pairs {
        let index = allowed
            .iter()
            .position(|allowed| allowed == name)
            .ok_or_else(refused)?;
        if values
            .get_mut(index)
            .and_then(|slot| slot.replace(value.as_slice()))
            .is_some()
        {
            return Err(refused());
        }
    }
    Ok(values)
}

/// A page limit: a whole number from 1 to 100 in decimal digits.
fn page_limit(value: Option<&[u8]>) -> Result<u32, Failure> {
    let Some(value) = value else {
        return Ok(DEFAULT_PAGE_LIMIT);
    };
    let refused = || Failure::refuse(Code::InvalidLimit, "limit is a whole number from 1 to 100.");
    if value.is_empty() || value.len() > 3 || !value.iter().all(u8::is_ascii_digit) {
        return Err(refused());
    }
    let limit = value.iter().fold(0u32, |limit, digit| {
        limit
            .saturating_mul(10)
            .saturating_add(u32::from(digit.saturating_sub(b'0')))
    });
    if (1..=MAX_PAGE_LIMIT).contains(&limit) {
        Ok(limit)
    } else {
        Err(refused())
    }
}

/// An opaque cursor from the previous page.
fn decode_cursor(
    prefix: char,
    value: Option<&[u8]>,
) -> Result<Option<invitations::Position>, Failure> {
    let Some(value) = value else {
        return Ok(None);
    };
    store::decode_cursor(prefix, value)
        .map(Some)
        .ok_or_else(|| Failure::refuse(Code::InvalidCursor, "cursor is malformed."))
}

/// The position and the page size of a request for a page of the list whose
/// cursors start with `prefix`.
fn page_query(
    signed: &SignedRequest,
    prefix: char,
) -> Result<(Option<invitations::Position>, usize), Failure> {
    let [cursor, limit] = query(signed, [b"cursor", b"limit"])?;
    let limit = usize::try_from(page_limit(limit)?).unwrap_or(usize::MAX);
    Ok((decode_cursor(prefix, cursor)?, limit))
}

/// A request that takes no query.
fn no_query(signed: &SignedRequest) -> Result<(), Failure> {
    query(signed, []).map(|[]| ())
}

// Handlers.

/// Create a project.
///
/// The caller creates a project with a name and a description, and
/// becomes its owner. A retry with the same `creation_key` returns the
/// existing project and compares nothing of the body: the answer
/// shows the stored name, so it claims nothing false. An account creates
/// no project while it owns 25 or more.
#[utoipa::path(
    post,
    path = "",
    tag = "projects",
    request_body = CreateProjectInput,
    security(("whitespace_signature" = [])),
    responses(
        (
            status = 201,
            description = "The project was created. The caller is its owner.",
            body = ProjectViewResponse,
            headers(("Location" = String, description = "The path of this project.")),
        ),
        (
            status = 200,
            description = "The creation key was used before. The existing project.",
            body = ProjectViewResponse,
        ),
        (
            status = 400,
            description = "`malformed`: the body does not parse, the creation key is \
                           not 32 lowercase hex digits, or the request has a query. \
                           `name_too_short`, `name_too_long`, `name_bad_characters`: \
                           the name is invalid. \
                           `description_too_long`, `description_bad_characters`, \
                           `too_many_line_breaks`: the description is invalid.",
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
            description = "`project_limit_reached`: the caller already owns 25 or \
                           more projects.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted this account.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The body is too large.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn create_project(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    no_query(&signed)?;
    let input: CreateProjectInput = serde_json::from_slice(signed.body()).map_err(|_| {
        malformed("The body is not a valid JSON object with name, description and creation_key.")
    })?;
    let name = text::ValidName::parse(&input.name)?;
    let description = text::ValidDescription::parse(&input.description)?;
    let client_key: [u8; 16] =
        text::parse_hex::<16>(input.creation_key.as_bytes()).ok_or_else(|| {
            malformed("creation_key is 32 lowercase hex digits the client drew at random.")
        })?;
    let caller = signed.caller().account();

    let created = store::create(
        state.pool(),
        standing(&state)?,
        &caller,
        &client_key,
        &name.0,
        &description.0,
    )
    .await?;

    let view = ProjectViewResponse {
        id: text::hex(&created.id),
        name: created.name,
        description: created.description,
        created_at: created.created_at,
        is_private: created.is_private,
        role: store::role_name(created.role).to_owned(),
    };
    if created.new {
        let location = HeaderValue::from_str(&format!("/projects/{}", view.id))
            .map_err(|_| Failure::Internal("a project id is not a header value"))?;
        Ok((
            StatusCode::CREATED,
            [(header::LOCATION, location)],
            Json(view),
        )
            .into_response())
    } else {
        Ok((StatusCode::OK, Json(view)).into_response())
    }
}

/// Read one project.
///
/// Returns the project if the caller is a member. For anyone else,
/// and for an id that does not exist, the same 404 with the same body
/// and headers, so the route tells nobody whether a project exists.
#[utoipa::path(
    get,
    path = "/{id}",
    tag = "projects",
    params(("id" = String, Path, description = "The project, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The project, as the caller's membership sees it.", body = ProjectViewResponse),
        (
            status = 400,
            description = "`malformed`: the id is not 32 lowercase hex digits, \
                           or the request has a query.",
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
            description = "`not_found`: the project does not exist, or the caller \
                           is not a member.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted this account.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The request has a body.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn get_project(
    State(state): State<AppState>,
    proj_id: ProjPath,
    signed: SignedRequest,
) -> Result<Json<ProjectViewResponse>, Failure> {
    let proj_id = path_project_id(proj_id)?;
    no_query(&signed)?;
    let caller = signed.caller().account();
    let view = store::get(state.pool(), standing(&state)?, &caller, &proj_id).await?;
    let Some(view) = view else {
        return Err(invitations::not_a_member());
    };
    Ok(Json(ProjectViewResponse {
        id: text::hex(&view.id),
        name: view.name,
        description: view.description,
        created_at: view.created_at.unix_timestamp(),
        is_private: view.is_private,
        role: store::role_name(view.role).to_owned(),
    }))
}

/// Your projects.
///
/// The projects the caller is a member of, newest membership first,
/// in pages.
#[utoipa::path(
    get,
    path = "",
    tag = "projects",
    params(
        ("cursor" = Option<String>, Query, description = "A position, as the `next_cursor` of the page before gives it. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many entries a page holds at most: 1 to 100, by default 50.", minimum = 1, maximum = 100),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page of the caller's projects, newest membership first.", body = ProjectPage),
        (
            status = 400,
            description = "`invalid_cursor`: the cursor is malformed. \
                           `invalid_limit`: the limit is not a whole number from 1 to 100. \
                           `malformed`: the query has another parameter, or one twice.",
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
            status = 410,
            description = "`account_deleted`: the hub deleted this account.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 413,
            description = "The request has a body.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn list_my_projects(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<ProjectPage>, Failure> {
    let [cursor, limit] = query(&signed, [b"cursor", b"limit"])?;
    let limit = page_limit(limit)?;
    let before = decode_cursor(store::CURSOR_PROJECTS, cursor)?;
    let caller = signed.caller().account();
    let page = store::list(state.pool(), standing(&state)?, &caller, before, limit).await?;
    Ok(Json(ProjectPage {
        projects: page
            .memberships
            .iter()
            .map(|m| ProjectEntry {
                id: text::hex(&m.project_id),
                name: m.name.clone(),
                role: store::role_name(m.role).to_owned(),
            })
            .collect(),
        next_cursor: page.next,
    }))
}

/// Invite a person to the project.
///
/// The owner or an admin invites an account as `contributor` or `admin`.
/// While an invitation for the account is open, a repeat returns it
/// unchanged. An account that does not exist, a deleted one, the caller and
/// an account with a block between it and the caller get the same refusal.
#[utoipa::path(
    post,
    path = "/{id}/invitations",
    tag = "projects",
    params(("id" = String, Path, description = "The project, 32 lowercase hex digits.")),
    request_body = ProjectInviteInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The person is invited.", body = ProjectInvitationView,
         headers(("Location" = String, description = "The path of the invitation."))),
        (status = 200, description = "The invitation that is already open.", body = ProjectInvitationView),
        (status = 400, description = "`malformed`: the id or the body does not parse, or the request has a query.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`: the caller is a contributor.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`: the project does not exist, or the caller is not a member.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`already_a_member`, or `invitation_limit_reached`: the project has 100 open invitations.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted this account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`invalid_role`: the role is not `contributor` or `admin`. `cannot_invite_account`: this account cannot be invited.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn invite_to_project(
    State(state): State<AppState>,
    path: ProjPath,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    let project = path_project_id(path)?;
    no_query(&signed)?;
    let input: ProjectInviteInput = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body is not a valid JSON object with account and role."))?;
    let target = text::parse_hex::<16>(input.account.as_bytes())
        .map(AccountId::from_bytes)
        .ok_or_else(|| malformed("account is 32 lowercase hex digits."))?;
    let role = store::parse_role(&input.role)
        .ok_or_else(|| Failure::refuse(Code::InvalidRole, "role is contributor or admin."))?;
    let (invitation, new) = invitations::invite(
        state.pool(),
        standing(&state)?,
        block_check(&state)?,
        &signed.caller().account(),
        &project,
        &target,
        role,
    )
    .await?;
    let view = invitation_view(&invitation);
    if !new {
        return Ok(Json(view).into_response());
    }
    let location = format!("/projects/{}/invitations/{}", view.project, view.id);
    let location = HeaderValue::from_str(&location)
        .map_err(|_| Failure::Internal("an invitation id is not a header value"))?;
    Ok((
        StatusCode::CREATED,
        [(header::LOCATION, location)],
        Json(view),
    )
        .into_response())
}

/// Accept an invitation.
///
/// The caller becomes a member with the offered role. A repeat answers
/// with the membership.
#[utoipa::path(
    post,
    path = "/{id}/invitations/{invitation_id}/accept",
    tag = "projects",
    params(
        ("id" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("invitation_id" = String, Path, description = "The invitation, 32 lowercase hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The caller is a member.", body = ProjectAcceptView),
        (status = 400, description = "`malformed`: an id does not parse, or the request has a query.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`invitation_not_found`: no open invitation with this id for the caller.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted this account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn accept_project_invitation(
    State(state): State<AppState>,
    path: TwoPath,
    signed: SignedRequest,
) -> Result<Json<ProjectAcceptView>, Failure> {
    let (project, invitation) = path_two_ids(path)?;
    no_query(&signed)?;
    let accepted = invitations::accept(
        state.pool(),
        standing(&state)?,
        block_check(&state)?,
        &signed.caller().account(),
        &project,
        &invitation,
    )
    .await?;
    Ok(Json(ProjectAcceptView {
        project: text::hex(&project),
        name: accepted.project_name,
        role: store::role_name(accepted.role).to_owned(),
        joined_at: accepted.joined_at.unix_timestamp(),
    }))
}

/// Decline or withdraw an invitation.
///
/// The invited person declines, or the owner or an admin withdraws. A
/// caller who is not a member gets 204 whatever exists, and so does a
/// repeat.
#[utoipa::path(
    delete,
    path = "/{id}/invitations/{invitation_id}",
    tag = "projects",
    params(
        ("id" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("invitation_id" = String, Path, description = "The invitation, 32 lowercase hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The caller has no such invitation to answer or withdraw any more."),
        (status = 400, description = "`malformed`: an id does not parse, or the request has a query.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`: the caller is a contributor.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted this account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn remove_project_invitation(
    State(state): State<AppState>,
    path: TwoPath,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let (project, invitation) = path_two_ids(path)?;
    no_query(&signed)?;
    invitations::remove(
        state.pool(),
        standing(&state)?,
        &signed.caller().account(),
        &project,
        &invitation,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Your open project invitations.
///
/// Newest first, in pages. Leaves out an invitation when a block stands
/// between the caller and its inviter, so a page can hold fewer than
/// `limit` entries, or none, and still have a next one.
#[utoipa::path(
    get,
    path = "/invitations",
    tag = "projects",
    params(
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many entries a page holds at most, by default 50.", minimum = 1, maximum = 100),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page of the caller's open invitations.", body = ProjectOwnInvitationPage),
        (status = 400, description = "`invalid_cursor`, `invalid_limit`, or `malformed`: the query has another parameter, or one twice.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted this account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn list_my_project_invitations(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<ProjectOwnInvitationPage>, Failure> {
    let (after, limit) = page_query(&signed, invitations::CURSOR_MINE)?;
    let page = invitations::mine(
        state.pool(),
        standing(&state)?,
        block_check(&state)?,
        &signed.caller().account(),
        after,
        limit,
    )
    .await?;
    Ok(Json(ProjectOwnInvitationPage {
        invitations: page.items.iter().map(invitation_view).collect(),
        next_cursor: page.next,
    }))
}

/// The open invitations of a project.
///
/// For the owner and the admins, newest first, in pages.
#[utoipa::path(
    get,
    path = "/{id}/invitations",
    tag = "projects",
    params(
        ("id" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many entries a page holds at most, by default 50.", minimum = 1, maximum = 100),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page of the project's open invitations.", body = ProjectInvitationPage),
        (status = 400, description = "`invalid_cursor`, `invalid_limit`, or `malformed`: an id or another parameter is wrong.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`: the caller is a contributor.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`: the project does not exist, or the caller is not a member.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted this account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn list_project_invitations(
    State(state): State<AppState>,
    path: ProjPath,
    signed: SignedRequest,
) -> Result<Json<ProjectInvitationPage>, Failure> {
    let project = path_project_id(path)?;
    let (after, limit) = page_query(&signed, invitations::CURSOR_PROJECT)?;
    let page = invitations::of_project(
        state.pool(),
        standing(&state)?,
        &signed.caller().account(),
        &project,
        after,
        limit,
    )
    .await?;
    Ok(Json(ProjectInvitationPage {
        invitations: page
            .items
            .iter()
            .map(|inv| ProjectInvitationEntry {
                id: text::hex(&inv.id),
                account: text::hex(&inv.account),
                role: store::role_name(inv.role).to_owned(),
                invited_by: inv.invited_by.map(|by| text::hex(&by)),
                invited_at: inv.created_at.unix_timestamp(),
            })
            .collect(),
        next_cursor: page.next,
    }))
}

/// The members of a project.
///
/// For every member, newest first, in pages, with no count.
#[utoipa::path(
    get,
    path = "/{id}/members",
    tag = "projects",
    params(
        ("id" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many entries a page holds at most, by default 50.", minimum = 1, maximum = 100),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page of the project's members.", body = ProjectMemberPage),
        (status = 400, description = "`invalid_cursor`, `invalid_limit`, or `malformed`: an id or another parameter is wrong.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`: the project does not exist, or the caller is not a member.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted this account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn list_project_members(
    State(state): State<AppState>,
    path: ProjPath,
    signed: SignedRequest,
) -> Result<Json<ProjectMemberPage>, Failure> {
    let project = path_project_id(path)?;
    let (after, limit) = page_query(&signed, invitations::CURSOR_MEMBER)?;
    let page = invitations::members(
        state.pool(),
        standing(&state)?,
        &signed.caller().account(),
        &project,
        after,
        limit,
    )
    .await?;
    Ok(Json(ProjectMemberPage {
        members: page
            .items
            .iter()
            .map(|member| ProjectMemberEntry {
                account: text::hex(&member.account),
                role: store::role_name(member.role).to_owned(),
                joined_at: member.joined_at.unix_timestamp(),
            })
            .collect(),
        next_cursor: page.next,
    }))
}
