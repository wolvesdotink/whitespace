//! The HTTP routes of the organisations module, mounted under `/organisations`.
//!
//! Every route but the two in `search` is signed. Someone who may not know that an organisation exists
//! gets the answer for an id that does not exist.

mod bodies;
mod drafts;
mod invitations;
mod members;
mod search;
mod verification;
mod voice;

use std::sync::Arc;

use axum::extract::{DefaultBodyLimit, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::middleware::map_response;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AccountStanding, AppState, BlockCheck, LimitClass, OrganisationAccounts, PathId, Problem,
    SignedRequest, created, hex, limited, no_query, open_to_suspended, page_query, parse_hex,
    path_id, shown_pictures, told_among,
};
use ws_protocol::AccountId;
use ws_protocol::limits::MAX_ENVELOPE_LEN;

pub use bodies::*;

use crate::error::{Code, Failure};
use crate::verification::WebsiteReader;
use crate::{store, text};

/// The largest body a route that takes one reads: above the three texts of a
/// legal notice, each of 300 grapheme clusters of 16 characters of 4 bytes.
const BODY_LIMIT: usize = 58_000;

/// The largest body with a root key change: its envelope, with 1024 voice keys
/// and two signatures of the root keys, has 50 KB, and base64url a third more.
const CHANGE_LIMIT: usize = 72_000;

/// The largest body with a shared draft: what the envelope of a post has room for,
/// and the names of the members in JSON.
const DRAFT_LIMIT: usize = MAX_ENVELOPE_LEN + 16 * 1024;

/// The routes. `reader` fetches from the website of an organisation.
pub(crate) fn router(reader: Arc<dyn WebsiteReader>) -> OpenApiRouter<AppState> {
    let with_body = OpenApiRouter::default()
        .routes(limited(LimitClass::OrganisationWrite, routes!(create)))
        .routes(limited(LimitClass::OrganisationWrite, routes!(set_words)))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(invitations::invite),
        ))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(members::set_role),
        ))
        .routes(limited(
            LimitClass::OrganisationWrite,
            routes!(verification::set_legal_notice),
        ))
        .routes(limited(
            LimitClass::OrganisationWrite,
            routes!(verification::set_website),
        ))
        .routes(limited(
            LimitClass::OrganisationWrite,
            routes!(voice::approve_voice_key),
        ))
        .routes(limited(
            LimitClass::OrganisationWrite,
            routes!(voice::revoke_voice_key),
        ))
        .routes(open_to_suspended(limited(
            LimitClass::InvitationWrite,
            routes!(members::set_membership),
        )))
        .layer(DefaultBodyLimit::max(BODY_LIMIT));
    let with_change = OpenApiRouter::default()
        .routes(limited(
            LimitClass::OwnKeys,
            routes!(voice::change_organisation_root_key),
        ))
        .layer(Extension(Arc::clone(&reader)))
        .layer(DefaultBodyLimit::max(CHANGE_LIMIT));
    let with_draft = OpenApiRouter::default()
        .routes(limited(LimitClass::PostWrite, routes!(drafts::save_draft)))
        .layer(DefaultBodyLimit::max(DRAFT_LIMIT));
    // A body of one byte or more gets 413 before the signature is checked.
    let without_body = OpenApiRouter::default()
        .routes(limited(
            LimitClass::WebsiteCheck,
            routes!(verification::check_website),
        ))
        .layer(Extension(reader))
        .routes(limited(
            LimitClass::OrganisationWrite,
            routes!(verification::end_verification),
        ))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(invitations::accept_invitation),
        ))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(invitations::remove_invitation),
        ))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(members::remove_member),
        ))
        .routes(open_to_suspended(limited(
            LimitClass::InvitationWrite,
            routes!(members::leave_organisation),
        )))
        .routes(limited(LimitClass::AccountRead, routes!(get_one)))
        .routes(limited(
            LimitClass::ProfileSearch,
            routes!(search::search_organisations),
        ))
        .routes(limited(
            LimitClass::HandleLookup,
            routes!(search::organisation_page),
        ))
        .routes(limited(
            LimitClass::OrganisationWrite,
            routes!(delete_organisation),
        ))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(list_my_organisations),
        ))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(invitations::list_my_invitations),
        ))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(members::list_members),
        ))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(members::list_shown_members),
        ))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(members::list_organisations_of),
        ))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(invitations::list_org_invitations),
        ))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(drafts::list_drafts),
        ))
        .routes(limited(LimitClass::AccountRead, routes!(drafts::get_draft)))
        .routes(limited(
            LimitClass::PostWrite,
            routes!(drafts::delete_draft),
        ))
        .layer(DefaultBodyLimit::max(0));
    with_body
        .merge(with_change)
        .merge(with_draft)
        .merge(without_body)
        .layer(map_response(no_store))
}

fn standing(state: &AppState) -> Result<&dyn AccountStanding, Failure> {
    state
        .account_standing()
        .ok_or(Failure::Internal("the app has no account standing"))
}

fn accounts(state: &AppState) -> Result<&dyn OrganisationAccounts, Failure> {
    state.organisation_accounts().ok_or(Failure::Internal(
        "the app holds no accounts of organisations",
    ))
}

fn block_check(state: &AppState) -> Result<&dyn BlockCheck, Failure> {
    state
        .block_check()
        .ok_or(Failure::Internal("the app has no block check"))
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

/// The organisation id of a path.
fn org_id(path: PathId) -> Result<[u8; 16], Failure> {
    path_id(path, "An organisation id is 32 lowercase hex digits.")
}

/// The role of a body.
fn role(name: &str) -> Result<i16, Failure> {
    store::parse_role(name).ok_or_else(|| {
        Failure::refuse(Code::InvalidRole, "role is member, editor, admin or owner.")
    })
}

async fn view(state: &AppState, org: store::Organisation) -> Result<OrganisationView, Failure> {
    let page_down = org.role.is_some() && org.verified_at.is_some() && !org.removed_by.is_empty();
    let removed_by_cases = match org.role {
        Some(_) if !org.removed_by.is_empty() => {
            let mut conn = state.pool().acquire().await?;
            told_among(state.content_cases(), &mut conn, org.removed_by).await?
        }
        Some(_) | None => Vec::new(),
    };
    Ok(OrganisationView {
        picture: picture(state, &org.id).await?,
        id: hex(&org.id),
        name: org.name,
        description: org.description,
        links: org.links,
        verified: org.verified_at.is_some(),
        verified_at: org.verified_at.map(|at| at.unix_timestamp()),
        website: org.website,
        legal_notice: org.legal_notice,
        created_at: org.role.map(|_| org.created_at.unix_timestamp()),
        removed_by_cases: removed_by_cases.iter().map(|case| hex(case)).collect(),
        page_down,
        role: org.role.map(|role| store::role_name(role).to_owned()),
        hidden: org.hidden,
    })
}

/// The picture the page of `org` shows.
async fn picture(state: &AppState, org: &[u8; 16]) -> Result<Option<String>, Failure> {
    let page = AccountId::from_bytes(*org);
    let mut conn = state.pool().acquire().await?;
    let mut shown = shown_pictures(state, &mut conn, &[page]).await?;
    Ok(shown.remove(&page))
}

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
            `name_bad_characters`, `name_check_mark`, `description_too_long`, \
            `description_bad_characters`, \
            `too_many_line_breaks`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`.",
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
    no_query::<Code>(&signed)?;
    let input: CreateInput = serde_json::from_slice(signed.body()).map_err(|_| {
        malformed("The body is not a valid JSON object with name, description and creation_key.")
    })?;
    let name = text::name(&input.name)?;
    let description = text::description(&input.description)?;
    let client_key = parse_hex(input.creation_key.as_bytes()).ok_or_else(|| {
        malformed("creation_key is 32 lowercase hex digits the client drew at random.")
    })?;
    let (stored, new) = store::create(
        state.pool(),
        standing(&state)?,
        &signed.caller().account(),
        &client_key,
        &name,
        &description,
    )
    .await?;
    let view = view(&state, stored).await?;
    if new {
        created(&format!("/organisations/{}", view.id), view)
    } else {
        Ok(Json(view).into_response())
    }
}

/// Read one organisation.
///
/// Returns the organisation if the caller is a member, and its public page
/// to anyone else once it is verified, unless a moderator removed it. For
/// anyone else without a public page, and for an id that does not exist, the
/// same 404.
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
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<OrganisationView>, Failure> {
    let id = org_id(path)?;
    no_query::<Code>(&signed)?;
    let caller = signed.caller().account();
    let found = store::get(state.pool(), standing(&state)?, &caller, &id).await?;
    Ok(Json(view(&state, found).await?))
}

/// Change the name, the description and the links.
///
/// An admin or owner replaces them. Without `links` in the body, the links stay as they
/// are. A verified organisation stays verified, and its page shows the new
/// words at once. If neither the words named in `replaces` nor the new ones
/// stand, nothing changes.
#[utoipa::path(
    put, path = "/{id}", tag = "organisations",
    params(("id" = String, Path, description = "The organisation, 32 hex digits.")),
    request_body = WordsInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The organisation after the change.", body = OrganisationView),
        (status = 400, description = "`malformed`, `name_too_short`, `name_too_long`, \
            `name_bad_characters`, `name_check_mark`, `description_too_long`, \
            `description_bad_characters`, \
            `too_many_line_breaks`, `invalid_links`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`words_changed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn set_words(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<OrganisationView>, Failure> {
    let org = org_id(path)?;
    no_query::<Code>(&signed)?;
    let input: WordsInput = serde_json::from_slice(signed.body()).map_err(|_| {
        malformed("The body is not a valid JSON object with name, description and replaces.")
    })?;
    let name = text::name(&input.name)?;
    let description = text::description(&input.description)?;
    let links = input.links.as_deref().map(text::links).transpose()?;
    let old = input.replaces;
    let caller = signed.caller().account();
    let changed = store::set_words(
        state.pool(),
        standing(&state)?,
        &caller,
        &org,
        (&name, &description, links.as_deref()),
        (&old.name, &old.description, old.links.as_deref()),
    )
    .await?;
    Ok(Json(view(&state, changed).await?))
}

/// Delete an organisation.
///
/// An owner closes the organisation for good, also while it has other owners
/// and members: the page, the memberships, the invitations and the account
/// with its voice keys go. A caller
/// who is not a member always gets 204, so a repeat succeeds and the route
/// tells nobody whether the organisation exists.
#[utoipa::path(
    delete, path = "/{id}", tag = "organisations",
    params(("id" = String, Path, description = "The organisation, 32 hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The organisation is gone, or the caller is not a member."),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`. `device_too_new`: the owner signed in on \
            this device less than 14 days ago.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn delete_organisation(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let org = org_id(path)?;
    no_query::<Code>(&signed)?;
    let (standing, accounts) = (standing(&state)?, accounts(&state)?);
    store::delete(state.pool(), standing, accounts, &signed.caller(), &org).await?;
    Ok(StatusCode::NO_CONTENT)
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
    let (after, limit) = page_query::<Code>(&signed, store::CURSOR_MINE)?;
    let caller = signed.caller().account();
    let page = store::list(state.pool(), standing(&state)?, &caller, after, limit).await?;
    Ok(Json(OrganisationPage {
        organisations: page
            .items
            .into_iter()
            .map(|(id, name, role, _, others, hidden)| OrganisationEntry {
                id: hex(&id),
                name,
                role: store::role_name(role).to_owned(),
                // As `store::erase` does it.
                on_account_deletion: match others {
                    None | Some(store::ROLE_OWNER) => None,
                    Some(store::ROLE_ADMIN) => Some(OnAccountDeletion::PassesToAdmin),
                    Some(_) => Some(OnAccountDeletion::Closes),
                },
                hidden,
            })
            .collect(),
        next_cursor: page.next,
    }))
}
