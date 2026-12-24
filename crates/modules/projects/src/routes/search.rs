//! `GET /projects/search`.

use axum::Json;
use axum::extract::{RawQuery, State};
use axum::response::{IntoResponse, Response};
use ws_core::{
    AppState, Problem, Reader, hex, ordered_search_query, shown_pictures, sign_in_required,
};
use ws_protocol::AccountId;

use super::bodies::{FoundProject, FoundProjectPage};
use crate::error::Failure;
use crate::search;

/// Search public projects by name.
///
/// Finds the projects whose page everyone who is signed in can read and whose
/// name has every word of the query as the start of a word, without regard to
/// case. The project that went public last comes first, or with `sort=oldest`
/// the one that did so first.
///
/// The route is unsigned, so the hub does not learn who searched, and needs a
/// reading pass, as the page of a project needs an account. The request log
/// records only the route, not the query.
#[utoipa::path(
    get, path = "/search", tag = "projects",
    params(
        ("q" = String, Query, description = "The search query. Any text is one: the first 8 words of its first 100 characters count, and one without a word finds nothing."),
        ("sort" = Option<String>, Query, description = "`newest` (default) or `oldest`."),
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before."),
        ("limit" = Option<u32>, Query, description = "1 to 100, by default 50.", minimum = 1, maximum = 100),
    ),
    security((), ("whitespace_reading_pass" = [])),
    responses(
        (status = 200, description = "One page of the matches.", body = FoundProjectPage),
        (status = 400, description = "`invalid_cursor`, `invalid_limit` or `malformed`: `q` is \
            missing or not UTF-8, or another parameter breaks its rule. The cursor of one order \
            is none of the other.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "`sign_in_required`: the request carries no reading pass. \
            `reading_pass_refused`: the reading pass ended or is not one of this hub.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn search_projects(
    State(state): State<AppState>,
    reader: Reader,
    RawQuery(query): RawQuery,
) -> Result<Response, Failure> {
    if !reader.is_signed_in() {
        return Ok(sign_in_required());
    }
    let (text, order, after, limit) = ordered_search_query(query.as_deref())?;
    let page = search::search(state.pool(), &text, order, after, limit).await?;
    let ids = page.items.iter().map(|(id, ..)| AccountId::from_bytes(*id));
    let ids: Vec<_> = ids.collect();
    let mut conn = state.pool().acquire().await?;
    let mut pictures = shown_pictures(&state, &mut conn, &ids).await?;
    let projects = page.items.into_iter();
    let answer = Json(FoundProjectPage {
        projects: projects
            .map(|(id, name, description, _)| FoundProject {
                id: hex(&id),
                name,
                description,
                picture: pictures.remove(&AccountId::from_bytes(id)),
            })
            .collect(),
        next_cursor: page.next,
    });
    Ok(answer.into_response())
}
