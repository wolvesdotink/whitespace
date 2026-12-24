//! The routes of the directory of people who are open to work together.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::Serialize;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{AppState, FollowerBand, LimitClass, Problem, SignedRequest, limited, no_query};

use crate::directory::{self, DirectoryWords};
use crate::error::{Code, Failure};
use crate::routes::malformed;

/// The most topics of an entry.
const TOPICS_MAX: usize = 3;
/// The most languages of an entry.
const LANGUAGES_MAX: usize = 5;

/// The route that takes a body.
pub(crate) fn with_body() -> OpenApiRouter<AppState> {
    OpenApiRouter::default().routes(limited(
        LimitClass::InvitationWrite,
        routes!(join_directory),
    ))
}

/// The routes that take none.
pub(crate) fn without_body() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(
            LimitClass::AccountRead,
            routes!(read_own_directory_entry),
        ))
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(leave_directory),
        ))
}

/// The caller's own part of the directory.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct OwnDirectoryEntry {
    /// What the caller says there, or null while they are not in it.
    pub entry: Option<DirectoryWords>,
    /// The band of their followers that others read there, taken once a month,
    /// or that they would read if the caller joined now.
    pub band: FollowerBand,
}

/// Whether `language` is a code of 2 or 3 lowercase letters.
fn is_language(language: &str) -> bool {
    (2..=3).contains(&language.len()) && language.bytes().all(|b| b.is_ascii_lowercase())
}

/// Whether `all` holds 1 to `most` items, each once.
fn each_once<T: PartialEq>(all: &[T], most: usize) -> bool {
    let twice = |(at, item): (usize, &T)| all.iter().skip(at.saturating_add(1)).any(|i| i == item);
    (1..=most).contains(&all.len()) && !all.iter().enumerate().any(twice)
}

/// Read your entry in the directory.
#[utoipa::path(
    get,
    path = "/directory/entry",
    tag = "collaborations",
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The entry, if there is one, and the band.", body = OwnDirectoryEntry),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn read_own_directory_entry(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<OwnDirectoryEntry>, Failure> {
    no_query::<Code>(&signed)?;
    let (entry, band) = directory::own(&state, &signed).await?;
    Ok(Json(OwnDirectoryEntry { entry, band }))
}

/// Join the directory, or change what you say there.
///
/// The directory lists people, so this takes no `organisation`. A change does
/// not take the band again.
#[utoipa::path(
    put,
    path = "/directory/entry",
    tag = "collaborations",
    request_body = DirectoryWords,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The entry holds.", body = OwnDirectoryEntry),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn join_directory(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<OwnDirectoryEntry>, Failure> {
    no_query::<Code>(&signed)?;
    let words: DirectoryWords = serde_json::from_slice(signed.body())
        .ok()
        .filter(|words: &DirectoryWords| {
            each_once(&words.topics, TOPICS_MAX)
                && each_once(&words.languages, LANGUAGES_MAX)
                && words.languages.iter().all(|language| is_language(language))
        })
        .ok_or_else(|| {
            malformed(
                "The body holds 1 to 3 topics, 1 to 5 languages of 2 or 3 lowercase letters, each once, and work: paid, unpaid or both.",
            )
        })?;
    let (entry, band) = directory::join(&state, &signed, &words).await?;
    Ok(Json(OwnDirectoryEntry {
        entry: Some(entry),
        band,
    }))
}

/// Leave the directory.
#[utoipa::path(
    delete,
    path = "/directory/entry",
    tag = "collaborations",
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The caller is not in the directory."),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn leave_directory(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    no_query::<Code>(&signed)?;
    directory::leave(&state, &signed).await?;
    Ok(StatusCode::NO_CONTENT)
}
