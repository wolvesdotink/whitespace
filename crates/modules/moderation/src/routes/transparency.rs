//! The transparency numbers: the published years for everybody, any year for
//! staff who read the staff log, and the step that publishes one.

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::header;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use ws_core::{AppState, Problem, StaffRequest, require};

use super::parse::{malformed, parse_hex};
use super::{PROBLEM, answer, comments, staff_log};
use crate::error::Failure;
use crate::store;
use crate::transparency::TransparencyNumbers;

/// The years the operator published.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TransparencyYears {
    /// Newest first. A year that is missing is not published.
    pub years: Vec<TransparencyYear>,
}

/// The numbers of a year as everybody reads them, without a total from 1 to 4
/// and without the kinds of a tally of which one is that small. They never
/// change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct TransparencyYear {
    /// The UTC year.
    pub year: i32,
    /// The numbers.
    pub numbers: TransparencyNumbers,
    /// When the operator published them, in seconds since the Unix epoch.
    pub published_at: i64,
}

/// The numbers of a year for staff.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TransparencyDraft {
    /// Every number as it is now. The small ones can point at a person.
    pub exact: TransparencyNumbers,
    /// What everybody reads, once the year is published or since.
    pub public: TransparencyNumbers,
    /// When the year was published, in seconds since the Unix epoch, or null.
    pub published_at: Option<i64>,
}

/// The year a path names, and its digits two to a byte.
fn year_of(path: Result<Path<String>, PathRejection>) -> Result<(i32, [u8; 2]), Failure> {
    path.ok()
        .filter(|Path(text)| text.starts_with('2'))
        .and_then(|Path(text)| Some((text.parse().ok()?, parse_hex(text.as_bytes())?)))
        .ok_or_else(|| malformed("A year is four digits, from 2000 on."))
}

/// The transparency numbers of every year the operator published, for
/// everybody and without signing in.
#[utoipa::path(
    get,
    path = "/transparency",
    tag = "moderation",
    responses((status = 200, description = "The published years. A cache may keep them for five minutes.", body = TransparencyYears)),
)]
pub(super) async fn list_years(State(state): State<AppState>) -> Result<Response, Failure> {
    let years = store::published(&mut *state.pool().acquire().await?, None).await?;
    let cache = [(header::CACHE_CONTROL, "public, max-age=300")];
    Ok((cache, Json(TransparencyYears { years })).into_response())
}

/// The transparency numbers of any counted year, also the running one.
/// Requires `read_staff_log`.
#[utoipa::path(
    get,
    path = "/transparency/{year}",
    tag = "moderation",
    params(("year" = String, Path, description = "The UTC year, four digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The numbers of the year.", body = TransparencyDraft),
        (status = 400, description = "`malformed`: the year is not four digits from 2000 on.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `read_staff_log`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`year_not_counted`: the year ended before the hub began to count, or it has not begun.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn get_year(
    State(state): State<AppState>,
    year: Result<Path<String>, PathRejection>,
    _staff: StaffRequest<require::ReadStaffLog>,
) -> Result<Json<TransparencyDraft>, Failure> {
    let (year, _) = year_of(year)?;
    let mut conn = state.pool().acquire().await?;
    let exact = store::numbers(&mut conn, comments(&state)?, year).await?;
    let first = store::published(&mut conn, Some(year)).await?.pop();
    let published_at = first.as_ref().map(|first| first.published_at);
    let public = first.map_or_else(|| exact.clone().published(), |first| first.numbers);
    Ok(Json(TransparencyDraft {
        exact,
        public,
        published_at,
    }))
}

/// Publish the transparency numbers of a finished year, for good. Requires
/// `manage_staff`.
///
/// Everybody then reads what the staff read shows as `public`. Writes
/// `transparency_publish` with the year to the staff log.
#[utoipa::path(
    post,
    path = "/transparency/{year}",
    tag = "moderation",
    params(("year" = String, Path, description = "The UTC year, four digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The year is published now.", body = TransparencyYear),
        (status = 200, description = "The year was published before: the first, unchanged.", body = TransparencyYear),
        (status = 400, description = "`malformed`: the year is not four digits from 2000 on.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `manage_staff`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`year_not_counted`: the year ended before the hub began to count.", body = Problem, content_type = PROBLEM),
        (status = 409, description = "`year_not_over`: the year can be published from 2 January after it, in UTC.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn publish_year(
    State(state): State<AppState>,
    year: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::ManageStaff>,
) -> Result<Response, Failure> {
    let (year, log) = (year_of(year)?, staff_log(&state)?);
    let caller = staff.caller();
    let written = store::publish_year(state.pool(), comments(&state)?, log, caller, year).await?;
    Ok(answer(written, |stored| stored))
}
