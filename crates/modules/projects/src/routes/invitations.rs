//! The routes of a project's invitations.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use ws_core::{
    AppState, PathId, PathIds, Problem, SignedRequest, created, hex, organisation_page_query,
    organisation_query, parse_hex, path_ids,
};
use ws_protocol::AccountId;

use super::bodies::{
    ProjectAcceptView, ProjectInvitation, ProjectInvitationPage, ProjectInviteInput,
};
use super::{ORGANISATION, ORGANISATION_IN, kind, malformed, project_id};
use crate::acting::Acting;
use crate::error::{Code, Failure};
use crate::{invitations, store};

async fn views(
    state: &AppState,
    open: Vec<invitations::Invitation>,
) -> Result<Vec<ProjectInvitation>, Failure> {
    let mut projects: Vec<[u8; 16]> = open.iter().map(|inv| inv.project).collect();
    projects.dedup();
    let mut conn = state.pool().acquire().await?;
    let with_part = store::public_with_part(state, &mut conn, &projects).await?;
    let view = |inv: invitations::Invitation| ProjectInvitation {
        public_with_part: with_part.contains(&inv.project),
        id: hex(&inv.id),
        project: hex(&inv.project),
        name: inv.project_name,
        account: hex(&inv.account),
        kind: kind(inv.kind),
        role: store::role_name(inv.role).to_owned(),
        invited_by: inv.invited_by.map(|by| hex(&by)),
        invited_at: inv.created_at.unix_timestamp(),
        public_at: inv.public_at.map(time::OffsetDateTime::unix_timestamp),
    };
    Ok(open.into_iter().map(view).collect())
}

/// Invite a person or an organisation to the project.
///
/// The owner or an admin invites an account as `contributor` or `admin`.
/// While an invitation for the account is open, a repeat returns it
/// unchanged. An account that does not exist, a deleted one, the caller and
/// an account with a block between it and the caller get the same refusal, and
/// so does an organisation whose page is not public.
#[utoipa::path(
    post,
    path = "/{id}/invitations",
    tag = "projects",
    params(
        ("id" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = ORGANISATION_IN),
    ),
    request_body = ProjectInviteInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The account is invited.", body = ProjectInvitation,
         headers(("Location" = String, description = "The path of the invitation."))),
        (status = 200, description = "The invitation that is already open.", body = ProjectInvitation),
        (status = 400, description = "`malformed`: the id or the body does not parse, or the query has another parameter than `organisation`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`: the caller is a contributor.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`: the caller does not act for this organisation there. `not_found`: the project does not exist, or the caller is not a member.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`already_a_member`, `invitation_limit_reached`: the project has 100 open invitations, or `project_archived`. `page_not_public`: the organisation that invites has no public page.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted this account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`invalid_role`: the role is not `contributor` or `admin`. `cannot_invite_account`: this account cannot be invited.", body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn invite_to_project(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    let project = project_id(path)?;
    organisation_query::<Code>(&signed)?;
    let input: ProjectInviteInput = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body is not a valid JSON object with account and role."))?;
    let target = parse_hex(input.account.as_bytes())
        .map(AccountId::from_bytes)
        .ok_or_else(|| malformed("account is 32 lowercase hex digits."))?;
    let role = store::parse_role(&input.role)
        .ok_or_else(|| Failure::refuse(Code::InvalidRole, "role is contributor or admin."))?;
    let (invitation, new) =
        invitations::invite(&Acting::new(&state, &signed)?, &project, &target, role).await?;
    let view = views(&state, vec![invitation]).await?.pop();
    let view = view.ok_or(Failure::Internal("an invitation has no view"))?;
    if new {
        let path = format!("/projects/{}/invitations/{}", view.project, view.id);
        created(&path, view)
    } else {
        Ok(Json(view).into_response())
    }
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
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The caller is a member.", body = ProjectAcceptView),
        (status = 400, description = "`malformed`: an id does not parse, or the query has another parameter than `organisation`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`: the caller is no owner or admin of an organisation with this id. `invitation_not_found`: no open invitation with this id for the caller.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`page_not_public`: the organisation has no public page.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted this account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn accept_project_invitation(
    State(state): State<AppState>,
    path: PathIds,
    signed: SignedRequest,
) -> Result<Json<ProjectAcceptView>, Failure> {
    let (project, invitation) = path_ids::<Code>(path)?;
    organisation_query::<Code>(&signed)?;
    let accepted =
        invitations::accept(&Acting::new(&state, &signed)?, &project, &invitation).await?;
    Ok(Json(ProjectAcceptView {
        project: hex(&project),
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
        ("organisation" = Option<String>, Query, description = ORGANISATION_IN),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The caller has no such invitation to answer or withdraw any more."),
        (status = 400, description = "`malformed`: an id does not parse, or the query has another parameter than `organisation`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`: the caller is a contributor.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`: the caller does not act for this organisation there.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted this account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn remove_project_invitation(
    State(state): State<AppState>,
    path: PathIds,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let (project, invitation) = path_ids::<Code>(path)?;
    organisation_query::<Code>(&signed)?;
    invitations::remove(&Acting::new(&state, &signed)?, &project, &invitation).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Your open project invitations.
///
/// Newest first, in pages. Leaves out an invitation when a block stands
/// between the caller and its inviter.
#[utoipa::path(
    get,
    path = "/invitations",
    tag = "projects",
    params(
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many entries a page holds at most, by default 50.", minimum = 1, maximum = 100),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page of the caller's open invitations.", body = ProjectInvitationPage),
        (status = 400, description = "`invalid_cursor`, `invalid_limit`, or `malformed`: the query has another parameter, or one twice.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`: the caller is no owner or admin of an organisation with this id.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted this account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn list_my_project_invitations(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<ProjectInvitationPage>, Failure> {
    let (after, limit) = organisation_page_query::<Code>(&signed, invitations::CURSOR_MINE)?;
    let page = invitations::mine(&Acting::new(&state, &signed)?, after, limit).await?;
    Ok(Json(ProjectInvitationPage {
        invitations: views(&state, page.items).await?,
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
        ("organisation" = Option<String>, Query, description = ORGANISATION_IN),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page of the project's open invitations.", body = ProjectInvitationPage),
        (status = 400, description = "`invalid_cursor`, `invalid_limit`, or `malformed`: an id or another parameter is wrong.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`: the caller is a contributor.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`: the caller does not act for this organisation there. `not_found`: the project does not exist, or the caller is not a member.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted this account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn list_project_invitations(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<ProjectInvitationPage>, Failure> {
    let project = project_id(path)?;
    let (after, limit) = organisation_page_query::<Code>(&signed, invitations::CURSOR_PROJECT)?;
    let page =
        invitations::of_project(&Acting::new(&state, &signed)?, &project, after, limit).await?;
    Ok(Json(ProjectInvitationPage {
        invitations: views(&state, page.items).await?,
        next_cursor: page.next,
    }))
}
