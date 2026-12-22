//! The routes of a project's invitations and members.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use ws_core::{
    AppState, PathId, PathIds, Problem, SignedRequest, created, hex, no_query, page_query,
    parse_hex, path_ids,
};
use ws_protocol::AccountId;

use super::bodies::{
    ProjectAcceptView, ProjectInvitation, ProjectInvitationPage, ProjectInviteInput,
    ProjectMemberEntry, ProjectMemberPage,
};
use super::{block_check, malformed, project_id, standing};
use crate::error::{Code, Failure};
use crate::{invitations, store};

fn invitation_view(inv: invitations::Invitation) -> ProjectInvitation {
    ProjectInvitation {
        id: hex(&inv.id),
        project: hex(&inv.project),
        name: inv.project_name,
        account: hex(&inv.account),
        role: store::role_name(inv.role).to_owned(),
        invited_by: inv.invited_by.map(|by| hex(&by)),
        invited_at: inv.created_at.unix_timestamp(),
    }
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
        (status = 201, description = "The person is invited.", body = ProjectInvitation,
         headers(("Location" = String, description = "The path of the invitation."))),
        (status = 200, description = "The invitation that is already open.", body = ProjectInvitation),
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
pub(super) async fn invite_to_project(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    let project = project_id(path)?;
    no_query::<Code>(&signed)?;
    let input: ProjectInviteInput = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body is not a valid JSON object with account and role."))?;
    let target = parse_hex(input.account.as_bytes())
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
    let view = invitation_view(invitation);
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
pub(super) async fn accept_project_invitation(
    State(state): State<AppState>,
    path: PathIds,
    signed: SignedRequest,
) -> Result<Json<ProjectAcceptView>, Failure> {
    let (project, invitation) = path_ids::<Code>(path)?;
    no_query::<Code>(&signed)?;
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
pub(super) async fn remove_project_invitation(
    State(state): State<AppState>,
    path: PathIds,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let (project, invitation) = path_ids::<Code>(path)?;
    no_query::<Code>(&signed)?;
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
/// between the caller and its inviter.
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
        (status = 200, description = "One page of the caller's open invitations.", body = ProjectInvitationPage),
        (status = 400, description = "`invalid_cursor`, `invalid_limit`, or `malformed`: the query has another parameter, or one twice.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted this account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn list_my_project_invitations(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<ProjectInvitationPage>, Failure> {
    let (after, limit) = page_query::<Code>(&signed, invitations::CURSOR_MINE)?;
    let page = invitations::mine(
        state.pool(),
        standing(&state)?,
        block_check(&state)?,
        &signed.caller().account(),
        after,
        limit,
    )
    .await?;
    Ok(Json(ProjectInvitationPage {
        invitations: page.items.into_iter().map(invitation_view).collect(),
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
pub(super) async fn list_project_invitations(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<ProjectInvitationPage>, Failure> {
    let project = project_id(path)?;
    let (after, limit) = page_query::<Code>(&signed, invitations::CURSOR_PROJECT)?;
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
        invitations: page.items.into_iter().map(invitation_view).collect(),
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
pub(super) async fn list_project_members(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<ProjectMemberPage>, Failure> {
    let project = project_id(path)?;
    let (after, limit) = page_query::<Code>(&signed, invitations::CURSOR_MEMBER)?;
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
            .map(|(account, role, joined_at)| ProjectMemberEntry {
                account: hex(account),
                role: store::role_name(*role).to_owned(),
                joined_at: joined_at.unix_timestamp(),
            })
            .collect(),
        next_cursor: page.next,
    }))
}
