//! What a moderator told the police about a case, noted beside it.

use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::response::Response;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use ws_core::{AppState, Problem, StaffRequest, require};

use super::orders::{LINE, TEXT};
use super::parse::{bounded, case_id_of, one_line};
use super::{PROBLEM, answer, staff_log};
use crate::error::Failure;
use crate::store;

/// What a moderator told the police or another authority about a case.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct CrimeReport {
    /// The office, never an official's name: 1 to 200 characters on one line.
    pub authority: String,
    /// The number the office gave it, 1 to 200 characters on one line, or null
    /// while there is none.
    #[serde(default)]
    pub reference: Option<String>,
    /// When, in seconds since the Unix epoch, not in the future.
    pub reported_at: i64,
    /// What was sent, 1 to 2000 characters of plain text: which links, words
    /// and ids, not the content itself.
    pub sent: String,
}

/// A note that a case was reported to the police, as staff read it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct CrimeReportView {
    /// Who noted it: a staff id, 32 lowercase hex digits.
    pub staff: String,
    /// When, in seconds since the Unix epoch.
    pub noted_at: i64,
    /// What they noted.
    pub report: CrimeReport,
}

/// Note that the case was reported to the police or another authority.
/// Requires `moderate`.
///
/// The hub sends nothing: a moderator did, by phone or mail (article 18 of the
/// Digital Services Act). Staff read the note in the case and nobody else
/// learns of it, neither the author nor a reporter. Writes `crime_report` to
/// the staff log. The same note again gets the first, and another stands beside
/// it, such as one with the number that the office gave later.
#[utoipa::path(
    post,
    path = "/cases/{case_id}/crime-reports",
    tag = "moderation",
    params(("case_id" = String, Path, description = "The case id, 32 lowercase hex digits.")),
    request_body = CrimeReport,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The hub keeps the note now.", body = CrimeReportView),
        (status = 200, description = "Somebody noted the same before: the first.", body = CrimeReportView),
        (status = 400, description = "`malformed`: the case id does not parse, or the body is not JSON of this shape.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `moderate` or was revoked before the log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`case_not_found`: no case has this id.", body = Problem, content_type = PROBLEM),
        (status = 422, description = "`invalid_report`: a member breaks a rule; `pointer` names it.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn note_crime_report(
    State(state): State<AppState>,
    case_id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Response, Failure> {
    let case_id = case_id_of(case_id)?;
    let report: CrimeReport = staff.json()?;
    for (holds, pointer, detail) in [
        (one_line(&report.authority, 200), "/authority", LINE),
        (
            report.reference.as_deref().is_none_or(|r| one_line(r, 200)),
            "/reference",
            LINE,
        ),
        (
            report.reported_at > 0,
            "/reported_at",
            "The time of the report is missing.",
        ),
        (bounded(&report.sent, 2000), "/sent", TEXT),
    ] {
        if !holds {
            return Err(Failure::invalid(pointer, detail));
        }
    }
    let (pool, log, caller) = (state.pool(), staff_log(&state)?, staff.caller());
    let written = store::note_crime_report(pool, log, caller, case_id, &report).await?;
    Ok(answer(written, |note| note))
}
