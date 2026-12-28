//! The HTTP routes of the projects module, mounted under `/projects`.
//!
//! Every route but the search is signed. Someone who may not know that a project exists
//! gets the answer for an id that does not exist.

mod bodies;
mod fund;
mod invitations;
mod members;
mod named;
mod search;

use axum::Json;
use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::map_response;
use axum::response::{IntoResponse, Response};
use time::OffsetDateTime;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AppState, LimitClass, PageKind, PathId, Problem, ProjectsOpen, SignedRequest, created, hex,
    limited, open_to_closed, open_to_suspended, organisation_page_query, organisation_query,
    parse_hex, path_id, shown_pictures, told_among,
};
use ws_protocol::AccountId;

pub use bodies::*;
pub use fund::{FundEntryInput, FundPurposeInput};

use crate::acting::Acting;
use crate::error::{Code, Failure};
use crate::{store, text};

/// The largest body a route that takes one reads: above two names of 60 and
/// two descriptions of 300 grapheme clusters of 16 characters of 4 bytes and
/// ten links of 200 characters, the new ones and those they replace.
const BODY_LIMIT: usize = 50_000;

/// The routes.
pub(crate) fn router() -> OpenApiRouter<AppState> {
    let with_body = OpenApiRouter::default()
        .routes(limited(LimitClass::ProjectWrite, routes!(create_project)))
        .routes(limited(
            LimitClass::ProjectWrite,
            routes!(set_project_words),
        ))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(invitations::invite_to_project),
        ))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(members::set_project_member_role),
        ))
        .routes(limited(
            LimitClass::ProjectWrite,
            routes!(fund::set_fund_purpose),
        ))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(fund::add_fund_entry),
        ))
        .layer(DefaultBodyLimit::max(BODY_LIMIT));
    // A body of one byte or more gets 413 before the signature is checked.
    let without_body = OpenApiRouter::default()
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(invitations::accept_project_invitation),
        ))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(invitations::remove_project_invitation),
        ))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(members::remove_project_member),
        ))
        .routes(open_to_closed(open_to_suspended(limited(
            LimitClass::InvitationWrite,
            routes!(members::leave_project),
        ))))
        .routes(limited(LimitClass::ProjectWrite, routes!(archive_project)))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(fund::take_fund_entry_back),
        ))
        .routes(limited(LimitClass::ProjectWrite, routes!(publish_project)))
        .routes(open_to_suspended(limited(
            LimitClass::ProjectWrite,
            routes!(call_off_project),
        )))
        .routes(limited(LimitClass::AccountRead, routes!(get_project)))
        .routes(limited(LimitClass::AccountRead, routes!(list_my_projects)))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(invitations::list_my_project_invitations),
        ))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(invitations::list_project_invitations),
        ))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(members::list_project_members),
        ))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(named::list_named_people),
        ))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(named::list_projects_named_in),
        ))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(named::name_person),
        ))
        .routes(open_to_suspended(limited(
            LimitClass::InvitationWrite,
            routes!(named::take_name_back),
        )))
        .routes(limited(
            LimitClass::ProfileSearch,
            routes!(search::search_projects),
        ))
        .layer(DefaultBodyLimit::max(0));
    with_body.merge(without_body).layer(map_response(no_store))
}

/// The parameter that names the organisation a request acts for.
const ORGANISATION: &str = "The id of the organisation to act for, 32 lowercase hex digits. The caller is an owner or admin of it, else 404 `organisation_not_found`. Without it, the caller acts for themselves.";

/// [`ORGANISATION`] for a request about one project, which also those make whom
/// the organisation named there.
const ORGANISATION_IN: &str = "The id of the organisation to act for, 32 lowercase hex digits. The caller is an owner or admin of it, or a member whom it named for this project, else 404 `organisation_not_found`. Without it, the caller acts for themselves.";

fn kind(kind: i16) -> PageKind {
    match kind {
        store::ORGANISATION => PageKind::Organisation,
        _ => PageKind::Person,
    }
}

async fn no_store(mut response: Response) -> Response {
    response
        .headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    response
}

fn malformed(detail: &'static str) -> Failure {
    Failure::refuse(Code::Malformed, detail)
}

/// The project id of a path.
fn project_id(path: PathId) -> Result<[u8; 16], Failure> {
    path_id(path, "A project id is 32 lowercase hex digits.")
}

async fn view(state: &AppState, project: store::Project) -> Result<ProjectViewResponse, Failure> {
    let page = AccountId::from_bytes(project.id);
    let mut conn = state.pool().acquire().await?;
    let mut pictures = shown_pictures(state, &mut conn, &[page]).await?;
    let told = told_among(state.content_cases(), &mut conn, project.removed_by).await?;
    let with_part = store::public_with_part(state, &mut conn, &[project.id]).await?;
    Ok(ProjectViewResponse {
        picture: pictures.remove(&page),
        id: hex(&project.id),
        name: project.name,
        description: project.description,
        links: project.links,
        created_at: project.created_at.unix_timestamp(),
        is_private: project.is_private,
        public_at: project.public_at.map(OffsetDateTime::unix_timestamp),
        public_is_final: project.is_final,
        public_with_part: !with_part.is_empty(),
        part_from: (project.part_from)
            .filter(|_| !with_part.is_empty())
            .map(OffsetDateTime::unix_timestamp),
        removed_by_cases: told.iter().map(|case| hex(case)).collect(),
        page_down: project.is_down,
        archived_at: project.archived_at.map(OffsetDateTime::unix_timestamp),
        role: project.role.map(|role| store::role_name(role).to_owned()),
        owner: project.owner.map(|(account, owner_kind)| ProjectOwner {
            account: hex(account.as_bytes()),
            kind: kind(owner_kind),
        }),
    })
}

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
    params(("organisation" = Option<String>, Query, description = ORGANISATION)),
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
                           not 32 lowercase hex digits, or the query has another parameter than `organisation`. \
                           `name_too_short`, `name_too_long`, `name_bad_characters`, `name_check_mark`: \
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
            status = 404,
            description = "`organisation_not_found`: the caller is no owner or admin of an \
                           organisation with this id. `not_found`: the creation key was \
                           used before, and the caller is no longer a member of that project.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 409,
            description = "`project_limit_reached`: the caller already owns 25 or \
                           more projects. `page_not_public`: the organisation has no \
                           public page.",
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
    organisation_query::<Code>(&signed)?;
    let input: CreateProjectInput = serde_json::from_slice(signed.body()).map_err(|_| {
        malformed("The body is not a valid JSON object with name, description and creation_key.")
    })?;
    let name = text::name(&input.name)?;
    let description = text::description(&input.description)?;
    let client_key = parse_hex(input.creation_key.as_bytes()).ok_or_else(|| {
        malformed("creation_key is 32 lowercase hex digits the client drew at random.")
    })?;
    let (stored, new) = store::create(
        &Acting::new(&state, &signed)?,
        &client_key,
        &name,
        &description,
    )
    .await?;
    let view = view(&state, stored).await?;
    if new {
        created(&format!("/projects/{}", view.id), view)
    } else {
        Ok(Json(view).into_response())
    }
}

/// Read one project.
///
/// Returns the project if the caller is a member, or if the project is public
/// and no moderator removed its page. For anyone else, and for an id that does not exist, the same 404 with the
/// same body and headers, so the route tells nobody whether a project exists.
#[utoipa::path(
    get,
    path = "/{id}",
    tag = "projects",
    params(
        ("id" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = ORGANISATION_IN),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The project, as the caller sees it.", body = ProjectViewResponse),
        (
            status = 400,
            description = "`malformed`: the id is not 32 lowercase hex digits, \
                           or the query has another parameter than `organisation`.",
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
            description = "`organisation_not_found`: the caller does not act for \
                           this organisation there. `not_found`: the project does not exist, or it is \
                           private and the caller is not a member.",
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
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<ProjectViewResponse>, Failure> {
    let id = project_id(path)?;
    organisation_query::<Code>(&signed)?;
    let found = store::get(&Acting::new(&state, &signed)?, &id).await?;
    Ok(Json(view(&state, found).await?))
}

/// Change the name, the description and the links.
///
/// The owner or an admin replaces them. Without `links` in the body, the links
/// stay as they are. If neither the words named in `replaces` nor the new ones
/// stand, nothing changes.
#[utoipa::path(
    put,
    path = "/{id}",
    tag = "projects",
    params(
        ("id" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = ORGANISATION_IN),
    ),
    request_body = ProjectWordsInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The project after the change.", body = ProjectViewResponse),
        (status = 400, description = "`malformed`, `name_too_short`, `name_too_long`, `name_bad_characters`, `name_check_mark`, `description_too_long`, `description_bad_characters`, `too_many_line_breaks`, `invalid_links`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`: the caller is a contributor.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`: the caller does not act for this organisation there. `not_found`: the project does not exist, or the caller is not a member.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`words_changed`, `project_archived`.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted this account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn set_project_words(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<ProjectViewResponse>, Failure> {
    let id = project_id(path)?;
    organisation_query::<Code>(&signed)?;
    let input: ProjectWordsInput = serde_json::from_slice(signed.body()).map_err(|_| {
        malformed("The body is not a valid JSON object with name, description and replaces.")
    })?;
    let name = text::name(&input.name)?;
    let description = text::description(&input.description)?;
    let links = input.links.as_deref().map(text::links).transpose()?;
    let old = input.replaces;
    let changed = store::set_words(
        &Acting::new(&state, &signed)?,
        &id,
        (&name, &description, links.as_deref()),
        (&old.name, &old.description, old.links.as_deref()),
    )
    .await?;
    Ok(Json(view(&state, changed).await?))
}

/// Archive a project.
///
/// The owner archives the project for good. Whoever could read it still
/// can. It takes no invitation and no change of its members, except that
/// they may leave, and its open invitations go. One that was to go public
/// stays private. A repeat answers 204.
#[utoipa::path(
    post,
    path = "/{id}/archive",
    tag = "projects",
    params(
        ("id" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The project is archived."),
        (status = 400, description = "`malformed`: the id does not parse, or the query has another parameter than `organisation`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`: the caller is not the owner. `device_too_new`: the owner signed in on this device less than 14 days ago.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`: the caller is no owner or admin of an organisation with this id. `not_found`: the project does not exist, or the caller is not a member.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`part_open`: a part of the project's collaboration is open.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted this account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn archive_project(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let id = project_id(path)?;
    organisation_query::<Code>(&signed)?;
    store::archive(&Acting::new(&state, &signed)?, &id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Announce that a project goes public.
///
/// Seven days later everyone may read its page and who its members are, with
/// their roles, for good, unless a moderator removes the page. Every member is told at once, so that whoever does
/// not want to be named there can leave before, and the owner can call off
/// what a stolen device announced. A repeat changes nothing.
#[utoipa::path(
    put,
    path = "/{id}/publication",
    tag = "projects",
    params(
        ("id" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The project, with the time it goes public or went public.", body = ProjectViewResponse),
        (status = 400, description = "`malformed`: the id does not parse, or the query has another parameter than `organisation`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`projects_closed`: no project of this hub goes public yet. `forbidden`: the caller is not the owner. `device_too_new`: the owner signed in on this device less than 14 days ago.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`: the caller is no owner or admin of an organisation with this id. `not_found`: the project does not exist, or the caller is not a member.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`project_archived`: also for one that is public.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted this account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn publish_project(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<ProjectViewResponse>, Failure> {
    let id = project_id(path)?;
    organisation_query::<Code>(&signed)?;
    if state.extension::<ProjectsOpen>().is_none() {
        return Err(Failure::refuse(
            Code::ProjectsClosed,
            "No project of this hub goes public yet.",
        ));
    }
    let found = store::publish(&Acting::new(&state, &signed)?, &id).await?;
    Ok(Json(view(&state, found).await?))
}

/// Call off that a project goes public.
///
/// The owner may do so until the project is public, also from a device they
/// just signed in on and while their account is suspended. A repeat changes
/// nothing.
#[utoipa::path(
    delete,
    path = "/{id}/publication",
    tag = "projects",
    params(
        ("id" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The project, which stays private.", body = ProjectViewResponse),
        (status = 400, description = "`malformed`: the id does not parse, or the query has another parameter than `organisation`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`: the caller is not the owner.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`: the caller is no owner or admin of an organisation with this id. `not_found`: the project does not exist, or the caller is not a member.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`project_public`: the project is public already, and stays so.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted this account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn call_off_project(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<ProjectViewResponse>, Failure> {
    let id = project_id(path)?;
    organisation_query::<Code>(&signed)?;
    let found = store::call_off(&Acting::new(&state, &signed)?, &id).await?;
    Ok(Json(view(&state, found).await?))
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
        ("organisation" = Option<String>, Query, description = ORGANISATION),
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
            status = 404,
            description = "`organisation_not_found`: the caller is no owner or admin of an \
                           organisation with this id.",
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
    let (after, limit) = organisation_page_query::<Code>(&signed, store::CURSOR_MINE)?;
    let page = store::list(&Acting::new(&state, &signed)?, after, limit).await?;
    Ok(Json(ProjectPage {
        projects: page
            .items
            .into_iter()
            .map(|(id, name, role, _, archived_at)| ProjectEntry {
                id: hex(&id),
                name,
                archived_at: archived_at.map(OffsetDateTime::unix_timestamp),
                role: store::role_name(role).to_owned(),
            })
            .collect(),
        next_cursor: page.next,
    }))
}
