//! The HTTP routes of the moderation module: the report route, which an
//! account signs, and the staff routes under `/moderation`, which require
//! the permission `moderate`.

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AppState, CommentStanding, LimitClass, LookupError, Problem, SignedRequest, StaffRequest,
    limited, require,
};
use ws_protocol::{AccountId, ContentId};

use crate::error::{Code, Failure};
use crate::store::{
    self, Basis, Decided, Position, Received, Ruling, TimePosition, Verdict, Written,
};
use crate::{
    CaseState, Category, Complaint, ComplaintOutcome, ContentKind, Ground, Outcome, Party, Reach,
    StartedBy, hex,
};

/// The most characters, Unicode scalar values, an explanation may have.
pub const EXPLANATION_MAX_CHARS: usize = 2000;

/// The most characters of a reporter's name: room for any personal name,
/// and a bound on what a report stores.
const NAME_MAX_CHARS: usize = 200;

/// The most characters of an email address: the longest path of RFC 5321,
/// section 4.5.3.1.3.
const EMAIL_MAX_CHARS: usize = 254;

/// The most characters of the law a removal names: room for a provision
/// with the name of its act, and a bound on what a decision stores.
const LAW_MAX_CHARS: usize = 200;

/// The routes, with their rate limit classes: a report, an appeal and a
/// complaint are `report`, a budget per account, so one person cannot
/// flood the queue; the staff routes are `staff`, spent against the
/// client address as every staff route; the author's statements and the
/// reporter's reports are `account_read`, as every signed read of the
/// caller's own records.
pub(crate) fn router() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(LimitClass::Report, routes!(post_report)))
        .routes(limited(LimitClass::Report, routes!(post_appeal)))
        .routes(limited(LimitClass::Staff, routes!(list_cases)))
        .routes(limited(LimitClass::Staff, routes!(get_case)))
        .routes(limited(LimitClass::Staff, routes!(get_case_comment)))
        .routes(limited(LimitClass::Staff, routes!(decide_case)))
        .routes(limited(LimitClass::AccountRead, routes!(list_statements)))
        .routes(limited(LimitClass::AccountRead, routes!(list_own_reports)))
        .routes(limited(LimitClass::Report, routes!(post_complaint)))
        .routes(limited(LimitClass::Staff, routes!(list_complaints)))
        .routes(limited(LimitClass::Staff, routes!(decide_complaint)))
}

/// A report of a post, or of a comment under a post.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewReport {
    /// The post id, 66 lowercase hex digits, as the posts routes name a
    /// post: the post reported, or the post the reported comment stands
    /// under.
    pub post_id: String,
    /// For a report of a comment only: the comment id, 66 lowercase hex
    /// digits, as the comments routes name a comment.
    #[serde(default)]
    pub comment_id: Option<String>,
    /// What the report says is wrong.
    pub category: Category,
    /// Whether the reporter holds the post to be illegal or against the
    /// guideline.
    pub ground: Ground,
    /// Why, in plain text: 1 to 2000 characters, not only white space, no
    /// control characters but line feed and tab.
    pub explanation: String,
    /// For the ground `illegal` only, and then required and true: the
    /// reporter believes the report accurate and complete, in good faith.
    #[serde(default)]
    pub good_faith: Option<bool>,
    /// For the ground `illegal` outside the category `child_sexual_abuse`
    /// only, and then required: the reporter's name, 1 to 200 characters.
    #[serde(default)]
    pub name: Option<String>,
    /// Required with `name`, and only with it: the reporter's email
    /// address, at most 254 characters, with one `@` and text on both
    /// sides. The hub sends it no mail yet.
    #[serde(default)]
    pub email: Option<String>,
}

/// The reporter's confirmation: the report's id and when the hub received
/// it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReportReceived {
    /// The report id, 32 lowercase hex digits.
    pub report_id: String,
    /// When the hub received the report, in seconds since the Unix epoch.
    pub received_at: i64,
}

/// The content a case names.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ContentRef {
    /// What kind of content.
    pub kind: ContentKind,
    /// The account id of the post's author, or of the comment's writer, 32
    /// lowercase hex digits.
    pub author: String,
    /// The post id, 66 lowercase hex digits: the post, or the post the
    /// comment stands under. Read the post through `GET /posts/{post_id}`
    /// and the comment through `GET /moderation/cases/{case_id}/comment`.
    pub post_id: String,
    /// For a comment only: the comment id, 66 lowercase hex digits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment_id: Option<String>,
}

/// An open case as the queue lists it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CaseSummary {
    /// The case id, 32 lowercase hex digits.
    pub case_id: String,
    /// What the case names.
    pub content: ContentRef,
    /// What started the case: `report` or `appeal`.
    pub started_by: StartedBy,
    /// When the case opened, in seconds since the Unix epoch.
    pub opened_at: i64,
    /// How many reports the case holds. Only the queue, which requires
    /// `moderate`, shows it. Zero for an appeal case.
    pub report_count: i64,
    /// Whether a report of the case says `illegal`.
    pub illegal: bool,
}

/// A page of the queue.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CaseList {
    /// Open cases, those with an `illegal` report first, then oldest
    /// first. At most 50.
    pub cases: Vec<CaseSummary>,
    /// The cursor of the next page, or null on the last page. Treat it as
    /// opaque.
    pub next_cursor: Option<String>,
}

/// The name and email address an `illegal` report gave.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Contact {
    /// The reporter's name.
    pub name: String,
    /// The reporter's email address.
    pub email: String,
}

/// A report of a case, as a moderator reads it. It never names the
/// reporter's account.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReportView {
    /// The report id, 32 lowercase hex digits.
    pub report_id: String,
    /// When the hub received the report, in seconds since the Unix epoch.
    pub received_at: i64,
    /// What the report says is wrong.
    pub category: Category,
    /// Illegal or against the guideline.
    pub ground: Ground,
    /// The reporter's explanation.
    pub explanation: String,
    /// For an `illegal` report outside `child_sexual_abuse`, the name and
    /// email address the reporter gave; otherwise null.
    pub contact: Option<Contact>,
}

/// Who the comment a case names is served to now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CaseCommentState {
    /// To everyone, in the post's list.
    Published,
    /// Hidden by the post's author: to the writer and the post's author.
    Hidden,
    /// Withheld by a moderator's removal: to the writer, and to a
    /// moderator through the case.
    Withheld,
    /// Held by the reviewer: only the writer sees it.
    Held,
    /// Sent back by the reviewer with a reason: only the writer sees it.
    Rephrase,
    /// To nobody: the writer deleted it, or it went with its post or an
    /// account, the writer's from the moment of its deletion. The answer
    /// holds none of its text.
    Gone,
}

/// The key directory's answers a moderator needs to verify the comment,
/// as the post's list serves them (section 9 of
/// docs/protocol/comments.md).
#[derive(Debug, Clone, Default, Serialize, Deserialize, ToSchema)]
pub struct CaseCommentDirectory {
    /// The key standing envelopes (structure type 49) of the device key
    /// that signed the comment, in base64url without padding.
    pub key_standings: Vec<String>,
    /// The hub key certificate envelopes (structure type 48) of the hub
    /// media key that signed the record and of the hub directory key, in
    /// base64url without padding.
    pub hub_key_certificates: Vec<String>,
}

/// The comment a case names, as the hub holds it now. The hub does not
/// vouch for the text: a client verifies the signature as for the post's
/// list.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CaseComment {
    /// The comment's writer, the `author` of the case, 32 lowercase hex
    /// digits.
    pub writer: String,
    /// Who the comment is served to now.
    pub state: CaseCommentState,
    /// The reviewer's reason for holding or sending back the comment, for
    /// `held` and `rephrase` only. Absent otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
    /// The comment envelope in base64url without padding, null when gone.
    pub comment: Option<String>,
    /// The comment record in base64url without padding, null when gone.
    pub record: Option<String>,
    /// Hub data, outside every signature: when the hub published the
    /// comment, in seconds since the Unix epoch, null when gone or not yet
    /// published.
    pub published_at: Option<u64>,
    /// The directory answers to verify the comment, empty when gone.
    pub directory: CaseCommentDirectory,
}

/// A case with its reports.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CaseView {
    /// The case id, 32 lowercase hex digits.
    pub case_id: String,
    /// What the case names.
    pub content: ContentRef,
    /// What started the case: `report` or `appeal`.
    pub started_by: StartedBy,
    /// Where the case stands.
    pub state: CaseState,
    /// When the case opened, in seconds since the Unix epoch.
    pub opened_at: i64,
    /// The reports, oldest first. Empty for an appeal case.
    pub reports: Vec<ReportView>,
    /// The decision that closed the case, or null while it is open.
    pub decision: Option<DecisionView>,
    /// The complaints against the decision, oldest first.
    pub complaints: Vec<ComplaintView>,
}

/// A complaint against a case's decision, as a moderator reads it. It
/// never names the complainant's account.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ComplaintView {
    /// The complaint id, 32 lowercase hex digits, which its decision names.
    pub complaint_id: String,
    /// Who lodged it: the author of the content, or a reporter of the case.
    pub party: Party,
    /// When the hub received it, in seconds since the Unix epoch.
    pub received_at: i64,
    /// The complainant's reasons, plain text as they wrote it.
    pub explanation: String,
    /// The moderator's decision of the complaint, or null while it is open.
    pub decision: Option<ComplaintDecisionView>,
}

/// An open complaint as the staff list shows it. Its text is in the case
/// read, which writes the staff log.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ComplaintSummary {
    /// The complaint id, 32 lowercase hex digits.
    pub complaint_id: String,
    /// The case whose decision it contests, 32 lowercase hex digits.
    pub case_id: String,
    /// Who lodged it: the author of the content, or a reporter of the case.
    pub party: Party,
    /// When the hub received it, in seconds since the Unix epoch.
    pub received_at: i64,
}

/// A page of the open complaints.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ComplaintList {
    /// Open complaints, oldest first. At most 50.
    pub complaints: Vec<ComplaintSummary>,
    /// The cursor of the next page, or null on the last page. Treat it as
    /// opaque.
    pub next_cursor: Option<String>,
}

/// A moderator's decision of a complaint (article 20 of the Digital
/// Services Act).
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewComplaintDecision {
    /// Whether the decision stands or is reversed. A reporter's complaint
    /// against a removal cannot be reversed in this version.
    pub outcome: ComplaintOutcome,
    /// Why, in plain text, for the complainant: 1 to 2000 characters, not
    /// only white space, no control characters but line feed and tab.
    pub reasons: String,
    /// For `reversed` on a reporter's complaint against no action only,
    /// and then required unless another complaint reversed the decision
    /// before: the removal of the post, with the members and the rules of
    /// a case's removal.
    #[serde(default)]
    pub removal: Option<NewRemoval>,
}

/// The removal a reversal of a reporter's complaint against no action
/// makes: what a decision of a case gives for `removed`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewRemoval {
    /// Required: whether the content is illegal or breaks the guideline.
    #[serde(default)]
    pub ground: Option<Ground>,
    /// For the ground `illegal` only, and then required: the law the
    /// content breaks, 1 to 200 characters on one line.
    #[serde(default)]
    pub law: Option<String>,
    /// For the ground `guideline` only, and then required: the guideline
    /// rule the content breaks.
    #[serde(default)]
    pub rule: Option<Category>,
    /// Why, in plain text, for the author, who reads it in the statement
    /// of reasons: 1 to 2000 characters, not only white space, no control
    /// characters but line feed and tab.
    pub explanation: String,
    /// For the ground `illegal` only: delist every object of the post's
    /// media, as a case's removal does. Absent means false.
    #[serde(default)]
    pub delist_media: bool,
}

/// A complaint's decision as the hub holds it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ComplaintDecisionView {
    /// Whether the decision stands or was reversed.
    pub outcome: ComplaintOutcome,
    /// The moderator's reasons for the complainant.
    pub reasons: String,
    /// The staff id of the moderator who decided the complaint, 32
    /// lowercase hex digits.
    pub staff: String,
    /// Whether that moderator also made the decision the complaint
    /// contests. The hub does not refuse it; see the module README.
    pub same_moderator: bool,
    /// When the hub recorded it, in seconds since the Unix epoch.
    pub decided_at: i64,
    /// For a reversal of a reporter's complaint that removed the post: the
    /// case whose decision is the removal, 32 lowercase hex digits;
    /// otherwise null.
    pub removal_case_id: Option<String>,
}

/// A complaint against a decision (article 20 of the Digital Services
/// Act). It names the decision by exactly one of `case_id` and
/// `report_id`.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewComplaint {
    /// For the author: the `case_id` of a statement of reasons, 32
    /// lowercase hex digits.
    #[serde(default)]
    pub case_id: Option<String>,
    /// For a reporter: the id of their report, 32 lowercase hex digits,
    /// whose case's decision they contest.
    #[serde(default)]
    pub report_id: Option<String>,
    /// Why, in plain text: 1 to 2000 characters, not only white space, no
    /// control characters but line feed and tab.
    pub explanation: String,
}

/// The complainant's confirmation: the complaint's id and when the hub
/// received it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ComplaintReceived {
    /// The complaint id, 32 lowercase hex digits.
    pub complaint_id: String,
    /// When the hub received the complaint, in seconds since the Unix
    /// epoch.
    pub received_at: i64,
}

/// A moderator's decision of a case: the facts of a statement of reasons
/// (article 17(3) of the Digital Services Act) that the moderator gives.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewDecision {
    /// What the moderator decides.
    pub outcome: Outcome,
    /// For `removed` only, and then required: whether the content is
    /// illegal or breaks the guideline.
    #[serde(default)]
    pub ground: Option<Ground>,
    /// For the ground `illegal` only, and then required: the law the
    /// content breaks, 1 to 200 characters on one line.
    #[serde(default)]
    pub law: Option<String>,
    /// For the ground `guideline` only, and then required: the guideline
    /// rule the content breaks.
    #[serde(default)]
    pub rule: Option<Category>,
    /// Why, in plain text, for the person who will read it: 1 to 2000
    /// characters, not only white space, no control characters but line
    /// feed and tab.
    pub explanation: String,
    /// For the ground `illegal` only: delist every object of the removed
    /// post's media, at once and for good. The hosted provider stops
    /// serving the bytes and never stores them again, also for every
    /// other post that holds the same bytes, of any account. Version 1
    /// cannot undo it. Absent means false.
    #[serde(default)]
    pub delist_media: bool,
}

/// A decision as the hub holds it: what the moderator gave, and what the
/// hub adds.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DecisionView {
    /// What the moderator decided.
    pub outcome: Outcome,
    /// For `removed`, illegal or against the guideline; otherwise null.
    pub ground: Option<Ground>,
    /// For the ground `illegal`, the law; otherwise null.
    pub law: Option<String>,
    /// For the ground `guideline`, the rule; otherwise null.
    pub rule: Option<Category>,
    /// Whether the moderator chose to delist the removed post's media.
    pub delist_media: bool,
    /// Whether the decision withheld the post: true for a removal of a
    /// post the hub still held, false for no action and for a removal of
    /// a post its author or the account deletion had removed before. A
    /// removal that withheld nothing delisted nothing either.
    pub withheld: bool,
    /// The moderator's explanation.
    pub explanation: String,
    /// What started the case.
    pub started_by: StartedBy,
    /// Whether automated means decided. Always false: a person decides.
    pub automated: bool,
    /// How far the decision reaches.
    pub reach: Reach,
    /// When the decision's effect ends, in seconds since the Unix epoch,
    /// or null for no end.
    pub ends_at: Option<i64>,
    /// The staff id of the moderator who decided, 32 lowercase hex digits.
    pub staff: String,
    /// When the hub recorded the decision, in seconds since the Unix
    /// epoch.
    pub decided_at: i64,
}

/// A statement of reasons (article 17(3) of the Digital Services Act)
/// about content the caller wrote: what the decision stores, without
/// anything about the reports or the moderator.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Statement {
    /// The case id, 32 lowercase hex digits: the decision's name, which a
    /// complaint will give.
    pub case_id: String,
    /// The content the decision restricts.
    pub content: ContentRef,
    /// What was decided.
    pub outcome: Outcome,
    /// How far the decision reaches.
    pub reach: Reach,
    /// When the decision's effect ends, in seconds since the Unix epoch,
    /// or null for no end.
    pub ends_at: Option<i64>,
    /// When the hub recorded the decision, in seconds since the Unix
    /// epoch.
    pub decided_at: i64,
    /// What started the case: `report`, a person's report, not the
    /// platform's own check.
    pub started_by: StartedBy,
    /// Whether automated means decided, or found the content. Always
    /// false: a person reported it and a person decided.
    pub automated: bool,
    /// Illegal or against the guideline, for a removal. Null for an
    /// appeal decision.
    pub ground: Option<Ground>,
    /// For the ground `illegal`, the law the content breaks; otherwise
    /// null.
    pub law: Option<String>,
    /// For the ground `guideline`, the rule the content breaks; otherwise
    /// null.
    pub rule: Option<Category>,
    /// The moderator's explanation of why the content breaks the law or
    /// the rule.
    pub explanation: String,
    /// Whether the decision delisted the post's media: the hub issues no
    /// grant for the bytes, in any post, and its provider stops serving
    /// them and never stores them again. Always false for a comment, which
    /// has no media.
    pub media_delisted: bool,
    /// Whether the platform takes a complaint about the decision.
    pub complaint: Complaint,
    /// When a moderator reversed the decision on a complaint, in seconds
    /// since the Unix epoch, or null while it stands. A reversed removal no
    /// longer withholds the post; media it delisted stays delisted.
    pub reversed_at: Option<i64>,
}

/// A page of the caller's statements.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct StatementList {
    /// The statements about posts, newest first.
    pub statements: Vec<Statement>,
    /// The statements about comments, newest first, each with a `content`
    /// of kind `comment`. Apart from `statements`, so that a client that
    /// knows only statements about posts shows none of them as one about a
    /// post. The two lists together hold at most 50, and the cursor follows
    /// the last of both.
    pub comment_statements: Vec<Statement>,
    /// The cursor of the next page, or null on the last page. Treat it as
    /// opaque.
    pub next_cursor: Option<String>,
}

/// The decision of a report's case, as its reporter reads it: what was
/// decided, on which ground, that a person decided, and how to contest
/// it. Nothing of the law, the rule, the explanation, the media or the
/// moderator.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OwnReportDecision {
    /// When the hub recorded the decision, in seconds since the Unix
    /// epoch.
    pub decided_at: i64,
    /// What was decided.
    pub outcome: Outcome,
    /// For `removed`, whether the post was removed as illegal or as
    /// against the guideline; otherwise null.
    pub ground: Option<Ground>,
    /// Whether automated means decided. Always false: a person decides.
    pub automated: bool,
    /// Whether the platform takes a complaint about the decision.
    pub complaint: Complaint,
    /// When a moderator reversed the decision on a complaint, in seconds
    /// since the Unix epoch, or null while it stands. It never says who
    /// complained.
    pub reversed_at: Option<i64>,
    /// What holds in place of a decision of no action that a complaint
    /// reversed: the removal of the post. Null while the decision stands,
    /// and for a reversed removal, which no decision replaces.
    pub replaced_by: Option<ReplacingRemoval>,
}

/// The removal that holds in place of a reversed decision of no action.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReplacingRemoval {
    /// What was decided: `removed`.
    pub outcome: Outcome,
    /// Whether the post was removed as illegal or as against the
    /// guideline.
    pub ground: Option<Ground>,
    /// When the hub recorded the removal, in seconds since the Unix
    /// epoch.
    pub decided_at: i64,
    /// When a moderator reversed the removal on the author's complaint, in
    /// seconds since the Unix epoch, or null while it stands.
    pub reversed_at: Option<i64>,
}

/// A report the caller sent, with the decision of its case.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OwnReport {
    /// The report id, 32 lowercase hex digits, as the confirmation gave
    /// it.
    pub report_id: String,
    /// When the hub received the report, in seconds since the Unix epoch.
    pub received_at: i64,
    /// The post id the report named, 66 lowercase hex digits, or for a
    /// report of a comment the post the comment stands under.
    pub post_id: String,
    /// For a report of a comment only: the comment id, 66 lowercase hex
    /// digits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment_id: Option<String>,
    /// The decision of the report's case, or null while the case is open.
    pub decision: Option<OwnReportDecision>,
}

/// A page of the caller's reports.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OwnReportList {
    /// The reports of posts, newest first.
    pub reports: Vec<OwnReport>,
    /// The reports of comments, newest first, each with `comment_id`.
    /// Apart from `reports`, so that a client that knows only reports of
    /// posts shows none of them as a report of a post. The two lists
    /// together hold at most 50, and the cursor follows the last of both.
    pub comment_reports: Vec<OwnReport>,
    /// The cursor of the next page, or null on the last page. Treat it as
    /// opaque.
    pub next_cursor: Option<String>,
}

/// `N` bytes from `2 * N` lowercase hex digits.
fn parse_hex<const N: usize>(text: &[u8]) -> Option<[u8; N]> {
    let (pairs, rest) = text.as_chunks::<2>();
    if !rest.is_empty() || pairs.len() != N {
        return None;
    }
    let digit = |b: u8| match b {
        b'0'..=b'9' | b'a'..=b'f' => char::from(b).to_digit(16),
        _ => None,
    };
    let mut bytes = [0; N];
    for (byte, &[high, low]) in bytes.iter_mut().zip(pairs) {
        let value = digit(high)?.checked_mul(16)?.checked_add(digit(low)?)?;
        *byte = u8::try_from(value).ok()?;
    }
    Some(bytes)
}

fn malformed(detail: &'static str) -> Failure {
    Failure::refuse(Code::Malformed, detail)
}

/// Text that holds no control character but line feed and tab.
fn plain(text: &str) -> bool {
    !text
        .chars()
        .any(|c| c.is_control() && c != '\n' && c != '\t')
}

/// Text of 1 to `max` characters, not only white space, with no control
/// character but line feed and tab.
fn bounded(text: &str, max: usize) -> bool {
    !text.trim().is_empty() && text.chars().count() <= max && plain(text)
}

/// A name: bounded text on one line, so with no control character at all
/// and neither of Unicode's two line separators.
fn one_line(text: &str, max: usize) -> bool {
    bounded(text, max)
        && !text
            .chars()
            .any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'))
}

/// An email address as far as the hub checks one: one `@` with text on
/// both sides, no white space or control character, at most 254
/// characters.
fn email_form(text: &str) -> bool {
    let mut parts = text.split('@');
    let (Some(local), Some(domain), None) = (parts.next(), parts.next(), parts.next()) else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && text.chars().count() <= EMAIL_MAX_CHARS
        && !text.chars().any(|c| c.is_whitespace() || c.is_control())
}

/// The report a body states, or the refusal of its first broken rule.
fn parse_report(body: NewReport) -> Result<store::Report, Failure> {
    let post_id = ContentId::from_text(&body.post_id)
        .map_err(|_| malformed("post_id is 66 lowercase hex digits."))?;
    let comment_id = body
        .comment_id
        .map(|id| ContentId::from_text(&id))
        .transpose()
        .map_err(|_| malformed("comment_id is 66 lowercase hex digits."))?;
    if !bounded(&body.explanation, EXPLANATION_MAX_CHARS) {
        return Err(Failure::invalid(
            "/explanation",
            "The explanation is 1 to 2000 characters of plain text.",
        ));
    }
    let asks_contact =
        body.ground == Ground::Illegal && body.category != Category::ChildSexualAbuse;
    match (body.ground, body.good_faith) {
        (Ground::Illegal, Some(true)) | (Ground::Guideline, None) => {}
        (Ground::Illegal, _) => {
            return Err(Failure::invalid(
                "/good_faith",
                "A report of illegal content states good faith as true.",
            ));
        }
        (Ground::Guideline, Some(_)) => {
            return Err(Failure::invalid(
                "/good_faith",
                "Only a report of illegal content states good faith.",
            ));
        }
    }
    let contact = match (asks_contact, body.name, body.email) {
        (false, None, None) => None,
        (false, ..) => {
            return Err(Failure::invalid(
                "/name",
                "Only a report of illegal content outside child sexual abuse gives a name and an \
                 email address.",
            ));
        }
        (true, Some(name), _) if !one_line(&name, NAME_MAX_CHARS) => {
            return Err(Failure::invalid(
                "/name",
                "The name is 1 to 200 characters on one line.",
            ));
        }
        (true, None, _) => {
            return Err(Failure::invalid(
                "/name",
                "A report of illegal content gives the reporter's name.",
            ));
        }
        (true, Some(name), Some(email)) if email_form(&email) => Some((name, email)),
        (true, Some(_), _) => {
            return Err(Failure::invalid(
                "/email",
                "A report of illegal content gives an email address with one @ and text on \
                 both sides.",
            ));
        }
    };
    Ok(store::Report {
        post_id,
        comment_id,
        category: body.category,
        ground: body.ground,
        explanation: body.explanation,
        contact,
    })
}

/// The decision a body states, or the refusal of its first broken rule.
fn parse_decision(body: NewDecision) -> Result<store::Decision, Failure> {
    if !bounded(&body.explanation, EXPLANATION_MAX_CHARS) {
        return Err(Failure::invalid_decision(
            "/explanation",
            "The explanation is 1 to 2000 characters of plain text.",
        ));
    }
    let ruling = match (body.outcome, body.ground, body.law, body.rule) {
        (Outcome::NoAction, None, None, None) => Ruling::NoAction,
        (Outcome::AppealUpheld, None, None, None) => Ruling::AppealUpheld,
        (Outcome::AppealRejected, None, None, None) => Ruling::AppealRejected,
        (Outcome::AppealUpheld | Outcome::AppealRejected, ..) => {
            return Err(Failure::invalid_decision(
                "/ground",
                "An appeal decision names no ground, law or rule.",
            ));
        }
        (Outcome::NoAction, ..) => {
            return Err(Failure::invalid_decision(
                "/ground",
                "A decision of no action names no ground, law or rule.",
            ));
        }
        (Outcome::Removed, None, ..) => {
            return Err(Failure::invalid_decision(
                "/ground",
                "A removal names its ground, illegal or guideline.",
            ));
        }
        (Outcome::Removed, Some(Ground::Illegal), _, Some(_)) => {
            return Err(Failure::invalid_decision(
                "/rule",
                "A removal of illegal content names a law, not a guideline rule.",
            ));
        }
        (Outcome::Removed, Some(Ground::Illegal), Some(law), None)
            if one_line(&law, LAW_MAX_CHARS) =>
        {
            Ruling::Removed(Basis::Illegal {
                law,
                delist_media: body.delist_media,
            })
        }
        (Outcome::Removed, Some(Ground::Illegal), _, None) => {
            return Err(Failure::invalid_decision(
                "/law",
                "A removal of illegal content names the law, 1 to 200 characters on one line.",
            ));
        }
        (Outcome::Removed, Some(Ground::Guideline), Some(_), _) => {
            return Err(Failure::invalid_decision(
                "/law",
                "A removal for the guideline names a rule, not a law.",
            ));
        }
        (Outcome::Removed, Some(Ground::Guideline), None, Some(rule)) => {
            Ruling::Removed(Basis::Guideline(rule))
        }
        (Outcome::Removed, Some(Ground::Guideline), None, None) => {
            return Err(Failure::invalid_decision(
                "/rule",
                "A removal for the guideline names the rule the content breaks.",
            ));
        }
    };
    if body.delist_media && !ruling.delists_media() {
        return Err(Failure::invalid_decision(
            "/delist_media",
            "Only a removal of illegal content delists its media.",
        ));
    }
    Ok(store::Decision {
        ruling,
        explanation: body.explanation,
    })
}

/// The removal of a reversal, checked by the rules of a case's removal;
/// a refusal names the member under `/removal`.
fn parse_removal(body: NewRemoval) -> Result<store::Decision, Failure> {
    let decision = NewDecision {
        outcome: Outcome::Removed,
        ground: body.ground,
        law: body.law,
        rule: body.rule,
        explanation: body.explanation,
        delist_media: body.delist_media,
    };
    parse_decision(decision).map_err(|failure| match failure {
        Failure::Refused {
            code,
            detail,
            pointer,
        } => Failure::Refused {
            code,
            detail,
            pointer: pointer.map(|pointer| match pointer {
                "/explanation" => "/removal/explanation",
                "/ground" => "/removal/ground",
                "/law" => "/removal/law",
                "/rule" => "/removal/rule",
                "/delist_media" => "/removal/delist_media",
                _ => "/removal",
            }),
        },
        other @ (Failure::Problem(_)
        | Failure::Busy
        | Failure::Database(_)
        | Failure::Internal(_)) => other,
    })
}

fn decision_view(decided: Decided) -> DecisionView {
    let (outcome, ground, law, rule) = decided.decision.ruling.columns();
    DecisionView {
        outcome,
        ground,
        law: law.map(str::to_owned),
        rule,
        delist_media: decided.decision.ruling.delists_media(),
        withheld: decided.withheld,
        explanation: decided.decision.explanation,
        started_by: decided.started_by,
        automated: decided.automated,
        reach: decided.reach,
        ends_at: decided.ends_at,
        staff: hex(decided.staff.as_bytes()),
        decided_at: decided.decided_at,
    }
}

fn received(received: Received) -> ReportReceived {
    ReportReceived {
        report_id: hex(&received.report_id),
        received_at: received.received_at,
    }
}

fn wired<'a, T: ?Sized>(found: Option<&'a T>, what: &'static str) -> Result<&'a T, Failure> {
    found.ok_or(Failure::Internal(what))
}

const PROBLEM: &str = "application/problem+json";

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
async fn post_report(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    if !signed.query_pairs().is_empty() {
        return Err(malformed("This route takes no query."));
    }
    let report = parse_report(signed.json()?)?;
    let with = store::Reporting {
        posts: wired(state.published_posts(), "the app has no published posts")?,
        comments: wired(
            state.published_comments(),
            "the app has no published comments",
        )?,
        standing: wired(state.account_standing(), "the app has no account standing")?,
    };
    let outcome = store::report(state.pool(), with, &signed.caller().account(), &report).await?;
    Ok(match outcome {
        Written::New(new) => (StatusCode::CREATED, Json(received(new))).into_response(),
        Written::Existing(old) => (StatusCode::OK, Json(received(old))).into_response(),
    })
}

/// An appeal against the reviewer's verdict on a comment.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewAppeal {
    /// The comment id, 66 lowercase hex digits.
    pub comment_id: String,
}

/// The confirmation of an appeal: the case id and when the hub received
/// it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AppealReceived {
    /// The case id, 32 lowercase hex digits.
    pub case_id: String,
    /// When the hub received the appeal, in seconds since the Unix epoch.
    pub received_at: i64,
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
async fn post_appeal(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    if !signed.query_pairs().is_empty() {
        return Err(malformed("This route takes no query."));
    }
    let body: NewAppeal = signed.json()?;
    let comment_id = ContentId::from_text(&body.comment_id)
        .map_err(|_| malformed("comment_id is 66 lowercase hex digits."))?;
    let comments = wired(
        state.published_comments(),
        "the app has no published comments",
    )?;
    let standing = wired(state.account_standing(), "the app has no account standing")?;
    let account = signed.caller().account();
    let outcome = store::appeal(state.pool(), comments, standing, &account, &comment_id).await?;
    let (status, received) = match outcome {
        Written::New(new) => (StatusCode::CREATED, new),
        Written::Existing(old) => (StatusCode::OK, old),
    };
    Ok((
        status,
        Json(AppealReceived {
            case_id: hex(&received.case_id),
            received_at: received.received_at,
        }),
    )
        .into_response())
}

/// The 1 byte of the group, 1 for cases with an `illegal` report, and the
/// 8 bytes of the seq of the last case a page served, in hex.
fn cursor((illegal, seq): Position) -> String {
    let mut bytes = vec![u8::from(illegal)];
    bytes.extend_from_slice(&seq.to_be_bytes());
    hex(&bytes)
}

fn read_cursor(value: &[u8]) -> Result<Position, Failure> {
    let invalid = || Failure::refuse(Code::InvalidCursor, "The cursor is malformed.");
    let [group, seq @ ..] = parse_hex::<9>(value).ok_or_else(invalid)?;
    let illegal = match group {
        0 => false,
        1 => true,
        _ => return Err(invalid()),
    };
    Ok((illegal, i64::from_be_bytes(seq)))
}

fn content_ref(content: &store::Content) -> ContentRef {
    ContentRef {
        kind: content.kind(),
        author: hex(content.author.as_bytes()),
        post_id: content.post_id.to_text(),
        comment_id: content.comment_id.map(|id| id.to_text()),
    }
}

/// The open cases. Requires `moderate`.
///
/// Cases with a report that says `illegal` come first, because a notice
/// of illegal content must be handled in a timely way, then the others;
/// within each group, oldest first. Pass `cursor` from the last page for
/// the next.
#[utoipa::path(
    get,
    path = "/cases",
    tag = "moderation",
    params(("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "A page of open cases.", body = CaseList),
        (status = 400, description = "`malformed`: more than one `cursor`. `invalid_cursor`: the cursor is malformed.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
    ),
)]
async fn list_cases(
    State(state): State<AppState>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Json<CaseList>, Failure> {
    let cursors: Vec<&[u8]> = staff.query_values(b"cursor").collect();
    let after = match cursors.as_slice() {
        [] => None,
        [one] => Some(read_cursor(one)?),
        _ => return Err(malformed("The query names at most one cursor.")),
    };
    let page = store::queue(state.pool(), after).await?;
    let next_cursor = match page.last() {
        Some(last) if i64::try_from(page.len()) == Ok(store::PAGE) => {
            Some(cursor((last.illegal, last.seq)))
        }
        _ => None,
    };
    let cases = page
        .iter()
        .map(|case| CaseSummary {
            case_id: hex(&case.case_id),
            content: content_ref(&case.content),
            started_by: case.started_by,
            opened_at: case.opened_at,
            report_count: case.reports,
            illegal: case.illegal,
        })
        .collect();
    Ok(Json(CaseList { cases, next_cursor }))
}

/// One case with its reports. Requires `moderate`.
///
/// Each report shows its category, ground, explanation and the time the
/// hub received it, and for an `illegal` report the name and email address
/// the reporter gave. No report names the reporter's account. The case
/// names the content; read the post through the routes that serve it to
/// everyone. Every read writes an entry `case_read` to the staff log.
#[utoipa::path(
    get,
    path = "/cases/{case_id}",
    tag = "moderation",
    params(("case_id" = String, Path, description = "The case id, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The case.", body = CaseView),
        (status = 400, description = "`malformed`: the case id does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `moderate` or was revoked before the read's log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`case_not_found`: no case has this id.", body = Problem, content_type = PROBLEM),
    ),
)]
async fn get_case(
    State(state): State<AppState>,
    case_id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Json<CaseView>, Failure> {
    let case_id = case_id_of(case_id)?;
    let log = wired(state.staff_log(), "the app has no staff log")?;
    let case = store::read_case(state.pool(), log, staff.caller(), case_id)
        .await?
        .ok_or(Failure::refuse(Code::CaseNotFound, "No case has this id."))?;
    Ok(Json(CaseView {
        case_id: hex(&case.case_id),
        content: content_ref(&case.content),
        started_by: case.started_by,
        state: case.state,
        opened_at: case.opened_at,
        reports: case
            .reports
            .into_iter()
            .map(|report| ReportView {
                report_id: hex(&report.report_id),
                received_at: report.received_at,
                category: report.category,
                ground: report.ground,
                explanation: report.explanation,
                contact: report.contact.map(|(name, email)| Contact { name, email }),
            })
            .collect(),
        decision: case.decision.map(decision_view),
        complaints: case
            .complaints
            .into_iter()
            .map(|complaint| ComplaintView {
                complaint_id: hex(&complaint.complaint_id),
                party: complaint.party,
                received_at: complaint.received_at,
                explanation: complaint.explanation,
                decision: complaint.decided.map(complaint_decision_view),
            })
            .collect(),
    }))
}

/// The comment a case names. Requires `moderate`.
///
/// The comment as the hub holds it now, published, hidden by the post's
/// author or withheld by a removal, with its signed bytes and the
/// directory answers to verify them as for the post's list, or `gone`
/// with no text. Every read writes an entry `case_read` to the staff log
/// before it answers.
#[utoipa::path(
    get,
    path = "/cases/{case_id}/comment",
    tag = "moderation",
    params(("case_id" = String, Path, description = "The case id, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The comment.", body = CaseComment),
        (status = 400, description = "`malformed`: the case id does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `moderate` or was revoked before the read's log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`case_not_found`: no case has this id. `comment_not_found`: the case names a post.", body = Problem, content_type = PROBLEM),
        (status = 503, description = "`hub_key_unusable`: the directory cannot answer with its keys now. `busy`: the directory reached its work limit; ask again.", body = Problem, content_type = PROBLEM),
    ),
)]
async fn get_case_comment(
    State(state): State<AppState>,
    case_id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Json<CaseComment>, Failure> {
    let case_id = case_id_of(case_id)?;
    let log = wired(state.staff_log(), "the app has no staff log")?;
    let comments = wired(
        state.published_comments(),
        "the app has no published comments",
    )?;
    let standing = wired(state.account_standing(), "the app has no account standing")?;
    let read = store::read_case_comment(
        state.pool(),
        log,
        comments,
        standing,
        staff.caller(),
        case_id,
    )
    .await?;
    let base64 = |bytes: &[u8]| URL_SAFE_NO_PAD.encode(bytes);
    let gone = |writer: AccountId| CaseComment {
        writer: hex(writer.as_bytes()),
        state: CaseCommentState::Gone,
        reason: None,
        comment: None,
        record: None,
        published_at: None,
        directory: CaseCommentDirectory::default(),
    };
    let (_writer_id, signer_key_id, media_key_id, view) = match read {
        store::CaseCommentRead::Report(writer, None) => return Ok(Json(gone(writer))),
        store::CaseCommentRead::Appeal(writer, None) => return Ok(Json(gone(writer))),
        store::CaseCommentRead::Report(writer, Some(held)) => {
            let comment_state = match held.standing {
                CommentStanding::Published => CaseCommentState::Published,
                CommentStanding::Hidden => CaseCommentState::Hidden,
                CommentStanding::Withheld => CaseCommentState::Withheld,
            };
            (
                writer,
                held.signer_key_id,
                held.media_key_id,
                CaseComment {
                    writer: hex(writer.as_bytes()),
                    state: comment_state,
                    reason: None,
                    comment: Some(base64(&held.envelope)),
                    record: Some(base64(&held.record)),
                    published_at: Some(held.published_at.as_secs()),
                    directory: CaseCommentDirectory::default(),
                },
            )
        }
        store::CaseCommentRead::Appeal(writer, Some(appeal)) => (
            writer,
            appeal.signer_key_id,
            appeal.media_key_id,
            CaseComment {
                writer: hex(writer.as_bytes()),
                state: if appeal.held {
                    CaseCommentState::Held
                } else {
                    CaseCommentState::Rephrase
                },
                reason: appeal.reason,
                comment: Some(base64(&appeal.envelope)),
                record: Some(base64(&appeal.record)),
                published_at: None,
                directory: CaseCommentDirectory::default(),
            },
        ),
    };
    let hub = wired(
        state.hub_directory(),
        "the app has no key directory that signs",
    )?;
    let answers = hub
        .answers(&state, &[signer_key_id], &[media_key_id])
        .await
        .map_err(|error| match error {
            LookupError::Busy => Failure::Busy,
            LookupError::HubKeyUnusable(_) => Failure::Problem(
                Problem::new(StatusCode::SERVICE_UNAVAILABLE)
                    .with_code(ws_core::HUB_KEY_UNUSABLE)
                    .with_detail("The directory cannot answer with its keys now."),
            ),
            LookupError::Database(_) | LookupError::Internal(_) => Failure::from(error),
        })?;
    let directory = CaseCommentDirectory {
        key_standings: answers.key_standings.iter().map(|b| base64(b)).collect(),
        hub_key_certificates: answers
            .hub_key_certificates
            .iter()
            .map(|b| base64(b))
            .collect(),
    };
    Ok(Json(CaseComment { directory, ..view }))
}

fn case_id_of(path: Result<Path<String>, PathRejection>) -> Result<[u8; 16], Failure> {
    path.ok()
        .and_then(|Path(text)| parse_hex::<16>(text.as_bytes()))
        .ok_or_else(|| malformed("A case id is 32 lowercase hex digits."))
}

/// Decide a case. Requires `moderate`.
///
/// The moderator decides no action, or that the content is no longer
/// shown, and gives what a statement of reasons holds: for a removal the
/// ground and the law or guideline rule it rests on, and for every
/// outcome an explanation for the person who will read it. The hub adds
/// that a report started the case, that a person decided, that the
/// decision reaches the whole platform with no end, who decided and when.
/// The decision closes the case. A removal stops the hub serving the post
/// or the comment on every route from the answer on, to anyone but a
/// comment's writer; the hub keeps it. A removal of
/// illegal content with `delist_media` also delists every object of the
/// post's media, for good and for every post that holds the same bytes:
/// from the answer on the hub issues no grant for them and names them
/// delisted wherever it serves their manifest, and its provider stops
/// serving them shortly after, also when the author's account is deleted
/// in between. A comment has no media, and `delist_media` on its case is
/// refused. A removal of content its author or the
/// account deletion removed before still decides the case, and answers
/// `withheld` false: nothing is withheld or delisted. Each decision writes
/// an entry `case_decide` to the staff log, and one that delists the
/// media of a post it withheld a second entry, `media_delist`. The same moderator sending the same
/// decision again gets the first, unchanged; any other decision of a
/// closed case is refused.
#[utoipa::path(
    post,
    path = "/cases/{case_id}/decision",
    tag = "moderation",
    params(("case_id" = String, Path, description = "The case id, 32 lowercase hex digits.")),
    request_body = NewDecision,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The hub recorded the decision now.", body = DecisionView),
        (status = 200, description = "The caller sent this decision of this case before: the first, unchanged.", body = DecisionView),
        (status = 400, description = "`malformed`: the case id does not parse, or the body is not JSON of this shape or names an unknown outcome, ground or rule.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `moderate` or was revoked before the decision's log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`case_not_found`: no case has this id.", body = Problem, content_type = PROBLEM),
        (status = 409, description = "`case_closed`: a moderator decided this case before, other than this. `cannot_publish`: an `appeal_upheld` decision on a comment that can no longer be published (the post or an account is gone, the comment was deleted or replaced, or comments are closed for the post); the case stays open.", body = Problem, content_type = PROBLEM),
        (status = 422, description = "`invalid_decision`: a member breaks a rule; `pointer` names it. The explanation is empty, too long or holds control characters; a removal lacks its ground, or its law or rule, or names the other one; no action names a ground, law or rule; `delist_media` is true on anything but a removal of illegal content, or on a comment's case. An appeal case takes `appeal_upheld` or `appeal_rejected`, not a report's outcomes, and the reverse.", body = Problem, content_type = PROBLEM),
    ),
)]
async fn decide_case(
    State(state): State<AppState>,
    case_id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Response, Failure> {
    let case_id = case_id_of(case_id)?;
    let decision = parse_decision(staff.json()?)?;
    let posts = wired(state.published_posts(), "the app has no published posts")?;
    let comments = wired(
        state.published_comments(),
        "the app has no published comments",
    )?;
    let delisting = wired(state.media_delisting(), "the app has no delist list")?;
    let standing = wired(state.account_standing(), "the app has no account standing")?;
    let directory = wired(state.key_directory(), "the app has no key directory")?;
    let log = wired(state.staff_log(), "the app has no staff log")?;
    let caller = staff.caller();
    Ok(
        match store::decide(
            state.pool(),
            &store::Restrictions {
                posts,
                comments,
                delisting,
                standing,
                directory,
            },
            log,
            caller,
            case_id,
            &decision,
        )
        .await?
        {
            Written::New(new) => (StatusCode::CREATED, Json(decision_view(new))).into_response(),
            Written::Existing(old) => (StatusCode::OK, Json(decision_view(old))).into_response(),
        },
    )
}

/// The 8 bytes of the time and the 16 of the id of the last entry a page
/// served, in hex.
fn time_cursor((at, id): TimePosition) -> String {
    let mut bytes = at.to_be_bytes().to_vec();
    bytes.extend_from_slice(&id);
    hex(&bytes)
}

/// The position of the query's `cursor`, or `None` without one.
fn read_time_cursor(signed: &SignedRequest) -> Result<Option<TimePosition>, Failure> {
    let cursors: Vec<&[u8]> = signed.query_values(b"cursor").collect();
    let value = match cursors.as_slice() {
        [] => return Ok(None),
        [one] => one,
        _ => return Err(malformed("The query names at most one cursor.")),
    };
    let invalid = || Failure::refuse(Code::InvalidCursor, "The cursor is malformed.");
    let (at, id) = value.split_at_checked(16).ok_or_else(invalid)?;
    let at = parse_hex::<8>(at).ok_or_else(invalid)?;
    let id = parse_hex::<16>(id).ok_or_else(invalid)?;
    Ok(Some((i64::from_be_bytes(at), id)))
}

/// The cursor after the last entry of a full page, or `None`.
fn next_time_cursor<T>(page: &[T], position: impl Fn(&T) -> TimePosition) -> Option<String> {
    match page.last() {
        Some(last) if i64::try_from(page.len()) == Ok(store::PAGE) => {
            Some(time_cursor(position(last)))
        }
        _ => None,
    }
}

fn statement_view(statement: store::Statement) -> Result<Statement, Failure> {
    let decided = statement.decided;
    let (outcome, ground, law, rule) = decided.decision.ruling.columns();
    Ok(Statement {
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
    })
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
async fn list_statements(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<StatementList>, Failure> {
    let after = read_time_cursor(&signed)?;
    let page = store::statements(state.pool(), &signed.caller().account(), after).await?;
    let next_cursor = next_time_cursor(&page, |last| (last.decided.decided_at, last.case_id));
    let (comment_statements, statements) = page
        .into_iter()
        .map(statement_view)
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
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
async fn list_own_reports(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<OwnReportList>, Failure> {
    let after = read_time_cursor(&signed)?;
    let page = store::own_reports(state.pool(), &signed.caller().account(), after).await?;
    let next_cursor = next_time_cursor(&page, |last| {
        (last.received.received_at, last.received.report_id)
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

/// The decision a complaint names and its reasons, or the refusal of its
/// first broken rule. The reasons follow the rule of a report's
/// explanation.
fn parse_complaint(body: NewComplaint) -> Result<(store::Contested, String), Failure> {
    let id = |text: &str| {
        parse_hex::<16>(text.as_bytes())
            .ok_or_else(|| malformed("An id is 32 lowercase hex digits."))
    };
    let contested = match (body.case_id, body.report_id) {
        (Some(case_id), None) => store::Contested::Case(id(&case_id)?),
        (None, Some(report_id)) => store::Contested::Report(id(&report_id)?),
        _ => {
            return Err(malformed(
                "A complaint names either a case_id or a report_id.",
            ));
        }
    };
    if !bounded(&body.explanation, EXPLANATION_MAX_CHARS) {
        return Err(Failure::Refused {
            code: Code::InvalidComplaint,
            detail: "The explanation is 1 to 2000 characters of plain text.",
            pointer: Some("/explanation"),
        });
    }
    Ok((contested, body.explanation))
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
async fn post_complaint(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    if !signed.query_pairs().is_empty() {
        return Err(malformed("This route takes no query."));
    }
    let (contested, explanation) = parse_complaint(signed.json()?)?;
    let standing = wired(state.account_standing(), "the app has no account standing")?;
    let account = signed.caller().account();
    let written =
        store::complain(state.pool(), standing, &account, contested, &explanation).await?;
    let (status, lodged) = match written {
        Written::New(new) => (StatusCode::CREATED, new),
        Written::Existing(old) => (StatusCode::OK, old),
    };
    let received = ComplaintReceived {
        complaint_id: hex(&lodged.complaint_id),
        received_at: lodged.received_at,
    };
    Ok((status, Json(received)).into_response())
}

fn complaint_decision_view(decided: store::ComplaintDecided) -> ComplaintDecisionView {
    ComplaintDecisionView {
        outcome: decided.outcome,
        reasons: decided.reasons,
        staff: hex(decided.staff.as_bytes()),
        same_moderator: decided.same_moderator,
        decided_at: decided.decided_at,
        removal_case_id: decided.removal_case.map(|case_id| hex(&case_id)),
    }
}

/// The open complaints. Requires `moderate`.
///
/// Each complaint not yet decided, oldest first: its id, the case whose
/// decision it contests and who lodged it, the author or a reporter, never
/// an account. Read its text in the case, which writes the staff log.
/// Pass `cursor` from the last page for the next.
#[utoipa::path(
    get,
    path = "/complaints",
    tag = "moderation",
    params(("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "A page of open complaints.", body = ComplaintList),
        (status = 400, description = "`malformed`: more than one `cursor`. `invalid_cursor`: the cursor is malformed.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
    ),
)]
async fn list_complaints(
    State(state): State<AppState>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Json<ComplaintList>, Failure> {
    let cursors: Vec<&[u8]> = staff.query_values(b"cursor").collect();
    let after = match cursors.as_slice() {
        [] => None,
        [one] => Some(i64::from_be_bytes(parse_hex::<8>(one).ok_or_else(
            || Failure::refuse(Code::InvalidCursor, "The cursor is malformed."),
        )?)),
        _ => return Err(malformed("The query names at most one cursor.")),
    };
    let page = store::open_complaints(state.pool(), after).await?;
    let next_cursor = match page.last() {
        Some(last) if i64::try_from(page.len()) == Ok(store::PAGE) => {
            Some(hex(&last.seq.to_be_bytes()))
        }
        _ => None,
    };
    let complaints = page
        .into_iter()
        .map(|complaint| ComplaintSummary {
            complaint_id: hex(&complaint.complaint_id),
            case_id: hex(&complaint.case_id),
            party: complaint.party,
            received_at: complaint.received_at,
        })
        .collect();
    Ok(Json(ComplaintList {
        complaints,
        next_cursor,
    }))
}

/// Decide a complaint. Requires `moderate`.
///
/// The moderator decides whether the decision the complaint contests
/// stands (`upheld`) or is reversed (`reversed`), and gives the reasons
/// the complainant reads. Reversing the author's complaint against a
/// removal serves the post again from the answer on, where it was served
/// before; media the removal delisted stays delisted, and a post its
/// author deleted while it was withheld is deleted instead. On a
/// comment's case it serves the comment again in its place, hidden if the
/// post's author had hidden it, unless its writer deleted it meanwhile.
/// Reversing a reporter's complaint against no action removes the post or
/// the comment with the `removal` it names, as a decision of a case
/// removes it: it decides the content's open case, or a new case closed
/// at once, whose id the answer gives; the author or the writer reads its
/// statement of reasons and can complain about it. A later reversal of
/// another complaint against the same decision names no removal and makes
/// none. A reporter's complaint against a removal can only be upheld in
/// this version, as can one against no action while another case's
/// removal of the content stands or once the removal an earlier complaint
/// made was reversed. The contested
/// case and its decision stay as they are. Each decision writes an entry
/// `complaint_decide` to the staff log, after the entries of the removal's
/// decision. The same moderator sending the same decision again gets the
/// first, unchanged; any other decision of a decided complaint is refused.
#[utoipa::path(
    post,
    path = "/complaints/{complaint_id}/decision",
    tag = "moderation",
    params(("complaint_id" = String, Path, description = "The complaint id, 32 lowercase hex digits.")),
    request_body = NewComplaintDecision,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The hub recorded the decision now.", body = ComplaintDecisionView),
        (status = 200, description = "The caller sent this decision of this complaint before: the first, unchanged.", body = ComplaintDecisionView),
        (status = 400, description = "`malformed`: the complaint id does not parse, or the body is not JSON of this shape or names an unknown outcome.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `moderate` or was revoked before the decision's log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`complaint_not_found`: no complaint has this id.", body = Problem, content_type = PROBLEM),
        (status = 409, description = "`complaint_decided`: a moderator decided this complaint before, other than this.", body = Problem, content_type = PROBLEM),
        (status = 422, description = "`invalid_decision`: a member breaks a rule; `pointer` names it. The reasons are empty, too long or hold control characters (`/reasons`); a member of the removal breaks a rule of a case's removal (`/removal/...`); the removal is missing on the first reversal of a reporter's complaint against no action, or sent with anything else (`/removal`); the removal of a comment delists media (`/removal/delist_media`). `reversal_not_built`: this version cannot make the reversal: a reporter's complaint against a removal; a reporter's complaint against no action while another case's removal of the post or the comment stands, or once the removal an earlier complaint made on the same decision was reversed; nothing changes.", body = Problem, content_type = PROBLEM),
        (status = 503, description = "`busy`: the open case of the post or the comment changed on every attempt; ask again after `Retry-After`.", body = Problem, content_type = PROBLEM),
    ),
)]
async fn decide_complaint(
    State(state): State<AppState>,
    complaint_id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Response, Failure> {
    let complaint_id = complaint_id
        .ok()
        .and_then(|Path(text)| parse_hex::<16>(text.as_bytes()))
        .ok_or_else(|| malformed("A complaint id is 32 lowercase hex digits."))?;
    let body: NewComplaintDecision = staff.json()?;
    if !bounded(&body.reasons, EXPLANATION_MAX_CHARS) {
        return Err(Failure::invalid_decision(
            "/reasons",
            "The reasons are 1 to 2000 characters of plain text.",
        ));
    }
    let ruling = store::ComplaintRuling {
        outcome: body.outcome,
        reasons: body.reasons,
        removal: body.removal.map(parse_removal).transpose()?,
    };
    let posts = wired(state.published_posts(), "the app has no published posts")?;
    let comments = wired(
        state.published_comments(),
        "the app has no published comments",
    )?;
    let delisting = wired(state.media_delisting(), "the app has no delist list")?;
    let standing = wired(state.account_standing(), "the app has no account standing")?;
    let directory = wired(state.key_directory(), "the app has no key directory")?;
    let log = wired(state.staff_log(), "the app has no staff log")?;
    let written = store::decide_complaint(
        state.pool(),
        &store::Restrictions {
            posts,
            comments,
            delisting,
            standing,
            directory,
        },
        log,
        staff.caller(),
        complaint_id,
        &ruling,
    )
    .await?;
    let (status, decided) = match written {
        Written::New(new) => (StatusCode::CREATED, new),
        Written::Existing(old) => (StatusCode::OK, old),
    };
    Ok((status, Json(complaint_decision_view(decided))).into_response())
}
