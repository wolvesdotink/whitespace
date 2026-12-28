//! What repeats each month: support that a person gives until they stop, and
//! the fee of a partnership, which [`crate::parts`] begins and the signed terms
//! end.
//!
//! The provider charges a month only if the hub asked for that month, and the
//! hub asks for one at a time, in the last days before it. So while the hub is
//! away, at most the one month it had already asked for is charged, and after
//! that the support ends. The hub gives the month an id beforehand, which its charge carries. From then on it
//! is a payment like any other, and [`crate::apply`] enters it.
//!
//! [`monthly_step`] works on one support. It claims it for [`LEASE`] seconds
//! and calls the provider without a lock. It decides from what is stored and
//! what the provider says, so a step that died or failed is made again, and an
//! event of the provider only makes it come sooner.

use axum::Json;
use axum::extract::State;
use axum::http::HeaderName;
use axum::http::header::CONTENT_TYPE;
use serde::{Deserialize, Serialize};
use sqlx::types::Json as Jsonb;
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use tracing::warn;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;
use ws_core::{
    AccountStanding, AppState, CheckoutId, CheckoutState, CollaborationChange, LimitClass,
    LookupError, MonthlyChange, MonthlySupportChanged, Page, PaidWorkOpen, PathId, Position,
    Problem, ProviderError, SignedRequest, SubscriptionId, SubscriptionState, begin_read_as,
    begin_write, begin_write_as, hex, limited, no_query, one_more, page_query, parse_hex, path_id,
    publish,
};
use ws_protocol::{AccountId, UnixTime};

use crate::error::{Code, Failure};
use crate::onboarding::{Refusals, service, standing};
use crate::parts::{Asked, tell_of_month};
use crate::recipients::takes;
use crate::store::{Error, Seen, clock, enter, seconds};
use crate::support::hide_deleted;
use crate::terms::giving;
use crate::transfers::{DAY, LEASE, ask};
use crate::words::{EndReason, GoalState, MonthlyState, Visibility};
use crate::{PaymentService, Recipient, SupportKind, SupportTerms};

/// How many seconds before the next charge the hub first asks for it. A
/// worker that is away for longer ends the supports that fall due.
const RENEW_BEFORE: i64 = 3 * DAY;

/// How many seconds pass between two looks from then on. The last one before
/// the charge is [`LEASE`] seconds before it.
const LOOK_AGAIN: i64 = 60 * 60;

pub(crate) fn routes() -> OpenApiRouter<AppState> {
    // The two writes have the class of a read, which has room for all of a
    // person's supports at once and is open to a suspended account.
    OpenApiRouter::default()
        .routes(limited(LimitClass::AccountRead, routes!(list_monthly)))
        .routes(limited(LimitClass::AccountRead, routes!(stop_monthly)))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(agree_monthly, agreed_terms),
        ))
}

#[derive(Serialize, ToSchema)]
struct MonthlyList {
    /// The monthly supports, the newest first.
    supports: Vec<MonthlyView>,
    /// The cursor of the next page, or `null` on the last one.
    next_cursor: Option<String>,
}

/// What a person gives each month, as only they read it.
#[derive(Serialize, Deserialize, ToSchema)]
pub(crate) struct MonthlyView {
    /// The id of its first payment, 32 lowercase hex digits.
    id: String,
    /// The account it is for, 32 lowercase hex digits, or `null` if it is
    /// deleted or if the support is for a project or the platform.
    recipient: Option<String>,
    /// The project it is for, 32 lowercase hex digits, also one that is gone.
    project: Option<String>,
    /// Whether it is for the platform itself.
    platform: bool,
    /// The amount in euro cents. It never changes.
    amount: i64,
    visibility: Visibility,
    /// The goal its months are counted for while that is open. `null` if
    /// there was none.
    goal: Option<GoalState>,
    state: MonthlyState,
    /// When the giver asked for it, in Unix seconds.
    opened_at: i64,
    /// When the next charge is due, in Unix seconds. `null` if none is.
    next_charge_at: Option<i64>,
    /// The commission the platform takes from the next payment, in hundredths
    /// of a percent. The giver is told when it changes. 0 for the platform.
    commission_basis_points: u16,
    /// The terms the giver agreed to for the months to come, see
    /// `POST /payments/support`.
    terms: String,
    /// Since when the hub serves other terms, in Unix seconds, or `null`.
    /// Unless the giver agrees to those with
    /// `PUT /payments/monthly/{id}/terms`, the support ends before its next
    /// charge.
    terms_changed_at: Option<i64>,
    /// The newest payment that was charged and does not go back, and when the
    /// hub entered it.
    last_payment: Option<String>,
    last_paid_at: Option<i64>,
    /// Since when nothing is charged any more, in Unix seconds. A payment
    /// charged after that goes back.
    ended_at: Option<i64>,
    end_reason: Option<EndReason>,
}

impl MonthlyView {
    fn position(&self) -> Position {
        let at = OffsetDateTime::from_unix_timestamp(self.opened_at);
        let id = parse_hex(self.id.as_bytes()).unwrap_or_default();
        (at.unwrap_or(OffsetDateTime::UNIX_EPOCH), id)
    }
}

/// What the caller gives each month.
///
/// The ones that ended stay in the list. The payments of each month are read
/// like any other.
#[utoipa::path(
    get, path = "/monthly", tag = "payments",
    params(
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before."),
        ("limit" = Option<u8>, Query, description = "How many supports at most, 1 to 100. 50 without it."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "A page of the monthly supports.", body = MonthlyList),
        (status = 503, description = "`payments_off`: the hub has no payment provider.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
    ),
)]
async fn list_monthly(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<MonthlyList>, Failure> {
    service(&state)?;
    let (after, limit) = page_query::<Code>(&signed, 'm')?;
    let (caller, standing) = (signed.caller().account(), standing(&state)?);
    let mut tx = begin_read_as::<Code>(state.pool(), standing, &caller).await?;
    let rows = list(&mut tx, standing, &caller, (after, None), one_more(limit)).await?;
    let page = Page::new(rows, limit, 'm', MonthlyView::position);
    Ok(Json(MonthlyList {
        supports: page.items,
        next_cursor: page.next,
    }))
}

/// Stop a monthly support.
///
/// It holds at once, whether or not the provider answers: the hub returns any
/// charge made after `ended_at`. A month charged just before stays given.
/// `last_paid_at` tells of it once its fee is known, which can be after this
/// answer. A repeat changes nothing.
#[utoipa::path(
    delete, path = "/monthly/{id}", tag = "payments",
    params(("id" = String, Path, description = "Its first payment, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "What it is now.", body = MonthlyView),
        (status = 404, description = "`payment_not_found`: the caller gives nothing like this.",
            body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`payments_off`: the hub has no payment provider.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
    ),
)]
async fn stop_monthly(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<MonthlyView>, Failure> {
    let service = service(&state)?;
    no_query::<Code>(&signed)?;
    let id = path_id(path, "A payment id is 32 lowercase hex digits.")?;
    let (id, caller) = (Uuid::from_bytes(id), signed.caller().account());
    let (pool, standing) = (state.pool(), standing(&state)?);
    let mut tx = begin_write_as::<Code>(pool, standing, &caller).await?;
    let unknown = || Failure::refuse(Code::PaymentNotFound, "The caller gives nothing like this.");
    let found = list(&mut tx, standing, &caller, (None, Some(id)), 1).await?;
    if found.is_empty() {
        return Err(unknown());
    }
    let now = clock(pool).await?;
    end(&mut tx, id, EndReason::Giver, seconds(now)).await?;
    tx.commit().await?;
    // Without an answer now, the worker asks the provider until it has one.
    if let Err(error) = step(&state, service, Some(id), now).await {
        warn!(error = %error.loggable(), "payments: a monthly support ends later");
    }
    let mut tx = begin_read_as::<Code>(pool, standing, &caller).await?;
    let now = list(&mut tx, standing, &caller, (None, Some(id)), 1).await?;
    Ok(Json(now.into_iter().next().ok_or_else(unknown)?))
}

/// The terms the giver of a monthly support agrees to.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct MonthlyTerms {
    /// Their version, as in `POST /payments/support`.
    terms: String,
}

/// Agree to the terms for a monthly support.
///
/// The months to come run under them. A support that ended stays as it is. A
/// repeat changes nothing.
#[utoipa::path(
    put, path = "/monthly/{id}/terms", tag = "payments",
    params(("id" = String, Path, description = "Its first payment, 32 lowercase hex digits.")),
    request_body = MonthlyTerms,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "What it is now.", body = MonthlyView),
        (status = 404, description = "`payment_not_found`: the caller gives nothing like this.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`terms_not_current`: the hub serves other terms now, \
            show them first.",
            body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`payments_off`: the hub has no payment provider, or no \
            terms for supporters.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
    ),
)]
async fn agree_monthly(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<MonthlyView>, Failure> {
    let (_, terms) = giving(&state)?;
    no_query::<Code>(&signed)?;
    let id = path_id(path, "A payment id is 32 lowercase hex digits.")?;
    let (id, caller) = (Uuid::from_bytes(id), signed.caller().account());
    let input = serde_json::from_slice::<MonthlyTerms>(signed.body());
    let malformed = |_| Failure::refuse(Code::Malformed, "The body names no terms.");
    let MonthlyTerms { terms: version } = input.map_err(malformed)?;
    if !terms.keep(state.pool(), &version).await? {
        let detail = "Show the current terms first.";
        return Err(Failure::refuse(Code::TermsNotCurrent, detail));
    }
    let standing = standing(&state)?;
    let mut tx = begin_write_as::<Code>(state.pool(), standing, &caller).await?;
    // The worker may hold the support back until this, so it looks soon.
    let agree = "UPDATE payments.monthly m SET terms = $3, terms_changed_at = NULL, next_try = 0 \
                 FROM payments.support s JOIN payments.payees g ON g.payee = s.giver \
                 WHERE s.payment = m.id AND m.id = $1 AND g.account = $2 AND m.ended_at IS NULL";
    let agree = sqlx::query(agree).bind(id).bind(&caller.as_bytes()[..]);
    agree.bind(&version).execute(&mut *tx).await?;
    let now = list(&mut tx, standing, &caller, (None, Some(id)), 1).await?;
    tx.commit().await?;
    let unknown = Failure::refuse(Code::PaymentNotFound, "The caller gives nothing like this.");
    Ok(Json(now.into_iter().next().ok_or(unknown)?))
}

/// Read the terms the giver of a monthly support agreed to.
///
/// The answer to `GET /legal/support/{language}` as the hub gave it then, byte
/// for byte, so its SHA-256 is the version in `terms`.
#[utoipa::path(
    get, path = "/monthly/{id}/terms", tag = "payments",
    params(("id" = String, Path, description = "Its first payment, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The text.", body = ref("#/components/schemas/LegalText")),
        (status = 404, description = "`payment_not_found`: the caller gives nothing like this.",
            body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`payments_off`: the hub has no payment provider.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
    ),
)]
async fn agreed_terms(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<([(HeaderName, &'static str); 1], String), Failure> {
    service(&state)?;
    no_query::<Code>(&signed)?;
    let id = path_id(path, "A payment id is 32 lowercase hex digits.")?;
    let (caller, standing) = (signed.caller().account(), standing(&state)?);
    let mut tx = begin_read_as::<Code>(state.pool(), standing, &caller).await?;
    let text = "SELECT t.body FROM payments.monthly m \
                JOIN payments.support s ON s.payment = m.id \
                JOIN payments.payees g ON g.payee = s.giver \
                JOIN payments.terms_texts t ON t.version = m.terms \
                WHERE m.id = $1 AND g.account = $2";
    let text = sqlx::query_scalar(text).bind(Uuid::from_bytes(id));
    let text = text.bind(&caller.as_bytes()[..]).fetch_optional(&mut *tx);
    let unknown = Failure::refuse(Code::PaymentNotFound, "The caller gives nothing like this.");
    Ok((
        [(CONTENT_TYPE, "application/json")],
        text.await?.ok_or(unknown)?,
    ))
}

/// At most `limit` of what `account` gives each month, those after `after`, or
/// `only` one. One whose first month nobody paid is in no list.
pub(crate) async fn list(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    account: &AccountId,
    (after, only): (Option<Position>, Option<Uuid>),
    limit: i64,
) -> Result<Vec<MonthlyView>, LookupError> {
    let rows: Vec<Jsonb<MonthlyView>> = sqlx::query_scalar(
        "SELECT to_jsonb(m) || jsonb_build_object( \
             'id', replace(m.id::text, '-', ''), 'recipient', encode(r.account, 'hex'), \
             'project', replace(p.project::text, '-', ''), \
             'platform', p.payee IS NULL AND p.project IS NULL, \
             'amount', p.amount, 'visibility', s.visibility, 'opened_at', p.opened_at, \
             'goal', (SELECT CASE WHEN ended_at IS NULL THEN 'open' ELSE 'ended' END \
                 FROM payments.goals WHERE id = s.goal), \
             'state', CASE WHEN m.ended_at IS NOT NULL AND m.next_try IS NULL THEN 'ended' \
                 WHEN m.ended_at IS NOT NULL THEN 'ending' \
                 WHEN m.failed_at IS NOT NULL THEN 'charge_failed' ELSE 'active' END, \
             'next_charge_at', CASE WHEN m.ended_at IS NULL AND m.failed_at IS NULL \
                 THEN m.paid_until END, \
             'last_payment', replace(last.id::text, '-', ''), 'last_paid_at', last.at) \
         FROM payments.payees me \
         JOIN payments.support s ON s.giver = me.payee AND s.monthly = s.payment \
         JOIN payments.monthly m ON m.id = s.payment \
         JOIN payments.payments p ON p.id = m.id \
         LEFT JOIN payments.payees r ON r.payee = p.payee \
         LEFT JOIN LATERAL ( \
             SELECT c.id, e.entered_at AS at FROM payments.support o \
             JOIN payments.payments c ON c.id = o.payment \
             JOIN payments.entries e ON e.payment_id = c.id AND e.kind = 'charge' \
             WHERE o.monthly = m.id AND c.back_reason IS NULL ORDER BY e.id DESC LIMIT 1) last ON true \
         WHERE me.account = $1 AND ($4 IS NULL AND m.subscription_id IS NOT NULL OR m.id = $4) \
             AND ($2 IS NULL OR (p.opened_at, m.id) < ($2, $3)) \
         ORDER BY p.opened_at DESC, m.id DESC LIMIT $5",
    )
    .bind(&account.as_bytes()[..])
    .bind(after.map(|(at, _)| at.unix_timestamp()))
    .bind(after.map(|(_, id)| Uuid::from_bytes(id)))
    .bind(only)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await?;
    let mut rows: Vec<MonthlyView> = rows.into_iter().map(|Jsonb(row)| row).collect();
    let recipients = rows.iter_mut().map(|row| &mut row.recipient).collect();
    hide_deleted(conn, standing, recipients).await?;
    Ok(rows)
}

/// Stores that the support ends now, unless it has, or unless the giver just
/// agreed to the terms it would end for. Answers whether it did. An open page
/// to pay the first month on ends too. The rows are locked in the order of a
/// deletion.
async fn end(conn: &mut PgConnection, id: Uuid, why: EndReason, now: i64) -> Result<bool, Error> {
    let page = "UPDATE payments.support SET next_try = 0 FROM payments.payments p \
                WHERE payment = $1 AND p.id = payment AND charge_id IS NULL AND NOT ended";
    sqlx::query(page).bind(id).execute(&mut *conn).await?;
    let end = "UPDATE payments.monthly SET ended_at = $2, end_reason = $3::jsonb #>> '{}', \
                   next_try = 0 WHERE id = $1 AND ended_at IS NULL \
                   AND ($3 <> '\"terms_changed\"' OR terms_changed_at IS NOT NULL)";
    let end = sqlx::query(end).bind(id).bind(now).bind(Jsonb(why));
    Ok(end.execute(conn).await?.rows_affected() > 0)
}

/// Ends all that a closed account gives each month and tells its owner, who reads
/// it once they can. Before a session is paid nothing is there to tell of.
/// The caller locked the open sessions, as a deletion does before these rows.
pub(crate) async fn end_given(
    tx: &mut Transaction<'_, Postgres>,
    giver: Uuid,
    account: &AccountId,
    now: i64,
) -> Result<(), Error> {
    let given: Vec<(Uuid, bool)> = sqlx::query_as(
        "SELECT m.id, m.subscription_id IS NOT NULL FROM payments.monthly m \
         JOIN payments.support s ON s.payment = m.id \
         WHERE s.giver = $1 AND m.ended_at IS NULL ORDER BY m.id FOR UPDATE OF m",
    )
    .bind(giver)
    .fetch_all(&mut **tx)
    .await?;
    for (id, has_begun) in given {
        if end(tx, id, EndReason::NotRenewed, now).await? && has_begun {
            tell_giver(tx, id, hex(account.as_bytes()), MonthlyChange::Ended).await?;
        }
    }
    Ok(())
}

/// Lets the worker look soon at the support of a subscription or of a session.
pub(crate) async fn look_soon(pool: &PgPool, object: &str) -> Result<(), sqlx::Error> {
    let soon = "UPDATE payments.monthly m SET next_try = 0 FROM payments.months s \
                WHERE s.payment = m.id AND m.next_try IS NOT NULL \
                    AND (m.subscription_id = $1 OR s.checkout_id = $1)";
    let soon = sqlx::query(soon).bind(object).execute(pool);
    soon.await.map(|_| ())
}

/// A monthly support or a partnership the worker has claimed.
#[derive(Deserialize)]
struct Monthly {
    id: Uuid,
    subscription_id: Option<String>,
    paid_until: Option<i64>,
    next_payment: Option<Uuid>,
    /// The terms for supporters. `None` for a partnership.
    terms: Option<String>,
    terms_changed_at: Option<i64>,
    commission_basis_points: u16,
    failed_at: Option<i64>,
    ended_at: Option<i64>,
    /// The session of the first month.
    checkout_id: Option<String>,
    expires_at: i64,
    /// The two accounts in hex, unless they are deleted.
    giver: Option<String>,
    recipient: Option<String>,
    /// The project it is for instead of an account.
    project: Option<Uuid>,
    /// Whether it is for the platform itself.
    platform: bool,
    amount: i64,
    /// Whether money of a month went back or somebody asks for it.
    money_back: bool,
    /// The request of a partnership in hex, whose terms say what a month costs.
    request: Option<String>,
}

impl Monthly {
    /// Who it is for, unless their account is deleted.
    fn to(&self) -> Option<Recipient> {
        if self.platform {
            return Some(Recipient::Platform);
        }
        let account = || account(self.recipient.as_ref()).map(Recipient::Account);
        let project = self.project.map(Uuid::into_bytes);
        project.map(Recipient::Project).or_else(account)
    }
}

fn account(hex: Option<&String>) -> Option<AccountId> {
    parse_hex(hex?.as_bytes()).map(AccountId::from_bytes)
}

/// Does what one monthly support or partnership needs now. Answers `false` if
/// none needs anything. `now` is the database's time when the step begins.
pub async fn monthly_step(
    state: &AppState,
    service: &PaymentService,
    now: UnixTime,
) -> Result<bool, Error> {
    step(state, service, None, now).await
}

async fn step(
    state: &AppState,
    service: &PaymentService,
    only: Option<Uuid>,
    now: UnixTime,
) -> Result<bool, Error> {
    let pool = state.pool();
    let until = seconds(now).saturating_add(LEASE);
    let claimed: Option<Jsonb<Monthly>> = sqlx::query_scalar(
        "UPDATE payments.monthly m SET next_try = $2 \
         FROM payments.months s, payments.payees g, \
             payments.payments p LEFT JOIN payments.payees r USING (payee) \
         WHERE s.payment = m.id AND p.id = m.id AND g.payee = s.giver \
             AND m.id = (SELECT id FROM payments.monthly \
                 WHERE next_try <= $1 AND ($3 IS NULL OR id = $3) \
                 ORDER BY next_try LIMIT 1 FOR UPDATE SKIP LOCKED) \
         RETURNING to_jsonb(m) || jsonb_build_object( \
             'checkout_id', s.checkout_id, 'expires_at', s.expires_at, \
             'giver', encode(g.account, 'hex'), 'recipient', encode(r.account, 'hex'), \
             'project', p.project, 'platform', p.payee IS NULL AND p.project IS NULL, \
             'amount', p.amount, 'request', encode(s.request, 'hex'), \
             'money_back', EXISTS (SELECT FROM payments.claims c \
                 JOIN payments.months o ON o.payment = c.payment_id \
                 WHERE o.monthly = m.id AND c.stage NOT IN ('won', 'inquiry_closed')))",
    )
    .bind(seconds(now))
    .bind(until)
    .bind(only)
    .fetch_optional(pool)
    .await?;
    let Some(Jsonb(monthly)) = claimed else {
        return Ok(false);
    };
    let next = look(state, service, &monthly, now).await?;
    // An event or a request may have asked for a look since the claim.
    let store = "UPDATE payments.monthly SET next_try = $2 WHERE id = $1 AND next_try = $3";
    let next = next.map(|wait| seconds(now).saturating_add(wait));
    let store = sqlx::query(store).bind(monthly.id).bind(next).bind(until);
    store.execute(pool).await?;
    Ok(true)
}

/// Answers in how many seconds to look again, or `None` once nothing can be
/// charged any more.
async fn look(
    state: &AppState,
    service: &PaymentService,
    monthly: &Monthly,
    now: UnixTime,
) -> Result<Option<i64>, Error> {
    let pool = state.pool();
    let (provider, id, at) = (&*service.provider, monthly.id, seconds(now));
    let subscription = if let Some(known) = &monthly.subscription_id {
        SubscriptionId::new(known.clone())
    } else {
        let open = monthly.expires_at.saturating_sub(at).max(LEASE);
        let Some(session) = &monthly.checkout_id else {
            // A request may still wait for the provider and store its session.
            return Ok((monthly.expires_at > at).then_some(open));
        };
        let session = CheckoutId::new(session.clone());
        let begun = match ask(provider.read_checkout(&session)).await?.state {
            CheckoutState::Open { .. } | CheckoutState::Unpaid => return Ok(Some(open)),
            CheckoutState::Expired => return Ok(None),
            CheckoutState::Paid { subscription, .. } => subscription,
        };
        let begun = begun.ok_or(Error::Internal("a monthly session began no subscription"))?;
        let store = "UPDATE payments.monthly SET subscription_id = $2 WHERE id = $1";
        let store = sqlx::query(store).bind(id).bind(begun.as_str());
        store.execute(pool).await?;
        begun
    };
    let found = if monthly.ended_at.is_some() {
        ask(provider.cancel_subscription(&subscription)).await?
    } else {
        ask(provider.read_subscription(&subscription)).await?
    };
    if monthly.paid_until != Some(found.paid_until) {
        let charge = ask(provider.read_charge(&found.charge_id)).await?;
        let seen = Seen::Charge(charge);
        if !enter_month(state, service, monthly, (seen, found.paid_until), now).await? {
            return Ok(Some(LEASE));
        }
        let paid = "UPDATE payments.monthly \
                    SET paid_until = $2, next_payment = NULL, failed_at = NULL WHERE id = $1";
        let paid = sqlx::query(paid).bind(id).bind(found.paid_until);
        paid.execute(pool).await?;
        // What this step read of the support is about the month before.
        return Ok(monthly.ended_at.is_none().then_some(0));
    }
    if monthly.ended_at.is_some() {
        return Ok(None);
    }
    let left = found.paid_until.saturating_sub(at);
    let is_gone = monthly.giver.is_none() || monthly.to().is_none();
    let mut why = match found.state {
        SubscriptionState::Ended if monthly.failed_at.is_some() => Some(EndReason::ChargeFailed),
        SubscriptionState::Ended => Some(EndReason::NotRenewed),
        _ if is_gone || left <= RENEW_BEFORE => why_over(state, service, monthly).await?,
        SubscriptionState::Active | SubscriptionState::Failing => None,
    };
    let is_agreed = why.is_some() || agreed(state, service, monthly, at).await?;
    // No look before the charge comes after this one.
    if !is_agreed && left < LEASE.saturating_mul(2) {
        why = Some(EndReason::TermsChanged);
    }
    if let Some(why) = why {
        let mut tx = begin_write(pool).await?;
        if end(&mut tx, id, why, at).await? {
            tell(&mut tx, monthly, MonthlyChange::Ended).await?;
        }
        tx.commit().await?;
        return Ok(Some(0));
    }
    if left > RENEW_BEFORE {
        return Ok(Some(left.saturating_sub(RENEW_BEFORE).min(DAY)));
    }
    if found.state == SubscriptionState::Failing {
        let failed = "UPDATE payments.monthly SET failed_at = $2 \
                      WHERE id = $1 AND failed_at IS NULL AND ended_at IS NULL";
        let mut tx = begin_write(pool).await?;
        let failed = sqlx::query(failed).bind(id).bind(at).execute(&mut *tx);
        if failed.await?.rows_affected() > 0 {
            tell(&mut tx, monthly, MonthlyChange::ChargeFailed).await?;
        }
        tx.commit().await?;
        return Ok(Some(LOOK_AGAIN));
    }
    let next = "UPDATE payments.monthly SET next_payment = coalesce(next_payment, $2) \
                WHERE id = $1 AND ended_at IS NULL AND $3 RETURNING next_payment";
    let next = sqlx::query_scalar(next).bind(id).bind(Uuid::now_v7());
    let next: Option<Uuid> = next.bind(is_agreed).fetch_optional(pool).await?;
    if let Some(next) = next {
        let group = next.to_string();
        let renew = provider.renew_subscription(&subscription, found.paid_until, &group);
        match ask(renew).await {
            // It was charged, stopped or ended since the read.
            Err(ProviderError::Refused(_)) => {}
            renewed => renewed?,
        }
    }
    let last = left.saturating_sub(LEASE);
    Ok(Some(last.clamp(LEASE, LOOK_AGAIN)))
}

/// Whether the giver agreed to terms the hub serves now. Tells them once if
/// they did not, and once of another commission.
async fn agreed(
    state: &AppState,
    service: &PaymentService,
    monthly: &Monthly,
    at: i64,
) -> Result<bool, Error> {
    // The commission of a partnership stands in its signed terms.
    let Some(agreed_to) = &monthly.terms else {
        return Ok(true);
    };
    // A worker that was started without the texts does not take that for a
    // change. It renews nothing, so each support ends as `not_renewed` at its
    // next charge.
    let terms = state.extension::<SupportTerms>();
    let terms = terms.ok_or(Error::Internal("the app has no terms for supporters"))?;
    let is_agreed = terms.serves(agreed_to);
    let mut tx = begin_write(state.pool()).await?;
    let commission = commission(service, &mut tx, monthly.to()).await?;
    let is_other_rate = commission != i32::from(monthly.commission_basis_points);
    if !is_other_rate && is_agreed == monthly.terms_changed_at.is_none() {
        return Ok(is_agreed);
    }
    let store = "UPDATE payments.monthly SET commission_basis_points = $3, \
                     terms_changed_at = CASE WHEN NOT $4 THEN coalesce(terms_changed_at, $5) END \
                 WHERE id = $1 AND terms = $2 AND ended_at IS NULL";
    let store = sqlx::query(store).bind(monthly.id).bind(agreed_to);
    let store = store.bind(commission).bind(is_agreed).bind(at);
    if store.execute(&mut *tx).await?.rows_affected() == 0 {
        // The giver agreed or stopped since the claim, so the next look is soon.
        return Ok(false);
    }
    if is_other_rate {
        tell(&mut tx, monthly, MonthlyChange::Commission).await?;
    }
    if !is_agreed && monthly.terms_changed_at.is_none() {
        tell(&mut tx, monthly, MonthlyChange::Terms).await?;
    }
    tx.commit().await?;
    Ok(is_agreed)
}

/// The commission of a month charged now for `to`, in hundredths of a percent.
/// The platform takes none of what it gets itself.
pub(crate) async fn commission(
    service: &PaymentService,
    conn: &mut PgConnection,
    to: Option<Recipient>,
) -> Result<i32, LookupError> {
    if to == Some(Recipient::Platform) {
        return Ok(0);
    }
    Ok(service.rates.rate(conn).await?.value().into())
}

/// Publishes what the giver has to know, unless their account is deleted, or
/// what the sides of a partnership have to.
async fn tell(
    tx: &mut Transaction<'_, Postgres>,
    monthly: &Monthly,
    change: MonthlyChange,
) -> Result<(), Error> {
    if monthly.request.is_some() {
        let change = match change {
            MonthlyChange::ChargeFailed => CollaborationChange::MonthNotCharged,
            MonthlyChange::Ended => CollaborationChange::PartnershipEnded,
            // Its signed terms hold both.
            MonthlyChange::Terms | MonthlyChange::Commission => return Ok(()),
        };
        return tell_of_month(tx, monthly.id, change).await;
    }
    let Some(giver) = monthly.giver.clone() else {
        return Ok(());
    };
    tell_giver(tx, monthly.id, giver, change).await
}

async fn tell_giver(
    tx: &mut Transaction<'_, Postgres>,
    id: Uuid,
    giver: String,
    change: MonthlyChange,
) -> Result<(), Error> {
    let support = hex(id.as_bytes());
    let changed = MonthlySupportChanged {
        support,
        giver,
        change,
    };
    let told = publish(tx, &changed).await;
    told.map(|_| ())
        .map_err(|_| Error::Internal("publishing an event failed"))
}

/// Why no month may be charged any more, if there is a reason. The recipient
/// has to take this giver's money as when somebody begins to support them, and
/// the terms of a partnership have to ask for the same month again.
async fn why_over(
    state: &AppState,
    service: &PaymentService,
    monthly: &Monthly,
) -> Result<Option<EndReason>, Error> {
    if monthly.money_back {
        return Ok(Some(EndReason::MoneyBack));
    }
    if monthly.request.is_some() {
        let holds = month_holds(state, monthly).await?;
        return Ok((!holds).then_some(EndReason::NotRenewed));
    }
    let is_open = !monthly.platform || service.opens(SupportKind::Platform);
    if !is_open || !service.opens(SupportKind::Monthly) {
        return Ok(Some(EndReason::NotRenewed));
    }
    let Some(giver) = account(monthly.giver.as_ref()) else {
        return Ok(Some(EndReason::NotRenewed));
    };
    let Some(to) = monthly.to() else {
        return Ok(Some(EndReason::CannotReceive));
    };
    let conn = &mut *state.pool().acquire().await?;
    if !standing(state)?.hidden(conn, &[giver]).await?.is_empty() {
        return Ok(Some(EndReason::NotRenewed));
    }
    let takes = takes(state, service, conn, &giver, to).await?;
    Ok((takes != (true, true)).then_some(EndReason::CannotReceive))
}

/// Whether the hub is open for paid work and the signed terms ask for another
/// month like the last one.
async fn month_holds(state: &AppState, monthly: &Monthly) -> Result<bool, Error> {
    let request = monthly.request.as_ref();
    let request = request.and_then(|request| parse_hex(request.as_bytes()));
    let sides = account(monthly.giver.as_ref()).zip(account(monthly.recipient.as_ref()));
    let is_open = state.extension::<PaidWorkOpen>().is_some();
    let (Some(request), Some((payer, payee)), true) = (request, sides, is_open) else {
        return Ok(false);
    };
    let next = Asked {
        payer,
        payee,
        request,
        key: None,
        amount: monthly.amount,
        rate: monthly.commission_basis_points.into(),
        begins_at: monthly.paid_until.unwrap_or_default(),
    };
    next.holds(state, &mut *state.pool().acquire().await?).await
}

/// Stores the month of a charge as a payment like the first one, and enters
/// the charge. The month begins when it was charged, also if the hub hears of it
/// days later, since the provider counts from there how long money may stay with
/// it. Answers whether the charge is entered: it waits for its fee. A month of
/// a partnership also learns that it ends at `until`.
async fn enter_month(
    state: &AppState,
    service: &PaymentService,
    monthly: &Monthly,
    (seen, until): (Seen, i64),
    now: UnixTime,
) -> Result<bool, Error> {
    let Seen::Charge(charge) = &seen else {
        return Err(Error::Internal("a month is no charge"));
    };
    let (group, is_settled) = (charge.transfer_group.as_deref(), charge.settled.is_some());
    let payment = group.and_then(|group| group.parse::<Uuid>().ok());
    let payment = payment.filter(|p| *p == monthly.id || Some(*p) == monthly.next_payment);
    let payment = payment.ok_or(Error::Internal("nobody asked for a month"))?;
    let pool = state.pool();
    // Only one of the two tables has the first month and so gets this one.
    sqlx::query(
        "WITH month AS (INSERT INTO payments.payments (id, payee, amount, currency, opened_at, project) \
             SELECT $2, payee, amount, currency, $3, project FROM payments.payments WHERE id = $1 \
             ON CONFLICT (id) DO NOTHING), \
         part AS (INSERT INTO payments.parts \
                 (payment, giver, request, part, commission_rate, expires_at, monthly, ends_at) \
             SELECT $2, giver, request, decode(repeat('00', 16), 'hex') || uuid_send($2), \
                 commission_rate, $3, $1, $4 FROM payments.parts WHERE payment = $1 \
             ON CONFLICT (payment) DO UPDATE SET ends_at = EXCLUDED.ends_at) \
         INSERT INTO payments.support \
             (payment, giver, visibility, words, expires_at, terms, monthly, goal) \
         SELECT $2, giver, visibility, words, $3, m.terms, $1, \
             (SELECT g.id FROM payments.goals g WHERE g.id = support.goal AND g.ended_at IS NULL) \
         FROM payments.support JOIN payments.monthly m ON m.id = payment WHERE payment = $1 \
         ON CONFLICT (payment) DO NOTHING",
    )
    .bind(monthly.id)
    .bind(payment)
    .bind(charge.created_at)
    .bind(until)
    .execute(pool)
    .await?;
    // The first charge asks the terms, also if the hub hears of it here.
    enter(pool, Some(state), service, None, &seen, now, true).await?;
    Ok(is_settled)
}

/// Writes what `account` gives each month into its export.
pub(crate) async fn export(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    account: &AccountId,
    page: i64,
    sink: &mut ws_core::ExportSink,
) -> Result<(), ws_core::ExportError> {
    let mut after = None;
    loop {
        let supports = list(conn, standing, account, (after, None), page).await?;
        let Some(last) = supports.last() else {
            return Ok(());
        };
        after = Some(last.position());
        for support in &supports {
            sink.record("support_monthly", support).await?;
        }
    }
}
