//! The routes of an organisation's members.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use ws_core::{
    AppState, PathId, PathIds, Problem, SignedRequest, hex, no_query, page_query, path_ids,
};
use ws_protocol::AccountId;

use super::bodies::{MemberEntry, MemberPage, SetRoleInput};
use super::{accounts, malformed, org_id, role, standing};
use crate::error::{Code, Failure};
use crate::{members, store};

fn entry((account, role, joined_at): members::Member) -> MemberEntry {
    MemberEntry {
        account: hex(&account),
        role: store::role_name(role).to_owned(),
        joined_at: joined_at.unix_timestamp(),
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
pub(super) async fn list_members(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<MemberPage>, Failure> {
    let org = org_id(path)?;
    let (after, limit) = page_query::<Code>(&signed, members::CURSOR)?;
    let page = members::list(
        state.pool(),
        standing(&state)?,
        &signed.caller().account(),
        &org,
        after,
        limit,
    )
    .await?;
    Ok(Json(MemberPage {
        members: page.items.into_iter().map(entry).collect(),
        next_cursor: page.next,
    }))
}

/// Set a member's role.
///
/// An admin or owner sets the role of another member. Any member may
/// lower their own role, and an owner only when another owner remains.
/// Setting the role a member already has returns the membership
/// unchanged.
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
        (status = 403, description = "`forbidden`. `device_too_new`: the caller signed in on \
            this device less than 14 days ago, and \
            would make an owner or an admin, or take away the role of owner.",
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
pub(super) async fn set_role(
    State(state): State<AppState>,
    path: PathIds,
    signed: SignedRequest,
) -> Result<Json<MemberEntry>, Failure> {
    let (org, account) = path_ids::<Code>(path)?;
    no_query::<Code>(&signed)?;
    let input: SetRoleInput = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body is not a valid JSON object with role."))?;
    let role = role(&input.role)?;
    let joined_at = members::set_role(
        state.pool(),
        standing(&state)?,
        accounts(&state)?,
        &signed.caller(),
        &org,
        &AccountId::from_bytes(account),
        role,
    )
    .await?;
    Ok(Json(entry((account, role, joined_at))))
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
        (status = 403, description = "`forbidden`. `device_too_new`: the caller signed in on \
            this device less than 14 days ago, and \
            would make an owner or an admin, or take away the role of owner.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`last_owner`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn remove_member(
    State(state): State<AppState>,
    path: PathIds,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let (org, account) = path_ids::<Code>(path)?;
    no_query::<Code>(&signed)?;
    let account = AccountId::from_bytes(account);
    if account != signed.caller().account() {
        signed.caller().refuse_suspended()?;
    }
    members::remove(
        state.pool(),
        standing(&state)?,
        accounts(&state)?,
        &signed.caller(),
        &org,
        &account,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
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
        (status = 403, description = "`device_too_new`: the owner signed in on \
            this device less than 14 days ago, and \
            cannot give up the role of owner.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`last_owner`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn leave_organisation(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let org = org_id(path)?;
    no_query::<Code>(&signed)?;
    let (standing, accounts) = (standing(&state)?, accounts(&state)?);
    members::leave(state.pool(), standing, accounts, &signed.caller(), &org).await?;
    Ok(StatusCode::NO_CONTENT)
}
