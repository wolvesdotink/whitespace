//! What staff who hold `enter_costs` see of a payment and do about it. No
//! route here calls the provider: an action commits with its entry in the
//! staff log, and the worker makes the calls that follow.

use axum::Json;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use sqlx::types::Json as Jsonb;
use utoipa::{IntoResponses, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;
use ws_core::{
    AppState, LimitClass, PathId, Problem, StaffAction, StaffLogEntry, StaffRequest, StaffResource,
    hex, limited, parse_hex, path_id, require,
};
use ws_protocol::UnixTime;

use crate::book::Book;
use crate::error::{Code, Failure};
use crate::split;
use crate::store::{Error, begin, book, clock, lock, needs_staff, save, seconds};
use crate::words::{Act, State as TransferState, SupportState};

/// How many characters the reason of an action may have.
const LONGEST_REASON: usize = 500;

pub(crate) fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(LimitClass::Staff, routes!(list_payment_cases)))
        .routes(limited(LimitClass::Staff, routes!(read_payment_case)))
        .routes(limited(LimitClass::Staff, routes!(act_on_payment)))
}

#[derive(Serialize, ToSchema)]
struct PaymentCases {
    /// At most 100, the oldest payment first. One with two reasons is here
    /// twice.
    cases: Vec<PaymentCase>,
}

#[derive(Serialize, ToSchema)]
struct PaymentCase {
    /// The payment, 32 lowercase hex digits.
    payment: String,
    /// Why staff must look at it: a code of the module's README.
    reason: String,
}

/// A payment as staff see it. It names neither of the two people.
#[derive(Serialize, ToSchema)]
struct PaymentCaseView {
    /// The amount in the smallest unit of the currency.
    amount: i64,
    /// The ISO 4217 code.
    currency: String,
    opened_at: i64,
    /// Where the payment stands as its supporter reads it: paid, disputed,
    /// or given back. `null` until the hub entered the money.
    supporter: Option<SupportState>,
    /// Where the newest transfer to the recipient is, if there is one.
    transfer: Option<TransferState>,
    /// What the platform owes the supporter after a failed refund.
    refund_owed: i64,
    /// Whether staff hold back the transfers to the recipient, or all those of
    /// the project.
    suspended: bool,
    /// Whether the payment is to a project. Each member then has a part, and
    /// staff hold back or let go the money of the project.
    to_project: bool,
    /// Whether the recipient deleted their account. What staff send then goes
    /// to the account at the provider that was theirs.
    recipient_deleted: bool,
    /// Why staff must look at it: codes of the module's README.
    reasons: Vec<String>,
    /// What staff can do now.
    possible: Vec<Act>,
    /// What staff did, the oldest first: about this payment, and when they held
    /// back or let go the money of the same recipient by another one.
    actions: Vec<PaymentActionTaken>,
}

#[derive(Serialize, Deserialize, ToSchema)]
struct PaymentActionTaken {
    /// The staff member, 32 lowercase hex digits.
    staff: String,
    action: Act,
    reason: String,
    at: i64,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct PaymentActionInput {
    /// An id the client made for this action, 32 lowercase hex digits. Use a
    /// random one, and the same one for a repeat.
    id: String,
    action: Act,
    /// Why, in 1 to 500 characters. Name no person: it stays with the
    /// payment after an account is deleted.
    reason: String,
}

/// What each route can refuse.
#[derive(IntoResponses)]
#[expect(dead_code, reason = "it only describes the answers")]
pub(crate) enum StaffRefusals {
    /// `not_staff`, `not_yet_valid`, `expired`, `replayed`: see
    /// docs/protocol/staff.md.
    #[response(status = 401, content_type = "application/problem+json")]
    NotStaff(Problem),
    /// `missing_permission`: the signer does not hold `enter_costs`.
    #[response(status = 403, content_type = "application/problem+json")]
    Permission(Problem),
}

/// The payments staff must look at. Requires `enter_costs`.
#[utoipa::path(
    get, path = "/cases", tag = "payments",
    security(("whitespace_signature" = [])),
    responses((status = 200, description = "The cases.", body = PaymentCases), StaffRefusals),
)]
async fn list_payment_cases(
    State(state): State<AppState>,
    _: StaffRequest<require::EnterCosts>,
) -> Result<Json<PaymentCases>, Failure> {
    let now = clock(state.pool()).await?;
    let conn = &mut *state.pool().acquire().await?;
    let cases = needs_staff(conn, None, now).await?.into_iter();
    let cases = cases.map(|(payment, reason)| PaymentCase {
        payment: hex(payment.as_bytes()),
        reason,
    });
    Ok(Json(PaymentCases {
        cases: cases.collect(),
    }))
}

/// Read any payment as staff. Requires `enter_costs`.
#[utoipa::path(
    get, path = "/cases/{id}", tag = "payments",
    params(("id" = String, Path, description = "The payment, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The payment.", body = PaymentCaseView),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`payment_not_found`.",
            body = Problem, content_type = "application/problem+json"),
        StaffRefusals,
    ),
)]
async fn read_payment_case(
    State(state): State<AppState>,
    path: PathId,
    _: StaffRequest<require::EnterCosts>,
) -> Result<Json<PaymentCaseView>, Failure> {
    let id = payment_id(path)?;
    let now = clock(state.pool()).await?;
    let conn = &mut *state.pool().acquire().await?;
    let book = book(conn, id).await.map_err(|error| match error {
        sqlx::Error::RowNotFound => unknown(),
        error => error.into(),
    })?;
    Ok(Json(view(conn, id, &book, now).await?))
}

/// Act on a payment as staff. Requires `enter_costs`.
///
/// The worker then makes the calls to the provider that follow, so the answer
/// shows what was asked for, not yet what became of it. A repeat with the
/// same id does nothing.
#[utoipa::path(
    post, path = "/cases/{id}/actions", tag = "payments",
    params(("id" = String, Path, description = "The payment, 32 lowercase hex digits.")),
    request_body = PaymentActionInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The payment after the action.", body = PaymentCaseView),
        (status = 400, description = "`malformed`. Nothing was stored.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`payment_not_found`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`action_not_possible`: read the payment again, \
            somebody may have acted on it. `action_id_taken`: the id stands for another action.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.",
            body = Problem, content_type = "application/problem+json"),
        StaffRefusals,
    ),
)]
async fn act_on_payment(
    State(state): State<AppState>,
    path: PathId,
    staff: StaffRequest<require::EnterCosts>,
) -> Result<Response, Failure> {
    let refuse = |code, detail| Err(Failure::refuse(code, detail));
    let payment = payment_id(path)?;
    let input = serde_json::from_slice::<PaymentActionInput>(staff.body()).ok();
    let input = input.and_then(|i| Some((Uuid::from_bytes(parse_hex(i.id.as_bytes())?), i)));
    let Some((id, input)) = input else {
        return refuse(Code::Malformed, "The body is not an action.");
    };
    if input.reason.trim().is_empty() || input.reason.chars().count() > LONGEST_REASON {
        return refuse(Code::Malformed, "A reason has 1 to 500 characters.");
    }
    let log = state.staff_log();
    let log = log.ok_or(Failure::Internal("the app has no staff log"))?;
    let time = clock(state.pool()).await?;
    let now = seconds(time);

    let mut tx = begin(state.pool()).await?;
    // Support locks the project or the payee before the payment too, so the
    // two cannot deadlock.
    let project = "SELECT project FROM payments.payments WHERE id = $1";
    let project = sqlx::query_scalar(project).bind(payment);
    let project: Option<Option<Uuid>> = project.fetch_optional(&mut *tx).await?;
    if let Some(project) = project.flatten() {
        split::lock(&mut tx, project).await?;
    }
    let payee = "SELECT 1 FROM payments.payees JOIN payments.payments USING (payee) \
                 WHERE id = $1 FOR UPDATE OF payees";
    sqlx::query(payee).bind(payment).execute(&mut *tx).await?;
    let locked = lock(&mut tx, &payment.to_string()).await?;
    let (_, mut book) = locked.ok_or_else(unknown)?;
    let entered = book.entries.len();
    let is_new = store(&mut tx, (id, payment), &staff, &input, now).await?;
    if !is_new {
        let answer = view(&mut tx, payment, &book, time).await?;
        return Ok(Json(answer).into_response());
    }
    if !book.act(input.action, now) {
        return refuse(Code::ActionNotPossible, "The payment does not ask for it.");
    }
    save(&mut tx, payment, &book, entered, now).await?;
    sqlx::query(
        "UPDATE payments.payees y SET suspended = $2 FROM payments.payments p \
         WHERE p.id = $1 AND y.payee = p.payee AND y.suspended <> $2",
    )
    .bind(payment)
    .bind(book.suspended)
    .execute(&mut *tx)
    .await?;
    if let Some(project) = book.project {
        split::hold(&mut tx, project, book.suspended == Some(true)).await?;
    }
    let answer = Json(view(&mut tx, payment, &book, time).await?);
    let entry = StaffLogEntry {
        action: logged(input.action),
        resource: StaffResource::Payment(*payment.as_bytes()),
    };
    if let Err(problem) = log.append(&mut tx, staff.caller(), entry).await {
        return Ok(problem.into_response());
    }
    tx.commit().await?;
    Ok(answer.into_response())
}

/// Stores an action. Answers `false` if it is stored already.
async fn store(
    conn: &mut PgConnection,
    (id, payment): (Uuid, Uuid),
    staff: &StaffRequest<require::EnterCosts>,
    input: &PaymentActionInput,
    now: i64,
) -> Result<bool, Failure> {
    let caller = staff.caller().staff();
    let stored = sqlx::query_scalar(
        "INSERT INTO payments.staff_actions AS a (id, payment, staff, action, reason, at) \
         VALUES ($1, $2, $3, $4::jsonb #>> '{}', $5, $6) \
         ON CONFLICT (id) DO UPDATE SET id = a.id \
         RETURNING CASE WHEN (a.payment, a.staff, a.action, a.reason) = \
             ($2, $3, $4::jsonb #>> '{}', $5) THEN xmax = 0 END",
    );
    let stored = stored.bind(id).bind(payment).bind(&caller.as_bytes()[..]);
    let stored = stored.bind(Jsonb(input.action)).bind(&input.reason);
    let stored: Option<bool> = stored.bind(now).fetch_one(conn).await?;
    let detail = "The id stands for another action.";
    stored.ok_or(Failure::refuse(Code::ActionIdTaken, detail))
}

async fn view(
    conn: &mut PgConnection,
    id: Uuid,
    book: &Book,
    now: UnixTime,
) -> Result<PaymentCaseView, Error> {
    let told = needs_staff(conn, Some(id), now).await?.into_iter();
    let actions = sqlx::query_scalar(
        "SELECT to_jsonb(a) || jsonb_build_object('staff', encode(staff, 'hex')) \
         FROM payments.staff_actions a WHERE payment = $1 \
             OR action IN ('suspend_transfers', 'resume_transfers') AND payment IN ( \
                 SELECT other.id FROM payments.payments p JOIN payments.payments other \
                     ON other.payee = p.payee OR other.project = p.project WHERE p.id = $1) \
         ORDER BY at, id",
    );
    let actions: Vec<Jsonb<PaymentActionTaken>> = actions.bind(id).fetch_all(conn).await?;
    let acts = [
        Act::Refund,
        Act::SettleRefund,
        Act::SendTransfer,
        Act::ReverseTransfer,
        Act::SuspendTransfers,
        Act::ResumeTransfers,
        Act::CloseCase,
    ];
    let possible = acts.into_iter().filter(|a| book.can(*a, seconds(now)));
    Ok(PaymentCaseView {
        amount: book.amount,
        currency: book.currency.clone(),
        opened_at: book.opened_at,
        supporter: book.is_charged().then(|| book.supporter_state()),
        transfer: book.transfer_state(),
        refund_owed: book.refunds_owed(),
        suspended: book.suspended == Some(true),
        to_project: book.project.is_some(),
        recipient_deleted: book.payee_left.is_some(),
        reasons: told.map(|(_, reason)| reason).collect(),
        possible: possible.collect(),
        actions: actions.into_iter().map(|Jsonb(action)| action).collect(),
    })
}

fn payment_id(path: PathId) -> Result<Uuid, Failure> {
    path_id(path, "A payment id is 32 lowercase hex digits.").map(Uuid::from_bytes)
}

fn unknown() -> Failure {
    Failure::refuse(Code::PaymentNotFound, "No payment has this id.")
}

const fn logged(act: Act) -> StaffAction {
    match act {
        Act::Refund => StaffAction::PaymentRefund,
        Act::SettleRefund => StaffAction::RefundSettle,
        Act::SendTransfer => StaffAction::TransferSend,
        Act::ReverseTransfer => StaffAction::TransferReverse,
        Act::SuspendTransfers => StaffAction::TransfersSuspend,
        Act::ResumeTransfers => StaffAction::TransfersResume,
        Act::CloseCase => StaffAction::PaymentClose,
    }
}
