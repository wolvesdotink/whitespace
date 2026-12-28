//! The HTTP routes of objections: for the two sides, and for staff who hold
//! `enter_costs`. No route here calls the payment provider: a decision commits
//! with its entry in the staff log, and the payments module's worker does the
//! rest.

use axum::Json;
use axum::extract::State;
use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::text::parse_text;
use ws_core::{
    AppState, LimitClass, PathId, Problem, SignedRequest, StaffRequest, hex, limited,
    open_to_suspended, organisation_query, parse_hex, path_id, require,
};
use ws_protocol::AccountId;
use ws_protocol::terms::PartKind;

use crate::drafts_routes::{CollaborationDraft, CollaborationParts, draft_view, read};
use crate::error::{Code, Failure};
use crate::objections::{self, Case, Decision, Objection};
use crate::partnership_routes::CollaborationMonthPost;
use crate::routes::ORGANISATION;
use crate::submitted::Submitted;
use crate::terms_routes::{
    CollaborationSide, CollaborationVersion, malformed, request_id, version_view,
};

/// The most grapheme clusters and line breaks of what a side or staff write.
const TEXT_MAX: usize = 2000;
const LINE_BREAKS: usize = 60;

/// The routes with a body.
pub(crate) fn with_body() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(
            LimitClass::InvitationWrite,
            routes!(object_to_collaboration_part),
        ))
        // Staff decide without an answer that does not come.
        .routes(open_to_suspended(limited(
            LimitClass::InvitationWrite,
            routes!(answer_collaboration_objection),
        )))
        .routes(limited(
            LimitClass::Staff,
            routes!(decide_collaboration_objection),
        ))
}

/// The routes without one.
pub(crate) fn without_body() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(
            LimitClass::Staff,
            routes!(list_collaboration_objections),
        ))
        .routes(limited(
            LimitClass::Staff,
            routes!(read_collaboration_objection),
        ))
}

/// The body of `POST /collaborations/requests/{id}/objections`, and of the answer
/// to one.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CollaborationObjectionInput {
    /// The key of the part, 64 lowercase hex digits, as
    /// `GET /collaborations/requests/{id}/parts` has it, or the `id` of a month in
    /// `GET /collaborations/requests/{id}/partnership`.
    pub part: String,
    /// What the side says, 1 to 2000 grapheme clusters. It cannot be changed.
    pub text: String,
}

/// What staff decided about the money of a part.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CollaborationOutcome {
    /// It goes to the side that delivered the part.
    Released,
    /// It goes back to the side that paid.
    Returned,
}

/// The body of `POST /collaborations/objections/{id}/decision`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CollaborationDecisionInput {
    /// What becomes of the money.
    pub outcome: CollaborationOutcome,
    /// Why, 1 to 2000 grapheme clusters. Both sides read it.
    pub reason: String,
}

/// A decision of staff about an objection.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CollaborationDecision {
    /// What becomes of the money.
    pub outcome: CollaborationOutcome,
    /// Why.
    pub reason: String,
    /// When, in seconds since the Unix epoch.
    pub decided_at: i64,
}

/// What the side that paid for a part has against it.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CollaborationObjection {
    /// What it says. Null once its account is deleted, and for the other side
    /// after a moderator removed the request.
    pub text: Option<String>,
    /// When it objected, in seconds since the Unix epoch.
    pub objected_at: i64,
    /// Until when the other side can answer.
    pub answer_by: i64,
    /// What the other side says to it, by the same rules as `text`. Null until it
    /// has written.
    pub statement: Option<String>,
    /// When it said so.
    pub stated_at: Option<i64>,
    /// Until when staff decide. After that the money goes back to the side that
    /// paid. Null once they have, or the money went back without them.
    pub decide_by: Option<i64>,
    /// What they decided.
    pub decision: Option<CollaborationDecision>,
}

/// An objection in the list of staff.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CollaborationObjectionSummary {
    /// Its id, 32 lowercase hex digits.
    pub id: String,
    /// When the side that paid objected, in seconds since the Unix epoch.
    pub objected_at: i64,
    /// Until when the other side can answer.
    pub answer_by: i64,
    /// Whether it has.
    pub answered: bool,
    /// Until when staff decide.
    pub decide_by: i64,
}

/// The objections that wait for staff.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CollaborationObjectionList {
    /// At most 100, the oldest first.
    pub objections: Vec<CollaborationObjectionSummary>,
}

/// A draft of a part as staff read it.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CollaborationObjectionDraft {
    /// What both sides read of it.
    pub draft: CollaborationDraft,
    /// The post envelope, in base64url without padding, while the hub keeps it.
    /// One that is live is at `GET /posts/{post_id}`.
    pub post: Option<String>,
    /// The story envelope, in base64url without padding, while the hub keeps it.
    pub story: Option<String>,
    /// What the envelope says, and what it says about its photos, videos and
    /// recordings. Null without one. The hub vouches for it: the answer lacks what
    /// a viewer needs to verify a draft.
    pub words: Option<String>,
}

/// The month of a partnership that an objection is about.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CollaborationObjectionMonth {
    /// When it began, in seconds since the Unix epoch.
    pub begins_at: i64,
    /// When it ended.
    pub ends_at: Option<i64>,
    /// What counts for it, the newest first. The terms say what it owes. The hub
    /// keeps no copy of a story after its day.
    pub posts: Vec<CollaborationMonthPost>,
}

/// Everything that staff read to decide about an objection.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct CollaborationObjectionCase {
    /// The request, 32 lowercase hex digits.
    pub request: String,
    /// The key of the part, 64 lowercase hex digits.
    pub part: String,
    /// The account that sent the request, 32 lowercase hex digits. Null once it
    /// is deleted.
    pub first: Option<String>,
    /// The account that was asked, by the same rule.
    pub second: Option<String>,
    /// The side that paid and objects.
    pub payer: CollaborationSide,
    /// The terms that hold, with both signatures.
    pub terms: Option<CollaborationVersion>,
    /// Which of their parts it is, from 0. Null if it stands in none.
    pub index: Option<usize>,
    /// The last day of the part, in days since the Unix epoch, if the bank of
    /// whoever paid moved it, also once it is over. Null if the day in the terms
    /// counts.
    pub last_day: Option<u32>,
    /// The month of the partnership that it is. Null for a part.
    pub month: Option<CollaborationObjectionMonth>,
    /// The drafts of the part, the newest first.
    pub drafts: Vec<CollaborationObjectionDraft>,
    /// What both sides say.
    pub objection: CollaborationObjection,
    /// Whether staff can decide now: the other side has answered, or its days are
    /// over, and the money still waits.
    pub can_decide: bool,
}

fn decision_view(decision: Decision) -> CollaborationDecision {
    CollaborationDecision {
        outcome: if decision.returned {
            CollaborationOutcome::Returned
        } else {
            CollaborationOutcome::Released
        },
        reason: decision.reason,
        decided_at: decision.at,
    }
}

/// `objection` as one of its sides or staff read it.
pub(crate) fn objection_view(
    objection: Objection,
    decide_by: Option<i64>,
) -> CollaborationObjection {
    CollaborationObjection {
        answer_by: objection.answer_by(),
        text: objection.text,
        objected_at: objection.objected_at,
        statement: objection.statement,
        stated_at: objection.stated_at,
        decide_by,
        decision: objection.decision.map(decision_view),
    }
}

fn case_view(case: Case) -> Result<CollaborationObjectionCase, Failure> {
    let named = |side: Option<AccountId>| side.map(|account| hex(account.as_bytes()));
    let [first, second] = case.sides.map(named);
    let drafts = case.drafts.into_iter().map(|(draft, content)| {
        let envelope = |kind| {
            let content = content.as_ref().filter(|content| content.kind() == kind);
            content.map(|content| URL_SAFE_NO_PAD.encode(content.as_bytes()))
        };
        Ok::<_, Failure>(CollaborationObjectionDraft {
            draft: draft_view(draft),
            post: envelope(PartKind::Post),
            story: envelope(PartKind::Story),
            words: content.as_ref().map(Submitted::words).transpose()?,
        })
    });
    Ok(CollaborationObjectionCase {
        request: hex(&case.objection.request),
        part: hex(&case.objection.part),
        first,
        second,
        payer: case.objection.by.into(),
        terms: case.terms.map(version_view),
        index: case.index,
        last_day: case.last_day,
        month: case
            .month
            .map(|(month, posts)| CollaborationObjectionMonth {
                begins_at: month.begins_at,
                ends_at: month.ends_at,
                posts: posts.iter().map(CollaborationMonthPost::from).collect(),
            }),
        drafts: drafts.collect::<Result<_, _>>()?,
        objection: objection_view(case.objection, case.decide_by),
        can_decide: case.is_ready,
    })
}

/// A text of a side or of staff.
fn text(input: &str) -> Result<String, Failure> {
    let refused = |detail| Failure::refuse(Code::InvalidNote, detail);
    let text = parse_text(input, TEXT_MAX, LINE_BREAKS);
    let text = text.map_err(|error| refused(error.detail()))?;
    if text.is_empty() {
        return Err(refused("The text is empty."));
    }
    Ok(text)
}

/// The key of a part and the text in the body of `signed`.
fn input(signed: &SignedRequest) -> Result<([u8; 32], String), Failure> {
    let refused = || malformed("The body is a JSON object with the key of a part and a text.");
    let input: CollaborationObjectionInput =
        serde_json::from_slice(signed.body()).map_err(|_| refused())?;
    let part = parse_hex(input.part.as_bytes()).ok_or_else(refused)?;
    Ok((part, text(&input.text)?))
}

/// Object to a part.
///
/// The side that paid for it does it within seven days after the part went live,
/// or to a draft that waits for it once it can ask for no more changes. For a month
/// of a partnership the seven days begin when it is over. The money waits until
/// staff decide. An objection cannot be taken back. A repeat with the
/// same text changes nothing.
#[utoipa::path(
    post,
    path = "/requests/{id}/objections",
    tag = "collaborations",
    params(
        ("id" = String, Path, description = "The request, 32 lowercase hex digits. It was accepted."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    request_body = CollaborationObjectionInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "Staff decide about the money. The parts as they stand now.", body = CollaborationParts),
        (status = 400, description = "`malformed`, `invalid_note`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`request_not_found`, `organisation_not_found`.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`cannot_object`: the caller did not pay for the part, can still ask for changes, or its seven days are over. `objection_closed`: it objected already with another text.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn object_to_collaboration_part(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<CollaborationParts>, Failure> {
    let request = request_id(path)?;
    organisation_query::<Code>(&signed)?;
    let (part, text) = input(&signed)?;
    objections::object(&state, &signed, &request, &part, &text).await?;
    read(&state, &signed, &request).await
}

/// Answer an objection.
///
/// The side that delivers the part does it once, within seven days. Staff decide
/// after that, or without an answer once the days are over. Open to a suspended
/// account. A repeat with the same text changes nothing.
#[utoipa::path(
    post,
    path = "/requests/{id}/objections/answer",
    tag = "collaborations",
    params(
        ("id" = String, Path, description = "The request, 32 lowercase hex digits. It was accepted."),
        ("organisation" = Option<String>, Query, description = ORGANISATION),
    ),
    request_body = CollaborationObjectionInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "Staff read the answer. The parts as they stand now.", body = CollaborationParts),
        (status = 400, description = "`malformed`, `invalid_note`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`request_not_found`, `organisation_not_found`. `objection_not_found`: the other side did not object to such a part.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`objection_closed`: it is answered or decided, or its days are over.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn answer_collaboration_objection(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<CollaborationParts>, Failure> {
    let request = request_id(path)?;
    organisation_query::<Code>(&signed)?;
    let (part, text) = input(&signed)?;
    objections::answer(&state, &signed, &request, &part, &text).await?;
    read(&state, &signed, &request).await
}

fn objection_id(path: PathId) -> Result<[u8; 16], Failure> {
    path_id(path, "An objection id is 32 lowercase hex digits.")
}

/// The objections that wait for staff. Requires `enter_costs`.
///
/// One whose money went back, because both sides signed the part away or because
/// nobody decided in time, is not among them.
#[utoipa::path(
    get,
    path = "/objections",
    tag = "collaborations",
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The objections.", body = CollaborationObjectionList),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`missing_permission`: the signer does not hold `enter_costs`.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn list_collaboration_objections(
    State(state): State<AppState>,
    _: StaffRequest<require::EnterCosts>,
) -> Result<Json<CollaborationObjectionList>, Failure> {
    let open = objections::undecided(&state).await?.into_iter();
    let open = open.map(|(objection, decide_by)| CollaborationObjectionSummary {
        id: hex(&objection.id),
        objected_at: objection.objected_at,
        answer_by: objection.answer_by(),
        answered: objection.stated_at.is_some(),
        decide_by,
    });
    Ok(Json(CollaborationObjectionList {
        objections: open.collect(),
    }))
}

/// One objection with everything that belongs to it. Requires `enter_costs`.
///
/// Every read writes an entry `objection_read` to the staff log.
#[utoipa::path(
    get,
    path = "/objections/{id}",
    tag = "collaborations",
    params(("id" = String, Path, description = "The objection, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The objection.", body = CollaborationObjectionCase),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `enter_costs` or was revoked before the read's log entry.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`missing_permission`: the signer does not hold `enter_costs`.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`objection_not_found`.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn read_collaboration_objection(
    State(state): State<AppState>,
    path: PathId,
    staff: StaffRequest<require::EnterCosts>,
) -> Result<Json<CollaborationObjectionCase>, Failure> {
    let id = objection_id(path)?;
    let case = objections::read(&state, staff.caller(), &id).await?;
    Ok(Json(case_view(case)?))
}

/// Decide about an objection. Requires `enter_costs`.
///
/// The money goes out or back as a whole, and both sides read the decision with
/// its reason. Nobody takes it back. The entry `objection_decide` in the staff log
/// commits with it, before the hub asks the payment provider. A repeat of the
/// same member changes nothing.
#[utoipa::path(
    post,
    path = "/objections/{id}/decision",
    tag = "collaborations",
    params(("id" = String, Path, description = "The objection, 32 lowercase hex digits.")),
    request_body = CollaborationDecisionInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "It is decided."),
        (status = 400, description = "`malformed`, `invalid_note`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`missing_permission`: the signer does not hold `enter_costs`.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`objection_not_found`.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`objection_waits`: the other side can still answer. `objection_closed`: it is decided, or the money went back.", body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.", body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn decide_collaboration_objection(
    State(state): State<AppState>,
    path: PathId,
    staff: StaffRequest<require::EnterCosts>,
) -> Result<StatusCode, Failure> {
    let id = objection_id(path)?;
    let input: CollaborationDecisionInput = serde_json::from_slice(staff.body())
        .map_err(|_| malformed("The body is a JSON object with outcome and reason."))?;
    let returned = input.outcome == CollaborationOutcome::Returned;
    let reason = text(&input.reason)?;
    objections::decide(&state, staff.caller(), &id, returned, &reason).await?;
    Ok(StatusCode::NO_CONTENT)
}
