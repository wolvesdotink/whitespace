//! The orders of authorities for information about a person, which only an owner
//! of the hub enters and reads, and what the person reads of them.

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::response::Response;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use ws_core::{
    ActingRole, AppState, Problem, SignedRequest, StaffRequest, reading_account, require,
};

use super::orders::{
    COUNTRY, DEADLINE, LINE, NewSilence, OrderAnswer, TEXT, country, in_time, order_id_of,
};
use super::parse::{bounded, invalid_cursor, next_cursor, one_cursor, one_line, parse_hex};
use super::{PROBLEM, answer, staff_log};
use crate::error::Failure;
use crate::{hex, store};

/// An order for information as the authority wrote it. It never says about
/// whom: the entry shows nothing of an account, not even whether there is one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct InformationOrder {
    /// The office that ordered it, never an official's name: 1 to 200
    /// characters on one line.
    pub authority: String,
    /// The country of the authority, two capital letters (ISO 3166-1).
    pub country: String,
    /// The authority's own reference, 1 to 200 characters on one line.
    pub reference: String,
    /// The law the order rests on, 1 to 200 characters on one line.
    pub legal_basis: String,
    /// When the mail arrived, in seconds since the Unix epoch, not in the
    /// future.
    pub received_at: i64,
    /// By when it must be answered, in seconds since the Unix epoch, at most
    /// 366 days after `received_at`, or null for none.
    #[serde(default)]
    pub deadline_at: Option<i64>,
    /// How the person can contest it with the authority or a court: 1 to 2000
    /// characters of plain text.
    pub redress: String,
}

/// An order for information to enter.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewInformationOrder {
    /// The order.
    pub order: InformationOrder,
    /// Until when the authority forbids to tell the person, in seconds since the
    /// Unix epoch: at most 184 days from now, or null if it does not. The hub
    /// tells nobody by itself, also not then.
    #[serde(default)]
    pub silent_until: Option<i64>,
}

/// What an owner gave out about one account for an order, with the command on
/// the hub's server.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct InformationGiven {
    /// The account id, 32 lowercase hex digits, or null once it is deleted.
    pub account: Option<String>,
    /// The sections of the account export that the file held, by their names.
    pub sections: Vec<String>,
    /// When the command wrote it last, in seconds since the Unix epoch.
    pub given_at: i64,
}

/// An order for information that the hub holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct InformationOrderView {
    /// The order id, 32 lowercase hex digits.
    pub order_id: String,
    /// Its number, in the order of entry.
    pub seq: i64,
    /// Who entered it: a staff id, 32 lowercase hex digits.
    pub staff: String,
    /// When, in seconds since the Unix epoch.
    pub entered_at: i64,
    /// When an owner said that the authority has the answer, or that no
    /// authority ordered this, in seconds since the Unix epoch. Absent until then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_at: Option<i64>,
    /// Who did: a staff id, 32 lowercase hex digits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub answered_by: Option<String>,
    /// Whether they said that no authority ordered this. Absent when not.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub not_an_order: bool,
    /// Until when the authority forbids to tell the person, in seconds since the
    /// Unix epoch, also once that is over. Absent if it does not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silent_until: Option<i64>,
    /// The authority's reference of the letter that changed that time last.
    /// Absent while it is the one of the order itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub silence_reference: Option<String>,
    /// When an owner told the person, in seconds since the Unix epoch. Absent
    /// until then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub told_at: Option<i64>,
    /// Who did: a staff id, 32 lowercase hex digits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub told_by: Option<String>,
    /// The order.
    pub order: InformationOrder,
    /// What was given out, one entry for each account. Empty when nothing was.
    pub given: Vec<InformationGiven>,
}

/// A page of orders for information.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct InformationOrderList {
    /// The orders, the one entered last first, at most 50.
    pub orders: Vec<InformationOrderView>,
    /// The cursor of the next page, or null on the last page. Treat it as
    /// opaque.
    pub next_cursor: Option<String>,
}

/// What the hub gave an authority about the caller.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct Disclosure {
    /// The order id, 32 lowercase hex digits.
    pub order_id: String,
    /// The order: who asked, on what basis, and how to contest it.
    pub order: InformationOrder,
    /// Which sections of the caller's account export the authority got at most,
    /// by their names: an owner removes what the order does not name.
    pub sections: Vec<String>,
    /// When, in seconds since the Unix epoch.
    pub given_at: i64,
    /// Since when the caller can read this, in seconds since the Unix epoch.
    pub told_at: i64,
}

/// What the hub gave authorities about the caller.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DisclosureList {
    /// What an owner of the hub told the caller of, the last one first, at most
    /// 50.
    pub disclosures: Vec<Disclosure>,
}

/// Enter an order of an authority for information about a person. Requires
/// `manage_staff`.
///
/// The hub gives nothing out by it and shows nothing about any account. An
/// owner writes what it asks for on the hub's server, with `ws-api
/// --export-account`, which names this order. The staff log gets
/// `information_enter`. The same order again gets the first.
#[utoipa::path(
    post,
    path = "/information-orders",
    tag = "moderation",
    request_body = NewInformationOrder,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The hub recorded the order now.", body = InformationOrderView),
        (status = 200, description = "The same order was entered before: the first.", body = InformationOrderView),
        (status = 400, description = "`malformed`: the body is not JSON of this shape.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `manage_staff` or was revoked before the log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `manage_staff`.", body = Problem, content_type = PROBLEM),
        (status = 409, description = "`order_entered`: another order with this country, reference and time of receipt was entered before.", body = Problem, content_type = PROBLEM),
        (status = 422, description = "`invalid_order`: a member breaks a rule; `pointer` names it.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn enter_information(
    State(state): State<AppState>,
    staff: StaffRequest<require::ManageStaff>,
) -> Result<Response, Failure> {
    let NewInformationOrder {
        order,
        silent_until,
    } = staff.json()?;
    let line = |text: &str| one_line(text, 200);
    for (holds, pointer, detail) in [
        (line(&order.authority), "/order/authority", LINE),
        (country(&order.country), "/order/country", COUNTRY),
        (line(&order.reference), "/order/reference", LINE),
        (line(&order.legal_basis), "/order/legal_basis", LINE),
        (
            order.received_at > 0,
            "/order/received_at",
            "The time of receipt is missing.",
        ),
        (
            in_time(order.received_at, order.deadline_at),
            "/order/deadline_at",
            DEADLINE,
        ),
        (bounded(&order.redress, 2000), "/order/redress", TEXT),
    ] {
        if !holds {
            return Err(Failure::invalid_order(pointer, detail));
        }
    }
    let written = store::enter_information(
        state.pool(),
        staff_log(&state)?,
        staff.caller(),
        (&order, silent_until),
    )
    .await?;
    Ok(answer(written, |order| order))
}

/// Say that the authority has the answer to an order for information, or that
/// no authority ordered this. Requires `manage_staff`.
///
/// The hub sends nothing. After an answer nothing more is given out for the
/// order. The staff log gets `information_answer`. Once it was said, it changes
/// nothing. Another owner than who entered the order can say `not_an_order`
/// instead, also after an answer, while nothing was given out for it.
#[utoipa::path(
    post,
    path = "/information-orders/{order_id}/answer",
    tag = "moderation",
    params(("order_id" = String, Path, description = "The order id, 32 lowercase hex digits.")),
    request_body = OrderAnswer,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The order, with who said it first and when.", body = InformationOrderView),
        (status = 400, description = "`malformed`: the order id does not parse, or the body is not JSON of this shape.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `manage_staff` or was revoked before the log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `manage_staff`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`order_not_found`: no order for information has this id.", body = Problem, content_type = PROBLEM),
        (status = 422, description = "`invalid_order` at `/not_an_order`: the signer entered the order, or something was given out for it.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn answer_information(
    State(state): State<AppState>,
    order_id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::ManageStaff>,
) -> Result<Json<InformationOrderView>, Failure> {
    let order_id = order_id_of(order_id)?;
    let OrderAnswer { not_an_order } = staff.json()?;
    let (pool, log, caller) = (state.pool(), staff_log(&state)?, staff.caller());
    store::answer_information(pool, log, caller, order_id, not_an_order)
        .await
        .map(Json)
}

/// Change until when an authority forbids to tell the person that it asked for
/// information. Requires `manage_staff`.
///
/// For the authority's written answer: it asks for more time, at most 184 days
/// from now and as often as it says so, or it lets the hub speak earlier, also
/// today. The staff log gets `information_silence`, and the order keeps the
/// letter's reference.
#[utoipa::path(
    post,
    path = "/information-orders/{order_id}/silence",
    tag = "moderation",
    params(("order_id" = String, Path, description = "The order id, 32 lowercase hex digits.")),
    request_body = NewSilence,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The order with its new end, or with the same one if it had it.", body = InformationOrderView),
        (status = 400, description = "`malformed`: the order id does not parse, or the body is not JSON of this shape.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `manage_staff` or was revoked before the log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `manage_staff`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`order_not_found`: no order for information has this id.", body = Problem, content_type = PROBLEM),
        (status = 422, description = "`invalid_order` at `/silent_until`: the time is before today or more than 184 days ahead, no authority ordered this, or the person was told. At `/reference`: that is empty, too long or not one line.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn silence_information(
    State(state): State<AppState>,
    order_id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::ManageStaff>,
) -> Result<Json<InformationOrderView>, Failure> {
    let order_id = order_id_of(order_id)?;
    let NewSilence {
        silent_until,
        reference,
    } = staff.json()?;
    if !one_line(&reference, 200) {
        return Err(Failure::invalid_order("/reference", LINE));
    }
    let (pool, log, caller) = (state.pool(), staff_log(&state)?, staff.caller());
    store::silence_information(pool, log, caller, order_id, (silent_until, &reference))
        .await
        .map(Json)
}

/// Tell each person whose data was given out for an order. Requires
/// `manage_staff`.
///
/// They get a notification and read who asked, on what basis, what was given,
/// when, and how to contest it (`GET /moderation/disclosures`). Nothing but this
/// tells them, and nobody can take it back. The staff log gets
/// `information_tell`. Once an owner did, it changes nothing.
#[utoipa::path(
    post,
    path = "/information-orders/{order_id}/tell",
    tag = "moderation",
    params(("order_id" = String, Path, description = "The order id, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The order, with who told them and when.", body = InformationOrderView),
        (status = 400, description = "`malformed`: the order id does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `manage_staff` or was revoked before the log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `manage_staff`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`order_not_found`: no order for information has this id.", body = Problem, content_type = PROBLEM),
        (status = 409, description = "`order_silent`: the authority forbids it until the day of the order. `nobody_to_tell`: the order is not answered yet, or nothing was given out about somebody who still has an account.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn tell_information(
    State(state): State<AppState>,
    order_id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::ManageStaff>,
) -> Result<Json<InformationOrderView>, Failure> {
    let order_id = order_id_of(order_id)?;
    let (pool, log, caller) = (state.pool(), staff_log(&state)?, staff.caller());
    store::tell_information(pool, log, caller, order_id)
        .await
        .map(Json)
}

/// The orders of authorities for information, the one entered last first.
/// Requires `manage_staff`.
#[utoipa::path(
    get,
    path = "/information-orders",
    tag = "moderation",
    params(("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "A page of orders.", body = InformationOrderList),
        (status = 400, description = "`malformed`: more than one `cursor`. `invalid_cursor`: the cursor is malformed.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `manage_staff`.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn list_information(
    State(state): State<AppState>,
    staff: StaffRequest<require::ManageStaff>,
) -> Result<Json<InformationOrderList>, Failure> {
    let before = one_cursor(staff.query_values(b"cursor"))?
        .map(|value| parse_hex::<8>(value).ok_or_else(invalid_cursor))
        .transpose()?
        .map_or(i64::MAX, i64::from_be_bytes);
    let mut conn = state.pool().acquire().await?;
    let orders = store::information(&mut conn, Some(before), None).await?;
    let next_cursor = next_cursor(&orders, |last| hex(&last.seq.to_be_bytes()));
    Ok(Json(InformationOrderList {
        orders,
        next_cursor,
    }))
}

/// What the hub gave authorities about the caller, as far as an owner of the hub
/// told them.
///
/// An authority can forbid that. Then nothing here, in the account export or in
/// a notification says that there is more. Reading writes nothing.
#[utoipa::path(
    get,
    path = "/disclosures",
    tag = "moderation",
    params(("organisation" = Option<String>, Query, description = "The id of the organisation to read for, 32 lowercase hex digits: its owners and admins.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "What was given, the one told last first.", body = DisclosureList),
        (status = 400, description = "`malformed`: more than one `organisation`, or one that is no id. Or the signature header does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "The request is not signed, or the signature was refused.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`organisation_not_found`: the caller is no owner or admin of an organisation with this id that has a voice key.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn list_disclosures(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<DisclosureList>, Failure> {
    let account = reading_account(&state, &signed, ActingRole::Admin).await?;
    let mut conn = state.pool().acquire().await?;
    let disclosures = store::disclosures(&mut conn, &account, 0).await?;
    Ok(Json(DisclosureList { disclosures }))
}
