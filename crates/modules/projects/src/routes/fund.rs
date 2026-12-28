//! What the owner says of the project's fund. The payments module shows it.

use axum::Json;
use axum::extract::State;
use serde::Deserialize;
use time::{Date, Month};
use utoipa::ToSchema;
use ws_core::{
    AppState, FundRecord, PathId, PathIds, Problem, SignedRequest, organisation_query, path_ids,
};

use super::{ORGANISATION, malformed, project_id};
use crate::acting::Acting;
use crate::error::{Code, Failure};
use crate::{fund, text};

/// The largest amount of an entry, 100 million euros in cents.
const LARGEST: i64 = 10_000_000_000;

/// What the fund is for.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct FundPurposeInput {
    /// The new words, by the rules of a description. They are never empty.
    pub purpose: String,
    /// The words that they replace, as the caller last read them.
    pub replaces: String,
}

/// Something the fund was spent on.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct FundEntryInput {
    /// The day, as `YYYY-MM-DD`.
    #[schema(example = "2026-05-31")]
    pub spent_on: String,
    /// The amount in euro cents, from 1 to 10 000 000 000.
    pub amount: i64,
    /// What it was for: 1 to 200 grapheme clusters on one line.
    pub words: String,
}

/// Say what the project's fund is for.
///
/// Only the owner says it, also of an archived project. They can say something
/// else, but no longer nothing. Before they said it, nobody can support a
/// project whose fund would get a share.
#[utoipa::path(
    put,
    path = "/{id}/fund",
    tag = "projects",
    params(
        ("id" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    request_body = FundPurposeInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "What the owner says of the fund.", body = FundRecord),
        (status = 400, description = "`malformed`: also for empty words. `description_too_long`, `description_bad_characters`, `too_many_line_breaks`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`: the caller is not the owner.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`: the caller is no owner or admin of an organisation with this id. `not_found`: the project does not exist, or the caller is not a member.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`words_changed`: neither the replaced words nor the new ones stand.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted this account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.", body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn set_fund_purpose(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<FundRecord>, Failure> {
    let id = project_id(path)?;
    organisation_query::<Code>(&signed)?;
    let input: FundPurposeInput = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body is not a valid JSON object with purpose and replaces."))?;
    let purpose = text::purpose(&input.purpose)?;
    let acting = Acting::new(&state, &signed)?;
    let record = fund::set_purpose(&acting, &id, &purpose, &input.replaces).await?;
    Ok(Json(record))
}

/// Add something the fund was spent on.
///
/// Only the owner adds it, also to an archived project. The client draws the
/// id. A repeat adds nothing and compares nothing: the answer shows what
/// stands. The hub does not compare an entry with what the fund got.
#[utoipa::path(
    put,
    path = "/{id}/fund/entries/{entry}",
    tag = "projects",
    params(
        ("id" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("entry" = String, Path, description = "The entry, 32 lowercase hex digits the client drew at random."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    request_body = FundEntryInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "What the owner says of the fund.", body = FundRecord),
        (status = 400, description = "`malformed`: also for a day in the future. `description_too_long`, `description_bad_characters`, `too_many_line_breaks`: the words.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`: the caller is not the owner.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`: the caller is no owner or admin of an organisation with this id. `not_found`: the project does not exist, or the caller is not a member.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`entry_limit_reached`: the project has 500 entries, or 100 of the last 24 hours.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted this account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.", body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn add_fund_entry(
    State(state): State<AppState>,
    path: PathIds,
    signed: SignedRequest,
) -> Result<Json<FundRecord>, Failure> {
    let (project, id) = path_ids(path)?;
    organisation_query::<Code>(&signed)?;
    let input: FundEntryInput = serde_json::from_slice(signed.body()).map_err(|_| {
        malformed("The body is not a valid JSON object with spent_on, amount and words.")
    })?;
    let spent_on = day(&input.spent_on).ok_or(malformed("spent_on is no day as YYYY-MM-DD."))?;
    if !(1..=LARGEST).contains(&input.amount) {
        return Err(malformed("The amount is from 1 to 10000000000 cents."));
    }
    let entry = fund::Entry {
        id,
        spent_on,
        amount: input.amount,
        words: text::line(&input.words)?,
    };
    let record = fund::add(&Acting::new(&state, &signed)?, &project, &entry).await?;
    Ok(Json(record))
}

/// Take back something the fund was spent on.
///
/// Only the owner does. The entry keeps its day and its amount and loses its
/// words, so that everybody sees it was there. A repeat changes nothing, and
/// so does an id that names no entry.
#[utoipa::path(
    delete,
    path = "/{id}/fund/entries/{entry}",
    tag = "projects",
    params(
        ("id" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("entry" = String, Path, description = "The entry, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "What the owner says of the fund.", body = FundRecord),
        (status = 400, description = "`malformed`: an id does not parse, or the query has another parameter than `organisation`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`: the caller is not the owner.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`: the caller is no owner or admin of an organisation with this id. `not_found`: the project does not exist, or the caller is not a member.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted this account.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.", body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn take_fund_entry_back(
    State(state): State<AppState>,
    path: PathIds,
    signed: SignedRequest,
) -> Result<Json<FundRecord>, Failure> {
    let (project, entry) = path_ids(path)?;
    organisation_query::<Code>(&signed)?;
    let record = fund::take_back(&Acting::new(&state, &signed)?, &project, &entry).await?;
    Ok(Json(record))
}

/// The day that `input` writes as `YYYY-MM-DD`, in a year above 0.
fn day(input: &str) -> Option<Date> {
    let mut parts = input.splitn(3, '-').map(str::parse);
    let mut next = || parts.next()?.ok();
    let (year, month, day): (u16, u16, u16) = (next()?, next()?, next()?);
    let month = Month::try_from(u8::try_from(month).ok()?).ok()?;
    let date = Date::from_calendar_date(year.into(), month, u8::try_from(day).ok()?).ok()?;
    // Whatever else reads as that day is not how a client writes it.
    (year > 0 && date.to_string() == input).then_some(date)
}
