//! The routes by which an organisation names members of its own to act for it in
//! a project.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use time::OffsetDateTime;
use ws_core::{
    AppState, PathId, PathIds, Problem, SignedRequest, hex, organisation_query, page_query,
    path_ids,
};
use ws_protocol::AccountId;

use super::bodies::{NamedPeople, NamedProject, NamedProjectPage};
use super::{malformed, project_id};
use crate::acting::Acting;
use crate::error::{Code, Failure};
use crate::{named, store};

/// The parameter that names the organisation these routes are about.
const ORGANISATION: &str = "The id of the organisation, 32 lowercase hex digits.";

/// Refuses a request that names no organisation: a person names nobody.
fn for_organisation(signed: &SignedRequest) -> Result<(), Failure> {
    if organisation_query::<Code>(signed)? {
        return Ok(());
    }
    Err(malformed("The query names the organisation."))
}

/// Whom an organisation named to act for it in a project.
///
/// For its owners and admins, who act for it anyway and are not in the list
/// unless somebody named them. No other member of the project learns of it.
#[utoipa::path(
    get,
    path = "/{id}/named",
    tag = "projects",
    params(
        ("id" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("organisation" = String, Query, description = ORGANISATION),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The people the organisation named.", body = NamedPeople),
        (status = 400, description = "`malformed`: the id does not parse, or the query is not one `organisation`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`: the caller is no owner or admin of an organisation with this id. `not_found`: the project does not exist, or the organisation is not a member.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted this account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn list_named_people(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<NamedPeople>, Failure> {
    let project = project_id(path)?;
    for_organisation(&signed)?;
    let people = named::list(&Acting::new(&state, &signed)?, &project).await?;
    Ok(Json(NamedPeople {
        people: people.iter().map(|one| hex(one.as_bytes())).collect(),
    }))
}

/// Name a member of the organisation to act for it in a project.
///
/// An owner or admin of the organisation names somebody who belongs to it. They
/// then read the project and do for the organisation what an admin of the project
/// may, as far as its role goes. Joining, leaving, what the owner of a project alone
/// decides, and naming others stay with the owners and admins. To post there in
/// the name of the organisation they need the role of an editor in it. A repeat
/// changes nothing.
#[utoipa::path(
    put,
    path = "/{id}/named/{account}",
    tag = "projects",
    params(
        ("id" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("account" = String, Path, description = "The member of the organisation, 32 lowercase hex digits."),
        ("organisation" = String, Query, description = ORGANISATION),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The person acts for the organisation there."),
        (status = 400, description = "`malformed`: an id does not parse, or the query is not one `organisation`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`: the caller is no owner or admin of an organisation with this id. `not_found`: the project does not exist, or the organisation is not a member.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`named_limit_reached`: the organisation named 20 members for this project. `project_archived`.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted this account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`not_a_member`: the account is no member of the organisation.", body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn name_person(
    State(state): State<AppState>,
    path: PathIds,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let (project, account) = path_ids::<Code>(path)?;
    for_organisation(&signed)?;
    let person = AccountId::from_bytes(account);
    named::name(&Acting::new(&state, &signed)?, &project, &person).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Take back that somebody acts for the organisation in a project.
///
/// An owner or admin of the organisation, or the person who was named, also while
/// suspended. Answers 204 also when there is nothing to take back.
#[utoipa::path(
    delete,
    path = "/{id}/named/{account}",
    tag = "projects",
    params(
        ("id" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("account" = String, Path, description = "The person who was named, 32 lowercase hex digits."),
        ("organisation" = String, Query, description = ORGANISATION),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The person is not named there any more."),
        (status = 400, description = "`malformed`: an id does not parse, or the query is not one `organisation`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`: the caller is no owner or admin of an organisation with this id, or takes back their own name and is no member of it.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted this account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn take_name_back(
    State(state): State<AppState>,
    path: PathIds,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let (project, account) = path_ids::<Code>(path)?;
    for_organisation(&signed)?;
    let person = AccountId::from_bytes(account);
    named::unname(&Acting::new(&state, &signed)?, &project, &person).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The projects in which organisations named the caller.
///
/// The latest first, in pages, each with the organisation the caller acts for
/// there. A page can hold fewer entries than `limit` before the last one.
#[utoipa::path(
    get,
    path = "/named",
    tag = "projects",
    params(
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many entries a page holds at most, by default 50.", minimum = 1, maximum = 100),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page of the projects.", body = NamedProjectPage),
        (status = 400, description = "`invalid_cursor`, `invalid_limit`, or `malformed`: the query has another parameter.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted this account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn list_projects_named_in(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<NamedProjectPage>, Failure> {
    let (after, limit) = page_query::<Code>(&signed, named::CURSOR)?;
    let page = named::mine(&Acting::new(&state, &signed)?, after, limit).await?;
    let entry = |(id, name, organisation, role, _, archived_at): named::Named| NamedProject {
        id: hex(&id),
        name,
        organisation: hex(&organisation),
        role: store::role_name(role.min(store::ROLE_ADMIN)).to_owned(),
        archived_at: archived_at.map(OffsetDateTime::unix_timestamp),
    };
    Ok(Json(NamedProjectPage {
        projects: page.items.into_iter().map(entry).collect(),
        next_cursor: page.next,
    }))
}
