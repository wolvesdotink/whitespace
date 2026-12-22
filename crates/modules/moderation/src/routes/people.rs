//! The routes an account signs: reports, appeals, statements and complaints.

use axum::Json;
use axum::extract::State;
use axum::response::Response;
use ws_core::{AppState, Problem, SignedRequest};
use ws_protocol::ContentId;

use super::bodies::{
    AppealReceived, ComplaintReceived, NewAppeal, NewComplaint, NewReport, OwnReport,
    OwnReportDecision, OwnReportList, ReplacingRemoval, ReportReceived, Statement, StatementList,
};
use super::parse::{
    malformed, next_cursor, parse_complaint, parse_report, read_time_cursor, time_cursor,
};
use super::{PROBLEM, answer, comments, content_ref, posts, standing};
use crate::error::Failure;
use crate::store::{self, Verdict};
use crate::{Ground, Outcome, hex};

/// Report a post or a comment.
///
/// The signed-in caller tells the platform that a published post, or a
/// comment others can see under it, is illegal or breaks the guideline. A report of illegal content is a
/// notice of article 16 of the Digital Services Act: it states good faith
/// and, outside child sexual abuse material, gives the reporter's name and
/// email address. The report opens a case for the post or the comment, or
/// joins its open case. The answer is the reporter's confirmation.
/// Reporting the same content again while its case is open answers the
/// first report and changes nothing. Nobody but staff who moderate learns of a report.
#[utoipa::path(
    post,
    path = "/reports",
    tag = "moderation",
    request_body = NewReport,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The hub took the report now.", body = ReportReceived),
        (status = 200, description = "The caller reported this content in its open case before: the first report, unchanged.", body = ReportReceived),
        (status = 400, description = "`malformed`: the body is not JSON of this shape, names an unknown category or ground, or the post id or comment id does not parse. Or the signature header does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`post_not_found`: no published post has this id. `comment_not_found`, for a report of a comment: no comment that others can see has this id under this post.", body = Problem, content_type = PROBLEM),
        (status = 410, description = "`account_deleted`: the hub deleted the caller's account.", body = Problem, content_type = PROBLEM),
        (status = 422, description = "`invalid_report`: a member breaks a rule; `pointer` names it. The explanation is empty, too long or holds control characters; good faith is missing or false on an illegal report, or given on another; a name and email address are missing or malformed on an illegal report outside child sexual abuse, or given on another.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn post_report(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    if !signed.query_pairs().is_empty() {
        return Err(malformed("This route takes no query."));
    }
    let report = parse_report(signed.json()?)?;
    let with = store::Reporting {
        posts: posts(&state)?,
        comments: comments(&state)?,
        standing: standing(&state)?,
    };
    let written = store::report(state.pool(), with, &signed.caller().account(), &report).await?;
    Ok(answer(written, |received| ReportReceived {
        report_id: hex(&received.report_id),
        received_at: received.received_at,
    }))
}

/// Appeal a reviewer's verdict on a comment.
///
/// The writer of a comment in `held` or `rephrase` state appeals against
/// the reviewer's verdict. The appeal opens a case that a moderator
/// reads and decides. One appeal per comment: appealing again answers the
/// first, unchanged. The rate limit class is `report`.
#[utoipa::path(
    post,
    path = "/appeals",
    tag = "moderation",
    request_body = NewAppeal,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The hub took the appeal now.", body = AppealReceived),
        (status = 200, description = "The caller appealed this comment before: the first case, unchanged.", body = AppealReceived),
        (status = 400, description = "`malformed`: the body is not JSON of this shape, or the comment id does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`comment_not_found`: no comment of this account in held or rephrase state has this id.", body = Problem, content_type = PROBLEM),
        (status = 410, description = "`account_deleted`: the hub deleted the caller's account.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn post_appeal(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    if !signed.query_pairs().is_empty() {
        return Err(malformed("This route takes no query."));
    }
    let body: NewAppeal = signed.json()?;
    let comment_id = ContentId::from_text(&body.comment_id)
        .map_err(|_| malformed("comment_id is 66 lowercase hex digits."))?;
    let written = store::appeal(
        state.pool(),
        comments(&state)?,
        standing(&state)?,
        &signed.caller().account(),
        &comment_id,
    )
    .await?;
    Ok(answer(written, |received| AppealReceived {
        case_id: hex(&received.case_id),
        received_at: received.received_at,
    }))
}

fn statement_view(statement: store::Statement) -> Statement {
    let decided = statement.decided;
    let (outcome, ground, law, rule) = decided.decision.ruling.columns();
    Statement {
        case_id: hex(&statement.case_id),
        content: content_ref(&statement.content),
        outcome,
        reach: decided.reach,
        ends_at: decided.ends_at,
        decided_at: decided.decided_at,
        started_by: decided.started_by,
        automated: decided.automated,
        ground,
        law: law.map(str::to_owned),
        rule,
        explanation: decided.decision.explanation,
        media_delisted: decided.decision.ruling.delists_media(),
        complaint: statement.complaint,
        reversed_at: statement.reversed_at,
    }
}

/// The statements of reasons about the caller's own content.
///
/// Each decision of a moderator that restricts content the caller wrote,
/// newest first: today a removal that withheld a post or a comment, the
/// statements about comments in a list of their own. A statement says
/// which post or comment, what was decided, how far it reaches and until when, when,
/// what started the case and that a person decided, the ground with the
/// law or the guideline rule, the moderator's explanation, whether the
/// post's media was delisted, and whether the platform takes a complaint
/// about it. It never says who reported, how often, or what a report
/// said, and never names the moderator. A decision of no action is not
/// listed. Reading writes nothing. Pass `cursor` from the last page for
/// the next.
#[utoipa::path(
    get,
    path = "/statements",
    tag = "moderation",
    params(("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "A page of the caller's statements, newest first.", body = StatementList),
        (status = 400, description = "`malformed`: more than one `cursor`. `invalid_cursor`: the cursor is malformed. Or the signature header does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn list_statements(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<StatementList>, Failure> {
    let after = read_time_cursor(&signed)?;
    let page = store::statements(state.pool(), &signed.caller().account(), after).await?;
    let next_cursor = next_cursor(&page, |last| {
        time_cursor((last.decided.decided_at, last.case_id))
    });
    let (comment_statements, statements) = page
        .into_iter()
        .map(statement_view)
        .partition(|statement| statement.content.comment_id.is_some());
    Ok(Json(StatementList {
        statements,
        comment_statements,
        next_cursor,
    }))
}

fn own_report_view(report: store::OwnReport) -> OwnReport {
    OwnReport {
        report_id: hex(&report.received.report_id),
        received_at: report.received.received_at,
        post_id: report.content.post_id.to_text(),
        comment_id: report.content.comment_id.map(|id| id.to_text()),
        decision: report.decision.map(|decision| {
            let (outcome, ground) = verdict_columns(decision.verdict);
            OwnReportDecision {
                decided_at: decision.decided_at,
                outcome,
                ground,
                automated: decision.automated,
                complaint: decision.complaint,
                reversed_at: decision.reversed_at,
                replaced_by: decision.replaced_by.map(|replacement| {
                    let (outcome, ground) = verdict_columns(replacement.verdict);
                    ReplacingRemoval {
                        outcome,
                        ground,
                        decided_at: replacement.decided_at,
                        reversed_at: replacement.reversed_at,
                    }
                }),
            }
        }),
    }
}

fn verdict_columns(verdict: Verdict) -> (Outcome, Option<Ground>) {
    match verdict {
        Verdict::NoAction => (Outcome::NoAction, None),
        Verdict::Removed(ground) => (Outcome::Removed, Some(ground)),
    }
}

/// The reports the caller sent, and what became of each.
///
/// Each report the caller sent, newest first, with its id and the time
/// the hub received it, as the confirmation gave them, the post it named,
/// or the comment and the post it stands under, the reports of comments
/// in a list of their own,
/// and the decision of its case once a moderator decided it: when, no
/// action or removed, for a removal whether as illegal or as against the
/// guideline, that a person decided, and whether the platform takes a
/// complaint about it. It never names the post's author, another report
/// or how many there are, the moderator, or the case. Reading writes
/// nothing. Pass `cursor` from the last page for the next.
#[utoipa::path(
    get,
    path = "/reports",
    tag = "moderation",
    params(("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "A page of the caller's reports, newest first.", body = OwnReportList),
        (status = 400, description = "`malformed`: more than one `cursor`. `invalid_cursor`: the cursor is malformed. Or the signature header does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn list_own_reports(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<OwnReportList>, Failure> {
    let after = read_time_cursor(&signed)?;
    let page = store::own_reports(state.pool(), &signed.caller().account(), after).await?;
    let next_cursor = next_cursor(&page, |last| {
        time_cursor((last.received.received_at, last.received.report_id))
    });
    let (comment_reports, reports) = page
        .into_iter()
        .map(own_report_view)
        .partition(|report| report.comment_id.is_some());
    Ok(Json(OwnReportList {
        reports,
        comment_reports,
        next_cursor,
    }))
}

/// Complain about a decision.
///
/// The author of a post a decision withheld contests it by the `case_id`
/// of its statement of reasons; a reporter contests the decision of their
/// report's case by the `report_id`. The hub takes a complaint at any
/// time after the decision. The answer is the complainant's confirmation.
/// Complaining again about the same decision answers the first complaint
/// and changes nothing. Staff who moderate read the complaint with the
/// case, nobody else learns of it, and a moderator decides it once; the
/// complainant reads the outcome in `complaint`.
#[utoipa::path(
    post,
    path = "/complaints",
    tag = "moderation",
    request_body = NewComplaint,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The hub took the complaint now.", body = ComplaintReceived),
        (status = 200, description = "The caller complained about this decision before: the first complaint, unchanged.", body = ComplaintReceived),
        (status = 400, description = "`malformed`: the body is not JSON of this shape, names both or neither of `case_id` and `report_id`, or the id does not parse. Or the signature header does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`decision_not_found`: no decision with this id is the caller's to contest. The same for an id that does not exist, an undecided case, and a decision of someone else.", body = Problem, content_type = PROBLEM),
        (status = 410, description = "`account_deleted`: the hub deleted the caller's account.", body = Problem, content_type = PROBLEM),
        (status = 422, description = "`invalid_complaint`: the explanation is empty, too long or holds control characters; `pointer` is `/explanation`.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn post_complaint(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    if !signed.query_pairs().is_empty() {
        return Err(malformed("This route takes no query."));
    }
    let (contested, explanation) = parse_complaint(signed.json()?)?;
    let written = store::complain(
        state.pool(),
        standing(&state)?,
        &signed.caller().account(),
        contested,
        &explanation,
    )
    .await?;
    Ok(answer(written, |lodged| ComplaintReceived {
        complaint_id: hex(&lodged.complaint_id),
        received_at: lodged.received_at,
    }))
}
