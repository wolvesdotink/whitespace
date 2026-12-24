//! The reads of public pages that nobody signs: the search, and one page by
//! its id.

use axum::Json;
use axum::extract::{RawQuery, State};
use axum::response::{IntoResponse, Response};
use ws_core::{
    AppState, Page, PathId, Problem, Reader, hex, search_page_query, shown_pictures,
    sign_in_required,
};
use ws_protocol::AccountId;

use super::bodies::{FoundOrganisation, FoundPage};
use super::{org_id, picture, standing};
use crate::error::Failure;
use crate::text::refused_search;
use crate::{search, store};

/// Search organisations by name.
///
/// Finds the organisations whose public page everyone who is signed in can
/// read and whose name has every word of the query as the start of a word,
/// without regard to case. The newest verification comes first.
///
/// The route is unsigned, so the hub does not learn who searched, and needs a
/// reading pass, as the page of an organisation needs an account. The request
/// log records only the route, not the query.
#[utoipa::path(
    get, path = "/search", tag = "organisations",
    params(
        ("q" = String, Query, description = "The search query, 2 to 100 characters. Words past the 8th are ignored."),
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before."),
        ("limit" = Option<u32>, Query, description = "1 to 100, by default 50.", minimum = 1, maximum = 100),
    ),
    security((), ("whitespace_reading_pass" = [])),
    responses(
        (status = 200, description = "One page of the matches.", body = FoundPage),
        (status = 400, description = "`query_too_short`, `invalid_cursor`, `invalid_limit` or \
            `malformed`: the query or a parameter breaks another rule.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "`sign_in_required`: the request carries no reading pass. \
            `reading_pass_refused`: the reading pass ended or is not one of this hub.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn search_organisations(
    State(state): State<AppState>,
    reader: Reader,
    RawQuery(query): RawQuery,
) -> Result<Response, Failure> {
    if !reader.is_signed_in() {
        return Ok(sign_in_required());
    }
    let (text, after, limit) = search_page_query(query.as_deref(), search::CURSOR, refused_search)?;
    let page = search::search(state.pool(), standing(&state)?, &text, after, limit).await?;
    Ok(found(&state, page).await?.into_response())
}

/// Organisations that everyone who is signed in can open.
pub(super) async fn found(
    state: &AppState,
    page: Page<search::Match>,
) -> Result<Json<FoundPage>, Failure> {
    let ids = page.items.iter().map(|(id, ..)| AccountId::from_bytes(*id));
    let ids: Vec<_> = ids.collect();
    let mut conn = state.pool().acquire().await?;
    let mut pictures = shown_pictures(state, &mut conn, &ids).await?;
    let organisations = page.items.into_iter();
    Ok(Json(FoundPage {
        organisations: organisations
            .map(|(id, name, website, _)| FoundOrganisation {
                id: hex(&id),
                name,
                website,
                picture: pictures.remove(&AccountId::from_bytes(id)),
            })
            .collect(),
        next_cursor: page.next,
    }))
}

/// Read what names an organisation.
///
/// Returns the name, the website and the picture of an organisation whose public page
/// everyone who is signed in can read. For any other, and for an id that does
/// not exist, the same 404, also to its members.
///
/// The route is unsigned, so the hub does not learn who reads what an
/// organisation published, and needs a reading pass, as its page needs an
/// account.
#[utoipa::path(
    get, path = "/{id}/page", tag = "organisations",
    params(("id" = String, Path, description = "The organisation, 32 hex digits.")),
    security((), ("whitespace_reading_pass" = [])),
    responses(
        (status = 200, description = "The organisation.", body = FoundOrganisation),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "`sign_in_required`: the request carries no reading pass. \
            `reading_pass_refused`: the reading pass ended or is not one of this hub.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn organisation_page(
    State(state): State<AppState>,
    reader: Reader,
    path: PathId,
) -> Result<Response, Failure> {
    if !reader.is_signed_in() {
        return Ok(sign_in_required());
    }
    let id = org_id(path)?;
    let page = store::public_page(state.pool(), standing(&state)?, &id).await?;
    let website = page
        .website
        .ok_or(Failure::Internal("a verified organisation has no website"))?;
    Ok(Json(FoundOrganisation {
        id: hex(&id),
        name: page.name,
        website,
        picture: picture(&state, &id).await?,
    })
    .into_response())
}
