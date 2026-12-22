//! The HTTP routes of the organisations module, mounted under
//! `/organisations`.
//!
//! Every route is signed. A member reads an organisation it belongs to;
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

use crate::error::{Code, Failure};
use crate::store;
use crate::text;

/// The largest body the create route reads.
pub const CREATE_BODY_LIMIT: usize = 24_000;

/// `Cache-Control` of every answer of the module.
pub const NO_STORE: &str = "no-store";

/// How many entries a page holds when the request names no `limit`.
pub const DEFAULT_PAGE_LIMIT: u32 = 50;

/// How many entries a page holds at most.
pub const MAX_PAGE_LIMIT: u32 = 100;

/// The largest body the read routes accept: none.
pub const READ_BODY_LIMIT: usize = 0;

/// The routes.
pub(crate) fn router() -> OpenApiRouter<AppState> {
    let writes = OpenApiRouter::default()
        .routes(limited(LimitClass::OrganisationWrite, routes!(create)))
        .layer(DefaultBodyLimit::max(CREATE_BODY_LIMIT));
    let inv_writes = OpenApiRouter::default()
        .routes(limited(LimitClass::InvitationWrite, routes!(invite)))
        .routes(limited(LimitClass::InvitationWrite, routes!(set_role)))
        .layer(DefaultBodyLimit::max(CREATE_BODY_LIMIT));
    let inv_actions = OpenApiRouter::default()
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(accept_invitation),
        ))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(remove_invitation),
        ))
        .routes(limited(LimitClass::InvitationWrite, routes!(remove_member)))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(leave_organisation),
        ))
        .layer(DefaultBodyLimit::max(READ_BODY_LIMIT));
    let reads = OpenApiRouter::default()
        .routes(limited(LimitClass::AccountRead, routes!(get_one)))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(list_my_organisations),
        ))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(list_my_invitations),
        ))
        .routes(limited(LimitClass::AccountRead, routes!(list_members)))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(list_org_invitations),
        ))
        .layer(DefaultBodyLimit::max(READ_BODY_LIMIT));
    writes
        .merge(inv_writes)
        .merge(inv_actions)
        .merge(reads)
        .layer(map_response(no_store))
}

fn standing(state: &AppState) -> Result<&dyn AccountStanding, Failure> {
    state
        .account_standing()
        .ok_or(Failure::Internal("the app has no account standing"))
}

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

// --- Bodies ---

/// The body of `POST /organisations`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CreateInput {
    /// The name: 1 to 60 grapheme clusters, at least one letter, number
    /// or emoji, same character rules as a display name.
    pub name: String,
    /// The description: 0 to 300 grapheme clusters, at most 5 line
    /// breaks, same character rules as a bio.
    #[serde(default)]
    pub description: String,
    /// 32 lowercase hex digits the client drew at random.
    pub creation_key: String,
}

/// One organisation as a member sees it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OrganisationView {
    /// The id, 32 lowercase hex digits.
    #[schema(example = "8f14e45fceea167a5a36dedd4bea2543")]
    pub id: String,
    /// The name.
    pub name: String,
    /// The description.
    pub description: String,
    /// Seconds since the Unix epoch.
    pub created_at: i64,
    /// Whether the organisation is verified. Always false today.
    pub verified: bool,
    /// The caller's role: `owner`, `admin`, `editor` or `member`.
    pub role: String,
}

/// One organisation in a list.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OrganisationEntry {
    /// The id, 32 lowercase hex digits.
    #[schema(example = "8f14e45fceea167a5a36dedd4bea2543")]
    pub id: String,
    /// The name.
    pub name: String,
    /// The caller's role.
    pub role: String,
}

/// One page of the caller's organisations.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OrganisationPage {
    /// The organisations of this page, newest membership first.
    pub organisations: Vec<OrganisationEntry>,
    /// The cursor of the next page, or null on the last page.
    pub next_cursor: Option<String>,
}

/// The body of `POST /organisations/{id}/invitations`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct InviteInput {
    /// The account to invite, 32 lowercase hex digits.
    pub account: String,
    /// The role: `member`, `editor`, `admin` or `owner`.
    pub role: String,
}

/// The body of `PUT /organisations/{id}/members/{account}`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct SetRoleInput {
    /// The new role: `member`, `editor`, `admin` or `owner`.
    pub role: String,
}

/// One invitation as the invited person sees it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct InvitationView {
    /// The invitation id, 32 lowercase hex digits.
    pub id: String,
    /// The organisation's id.
    pub organisation: String,
    /// The organisation's name.
    pub name: String,
    /// The offered role.
    pub role: String,
    /// Who invited, 32 lowercase hex digits, or null when the inviter's
    /// account was deleted.
    pub invited_by: Option<String>,
    /// Seconds since the Unix epoch.
    pub invited_at: i64,
}

/// One page of the caller's open invitations.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct InvitationPage {
    /// The invitations of this page, newest first. A page may hold fewer
    /// than `limit` entries when blocked invitations were left out.
    pub invitations: Vec<InvitationView>,
    /// The cursor of the next page, or null on the last page. A page
    /// with a cursor may hold fewer than `limit` entries or none.
    pub next_cursor: Option<String>,
}

/// One member of an organisation.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MemberEntry {
    /// The account, 32 lowercase hex digits.
    pub account: String,
    /// The role.
    pub role: String,
    /// Seconds since the Unix epoch when the person joined.
    pub joined_at: i64,
}

/// One page of an organisation's members.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct MemberPage {
    /// The members of this page, newest first.
    pub members: Vec<MemberEntry>,
    /// The cursor of the next page, or null on the last page.
    pub next_cursor: Option<String>,
}

/// The result of accepting an invitation.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AcceptView {
    /// The organisation's id.
    pub organisation: String,
    /// The organisation's name.
    pub name: String,
    /// The role the caller now holds.
    pub role: String,
    /// Seconds since the Unix epoch when the caller joined.
    pub joined_at: i64,
}

/// One invitation from the organisation's side.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OrgInvitationEntry {
    /// The invitation id, 32 lowercase hex digits.
    pub id: String,
    /// The invited account, 32 lowercase hex digits.
    pub account: String,
    /// The offered role.
    pub role: String,
    /// Who invited, or null when the inviter's account was deleted.
    pub invited_by: Option<String>,
    /// Seconds since the Unix epoch.
    pub invited_at: i64,
}

/// One page of an organisation's open invitations (admin and owner).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OrgInvitationPage {
    /// The invitations of this page, newest first.
    pub invitations: Vec<OrgInvitationEntry>,
    /// The cursor of the next page, or null on the last page.
    pub next_cursor: Option<String>,
}

// --- Parsing ---

fn malformed(detail: &'static str) -> Failure {
    Failure::refuse(Code::Malformed, detail)
}

type OrgPath = Result<Path<String>, PathRejection>;
type TwoPath = Result<Path<(String, String)>, PathRejection>;

fn path_org_id(path: OrgPath) -> Result<[u8; 16], Failure> {
    let refused = || malformed("An organisation id is 32 lowercase hex digits.");
    let Ok(Path(id_text)) = path else {
        return Err(refused());
    };
    text::parse_hex::<16>(id_text.as_bytes()).ok_or_else(refused)
}

fn path_two_ids(path: TwoPath) -> Result<([u8; 16], [u8; 16]), Failure> {
    let refused = || malformed("An id is 32 lowercase hex digits.");
    let Ok(Path((a, b))) = path else {
        return Err(refused());
    };
    let a = text::parse_hex::<16>(a.as_bytes()).ok_or_else(refused)?;
    let b = text::parse_hex::<16>(b.as_bytes()).ok_or_else(refused)?;
    Ok((a, b))
}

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

fn decode_cursor(
    prefix: u8,
    value: Option<&[u8]>,
) -> Result<Option<(time::OffsetDateTime, [u8; 16])>, Failure> {
    let Some(value) = value else {
        return Ok(None);
    };
    store::decode_cursor(prefix, value)
        .map(Some)
        .ok_or_else(|| Failure::refuse(Code::InvalidCursor, "cursor is malformed."))
}

fn no_query(signed: &SignedRequest) -> Result<(), Failure> {
    query(signed, []).map(|[]| ())
}

fn inv_view(v: &store::InvitationView) -> InvitationView {
    InvitationView {
        id: text::hex(&v.id),
        organisation: text::hex(&v.org_id),
        name: v.org_name.clone(),
        role: store::role_name(v.role).to_owned(),
        invited_by: v.invited_by.as_ref().map(|b| text::hex(b)),
        invited_at: v.created_at,
    }
}

// --- Handlers ---

/// Create an organisation.
///
/// The caller creates an organisation with a name and a description, and
/// becomes its owner. A retry with the same `creation_key` returns the
/// existing organisation.
#[utoipa::path(
    post, path = "", tag = "organisations",
    request_body = CreateInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The organisation was created.", body = OrganisationView,
         headers(("Location" = String, description = "The path."))),
        (status = 200, description = "The creation key was used before.", body = OrganisationView),
        (status = 400, description = "`malformed`, `name_too_short`, `name_too_long`, \
            `name_bad_characters`, `description_too_long`, `description_bad_characters`, \
            `too_many_line_breaks`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`organisation_limit_reached`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn create(State(state): State<AppState>, signed: SignedRequest) -> Result<Response, Failure> {
    no_query(&signed)?;
    let input: CreateInput = serde_json::from_slice(signed.body()).map_err(|_| {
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

    let (status, id, name, description, created_at) = match created {
        store::Created::New {
            id,
            name,
            description,
            created_at,
        } => (StatusCode::CREATED, id, name, description, created_at),
        store::Created::Existing {
            id,
            name,
            description,
            created_at,
        } => (StatusCode::OK, id, name, description, created_at),
    };
    let view = OrganisationView {
        id: text::hex(&id),
        name,
        description,
        created_at,
        verified: false,
        role: store::role_name(store::ROLE_OWNER).to_owned(),
    };
    if status == StatusCode::CREATED {
        let location = HeaderValue::from_str(&format!("/organisations/{}", view.id))
            .map_err(|_| Failure::Internal("an org id is not a header value"))?;
        Ok((status, [(header::LOCATION, location)], Json(view)).into_response())
    } else {
        Ok((status, Json(view)).into_response())
    }
}

/// Read one organisation.
///
/// Returns the organisation if the caller is a member. For anyone else,
/// and for an id that does not exist, the same 404.
#[utoipa::path(
    get, path = "/{id}", tag = "organisations",
    params(("id" = String, Path, description = "The organisation, 32 hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The organisation.", body = OrganisationView),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn get_one(
    State(state): State<AppState>,
    org_id: OrgPath,
    signed: SignedRequest,
) -> Result<Json<OrganisationView>, Failure> {
    let org_id = path_org_id(org_id)?;
    no_query(&signed)?;
    let caller = signed.caller().account();
    let view = store::get(state.pool(), standing(&state)?, &caller, &org_id).await?;
    let Some(view) = view else {
        return Err(Failure::refuse(
            Code::NotFound,
            "No organisation with this id exists, or the caller is not a member.",
        ));
    };
    Ok(Json(OrganisationView {
        id: text::hex(&view.id),
        name: view.name,
        description: view.description,
        created_at: view.created_at.unix_timestamp(),
        verified: view.verified,
        role: store::role_name(view.role).to_owned(),
    }))
}

/// Your organisations.
///
/// The organisations the caller is a member of, newest membership first,
/// in pages.
#[utoipa::path(
    get, path = "", tag = "organisations",
    params(
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before."),
        ("limit" = Option<u32>, Query, description = "1 to 100, by default 50.", minimum = 1, maximum = 100),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page.", body = OrganisationPage),
        (status = 400, description = "`invalid_cursor`, `invalid_limit` or `malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn list_my_organisations(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<OrganisationPage>, Failure> {
    let [cursor, limit] = query(&signed, [b"cursor", b"limit"])?;
    let limit = page_limit(limit)?;
    let before = decode_cursor(store::CURSOR_ORG, cursor)?;
    let caller = signed.caller().account();
    let page = store::list(state.pool(), standing(&state)?, &caller, before, limit).await?;
    Ok(Json(OrganisationPage {
        organisations: page
            .memberships
            .iter()
            .map(|m| OrganisationEntry {
                id: text::hex(&m.org_id),
                name: m.name.clone(),
                role: store::role_name(m.role).to_owned(),
            })
            .collect(),
        next_cursor: page.next,
    }))
}

/// Invite an account to the organisation.
///
/// An admin or owner invites an account with a role up to their own. If
/// an open invitation for this account already exists, the existing
/// invitation is returned unchanged.
#[utoipa::path(
    post, path = "/{id}/invitations", tag = "organisations",
    params(("id" = String, Path, description = "The organisation, 32 hex digits.")),
    request_body = InviteInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "Created.", body = InvitationView,
         headers(("Location" = String, description = "The path."))),
        (status = 200, description = "An open invitation already exists.", body = InvitationView),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`already_a_member` or `invitation_limit_reached`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.",
            body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`cannot_invite_account` or `invalid_role`.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn invite(
    State(state): State<AppState>,
    org_id: OrgPath,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    let org_id = path_org_id(org_id)?;
    no_query(&signed)?;
    let input: InviteInput = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body is not a valid JSON object with account and role."))?;
    let target: [u8; 16] = text::parse_hex::<16>(input.account.as_bytes())
        .ok_or_else(|| malformed("account is 32 lowercase hex digits."))?;
    let target = ws_protocol::AccountId::from_bytes(target);
    let role = store::parse_role(&input.role).ok_or_else(|| {
        Failure::refuse(Code::InvalidRole, "role is member, editor, admin or owner.")
    })?;
    let caller = signed.caller().account();
    let result = store::invite(
        state.pool(),
        standing(&state)?,
        block_check(&state)?,
        &caller,
        &org_id,
        &target,
        role,
    )
    .await?;

    match result {
        store::Invited::New(v) => {
            let view = inv_view(&v);
            let location = HeaderValue::from_str(&format!(
                "/organisations/{}/invitations/{}",
                text::hex(&org_id),
                view.id
            ))
            .map_err(|_| Failure::Internal("an invitation id is not a header value"))?;
            Ok((
                StatusCode::CREATED,
                [(header::LOCATION, location)],
                Json(view),
            )
                .into_response())
        }
        store::Invited::Existing(v) => Ok((StatusCode::OK, Json(inv_view(&v))).into_response()),
    }
}

/// Your open invitations.
///
/// The caller's own open invitations, newest first, in pages.
/// Invitations whose inviter blocks the caller or vice versa are left
/// out.
#[utoipa::path(
    get, path = "/invitations", tag = "organisations",
    params(
        ("cursor" = Option<String>, Query, description = "A cursor from the previous page."),
        ("limit" = Option<u32>, Query, description = "1 to 100, by default 50.", minimum = 1, maximum = 100),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page.", body = InvitationPage),
        (status = 400, description = "`invalid_cursor`, `invalid_limit` or `malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn list_my_invitations(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<InvitationPage>, Failure> {
    let [cursor, limit] = query(&signed, [b"cursor", b"limit"])?;
    let limit = page_limit(limit)?;
    let before = decode_cursor(store::CURSOR_MY_INV, cursor)?;
    let caller = signed.caller().account();
    let page = store::my_invitations(
        state.pool(),
        standing(&state)?,
        block_check(&state)?,
        &caller,
        before,
        limit,
    )
    .await?;
    Ok(Json(InvitationPage {
        invitations: page.items.iter().map(inv_view).collect(),
        next_cursor: page.next,
    }))
}

/// Accept an invitation.
///
/// The caller becomes a member of the organisation with the offered role.
/// A repeat of an accept that already held answers 200 with the
/// membership.
#[utoipa::path(
    post, path = "/{id}/invitations/{invitation_id}/accept", tag = "organisations",
    params(
        ("id" = String, Path, description = "The organisation, 32 hex digits."),
        ("invitation_id" = String, Path, description = "The invitation, 32 hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The caller is now a member.", body = AcceptView),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`invitation_not_found`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn accept_invitation(
    State(state): State<AppState>,
    path: TwoPath,
    signed: SignedRequest,
) -> Result<Json<AcceptView>, Failure> {
    let (org_id, inv_id) = path_two_ids(path)?;
    no_query(&signed)?;
    let caller = signed.caller().account();
    let result = store::accept(
        state.pool(),
        standing(&state)?,
        block_check(&state)?,
        &caller,
        &org_id,
        &inv_id,
    )
    .await?;
    Ok(Json(AcceptView {
        organisation: text::hex(&result.org_id),
        name: result.name,
        role: store::role_name(result.role).to_owned(),
        joined_at: result.joined_at,
    }))
}

/// Remove an invitation.
///
/// The invited person declines, or an admin or owner withdraws. A
/// repeated removal answers 204.
#[utoipa::path(
    delete, path = "/{id}/invitations/{invitation_id}", tag = "organisations",
    params(
        ("id" = String, Path, description = "The organisation, 32 hex digits."),
        ("invitation_id" = String, Path, description = "The invitation, 32 hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The invitation was removed."),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn remove_invitation(
    State(state): State<AppState>,
    path: TwoPath,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let (org_id, inv_id) = path_two_ids(path)?;
    no_query(&signed)?;
    let caller = signed.caller().account();
    match store::remove_invitation(state.pool(), standing(&state)?, &caller, &org_id, &inv_id)
        .await?
    {
        store::Removed::Done => Ok(StatusCode::NO_CONTENT),
        store::Removed::Forbidden => Err(Failure::refuse(
            Code::Forbidden,
            "Only an admin or an owner may withdraw an invitation.",
        )),
    }
}

/// The members of an organisation.
///
/// Any member reads the members in pages, newest first.
#[utoipa::path(
    get, path = "/{id}/members", tag = "organisations",
    params(
        ("id" = String, Path, description = "The organisation, 32 hex digits."),
        ("cursor" = Option<String>, Query, description = "A cursor from the previous page."),
        ("limit" = Option<u32>, Query, description = "1 to 100, by default 50.", minimum = 1, maximum = 100),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page.", body = MemberPage),
        (status = 400, description = "`invalid_cursor`, `invalid_limit` or `malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn list_members(
    State(state): State<AppState>,
    org_id: OrgPath,
    signed: SignedRequest,
) -> Result<Json<MemberPage>, Failure> {
    let org_id = path_org_id(org_id)?;
    let [cursor, limit] = query(&signed, [b"cursor", b"limit"])?;
    let limit = page_limit(limit)?;
    let before = decode_cursor(store::CURSOR_MEMBER, cursor)?;
    let caller = signed.caller().account();
    let page = store::list_members(
        state.pool(),
        standing(&state)?,
        &caller,
        &org_id,
        before,
        limit,
    )
    .await?;
    Ok(Json(MemberPage {
        members: page
            .members
            .iter()
            .map(|m| MemberEntry {
                account: text::hex(&m.account),
                role: store::role_name(m.role).to_owned(),
                joined_at: m.joined_at,
            })
            .collect(),
        next_cursor: page.next,
    }))
}

/// The open invitations of an organisation.
///
/// Admins and owners read the open invitations in pages, newest first.
#[utoipa::path(
    get, path = "/{id}/invitations", tag = "organisations",
    params(
        ("id" = String, Path, description = "The organisation, 32 hex digits."),
        ("cursor" = Option<String>, Query, description = "A cursor from the previous page."),
        ("limit" = Option<u32>, Query, description = "1 to 100, by default 50.", minimum = 1, maximum = 100),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page.", body = OrgInvitationPage),
        (status = 400, description = "`invalid_cursor`, `invalid_limit` or `malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn list_org_invitations(
    State(state): State<AppState>,
    org_id: OrgPath,
    signed: SignedRequest,
) -> Result<Json<OrgInvitationPage>, Failure> {
    let org_id = path_org_id(org_id)?;
    let [cursor, limit] = query(&signed, [b"cursor", b"limit"])?;
    let limit = page_limit(limit)?;
    let before = decode_cursor(store::CURSOR_ORG_INV, cursor)?;
    let caller = signed.caller().account();
    let page = store::list_org_invitations(
        state.pool(),
        standing(&state)?,
        &caller,
        &org_id,
        before,
        limit,
    )
    .await?;
    Ok(Json(OrgInvitationPage {
        invitations: page
            .items
            .iter()
            .map(|v| OrgInvitationEntry {
                id: text::hex(&v.id),
                account: text::hex(&v.account),
                role: store::role_name(v.role).to_owned(),
                invited_by: v.invited_by.as_ref().map(|b| text::hex(b)),
                invited_at: v.created_at,
            })
            .collect(),
        next_cursor: page.next,
    }))
}

/// Set a member's role.
///
/// An admin or owner sets the role of another member, or steps down
/// from their own. Only an owner may change an owner or set the role
/// to owner. Setting the role a member already has returns the
/// membership unchanged.
#[utoipa::path(
    put, path = "/{id}/members/{account}", tag = "organisations",
    params(
        ("id" = String, Path, description = "The organisation, 32 hex digits."),
        ("account" = String, Path, description = "The member, 32 hex digits."),
    ),
    request_body = SetRoleInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The membership after the change.", body = MemberEntry),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`last_owner`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.",
            body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`invalid_role`.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn set_role(
    State(state): State<AppState>,
    path: TwoPath,
    signed: SignedRequest,
) -> Result<Json<MemberEntry>, Failure> {
    let (org_id, target_bytes) = path_two_ids(path)?;
    no_query(&signed)?;
    let input: SetRoleInput = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body is not a valid JSON object with role."))?;
    let new_role = store::parse_role(&input.role).ok_or_else(|| {
        Failure::refuse(Code::InvalidRole, "role is member, editor, admin or owner.")
    })?;
    let target = ws_protocol::AccountId::from_bytes(target_bytes);
    let caller = signed.caller().account();
    let result = store::set_role(
        state.pool(),
        standing(&state)?,
        &caller,
        &org_id,
        &target,
        new_role,
    )
    .await?;
    Ok(Json(MemberEntry {
        account: text::hex(&result.account),
        role: store::role_name(result.role).to_owned(),
        joined_at: result.joined_at,
    }))
}

/// Remove a member from an organisation.
///
/// An admin or owner removes a member whose role is not above their
/// own. Only an owner removes an owner. A non-member caller always
/// gets 204, so the route tells nobody whether the organisation
/// exists.
#[utoipa::path(
    delete, path = "/{id}/members/{account}", tag = "organisations",
    params(
        ("id" = String, Path, description = "The organisation, 32 hex digits."),
        ("account" = String, Path, description = "The member, 32 hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The member was removed."),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`last_owner`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn remove_member(
    State(state): State<AppState>,
    path: TwoPath,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let (org_id, target_bytes) = path_two_ids(path)?;
    no_query(&signed)?;
    let target = ws_protocol::AccountId::from_bytes(target_bytes);
    let caller = signed.caller().account();
    match store::remove_member(state.pool(), standing(&state)?, &caller, &org_id, &target).await? {
        store::MemberRemoved::Done => Ok(StatusCode::NO_CONTENT),
        store::MemberRemoved::Forbidden => Err(Failure::refuse(
            Code::Forbidden,
            "Only an admin or an owner may remove a member.",
        )),
        store::MemberRemoved::RoleAbove => Err(Failure::refuse(
            Code::Forbidden,
            "Only an owner may remove an owner.",
        )),
        store::MemberRemoved::LastOwner => Err(Failure::refuse(
            Code::LastOwner,
            "Make another member owner first.",
        )),
    }
}

/// Leave an organisation.
///
/// A member ends their own membership. The last owner cannot leave.
/// Leaving when not a member answers 204.
#[utoipa::path(
    post, path = "/{id}/leave", tag = "organisations",
    params(("id" = String, Path, description = "The organisation, 32 hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The caller left the organisation."),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`last_owner`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn leave_organisation(
    State(state): State<AppState>,
    org_id: OrgPath,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let org_id = path_org_id(org_id)?;
    no_query(&signed)?;
    let caller = signed.caller().account();
    match store::leave_organisation(state.pool(), standing(&state)?, &caller, &org_id).await? {
        store::Left::Done => Ok(StatusCode::NO_CONTENT),
        store::Left::LastOwner => Err(Failure::refuse(
            Code::LastOwner,
            "Make another member owner first.",
        )),
    }
}
