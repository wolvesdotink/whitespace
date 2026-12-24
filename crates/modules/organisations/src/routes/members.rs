//! The routes of an organisation's members.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use ws_core::{
    AppState, PathId, PathIds, Problem, SignedRequest, hex, no_query, page_query, path_id, path_ids,
};
use ws_protocol::AccountId;

use super::bodies::{
    FoundPage, MemberEntry, MemberPage, MembershipInput, SetRoleInput, ShownMember, ShownMemberPage,
};
use super::search::found;
use super::{accounts, malformed, org_id, role, standing};
use crate::error::{Code, Failure};
use crate::{members, store};

fn entry((account, role, joined_at, hidden): members::Member) -> MemberEntry {
    MemberEntry {
        account: hex(&account),
        role: store::role_name(role).to_owned(),
        joined_at: joined_at.unix_timestamp(),
        hidden,
    }
}

/// The members of an organisation.
///
/// Any member reads the members in pages, newest first. A member below admin
/// is not shown those who hide their membership.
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

/// The members a public page shows.
///
/// Everyone who is signed in reads who belongs to an organisation with a
/// public page, in pages, by account id. It leaves out those who hide their
/// membership, for a member of it too. It tells not when anybody joined, and no
/// role: a reader could guess from it who writes in the organisation's voice.
#[utoipa::path(
    get, path = "/{id}/shown-members", tag = "organisations",
    params(
        ("id" = String, Path, description = "The organisation, 32 hex digits."),
        ("cursor" = Option<String>, Query, description = "A cursor from the previous page."),
        ("limit" = Option<u32>, Query, description = "1 to 100, by default 50.", minimum = 1, maximum = 100),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page.", body = ShownMemberPage),
        (status = 400, description = "`invalid_cursor`, `invalid_limit` or `malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`: there is no public page.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn list_shown_members(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<ShownMemberPage>, Failure> {
    let org = org_id(path)?;
    let (after, limit) = page_query::<Code>(&signed, members::CURSOR_SHOWN)?;
    let caller = signed.caller().account();
    let page = members::shown(state.pool(), standing(&state)?, &caller, &org, after, limit).await?;
    Ok(Json(ShownMemberPage {
        members: page
            .items
            .iter()
            .map(|account| ShownMember {
                account: hex(account),
            })
            .collect(),
        next_cursor: page.next,
    }))
}

/// The organisations a person shows.
///
/// Everyone who is signed in reads which organisations with a public page a
/// person belongs to, in pages, by the id of the organisation. It leaves out
/// memberships that the person hides, whoever asks, and answers for an account
/// that nobody has as for one without organisations.
#[utoipa::path(
    get, path = "/of/{account}", tag = "organisations",
    params(
        ("account" = String, Path, description = "The person, 32 hex digits."),
        ("cursor" = Option<String>, Query, description = "A cursor from the previous page."),
        ("limit" = Option<u32>, Query, description = "1 to 100, by default 50.", minimum = 1, maximum = 100),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page.", body = FoundPage),
        (status = 400, description = "`invalid_cursor`, `invalid_limit` or `malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted the caller's account.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn list_organisations_of(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<FoundPage>, Failure> {
    let person = AccountId::from_bytes(path_id(path, "An account id is 32 lowercase hex digits.")?);
    let (after, limit) = page_query::<Code>(&signed, members::CURSOR_OF)?;
    let caller = signed.caller().account();
    let page = members::shown_of(
        state.pool(),
        standing(&state)?,
        &caller,
        &person,
        after,
        limit,
    )
    .await?;
    found(&state, page).await
}

/// Hide your membership.
///
/// A member hides that they belong to the organisation, or shows it again. A
/// hidden membership shows on no page and no profile, and only the owners and
/// admins still see it. A post that the member attaches to the organisation
/// shows there under their name all the same, and whoever they invited sees who
/// it was. A suspended account can hide its membership, and not show it.
#[utoipa::path(
    put, path = "/{id}/membership", tag = "organisations",
    params(("id" = String, Path, description = "The organisation, 32 hex digits.")),
    request_body = MembershipInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The membership after the change.", body = MemberEntry),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn set_membership(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<MemberEntry>, Failure> {
    let org = org_id(path)?;
    no_query::<Code>(&signed)?;
    let input: MembershipInput = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body is not a valid JSON object with hidden."))?;
    if !input.hidden {
        signed.caller().refuse_suspended()?;
    }
    let caller = signed.caller().account();
    let standing = standing(&state)?;
    let changed = members::set_hidden(state.pool(), standing, &caller, &org, input.hidden).await?;
    Ok(Json(entry(changed)))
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
    let changed = members::set_role(
        state.pool(),
        standing(&state)?,
        accounts(&state)?,
        &signed.caller(),
        &org,
        &AccountId::from_bytes(account),
        role,
    )
    .await?;
    Ok(Json(entry(changed)))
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
