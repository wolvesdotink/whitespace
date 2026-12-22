//! `GET /profiles/search`.

use axum::Json;
use axum::extract::{RawQuery, State};
use serde::{Deserialize, Serialize};
use unicode_normalization::UnicodeNormalization;
use utoipa::ToSchema;
use ws_core::{AppState, Problem, Reader};
use ws_protocol::identity::CanonicalQuery;

use super::{ProfileView, profile_view, standing};
use crate::error::{Code, Failure};
use crate::store::{self, SearchCursor, SearchSort};

/// A page of search results.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SearchPage {
    /// The profiles that match, in the requested order.
    pub profiles: Vec<ProfileView>,
    /// The cursor of the next page, or null on the last page. Treat it as
    /// opaque.
    pub next_cursor: Option<String>,
    /// How the results are sorted, as a sentence a person can read.
    pub rule: &'static str,
}

/// The value of each parameter of `allowed`. Refuses any other parameter,
/// and one that is there twice.
fn pick<'a, const N: usize>(
    pairs: &'a [(Vec<u8>, Vec<u8>)],
    allowed: [&'static [u8]; N],
) -> Result<[Option<&'a [u8]>; N], Failure> {
    let mut values = [None; N];
    for (name, value) in pairs {
        let index = allowed.iter().position(|a| *a == name.as_slice());
        if index.is_none_or(|index| values[index].replace(value.as_slice()).is_some()) {
            return Err(Failure::refuse(
                Code::Malformed,
                "The query has a parameter this endpoint does not take, or one twice.",
            ));
        }
    }
    Ok(values)
}

/// The `q` parameter, NFC-normalised and trimmed: 2 to 100 characters, none
/// of them a control character.
fn query_text(bytes: Option<&[u8]>) -> Result<String, Failure> {
    let malformed = |detail: &'static str| Failure::refuse(Code::Malformed, detail);
    let bytes = bytes.ok_or_else(|| malformed("The q parameter is required."))?;
    let text = std::str::from_utf8(bytes).map_err(|_| malformed("The query is not valid text."))?;
    if text.chars().any(char::is_control) {
        return Err(malformed("The query holds a control character."));
    }
    let text = text.nfc().collect::<String>().trim().to_owned();
    if text.chars().nth(store::MIN_QUERY_LEN - 1).is_none() {
        return Err(Failure::refuse(
            Code::QueryTooShort,
            format!(
                "The query must be at least {} characters.",
                store::MIN_QUERY_LEN
            ),
        ));
    }
    if text.chars().nth(store::MAX_QUERY_LEN).is_some() {
        return Err(Failure::refuse(
            Code::Malformed,
            format!(
                "The query must be at most {} characters.",
                store::MAX_QUERY_LEN
            ),
        ));
    }
    Ok(text)
}

/// The `sort` parameter: `newest`, which is the default, or `handle`.
fn sort_order(value: Option<&[u8]>) -> Result<SearchSort, Failure> {
    match value {
        None | Some(b"newest") => Ok(SearchSort::Newest),
        Some(b"handle") => Ok(SearchSort::HandleAsc),
        Some(_) => Err(Failure::refuse(
            Code::InvalidSort,
            "sort is \"newest\" or \"handle\".",
        )),
    }
}

/// The `limit` parameter: a whole number from 1 to 50 in at most three
/// decimal digits.
fn page_limit(value: Option<&[u8]>) -> Result<u32, Failure> {
    let Some(value) = value else {
        return Ok(store::DEFAULT_SEARCH_PAGE);
    };
    std::str::from_utf8(value)
        .ok()
        .filter(|text| text.len() <= 3 && text.bytes().all(|b| b.is_ascii_digit()))
        .and_then(|text| text.parse().ok())
        .filter(|limit| (1..=store::MAX_SEARCH_PAGE).contains(limit))
        .ok_or_else(|| {
            Failure::refuse(
                Code::InvalidLimit,
                format!(
                    "limit is a whole number from 1 to {}.",
                    store::MAX_SEARCH_PAGE
                ),
            )
        })
}

/// Search profiles by handle or display name.
///
/// A profile matches when its handle starts with the query or every word
/// of the query starts a word of the display name, without regard to
/// case. The query is 2 to 100 characters and at most 8 terms. A
/// deleted account's profile is never in the results.
///
/// The route is unsigned: the hub does not learn who searched. It writes
/// nothing: no search history, no count. The request log records only
/// the route template `/profiles/search`, not the query string.
#[utoipa::path(
    get,
    path = "/search",
    tag = "profiles",
    params(
        ("q" = String, Query, description = "The search query, 2 to 100 characters, at most 8 terms."),
        ("sort" = Option<String>, Query, description = "The sort order: `newest` (default) or `handle`."),
        ("cursor" = Option<String>, Query, description = "The cursor of the next page, from a previous answer."),
        ("limit" = Option<u32>, Query, description = "How many profiles per page, 1 to 50, default 20."),
    ),
    security((), ("whitespace_reading_pass" = [])),
    responses(
        (
            status = 200,
            description = "The matching profiles.",
            body = SearchPage,
            headers(
                ("Cache-Control" = String, description = "`public, no-cache`, or `no-store` with a reading pass"),
                ("Vary" = String, description = "`whitespace-reading-pass`"),
            ),
        ),
        (
            status = 400,
            description = "`query_too_short`: the query has fewer than 2 characters. \
                           `malformed`: `q` is above 100 characters, above 8 terms, holds a \
                           control character, is not valid text, or the query string has a \
                           parameter this endpoint does not take, one twice, or `q` is missing. \
                           `invalid_sort`: the sort parameter is not `newest` or `handle`. \
                           `invalid_cursor`: the cursor does not parse or belongs to another sort. \
                           `invalid_limit`: limit is not a whole number from 1 to 50.",
            body = Problem,
            content_type = "application/problem+json",
            headers(
                ("Cache-Control" = String, description = "`public, max-age=60`, or `no-store` with a reading pass"),
                ("Vary" = String, description = "`whitespace-reading-pass`"),
            ),
        ),
        (status = 401, description = ws_core::READING_PASS_REFUSED, body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn search_profiles(
    State(state): State<AppState>,
    reader: Reader,
    raw_query: RawQuery,
) -> Result<Json<SearchPage>, Failure> {
    let query = CanonicalQuery::parse(raw_query.0.as_deref().unwrap_or_default())
        .map_err(|_| Failure::refuse(Code::Malformed, "The query does not parse."))?;
    let [q, sort, cursor, limit] = pick(query.pairs(), [b"q", b"sort", b"cursor", b"limit"])?;
    let q = query_text(q)?;
    let sort = sort_order(sort)?;
    let limit = page_limit(limit)?;
    let after = cursor
        .map(|cursor| {
            SearchCursor::decode(cursor, sort).ok_or_else(|| {
                Failure::refuse(
                    Code::InvalidCursor,
                    "The cursor is malformed or belongs to another sort.",
                )
            })
        })
        .transpose()?;

    let (profiles, next) = store::search(
        state.pool(),
        standing(&state)?,
        &reader,
        &q,
        sort,
        after,
        limit,
    )
    .await?;
    Ok(Json(SearchPage {
        profiles: profiles.into_iter().map(profile_view).collect(),
        next_cursor: next.map(|cursor| cursor.encode()),
        rule: match sort {
            SearchSort::Newest => "Newest profile first.",
            SearchSort::HandleAsc => "By handle, A to Z.",
        },
    }))
}
