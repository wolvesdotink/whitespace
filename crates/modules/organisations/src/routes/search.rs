//! `GET /organisations/search`.

use axum::Json;
use axum::extract::{RawQuery, State};
use axum::response::{IntoResponse, Response};
use ws_core::{AppState, Page, Problem, Reader, hex, search_page_query, sign_in_required};

use super::bodies::{FoundOrganisation, FoundPage};
use super::standing;
use crate::error::Failure;
use crate::search;
use crate::text::refused_search;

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
        ("q" = String, Query, description = "The search query, 2 to 100 characters, at most 8 terms."),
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
    Ok(found(page).into_response())
}

/// Organisations that everyone who is signed in can open.
pub(super) fn found(page: Page<search::Match>) -> Json<FoundPage> {
    let organisations = page.items.into_iter();
    Json(FoundPage {
        organisations: organisations
            .map(|(id, name, website, _)| FoundOrganisation {
                id: hex(&id),
                name,
                website,
            })
            .collect(),
        next_cursor: page.next,
    })
}
