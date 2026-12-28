//! The orders of authorities against content, which a member of staff with
//! `moderate` copies from the authority's mail.

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{Path, State};
use axum::response::Response;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use ws_core::{AppState, Problem, ProfileField, StaffRequest, require};

use super::parse::{
    bounded, invalid_cursor, malformed, next_cursor, one_cursor, one_line, parse_hex, parse_named,
};
use super::{PROBLEM, answer, reporting, restrictions, staff_log};
use crate::error::Failure;
use crate::store::{self, Which};
use crate::{Category, NotFollowed, OrderEffect, OrderEnded, OrderKind, hex};

/// What an order names: a post by `post_id`, a comment by `post_id` and
/// `comment_id`, and with one member alone a story, a profile by the id of its
/// account, an organisation or a project.
#[derive(
    Debug, Clone, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize, ToSchema,
)]
#[serde(deny_unknown_fields)]
pub struct NamedContent {
    /// The post id, 66 lowercase hex digits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_id: Option<String>,
    /// The comment id, 66 lowercase hex digits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment_id: Option<String>,
    /// The story id, 66 lowercase hex digits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub story_id: Option<String>,
    /// The account id, 32 lowercase hex digits. The deletion of the account
    /// takes it off the orders entered until then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    /// The organisation's id, 32 lowercase hex digits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub organisation_id: Option<String>,
    /// The project's id, 32 lowercase hex digits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project_id: Option<String>,
}

/// An order as the authority wrote it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct Order {
    /// What it orders, and by which rules.
    pub kind: OrderKind,
    /// The office that ordered it, never an official's name: 1 to 200
    /// characters on one line.
    pub authority: String,
    /// The country of the authority, two capital letters (ISO 3166-1).
    pub country: String,
    /// Whether that is another country than the operator's.
    pub cross_border: bool,
    /// The authority's own reference, 1 to 200 characters on one line. A
    /// further part of an order that names more than 50 pieces of content adds
    /// its number.
    pub reference: String,
    /// The law the order rests on, 1 to 200 characters on one line.
    pub legal_basis: String,
    /// When the mail arrived, in seconds since the Unix epoch, not in the
    /// future. An order entered again after the authority cleared it up has the
    /// time of the new mail.
    pub received_at: i64,
    /// By when it must be met, in seconds since the Unix epoch. For `content`
    /// what the order says, at most 366 days after `received_at`, or null for
    /// none. For `terrorist` the hub sets one hour after `received_at`, and
    /// refuses an entry that gives another time.
    #[serde(default)]
    pub deadline_at: Option<i64>,
    /// For `content` only, and then required: what the order says is wrong.
    #[serde(default)]
    pub category: Option<Category>,
    /// Where the order holds, for the person whose content it is: 1 to 2000
    /// characters of plain text.
    pub territory: String,
    /// How they can contest it with the authority or a court: 1 to 2000
    /// characters of plain text.
    pub redress: String,
}

/// An order to enter.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewOrder {
    /// The order.
    pub order: Order,
    /// The content it names, 1 to 50.
    pub content: Vec<NamedContent>,
    /// Until when the authority forbids to tell the person, in seconds since the
    /// Unix epoch: in the future, for `terrorist` at most 42 days after
    /// `received_at` and for `content` at most 184 days from now. Null for an
    /// order that says nothing of it. The same order entered again keeps the
    /// time it has, and is refused with another.
    #[serde(default)]
    pub silent_until: Option<i64>,
}

/// What closes an order whose cases are decided.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct OrderAnswer {
    /// False: the authority has the answer. True: no authority ordered this,
    /// the mail was forged or the entry a mistake, so there is nobody to answer.
    pub not_an_order: bool,
}

/// A new end of the silence that an order demands.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewSilence {
    /// Until when the authority forbids to tell the person, in seconds since the
    /// Unix epoch: today or later. A time that is over ends the silence now. A
    /// later end than before lies for `terrorist` at most 42 days after that one,
    /// once, and for any other order at most 184 days from now.
    pub silent_until: i64,
    /// The authority's reference of the letter that says so: 1 to 200 characters
    /// on one line.
    pub reference: String,
}

/// Why an order no longer holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewOrderEnd {
    /// Who ended it, and how.
    pub ended: OrderEnded,
    /// Whether the hub keeps its copy of terrorist content for the time it has:
    /// the moderator holds the content to be against the rules all the same, and
    /// reports it once it is shown again.
    #[serde(default)]
    pub keep: bool,
}

/// Content an order names, and what the hub did with it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct OrderedContent {
    /// The content, as it was entered.
    pub named: NamedContent,
    /// The case the order opened or joined, or of the removal that withheld the
    /// content before, 32 lowercase hex digits. Null if the content was not
    /// public for another reason: members of a private project can still read it.
    pub case_id: Option<String>,
    /// What became of it.
    pub effect: OrderEffect,
    /// When its case was decided, or removed on a complaint against that
    /// decision, in seconds since the Unix epoch. Absent for content without a
    /// case and of an open one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub decided_at: Option<i64>,
    /// Why a moderator did not follow the order here. Absent for content without
    /// a case, of an open one and of a decision that removed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub not_followed: Option<NotFollowed>,
    /// Of a profile, the parts that the removal withheld: the rest is still
    /// shown. Absent when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub withheld_fields: Vec<ProfileField>,
}

/// An order the hub holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct OrderView {
    /// The order id, 32 lowercase hex digits.
    pub order_id: String,
    /// Its number, in the order of entry.
    pub seq: i64,
    /// Who entered it: a staff id, 32 lowercase hex digits.
    pub staff: String,
    /// When, in seconds since the Unix epoch.
    pub entered_at: i64,
    /// When somebody said that they sent the authority the answer, or that
    /// no authority ordered this, in seconds since the Unix epoch. Absent until
    /// then, and again once the same order found more content.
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
    /// Why the order no longer holds. Absent while it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended: Option<OrderEnded>,
    /// When somebody said so, in seconds since the Unix epoch.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_at: Option<i64>,
    /// Who did: a staff id, 32 lowercase hex digits.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ended_by: Option<String>,
    /// The order.
    pub order: Order,
    /// The content it names.
    pub content: Vec<OrderedContent>,
}

/// A page of orders.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OrderList {
    /// The orders, the one entered last first, at most 50.
    pub orders: Vec<OrderView>,
    /// The cursor of the next page, or null on the last page. Treat it as
    /// opaque.
    pub next_cursor: Option<String>,
}

/// The most content one order names.
const CONTENT_MAX: usize = 50;

/// How long the law gives to remove terrorist content after the receipt of an
/// order (article 3(3) of Regulation (EU) 2021/784).
const TERRORIST_SECS: i64 = 3600;

/// The longest deadline of an order, from its receipt. It refuses a time in
/// milliseconds, which would sort behind every real one.
const DEADLINE_SECS: i64 = 366 * 86_400;

/// Refuses an order that breaks a rule, and gives a `terrorist` one its hour.
fn check(order: &mut Order) -> Result<(), Failure> {
    let line = |text: &str| one_line(text, 200);
    let plain = |text: &str| bounded(text, 2000);
    let hour = order.received_at.saturating_add(TERRORIST_SECS);
    let (deadline, category) = match order.kind {
        OrderKind::Terrorist => (
            order.deadline_at.is_none_or(|at| at == hour),
            order.category.is_none(),
        ),
        OrderKind::Content => (
            in_time(order.received_at, order.deadline_at),
            order.category.is_some(),
        ),
    };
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
            deadline,
            "/order/deadline_at",
            "The deadline is at most 366 days after the receipt, and an hour after it for terrorist content.",
        ),
        (
            category,
            "/order/category",
            "An order against other than terrorist content names a category.",
        ),
        (plain(&order.territory), "/order/territory", TEXT),
        (plain(&order.redress), "/order/redress", TEXT),
    ] {
        if !holds {
            return Err(Failure::invalid_order(pointer, detail));
        }
    }
    if order.kind == OrderKind::Terrorist {
        order.deadline_at = Some(hour);
    }
    Ok(())
}

/// Whether `text` has the form of a country's two letters.
pub(super) fn country(text: &str) -> bool {
    matches!(text.as_bytes(), [b'A'..=b'Z', b'A'..=b'Z'])
}

/// Whether an order received at `received_at` can have the deadline `deadline_at`.
pub(super) fn in_time(received_at: i64, deadline_at: Option<i64>) -> bool {
    deadline_at.is_none_or(|at| at > received_at && at <= received_at.saturating_add(DEADLINE_SECS))
}

pub(super) const COUNTRY: &str = "A country is two capital letters.";
pub(super) const DEADLINE: &str = "The deadline is at most 366 days after the receipt.";
pub(super) const LINE: &str = "This is 1 to 200 characters on one line.";
pub(super) const TEXT: &str = "This is 1 to 2000 characters of plain text.";

/// Enter an order of an authority against content. Requires `moderate`.
///
/// The hub cannot tell whether the order is real: the entry and who made it
/// are in `GET /moderation/orders` and, as `order_enter`, in the staff log.
/// Content that is shown to people opens a case, or the order joins the open
/// one, by the check of a report. Content that a removal withholds has the case
/// of that removal, and an order against terrorist content starts the keeping
/// there. An order removes nothing by itself: a moderator decides each case. The
/// same order again gets the first, and a case for each piece that had none or
/// whose removal a complaint reversed, if it is public now. A piece whose case
/// was decided otherwise keeps it: a new order opens another. With
/// `silent_until` nobody but staff reads until then that the hub removed the
/// content: to its author and to everybody it is not found, and a report of it is
/// not decided yet. The hub tells them by itself within the hour after that time.
#[utoipa::path(
    post,
    path = "/orders",
    tag = "moderation",
    request_body = NewOrder,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The hub recorded the order now.", body = OrderView),
        (status = 200, description = "The same order was entered before: the first, with a case for content that is shown again since.", body = OrderView),
        (status = 400, description = "`malformed`: the body is not JSON of this shape, names an unknown kind or category, or content by no id, by more than one or by one that does not parse.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `moderate` or was revoked before the log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
        (status = 409, description = "`order_entered`: another order with this country, reference and time of receipt was entered before.", body = Problem, content_type = PROBLEM),
        (status = 422, description = "`invalid_order`: a member breaks a rule; `pointer` names it.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn enter_order(
    State(state): State<AppState>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Response, Failure> {
    let mut body: NewOrder = staff.json()?;
    check(&mut body.order)?;
    body.content.sort();
    body.content.dedup();
    if !(1..=CONTENT_MAX).contains(&body.content.len()) {
        let detail = "An order names 1 to 50 pieces of content.";
        return Err(Failure::invalid_order("/content", detail));
    }
    let named = body.content.into_iter();
    let named = named.map(|named| Ok((named.clone(), parse_named(&named)?)));
    let named = named.collect::<Result<Vec<_>, Failure>>()?;
    let written = store::enter_order(
        state.pool(),
        reporting(&state)?,
        &restrictions(&state)?,
        staff_log(&state)?,
        staff.caller(),
        (&body.order, body.silent_until),
        &named,
    )
    .await?;
    Ok(answer(written, |order| order))
}

/// Say that the authority has the answer to an order, or that no authority
/// ordered this. Requires `moderate`.
///
/// The hub sends nothing: a moderator sends the answer by mail and then says
/// so. The staff log gets `order_answer`. Once it was said, by whomever, it
/// changes nothing. Somebody else than who entered the order can say
/// `not_an_order` instead, also after an answer. What was removed for this order
/// alone is then shown again, as when it no longer holds, see
/// `POST /moderation/orders/{order_id}/end`.
#[utoipa::path(
    post,
    path = "/orders/{order_id}/answer",
    tag = "moderation",
    params(("order_id" = String, Path, description = "The order id, 32 lowercase hex digits.")),
    request_body = OrderAnswer,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The order, with who said it first and when.", body = OrderView),
        (status = 400, description = "`malformed`: the order id does not parse, or the body is not JSON of this shape.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `moderate` or was revoked before the log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`order_not_found`: no order has this id.", body = Problem, content_type = PROBLEM),
        (status = 409, description = "`order_undecided`: a case of the order is open.", body = Problem, content_type = PROBLEM),
        (status = 422, description = "`invalid_order` at `/not_an_order`: the signer entered the order, or it ended.", body = Problem, content_type = PROBLEM),
        (status = 503, description = "`busy`: somebody decided a case of the order meanwhile, or entered another order for it, or another case of its post or story opened or ended. Send it again.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn answer_order(
    State(state): State<AppState>,
    order_id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Json<OrderView>, Failure> {
    let order_id = order_id_of(order_id)?;
    let OrderAnswer { not_an_order } = staff.json()?;
    let order = store::answer_order(
        state.pool(),
        &restrictions(&state)?,
        staff_log(&state)?,
        staff.caller(),
        order_id,
        not_an_order,
    )
    .await?;
    Ok(Json(order))
}

/// Change until when an authority forbids to tell the person of its order.
/// Requires `moderate`.
///
/// For a new letter of the authority: it asks for more time, or it lets the hub
/// speak earlier, also today. The hub cannot tell whether there is one: the
/// staff log gets `order_silence`, and the order keeps the letter's reference. An
/// order that said nothing of silence can get one until one of its cases is
/// decided. Once the silence is over and somebody was told, it has no other end.
#[utoipa::path(
    post,
    path = "/orders/{order_id}/silence",
    tag = "moderation",
    params(("order_id" = String, Path, description = "The order id, 32 lowercase hex digits.")),
    request_body = NewSilence,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The order with its new end, or with the same one if it had it.", body = OrderView),
        (status = 400, description = "`malformed`: the order id does not parse, or the body is not JSON of this shape.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `moderate` or was revoked before the log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`order_not_found`: no order has this id.", body = Problem, content_type = PROBLEM),
        (status = 422, description = "`invalid_order` at `/silent_until`: the time is before today or too late, the silence was made longer before, or it is over. At `/reference`: that is empty, too long or not one line.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn set_silence(
    State(state): State<AppState>,
    order_id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Json<OrderView>, Failure> {
    let order_id = order_id_of(order_id)?;
    let NewSilence {
        silent_until,
        reference,
    } = staff.json()?;
    if !one_line(&reference, 200) {
        return Err(Failure::invalid_order("/reference", LINE));
    }
    let order = store::set_silence(
        state.pool(),
        staff_log(&state)?,
        staff.caller(),
        order_id,
        (silent_until, &reference),
    )
    .await?;
    Ok(Json(order))
}

/// Say that an order no longer holds: the authority or a court withdrew it, or
/// it was found to break the law. Requires `moderate`.
///
/// What was removed for this order, and no other that holds, is shown again as
/// after a successful complaint: whatever withheld it, suspended its author or
/// closed their account is lifted, and media it delisted stays delisted. The hub
/// tells the author, or later if it may not tell of the removal yet. What our own
/// decision removed before the order stays removed. The copy that the hub keeps of
/// terrorist content goes, unless `keep` or another order asks for it. An open
/// case stays open, and is decided as if the order had not come. The staff log
/// gets `order_end`. Once somebody said so, it changes nothing.
#[utoipa::path(
    post,
    path = "/orders/{order_id}/end",
    tag = "moderation",
    params(("order_id" = String, Path, description = "The order id, 32 lowercase hex digits.")),
    request_body = NewOrderEnd,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The order, with who said it first, why and when.", body = OrderView),
        (status = 400, description = "`malformed`: the order id does not parse, or the body is not JSON of this shape.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md. `not_staff` also when the signer lost `moderate` or was revoked before the log entry.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
        (status = 404, description = "`order_not_found`: no order has this id.", body = Problem, content_type = PROBLEM),
        (status = 422, description = "`invalid_order` at `/ended`: somebody said that no authority ordered this.", body = Problem, content_type = PROBLEM),
        (status = 503, description = "`busy`: somebody decided a case of the order meanwhile, or entered another order for it, or another case of its post or story opened or ended. Send it again.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn end_order(
    State(state): State<AppState>,
    order_id: Result<Path<String>, PathRejection>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Json<OrderView>, Failure> {
    let order_id = order_id_of(order_id)?;
    let NewOrderEnd { ended, keep } = staff.json()?;
    let order = store::end_order(
        state.pool(),
        &restrictions(&state)?,
        staff_log(&state)?,
        staff.caller(),
        order_id,
        (ended, keep),
    )
    .await?;
    Ok(Json(order))
}

pub(super) fn order_id_of(
    order_id: Result<Path<String>, PathRejection>,
) -> Result<[u8; 16], Failure> {
    order_id
        .ok()
        .and_then(|Path(text)| parse_hex::<16>(text.as_bytes()))
        .ok_or_else(|| malformed("An order id is 32 lowercase hex digits."))
}

/// The orders of authorities, the one entered last first. Requires
/// `moderate`.
#[utoipa::path(
    get,
    path = "/orders",
    tag = "moderation",
    params(("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "A page of orders.", body = OrderList),
        (status = 400, description = "`malformed`: more than one `cursor`. `invalid_cursor`: the cursor is malformed.", body = Problem, content_type = PROBLEM),
        (status = 401, description = "`not_staff`, `not_yet_valid`, `expired`, `replayed`: see docs/protocol/staff.md.", body = Problem, content_type = PROBLEM),
        (status = 403, description = "`missing_permission`: the signer does not hold `moderate`.", body = Problem, content_type = PROBLEM),
    ),
)]
pub(super) async fn list_orders(
    State(state): State<AppState>,
    staff: StaffRequest<require::Moderate>,
) -> Result<Json<OrderList>, Failure> {
    let before = one_cursor(staff.query_values(b"cursor"))?
        .map(|value| parse_hex::<8>(value).ok_or_else(invalid_cursor))
        .transpose()?
        .map_or(i64::MAX, i64::from_be_bytes);
    let mut conn = state.pool().acquire().await?;
    let orders = store::orders(&mut conn, Which::Before(before)).await?;
    let next_cursor = next_cursor(&orders, |last| hex(&last.seq.to_be_bytes()));
    Ok(Json(OrderList {
        orders,
        next_cursor,
    }))
}
