//! The routes of a project's members.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use ws_core::{
    AppState, PathId, PathIds, Problem, SignedRequest, hex, organisation_page_query,
    organisation_query, path_ids,
};
use ws_protocol::AccountId;

use super::bodies::{ProjectMemberEntry, ProjectMemberPage, ProjectSetRoleInput};
use super::{ORGANISATION, ORGANISATION_IN, kind, malformed, project_id};
use crate::acting::Acting;
use crate::error::{Code, Failure};
use crate::{members, store};

fn entry(member: store::Member) -> ProjectMemberEntry {
    ProjectMemberEntry {
        account: hex(member.account.as_bytes()),
        kind: kind(member.kind),
        role: store::role_name(member.role).to_owned(),
        joined_at: member.joined_at.unix_timestamp(),
    }
}

/// The members of a project.
///
/// For every member, and for everyone once the project is public and while no
/// moderator removed its page, newest first, in pages, with no count. Who is not a member may get a page with
/// fewer entries than `limit` before the last one: accounts that are deleted
/// or closed are left out for them.
#[utoipa::path(
    get,
    path = "/{id}/members",
    tag = "projects",
    params(
        ("id" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many entries a page holds at most, by default 50.", minimum = 1, maximum = 100),
        ("organisation" = Option<String>, Query, description = ORGANISATION_IN),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page of the project's members.", body = ProjectMemberPage),
        (status = 400, description = "`invalid_cursor`, `invalid_limit`, or `malformed`: an id or another parameter is wrong.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`: the caller does not act for this organisation there. `not_found`: the project does not exist, or it is private and the caller is not a member.", body = Problem, content_type = "application/problem+json"),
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
    let (after, limit) = organisation_page_query::<Code>(&signed, members::CURSOR)?;
    let page = members::list(&Acting::new(&state, &signed)?, &project, after, limit).await?;
    Ok(Json(ProjectMemberPage {
        members: page.items.into_iter().map(entry).collect(),
        next_cursor: page.next,
    }))
}

/// Set a member's role, or hand the project over.
///
/// The owner or an admin makes a member who is not the owner `contributor`
/// or `admin`, and any member but the owner may lower their own role. The
/// owner hands the project over by making another member `owner`, and
/// becomes an admin. The role a member already has changes nothing.
#[utoipa::path(
    put,
    path = "/{id}/members/{account}",
    tag = "projects",
    params(
        ("id" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("account" = String, Path, description = "The member, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = ORGANISATION_IN),
    ),
    request_body = ProjectSetRoleInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The membership after the change.", body = ProjectMemberEntry),
        (status = 400, description = "`malformed`: an id or the body does not parse, or the query has another parameter than `organisation`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`: the caller's role does not allow this change. `device_too_new`: the owner signed in on this device less than 14 days ago, and cannot hand the project over.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`: the caller does not act for this organisation there. `not_found`: the project does not exist, or the caller or the account is not a member.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`last_owner`: the owner hands the project over before they step down. `project_archived`. `page_not_public`: the new owner is an organisation without a public page.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted this account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`invalid_role`: the role does not exist, or only the owner may give it.", body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn set_project_member_role(
    State(state): State<AppState>,
    path: PathIds,
    signed: SignedRequest,
) -> Result<Json<ProjectMemberEntry>, Failure> {
    let (project, account) = path_ids::<Code>(path)?;
    organisation_query::<Code>(&signed)?;
    let input: ProjectSetRoleInput = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body is not a valid JSON object with role."))?;
    let role = store::parse_role(&input.role).ok_or_else(|| {
        Failure::refuse(Code::InvalidRole, "role is contributor, admin or owner.")
    })?;
    let member = members::set_role(
        &Acting::new(&state, &signed)?,
        &project,
        &AccountId::from_bytes(account),
        role,
    )
    .await?;
    Ok(Json(entry(member)))
}

/// Remove a member from a project.
///
/// The owner or an admin removes a member who is not the owner. A new device
/// removes nobody who accepted a share of the project's money. A caller who is not a member gets 204 whatever exists, and so does a repeat.
#[utoipa::path(
    delete,
    path = "/{id}/members/{account}",
    tag = "projects",
    params(
        ("id" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("account" = String, Path, description = "The member, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = ORGANISATION_IN),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The account is not a member any more."),
        (status = 400, description = "`malformed`: an id does not parse, or the query has another parameter than `organisation`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`: the caller is a contributor, or the account is the owner. `device_too_new`: the caller signed in on this device less than 14 days ago, and the account accepted a share of the project's money.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`: the caller does not act for this organisation there.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`last_owner`: the owner tries to remove themselves. `project_archived`. `part_open`: the account is a side of the project's collaboration, and a part of it is open.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted this account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn remove_project_member(
    State(state): State<AppState>,
    path: PathIds,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let (project, account) = path_ids::<Code>(path)?;
    organisation_query::<Code>(&signed)?;
    let account = AccountId::from_bytes(account);
    if account != signed.caller().account() {
        signed.caller().refuse_suspended()?;
    }
    members::remove(&Acting::new(&state, &signed)?, &project, &account).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Leave a project.
///
/// A member ends their own membership. The owner hands the project over or
/// archives it first. A caller who is not a member gets 204.
#[utoipa::path(
    post,
    path = "/{id}/leave",
    tag = "projects",
    params(
        ("id" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The caller is not a member any more."),
        (status = 400, description = "`malformed`: the id does not parse, or the query has another parameter than `organisation`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`device_too_new`: the owner signed in on this device less than 14 days ago.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`: the caller is no owner or admin of an organisation with this id.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`last_owner`: the caller is the owner of a project that is not archived. `part_open`: the caller is a side of the project's collaboration, and a part of it is open.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted this account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn leave_project(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let project = project_id(path)?;
    organisation_query::<Code>(&signed)?;
    members::leave(&Acting::new(&state, &signed)?, &project).await?;
    Ok(StatusCode::NO_CONTENT)
}
