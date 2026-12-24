//! The routes for a report without an account. Nobody signs them: the code
//! of the confirmation stands for the reporter, always in a body, so that no
//! address or log holds it.

use axum::Json;
use axum::body::Bytes;
use axum::extract::State;
use axum::response::Response;
use ws_core::{AppState, Problem, begin_write};

use super::bodies::{
    ComplaintReceived, NewOpenComplaint, NewReport, OwnReportList, ReportCode, ReportReceived,
};
use super::parse::{
    EMAIL_MAX_CHARS, EXPLANATION_MAX_CHARS, NAME_MAX_CHARS, code_of, complaint_text, malformed,
    parse_code, parse_report, person_of, unsigned_json,
};
use super::people::{complaint_received, report_list};
use super::{PROBLEM, answer, reporting};
use crate::error::{Code, Failure};
use crate::{hex, store};

/// The largest body of a report: its texts with every character as the two
/// `\u` escapes of 6 bytes JSON may write, and room for the other members. A
/// complaint with a code, whose one text is no longer, has the same limit.
pub(super) const REPORT_BODY_LIMIT: usize =
    (EXPLANATION_MAX_CHARS + NAME_MAX_CHARS + EMAIL_MAX_CHARS) * 12 + 1024;

/// The largest body with a code, which has 32 digits.
pub(super) const CODE_BODY_LIMIT: usize = 256;

/// Report a post, a comment, a story, a profile or an organisation without an
/// account.
///
/// Takes what `POST /moderation/reports` takes, by the same rules, but for a
/// request to work together, which only its two sides report, with a
/// `request_id` the client chose, and not signed. The answer carries a code,
/// the only way to read what became of the report: the hub stores its digest,
/// sends no email and cannot give the code again. The same `request_id` again
/// answers the first report with the same code and changes nothing.
#[utoipa::path(
    post,
    path = "/open-reports",
    tag = "moderation",
    request_body = NewReport,
    responses(
        (status = 201, description = "The hub took the report now.", body = ReportReceived),
        (status = 200, description = "The hub took a report with this `request_id` before: that report, unchanged, with its code.", body = ReportReceived),
        (status = 400, description = "`malformed`: as for `POST /moderation/reports`, or `request_id` is missing or does not parse.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`post_not_found`, `comment_not_found`, `story_not_found`, `profile_not_found`, `organisation_not_found` or `project_not_found`, as for `POST /moderation/reports`. `request_not_found` for every request to work together.", body = Problem, content_type = PROBLEM),
        (status = 413, description = "The body is larger than any valid report.", body = Problem, content_type = PROBLEM),
        (status = 422, description = "`invalid_report`, as for `POST /moderation/reports`.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn post_open_report(
    State(state): State<AppState>,
    body: Bytes,
) -> Result<Response, Failure> {
    let body: NewReport = unsigned_json(&body)?;
    let code = code_of(body.request_id.as_deref())?;
    if body.group_id.is_some() {
        return Err(malformed(
            "Messages are reported by a member of their conversation, signed in.",
        ));
    }
    let report = parse_report(body)?;
    let with = reporting(&state)?;
    let tx = begin_write(state.pool()).await?;
    let written = store::report(tx, with, &person_of(&code), &report).await?;
    Ok(answer(written, |received| ReportReceived {
        report_id: hex(&received.report_id),
        received_at: received.received_at,
        code: Some(hex(&code)),
    }))
}

/// Read what became of a report without an account.
///
/// The one report the code stands for, as `GET /moderation/reports` gives an
/// account its own. A `POST`, so that the code stands in no address.
#[utoipa::path(
    post,
    path = "/open-reports/state",
    tag = "moderation",
    request_body = ReportCode,
    responses(
        (status = 200, description = "The report, alone in the list of its kind.", body = OwnReportList),
        (status = 400, description = "`malformed`: the body is not JSON of this shape, or the code does not parse.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`report_not_found`: no report has this code.", body = Problem, content_type = PROBLEM),
        (status = 413, description = "The body is larger than any with a code.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn read_open_report(
    State(state): State<AppState>,
    body: Bytes,
) -> Result<Json<OwnReportList>, Failure> {
    let body: ReportCode = unsigned_json(&body)?;
    let page = store::own_reports(state.pool(), &parse_code(&body.code)?, None).await?;
    if page.is_empty() {
        return Err(Failure::refuse(
            Code::ReportNotFound,
            "No report has this code.",
        ));
    }
    Ok(Json(report_list(page)))
}

/// Complain about the decision on a report without an account.
///
/// Whoever holds the code of a decided report contests its decision, by the
/// rules of a reporter's complaint at `POST /moderation/complaints`, and
/// reads what became of it with the code. A code has one complaint:
/// complaining again answers the first and changes nothing. The hub learns
/// nothing of who sent it but that they have the code.
#[utoipa::path(
    post,
    path = "/open-reports/complaint",
    tag = "moderation",
    request_body = NewOpenComplaint,
    responses(
        (status = 201, description = "The hub took the complaint now.", body = ComplaintReceived),
        (status = 200, description = "The hub took a complaint with this code before: the first complaint, unchanged.", body = ComplaintReceived),
        (status = 400, description = "`malformed`: the body is not JSON of this shape, or the code does not parse.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`decision_not_found`: no report has this code, or its report is not decided. The answer does not say which.", body = Problem, content_type = PROBLEM),
        (status = 413, description = "The body is larger than any valid complaint.", body = Problem, content_type = PROBLEM),
        (status = 422, description = "`invalid_complaint`, as for `POST /moderation/complaints`.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn post_open_complaint(
    State(state): State<AppState>,
    body: Bytes,
) -> Result<Response, Failure> {
    let body: NewOpenComplaint = unsigned_json(&body)?;
    let reporter = parse_code(&body.code)?;
    let explanation = complaint_text(body.explanation)?;
    let written = store::complain_with_code(state.pool(), &reporter, &explanation).await?;
    Ok(answer(written, complaint_received))
}
