//! How a person gives money to another, to an organisation, to a project or to
//! the platform. The hub stores the payment before it asks the provider for a
//! checkout session, holds no transaction during a call, and answers the
//! address of one session only. The README says why nobody pays twice for one
//! payment.

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use sqlx::types::Json as Jsonb;
use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use tracing::warn;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;
use ws_core::{
    AccountStanding, AppState, CheckoutId, CheckoutState, CreateCheckout, Currency, LimitClass,
    LookupError, Money, PathId, Position, Problem, ProviderError, SignedRequest, Standing,
    begin_read_as, begin_write_as, begin_write_on, hex, limited, no_query, parse_hex, path_id,
};
use ws_protocol::AccountId;

use crate::book::Book;
use crate::error::{Code, Failure};
use crate::onboarding::{Refusals, opened, service, standing};
use crate::payees::payees_of;
use crate::recipients::takes_first;
use crate::store::{self, Recipient, clock, open_payment, seconds};
use crate::terms::giving;
use crate::transfers::{DAY, ask};
use crate::words::{BackReason, GoalState, Kind, SupportState, Visibility};
use crate::{PaymentService, SupportKind, log_word, split};

/// The version of the words a giver states now. The README holds them.
const WORDS: i32 = 1;

/// The smallest amount in cents: section 12 of `docs/decisions/0006-money.md`.
pub(crate) const MINIMUM: u32 = 200;

/// How many seconds a checkout session is open: the 30 minutes that are the
/// provider's shortest, and five for the call and for a clock that is behind.
pub(crate) const OPEN_FOR: i64 = 35 * 60;

pub(crate) fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(LimitClass::SupportWrite, routes!(give)))
        .routes(limited(LimitClass::AccountRead, routes!(read_support)))
}

/// What a person gives.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct SupportInput {
    /// An id the client made for this payment, 32 lowercase hex digits. Use a
    /// random one, and the same one for a repeat.
    id: String,
    /// The account of the person or the organisation who gets the money, 32
    /// lowercase hex digits. It names this, `project` or `platform`.
    recipient: Option<String>,
    /// The project whose members get the money by its split, 32 lowercase hex
    /// digits.
    project: Option<String>,
    /// Whether the platform itself gets it. Then `visibility` is `unnamed`,
    /// and neither `monthly` nor `goal` is there. `false` without it.
    #[serde(default)]
    platform: bool,
    /// The amount in euro cents, at least 200.
    amount: u32,
    visibility: Visibility,
    /// The giver is 18 or older. Only `true` is taken.
    adult: bool,
    /// The version of the words the giver read for this: 1.
    words: i32,
    /// The terms the giver agreed to: the SHA-256 of the whole body of the
    /// hub's answer to `GET /legal/support/{language}`, 64 lowercase hex
    /// digits. A repeat keeps those of the first request.
    terms: String,
    /// Whether to give the same again each month until the giver stops, see
    /// `DELETE /payments/monthly/{id}`. `false` without it.
    #[serde(default)]
    monthly: bool,
    /// The recipient's open goal to give towards, from
    /// `GET /payments/goals/{account}`. The payment is counted for it, and
    /// goes to the recipient like any other, whether or not it is reached.
    goal: Option<String>,
}

#[derive(Serialize, ToSchema)]
struct SupportCheckout {
    /// The provider's page on which the giver pays, to open in a browser.
    url: String,
    /// Until when they can pay, in Unix seconds.
    expires_at: i64,
}

/// A payment as its giver reads it.
#[derive(Serialize, ToSchema)]
pub(crate) struct SupportView {
    /// The payment, 32 lowercase hex digits.
    id: String,
    /// The account it is for, 32 lowercase hex digits, or `null` if it is
    /// deleted or if the payment is for a project or the platform.
    recipient: Option<String>,
    /// The project it is for, 32 lowercase hex digits, also one that is gone.
    project: Option<String>,
    /// Whether it is for the platform itself.
    platform: bool,
    visibility: Visibility,
    /// The amount in euro cents.
    amount: i64,
    /// The platform's commission, in euro cents, which it returns when all of
    /// the payment goes back. `null` until it is paid.
    commission: Option<i64>,
    state: SupportState,
    /// Why money of it goes or went back to the giver. `null` if none does.
    gone_back: Option<BackReason>,
    /// The terms the giver agreed to, see `POST /payments/support`.
    terms: String,
    /// The support of `GET /payments/monthly` that this is a month of, 32
    /// lowercase hex digits. `null` for a single payment.
    monthly: Option<String>,
    /// The goal it was given towards. `null` if there was none.
    goal: Option<GoalState>,
    /// That goal's id, which a repeat of `POST /payments/support` names.
    goal_id: Option<String>,
    /// When the giver asked for it, in Unix seconds. For a later month of a
    /// monthly support, when it was charged.
    opened_at: i64,
    /// Until when they can or could pay, in Unix seconds. For a later month,
    /// the same as `opened_at`: it is charged without a page to pay on.
    expires_at: i64,
    /// When the hub entered the payment, in Unix seconds. `null` until then,
    /// which can be a short time after the giver paid.
    paid_at: Option<i64>,
}

impl SupportView {
    pub(crate) async fn of(support: Support, conn: &mut PgConnection) -> Result<Self, sqlx::Error> {
        let book = support.book(conn).await?;
        let book = book.as_ref();
        Ok(Self {
            id: hex(support.id.as_bytes()),
            state: support.state(book),
            commission: (support.paid_at.and(book)).map(|book| book.taken(Kind::Commission)),
            gone_back: book.and_then(Book::gone_back),
            recipient: support.other,
            project: support.project.map(|id| hex(id.as_bytes())),
            platform: support.platform,
            visibility: support.visibility,
            amount: support.amount,
            terms: support.terms,
            monthly: support.monthly.map(|id| hex(id.as_bytes())),
            goal: support.goal_state,
            goal_id: support.goal.map(|id| hex(id.as_bytes())),
            opened_at: support.opened_at,
            expires_at: support.expires_at,
            paid_at: support.paid_at,
        })
    }
}

/// Support a person, an organisation, a project or the platform.
///
/// Stores the payment and answers the provider's page to pay it on. A repeat
/// with the same id and content answers the same page, so nobody pays twice.
#[utoipa::path(
    post, path = "/support", tag = "payments",
    request_body = SupportInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The page to pay on.", body = SupportCheckout),
        (status = 409, description = "`words_outdated`: the hub asks for other words. \
            `terms_not_current`: the hub serves other terms now, show them first. \
            `payment_id_taken`: the id stands for another payment. `support_closed`: nobody can \
            pay this payment any more, read its state. `support_limit_reached`: it is more than the caller can \
            give in a day, with their open pages. `cannot_receive`: this account cannot be \
            given this now. The hub does not say why. `goal_ended`: this is no open goal of the \
            recipient. They can still be given this without it.",
            body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`amount_too_small`. Nothing was stored.",
            body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`payments_off`: the hub has no payment provider or no \
            terms for supporters, or is not open for monthly support, for support to the \
            platform or for public support. \
            `provider_unavailable`: it answered no page. Repeat the request with the same id.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
    ),
)]
async fn give(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<SupportCheckout>, Failure> {
    let refuse = |code, detail| Err(Failure::refuse(code, detail));
    no_query::<Code>(&signed)?;
    let (service, terms) = giving(&state)?;
    let input = serde_json::from_slice::<SupportInput>(signed.body()).ok();
    let input = input.filter(|input| input.adult).and_then(|input| {
        let id = Uuid::from_bytes(parse_hex(input.id.as_bytes())?);
        let one_unnamed = input.visibility == Visibility::Unnamed && !input.monthly;
        let recipient = match (&input.recipient, &input.project, input.platform) {
            (Some(account), None, false) => {
                Recipient::Account(AccountId::from_bytes(parse_hex(account.as_bytes())?))
            }
            (None, Some(project), false) => Recipient::Project(parse_hex(project.as_bytes())?),
            (None, None, true) if one_unnamed && input.goal.is_none() => Recipient::Platform,
            _ => return None,
        };
        let goal = input.goal.as_ref();
        let goal = goal.map(|goal| parse_hex(goal.as_bytes()).map(Uuid::from_bytes));
        (goal != Some(None)).then_some((id, recipient, goal.flatten(), input))
    });
    let Some((id, recipient, goal, input)) = input else {
        return refuse(Code::Malformed, "The body is no support by an adult.");
    };
    if input.monthly {
        opened(&state, SupportKind::Monthly)?;
    }
    if input.platform {
        opened(&state, SupportKind::Platform)?;
    }
    if input.visibility == Visibility::Public {
        opened(&state, SupportKind::Supporters)?;
    }
    if input.words != WORDS {
        return refuse(Code::WordsOutdated, "Show the current words first.");
    }
    if input.amount < MINIMUM {
        return refuse(Code::AmountTooSmall, "It starts at 2.00 euros.");
    }
    let (pool, giver) = (state.pool(), signed.caller().account());
    let version = &input.terms;
    let agreed = terms.keep(pool, version).await? || {
        // A repeat stands under the terms of its first request.
        let stored =
            "SELECT EXISTS (SELECT FROM payments.support WHERE payment = $1 AND terms = $2)";
        let stored = sqlx::query_scalar(stored).bind(id).bind(version);
        stored.fetch_one(pool).await?
    };
    if !agreed {
        return refuse(Code::TermsNotCurrent, "Show the current terms first.");
    }
    let (mut checkout, mut expires_at) =
        store(&state, service, id, (&giver, recipient), (&input, goal)).await?;
    if checkout.is_none() {
        let made = new_session(service, id, input.amount, expires_at, input.monthly).await?;
        // Another request may have stored its session first. Then nobody
        // learns the address of this one, so nobody can pay in it.
        (checkout, expires_at) = sqlx::query_as(
            "UPDATE payments.support SET \
                 expires_at = CASE WHEN checkout_id IS NULL THEN $3 ELSE expires_at END, \
                 checkout_id = coalesce(checkout_id, $2) \
             WHERE payment = $1 RETURNING checkout_id, expires_at",
        )
        .bind(id)
        .bind(made.as_str())
        .bind(expires_at)
        .fetch_one(pool)
        .await?;
    }
    // Only the provider knows what became of an earlier session.
    let checkout = CheckoutId::new(checkout.ok_or(Failure::Internal("no session is stored"))?);
    let read = ask(service.provider.read_checkout(&checkout)).await;
    match read.map_err(unavailable)?.state {
        CheckoutState::Open { url } => Ok(Json(SupportCheckout { url, expires_at })),
        CheckoutState::Unpaid | CheckoutState::Paid { .. } | CheckoutState::Expired => {
            refuse(Code::SupportClosed, "Nobody can pay it any more.")
        }
    }
}

/// Read a support payment.
///
/// Only its giver reads it. Everybody else gets the answer of an unknown id.
#[utoipa::path(
    get, path = "/support/{id}", tag = "payments",
    params(("id" = String, Path, description = "The payment, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The payment.", body = SupportView),
        (status = 404, description = "`payment_not_found`: the caller gave no such payment.",
            body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`payments_off`: the hub has no payment provider.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
    ),
)]
async fn read_support(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<SupportView>, Failure> {
    service(&state)?;
    no_query::<Code>(&signed)?;
    let id = path_id(path, "A payment id is 32 lowercase hex digits.")?;
    let caller = signed.caller().account();
    let standing = standing(&state)?;
    let mut tx = begin_read_as::<Code>(state.pool(), standing, &caller).await?;
    let only = Some(Uuid::from_bytes(id));
    let whose = (&caller, Side::Gave);
    let found = list(&mut tx, standing, whose, (None, only), 1).await?;
    let unknown = Failure::refuse(Code::PaymentNotFound, "The caller gave no such payment.");
    let found = found.into_iter().next().ok_or(unknown)?;
    Ok(Json(SupportView::of(found, &mut tx).await?))
}

/// Asks the provider for a session in which somebody can pay `amount` cents.
pub(crate) async fn new_session(
    service: &PaymentService,
    payment: Uuid,
    amount: u32,
    expires_at: i64,
    monthly: bool,
) -> Result<CheckoutId, Failure> {
    let params = CreateCheckout {
        amount: Money::new(amount.into(), Currency::Eur),
        transfer_group: payment.to_string(),
        expires_at,
        success_url: service.support_page.clone(),
        cancel_url: service.support_page.clone(),
        monthly,
    };
    let made = ask(service.provider.create_checkout(&params)).await;
    Ok(made.map_err(unavailable)?.id)
}

/// The log does not say for which payment the provider failed.
pub(crate) fn unavailable(error: ProviderError) -> Failure {
    let error = log_word(&error);
    warn!(error, "payments: the provider answered no checkout");
    Failure::refuse(Code::ProviderUnavailable, "Repeat it with the same id.")
}

/// Stores the payment, or finds it stored. Answers its session, or `None`
/// if it has none and the caller may ask for one, and the session's end.
///
/// The rows of both accounts are locked, in one order for everybody, or that
/// of the giver after the project, so the sums stand until the commit. Every
/// refusal but the giver's own cap and id is the same one: it must not tell of
/// a block, of what the recipient set up, or of what they got today.
async fn store(
    state: &AppState,
    service: &PaymentService,
    id: Uuid,
    (giver, to): (&AccountId, Recipient),
    (input, goal): (&SupportInput, Option<Uuid>),
) -> Result<(Option<String>, i64), Failure> {
    let refused = || Failure::refuse(Code::CannotReceive, "It cannot be given this now.");
    let (pool, standing) = (state.pool(), standing(state)?);
    let now = clock(pool).await?;
    let (mut tx, accounts, project) = match to {
        Recipient::Account(recipient) => {
            let begun = begin_write_on::<Code>(pool, standing, giver, &recipient);
            let (tx, other) = begun.await?;
            if *giver == recipient || !matches!(other, Standing::Active | Standing::Organisation) {
                return Err(refused());
            }
            (tx, vec![*giver, recipient], None)
        }
        Recipient::Project(project) => {
            let missing = Failure::Internal("the app has no projects");
            let pages = state.published_projects().ok_or(missing)?;
            let mut tx = begin_write_as::<Code>(pool, standing, giver).await?;
            // No decision removes the page before the commit, and the handler
            // of a later one finds the payment.
            if pages.lock_shown(&mut tx, &project).await?.is_none() {
                return Err(refused());
            }
            let project = Uuid::from_bytes(project);
            split::lock(&mut tx, project).await?;
            (tx, vec![*giver], Some(project))
        }
        Recipient::Platform => {
            let tx = begin_write_as::<Code>(pool, standing, giver).await?;
            (tx, vec![*giver], None)
        }
    };
    let rows = payees_of(&mut tx, &accounts).await?;
    let row = |is_giver: bool| {
        let mut rows = rows.iter();
        rows.find(|(account, _)| (account == giver) == is_giver)
            .map(|(_, payee)| *payee)
    };
    let got_by = project.or(row(false));
    let is_known = got_by.is_some() || to == Recipient::Platform;
    let Some(giver_row) = row(true).filter(|_| is_known) else {
        return Err(Failure::Internal("an account has no row"));
    };
    let (is_open, able) = takes_first(state, service, &mut tx, giver, to).await?;
    if !is_open {
        return Err(refused());
    }

    // A repeat keeps its goal. A project has none.
    let is_goal = "SELECT EXISTS (SELECT FROM payments.goals WHERE id = $1 AND payee = $2 \
                       AND (ended_at IS NULL AND $4 OR EXISTS ( \
                           SELECT FROM payments.support WHERE payment = $3 AND goal = $1)))";
    let is_goal = sqlx::query_scalar(is_goal)
        .bind(goal)
        .bind(row(false))
        .bind(id)
        .bind(service.opens(SupportKind::Goals));
    if goal.is_some() && !is_goal.fetch_one(&mut *tx).await? {
        let detail = "It is no open goal of theirs.";
        return Err(Failure::refuse(Code::GoalEnded, detail));
    }

    let amount = input.amount.into();
    let same = open_payment(&mut tx, id, to, Money::new(amount, Currency::Eur), now).await?;
    // A session keeps its end. Without one, this is a new attempt, which the
    // end of an earlier one, before a closing was reversed, does not touch.
    let (as_stored, checkout, end): (bool, Option<String>, i64) = sqlx::query_as(
        "INSERT INTO payments.support AS s \
             (payment, giver, visibility, words, expires_at, terms, monthly, goal) \
         VALUES ($1, $2, $3::jsonb #>> '{}', $4, $5, $6, CASE WHEN $7 THEN $1 END, $8) \
         ON CONFLICT (payment) DO UPDATE SET \
             expires_at = CASE WHEN s.checkout_id IS NULL \
                 THEN EXCLUDED.expires_at ELSE s.expires_at END, \
             ended = s.ended AND s.checkout_id IS NOT NULL, \
             next_try = CASE WHEN s.checkout_id IS NOT NULL THEN s.next_try END \
         RETURNING giver = $2 AND visibility = $3::jsonb #>> '{}' AND terms = $6 \
             AND $7 = (monthly IS NOT NULL) AND goal IS NOT DISTINCT FROM $8, \
             checkout_id, expires_at",
    )
    .bind(id)
    .bind(giver_row)
    .bind(Jsonb(input.visibility))
    .bind(WORDS)
    .bind(seconds(now).saturating_add(OPEN_FOR))
    .bind(&input.terms)
    .bind(input.monthly)
    .bind(goal)
    .fetch_one(&mut *tx)
    .await?;
    if !same || !as_stored {
        let detail = "The id stands for another payment.";
        return Err(Failure::refuse(Code::PaymentIdTaken, detail));
    }
    if checkout.is_some() {
        return Ok((checkout, end));
    }
    if input.monthly {
        let commission = service.rates.rate(&mut tx).await?.value();
        let begin = "INSERT INTO payments.monthly AS m \
                         (id, next_try, terms, commission_basis_points) VALUES ($1, $2, $3, $4) \
                     ON CONFLICT (id) DO UPDATE SET next_try = EXCLUDED.next_try \
                     WHERE m.ended_at IS NULL";
        let begin = sqlx::query(begin).bind(id).bind(end).bind(&input.terms);
        let begun = begin.bind(i32::from(commission)).execute(&mut *tx);
        if begun.await?.rows_affected() == 0 {
            return Err(Failure::refuse(
                Code::SupportClosed,
                "The giver stopped it.",
            ));
        }
    }

    // What was paid, and what can still be paid: a session until the
    // provider says that it ended, and a call that may be under way. The
    // platform has no cap.
    let (given, received): (bool, bool) = sqlx::query_as(
        "SELECT coalesce(sum(p.amount) FILTER (WHERE s.giver = $1), 0) <= $3, \
                coalesce(sum(p.amount) FILTER (WHERE $2 IN (p.payee, p.project)), 0) <= $4 \
         FROM payments.support s JOIN payments.payments p ON p.id = s.payment \
         WHERE (s.giver = $1 OR p.payee = $2 OR p.project = $2) AND s.expires_at > $5 - $6 AND NOT s.ended \
             AND (s.checkout_id IS NOT NULL OR p.charge_id IS NOT NULL OR s.expires_at > $5)",
    )
    .bind(giver_row)
    .bind(got_by)
    .bind(i64::from(service.giver_cap))
    .bind(i64::from(service.recipient_cap))
    .bind(seconds(now))
    .bind(DAY)
    .fetch_one(&mut *tx)
    .await?;
    if !given {
        let detail = "The caller reached the limit of a day.";
        return Err(Failure::refuse(Code::SupportLimitReached, detail));
    }
    if !able || !received {
        return Err(refused());
    }
    tx.commit().await?;
    Ok((None, end))
}

/// Stores that a session ended without a payment. The worker has nothing
/// left to do for it.
pub(crate) async fn end(pool: &PgPool, checkout: &CheckoutId) -> Result<(), sqlx::Error> {
    let end = "WITH part AS (UPDATE payments.parts SET ended = true, next_try = NULL \
                   WHERE checkout_id = $1) \
               UPDATE payments.support SET ended = true, next_try = NULL WHERE checkout_id = $1";
    let end = sqlx::query(end).bind(checkout.as_str());
    end.execute(pool).await.map(|_| ())
}

/// Whose payments a list holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Side<'a> {
    /// Those the account gave.
    Gave,
    /// Those it got, or a part of. It owns these projects, whose fund it gets.
    Got(&'a [[u8; 16]]),
    /// Those this project got. The caller knows that the account may read them.
    Project(Uuid),
}

/// One support payment as one of its two sides may know it.
#[derive(Deserialize)]
pub(crate) struct Support {
    pub(crate) id: Uuid,
    /// The project it is for, if it is for one.
    pub(crate) project: Option<Uuid>,
    /// Whether it is for the platform itself.
    platform: bool,
    /// The payee that the account of the list is, if it is one.
    pub(crate) reader: Option<Uuid>,
    /// The account on the other side in hex, or `None` if it is deleted or
    /// is a giver who chose to stay unnamed.
    pub(crate) other: Option<String>,
    pub(crate) amount: i64,
    pub(crate) currency: String,
    pub(crate) visibility: Visibility,
    pub(crate) words: i32,
    pub(crate) terms: String,
    monthly: Option<Uuid>,
    goal: Option<Uuid>,
    pub(crate) goal_state: Option<GoalState>,
    pub(crate) opened_at: i64,
    pub(crate) expires_at: i64,
    pub(crate) paid_at: Option<i64>,
    /// Where it stands in the list it was read for.
    listed_at: i64,
    charge_id: Option<String>,
    checkout_id: Option<String>,
    ended: bool,
}

impl Support {
    /// The payment's book, once somebody paid.
    pub(crate) async fn book(&self, conn: &mut PgConnection) -> Result<Option<Book>, sqlx::Error> {
        match self.charge_id {
            Some(_) => store::book(conn, self.id).await.map(Some),
            None => Ok(None),
        }
    }

    pub(crate) fn state(&self, book: Option<&Book>) -> SupportState {
        state(book, !self.ended && self.checkout_id.is_some())
    }

    /// Where the next page of its list begins.
    pub(crate) fn position(&self) -> Position {
        let at = OffsetDateTime::from_unix_timestamp(self.listed_at);
        (
            at.unwrap_or(OffsetDateTime::UNIX_EPOCH),
            *self.id.as_bytes(),
        )
    }
}

/// Where a payment stands for whoever paid it, or can still pay it.
pub(crate) fn state(book: Option<&Book>, can_pay: bool) -> SupportState {
    match book {
        Some(book) => book.supporter_state(),
        None if can_pay => SupportState::Open,
        None => SupportState::Ended,
    }
}

/// At most `limit` support payments of a side of `account`, the newest first:
/// what it gave by when it asked for them, otherwise those that are
/// paid, by when they were. Only what comes after the position, and `only`
/// the one with this id.
pub(crate) async fn list(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    (account, side): (&AccountId, Side<'_>),
    (after, only): (Option<Position>, Option<Uuid>),
    limit: i64,
) -> Result<Vec<Support>, LookupError> {
    let (owned, project): (Option<&[[u8; 16]]>, _) = match side {
        Side::Gave => (None, None),
        Side::Got(owned) => (Some(owned), None),
        Side::Project(project) => (None, Some(project)),
    };
    let owned = owned.map(|ids| {
        ids.iter()
            .copied()
            .map(Uuid::from_bytes)
            .collect::<Vec<_>>()
    });
    let rows: Vec<Jsonb<Support>> = sqlx::query_scalar(
        "WITH me AS (SELECT payee FROM payments.payees WHERE account = $1) \
         SELECT to_jsonb(s) || to_jsonb(p) || jsonb_build_object( \
             'paid_at', charge.entered_at, 'listed_at', listed.at, 'reader', (TABLE me), \
             'platform', p.payee IS NULL AND p.project IS NULL, \
             'goal_state', (SELECT CASE WHEN ended_at IS NULL THEN 'open' ELSE 'ended' END \
                 FROM payments.goals WHERE id = s.goal), \
             'other', CASE WHEN $2 THEN encode(r.account, 'hex') \
                 WHEN s.visibility <> 'unnamed' THEN encode(g.account, 'hex') END) \
         FROM payments.payments p \
         JOIN payments.support s ON s.payment = p.id \
         JOIN payments.payees g ON g.payee = s.giver \
         LEFT JOIN payments.payees r ON r.payee = p.payee \
         LEFT JOIN payments.entries charge ON charge.payment_id = p.id AND charge.kind = 'charge' \
         CROSS JOIN LATERAL ( \
             SELECT CASE WHEN $2 THEN p.opened_at ELSE charge.entered_at END AS at) listed \
         WHERE p.id IN ( \
                 SELECT payment FROM payments.support WHERE $2 AND giver = (TABLE me) \
                 UNION ALL SELECT id FROM payments.payments \
                     WHERE $3 IS NOT NULL AND payee = (TABLE me) \
                 UNION ALL SELECT payment_id FROM payments.transfer_intents \
                     WHERE $3 IS NOT NULL AND payee = (TABLE me) \
                 UNION ALL SELECT payment_id FROM payments.transfer_intents i \
                     JOIN payments.payments f ON f.id = payment_id \
                     WHERE f.project = ANY($3) AND i.fund AND i.payee IS NULL \
                 UNION ALL SELECT id FROM payments.payments WHERE project = $4) \
             AND listed.at IS NOT NULL AND ($7 IS NULL OR p.id = $7) \
             AND ($5 IS NULL OR (listed.at, p.id) < ($5, $6)) \
         ORDER BY listed.at DESC, p.id DESC LIMIT $8",
    )
    .bind(&account.as_bytes()[..])
    .bind(side == Side::Gave)
    .bind(owned)
    .bind(project)
    .bind(after.map(|(at, _)| at.unix_timestamp()))
    .bind(after.map(|(_, id)| Uuid::from_bytes(id)))
    .bind(only)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await?;
    let mut rows: Vec<Support> = rows.into_iter().map(|Jsonb(row)| row).collect();
    let others = rows.iter_mut().map(|row| &mut row.other).collect();
    hide_deleted(conn, standing, others).await?;
    Ok(rows)
}

/// Takes out those of `others`, accounts in hex, that the hub deleted: it may
/// not yet have taken them off their rows.
pub(crate) async fn hide_deleted(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    others: Vec<&mut Option<String>>,
) -> Result<(), LookupError> {
    let account = |other: &Option<String>| {
        let other = parse_hex(other.as_ref()?.as_bytes())?;
        Some(AccountId::from_bytes(other))
    };
    let named: Vec<AccountId> = others.iter().filter_map(|other| account(other)).collect();
    let gone = standing.deleted(conn, &named).await?;
    for other in others {
        if account(other).is_some_and(|other| gone.contains(&other)) {
            *other = None;
        }
    }
    Ok(())
}
