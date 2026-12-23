//! The routes of an organisation's invitations.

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
    AcceptView, InvitationPage, InvitationView, InviteInput, OrgInvitationEntry, OrgInvitationPage,
};
use super::{accounts, block_check, malformed, org_id, role, standing};
use crate::error::{Code, Failure};
use crate::{invitations, store};

/// An invitation as the invited person and the inviter see it.
fn view(inv: invitations::Invitation) -> InvitationView {
    InvitationView {
        id: hex(&inv.id),
        organisation: hex(&inv.org),
        name: inv.org_name,
        role: store::role_name(inv.role).to_owned(),
        invited_by: inv.invited_by.map(|by| hex(&by)),
        invited_at: inv.created_at.unix_timestamp(),
    }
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
        (status = 403, description = "`forbidden`. `device_too_new`: the caller signed in on \
            this device less than 14 days ago, and \
            invites nobody as owner or admin.",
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
pub(super) async fn invite(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    let org = org_id(path)?;
    no_query::<Code>(&signed)?;
    let input: InviteInput = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body is not a valid JSON object with account and role."))?;
    let target = parse_hex(input.account.as_bytes())
        .map(AccountId::from_bytes)
        .ok_or_else(|| malformed("account is 32 lowercase hex digits."))?;
    let role = role(&input.role)?;
    let (invitation, new) = invitations::invite(
        state.pool(),
        standing(&state)?,
        accounts(&state)?,
        block_check(&state)?,
        &signed.caller(),
        &org,
        &target,
        role,
    )
    .await?;
    let view = view(invitation);
    if new {
        let path = format!(
            "/organisations/{}/invitations/{}",
            view.organisation, view.id
        );
        created(&path, view)
    } else {
        Ok(Json(view).into_response())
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
pub(super) async fn list_my_invitations(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<InvitationPage>, Failure> {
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
    Ok(Json(InvitationPage {
        invitations: page.items.into_iter().map(view).collect(),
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
pub(super) async fn accept_invitation(
    State(state): State<AppState>,
    path: PathIds,
    signed: SignedRequest,
) -> Result<Json<AcceptView>, Failure> {
    let (org, invitation) = path_ids::<Code>(path)?;
    no_query::<Code>(&signed)?;
    let accepted = invitations::accept(
        state.pool(),
        standing(&state)?,
        block_check(&state)?,
        &signed.caller().account(),
        &org,
        &invitation,
    )
    .await?;
    Ok(Json(AcceptView {
        organisation: hex(&org),
        name: accepted.org_name,
        role: store::role_name(accepted.role).to_owned(),
        joined_at: accepted.joined_at.unix_timestamp(),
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
pub(super) async fn remove_invitation(
    State(state): State<AppState>,
    path: PathIds,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let (org, invitation) = path_ids::<Code>(path)?;
    no_query::<Code>(&signed)?;
    invitations::remove(
        state.pool(),
        standing(&state)?,
        &signed.caller(),
        &org,
        &invitation,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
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
pub(super) async fn list_org_invitations(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<OrgInvitationPage>, Failure> {
    let org = org_id(path)?;
    let (after, limit) = page_query::<Code>(&signed, invitations::CURSOR_THEIRS)?;
    let page = invitations::of_organisation(
        state.pool(),
        standing(&state)?,
        &signed.caller().account(),
        &org,
        after,
        limit,
    )
    .await?;
    Ok(Json(OrgInvitationPage {
        invitations: page
            .items
            .into_iter()
            .map(|inv| OrgInvitationEntry {
                id: hex(&inv.id),
                account: hex(&inv.account),
                role: store::role_name(inv.role).to_owned(),
                invited_by: inv.invited_by.map(|by| hex(&by)),
                invited_at: inv.created_at.unix_timestamp(),
            })
            .collect(),
        next_cursor: page.next,
    }))
}
