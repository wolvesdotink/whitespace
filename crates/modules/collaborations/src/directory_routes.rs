//! The routes of the directory of people who are open to work together.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use serde::Serialize;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AppState, FollowerBand, LimitClass, Problem, SignedRequest, Topic, filtered_page_query, hex,
    limited, no_query,
};

use crate::directory::{self, DirectoryWords, DirectoryWork, Wanted};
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
        .routes(limited(LimitClass::AccountRead, routes!(read_directory)))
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

/// One person in the directory.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DirectoryPerson {
    /// The account, 32 lowercase hexadecimal digits.
    pub account: String,
    /// What they say of themselves.
    #[serde(flatten)]
    pub entry: DirectoryWords,
    /// The band of their followers, taken once a month.
    pub band: FollowerBand,
    /// Whether the caller may send them a request, as
    /// `GET /collaborations/reach/{account}` answers. False for the caller.
    pub reachable: bool,
}

/// A page of the directory.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct DirectoryPage {
    /// The people, in the order of the day.
    pub people: Vec<DirectoryPerson>,
    /// Pass it as `cursor` for the next page. Null on the last one. It holds
    /// until the end of the next day, in UTC.
    pub next_cursor: Option<String>,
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

/// Whom the query looks for.
fn wanted([topic, language, work, band]: [Option<&[u8]>; 4]) -> Result<Wanted, Failure> {
    /// The value that `read` makes of a parameter, if the query has it.
    fn read<T>(
        value: Option<&[u8]>,
        read: impl Fn(&str) -> Option<T>,
        rule: &'static str,
    ) -> Result<Option<T>, Failure> {
        let value = value.map(|value| std::str::from_utf8(value).ok().and_then(read));
        value
            .map(|value| value.ok_or_else(|| malformed(rule)))
            .transpose()
    }
    Ok(Wanted {
        topic: read(topic, Topic::from_word, "topic is a word of the list.")?,
        language: read(
            language,
            |code| is_language(code).then(|| code.to_owned()),
            "language is a code of 2 or 3 lowercase letters.",
        )?,
        work: read(
            work,
            |work| match work {
                "paid" => Some(DirectoryWork::Paid),
                "unpaid" => Some(DirectoryWork::Unpaid),
                _ => None,
            },
            "work is paid or unpaid.",
        )?,
        band: read(
            band,
            |band| serde_json::from_value(band.into()).ok(),
            "band is a word of the list.",
        )?,
    })
}

/// Read the directory of people who are open to work together.
///
/// The order is shuffled anew each day, in UTC, and is the same for every
/// reader. Without people who take requests from nobody, who are behind a
/// block, of whom the hub shows no profile, or whose account a moderator closed
/// or suspended. People who take requests, but not from the caller, stay in it
/// with `reachable` false.
#[utoipa::path(
    get,
    path = "/directory",
    tag = "collaborations",
    params(
        ("topic" = Option<Topic>, Query, description = "Only people who name this topic."),
        ("language" = Option<String>, Query, description = "Only people who work in this language, a code of 2 or 3 lowercase letters."),
        ("work" = Option<String>, Query, description = "`paid` or `unpaid`: only people who look for it, or for both."),
        ("band" = Option<FollowerBand>, Query, description = "Only people in this band."),
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before. Without it, the first page."),
        ("limit" = Option<u32>, Query, description = "How many entries a page holds at most, by default 50.", minimum = 1, maximum = 100),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The page.", body = DirectoryPage),
        (status = 400, description = "`malformed`, `invalid_cursor` or `invalid_limit`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn read_directory(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<DirectoryPage>, Failure> {
    let filters = [&b"topic"[..], b"language", b"work", b"band"];
    let (filters, after, limit) =
        filtered_page_query::<Code, 4>(&signed, directory::CURSOR, filters)?;
    let (page, reachable) =
        directory::page(&state, &signed, &wanted(filters)?, after, limit).await?;
    let people = page.items.into_iter().map(|listed| DirectoryPerson {
        account: hex(listed.account.as_bytes()),
        reachable: reachable.contains(&listed.account),
        entry: listed.words,
        band: listed.band,
    });
    Ok(Json(DirectoryPage {
        people: people.collect(),
        next_cursor: page.next,
    }))
}
