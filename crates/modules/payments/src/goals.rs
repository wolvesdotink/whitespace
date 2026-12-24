//! What a person collects money for, and what others see of the money they
//! got: a goal with its bar, and the total raised. The README says when a
//! payment counts, and why others read steps of the day before.

use axum::Json;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;
use ws_core::{
    AppState, GoalWordsRefused, LimitClass, PathId, Problem, Reader, SignedRequest, begin_read_as,
    begin_write_as, hex, limited, no_query, parse_hex, path_id, sign_in_required,
};
use ws_protocol::AccountId;

use crate::error::{Code, Failure};
use crate::onboarding::{Refusals, service, standing};
use crate::store::{clock, seconds};
use crate::transfers::DAY;
use crate::{PaymentService, SupportKind};

/// The smallest goal, in cents. A tenth of a smaller one, which is a step of
/// its bar, would say closely what one supporter gave.
const SMALLEST: u32 = 10_000;

pub(crate) fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(LimitClass::AccountRead, routes!(read_own)))
        .routes(limited(LimitClass::ProfileWrite, routes!(set)))
        .routes(limited(LimitClass::HandleLookup, routes!(read_shown)))
}

/// Which goal is open, and what others see of the money.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct RaisingInput {
    /// The goal to have open, or `null` to end the open one.
    #[serde(deserialize_with = "Option::deserialize")]
    #[schema(required)]
    goal: Option<GoalInput>,
    /// Whether others see the total raised.
    total_public: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct GoalInput {
    /// An id the client made for this goal, 32 lowercase hex digits. The same
    /// one changes the open goal.
    id: String,
    /// The amount in euro cents, at least 10000. It never changes.
    amount: u32,
    /// What the goal is for, under the rules of a bio. Left out, the words
    /// stay as they are.
    words: Option<String>,
    /// Whether others see the goal.
    public: bool,
}

/// What an account raises, as only its owner reads it.
#[derive(Serialize, ToSchema)]
struct Raising {
    /// The open goal.
    goal: Option<OwnGoal>,
    /// Whether the hub is open for goals. If not, the owner sets no new one
    /// and nobody else sees the open one.
    goals_open: bool,
    /// Everything people gave that arrived, less what went back, in euro
    /// cents. Shares of a project's money are not in it.
    total: i64,
    /// Whether others see the total. `null`, and then they do not, until the
    /// owner first says so with `PUT /payments/goal`.
    total_public: Option<bool>,
    /// What others read now, or `null` if they read nothing.
    shown: Option<ShownRaising>,
}

#[derive(Serialize, ToSchema)]
struct OwnGoal {
    /// 32 lowercase hex digits.
    id: String,
    /// In euro cents.
    amount: i64,
    /// What it is for. `null` once the profile is deleted.
    words: Option<String>,
    /// Whether others may see the goal.
    public: bool,
    /// Whether a moderator's decision removed the words. Others do not see
    /// the goal until it has other words.
    removed: bool,
    /// What arrived for it, less what went back, in euro cents.
    raised: i64,
}

/// What everybody reads of what an account raises.
#[derive(Serialize, ToSchema)]
struct ShownRaising {
    goal: Option<ShownGoal>,
    /// The total raised is at least this, in euro cents: 0, or 1, 2 or 5
    /// times a power of ten from 10 euros up. `null` if the account hides it.
    total_at_least: Option<i64>,
}

#[derive(Serialize, ToSchema)]
struct ShownGoal {
    /// To give towards it with `POST /payments/support`, 32 lowercase hex
    /// digits.
    id: String,
    /// In euro cents.
    amount: i64,
    /// What it is for.
    words: String,
    /// How much of it is raised, in percent: 0, 10 and so on up to 100, which
    /// also stands for more.
    percent: i64,
}

/// Read what the caller raises.
#[utoipa::path(
    get, path = "/goal", tag = "payments",
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The goal and the total.", body = Raising),
        (status = 409, description = "`not_started`: the caller has made no statement.",
            body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`payments_off`: the hub has no payment provider.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
    ),
)]
async fn read_own(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<Raising>, Failure> {
    let service = service(&state)?;
    no_query::<Code>(&signed)?;
    let caller = signed.caller().account();
    let now = seconds(clock(state.pool()).await?);
    let mut tx = begin_read_as::<Code>(state.pool(), standing(&state)?, &caller).await?;
    Ok(Json(own(&mut tx, service, &caller, now).await?))
}

/// Set, change or end the caller's goal, and choose what others see.
///
/// A repeat changes nothing. The payments to a goal that ended stay with the
/// caller, and monthly support for it goes on without a goal.
#[utoipa::path(
    put, path = "/goal", tag = "payments",
    request_body = RaisingInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "What it is now.", body = Raising),
        (status = 409, description = "`not_started`: the caller has made no statement. \
            `goal_open`: another goal is open, end it first. `goal_ended`: this one ended, set \
            a new one. `goal_words_removed`: a moderator's decision removed these words. \
            `cannot_receive`: the caller cannot receive money now, so they set no new goal.",
            body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`amount_too_small`. `goal_words_invalid`: the words break \
            a rule of a bio, or there are none.",
            body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`payments_off`: the hub has no payment provider, or \
            the goal is a new one and the hub is not open for goals.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
    ),
)]
async fn set(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<Raising>, Failure> {
    let service = service(&state)?;
    no_query::<Code>(&signed)?;
    let input = serde_json::from_slice::<RaisingInput>(signed.body()).ok();
    let input = input.and_then(|input| {
        let id = |goal: &GoalInput| parse_hex(goal.id.as_bytes()).map(Uuid::from_bytes);
        let id = input.goal.as_ref().map(id);
        (id != Some(None)).then_some((id.flatten(), input))
    });
    let malformed = || Failure::refuse(Code::Malformed, "The body sets no goal.");
    let (id, input) = input.ok_or_else(malformed)?;
    let caller = signed.caller().account();
    let now = seconds(clock(state.pool()).await?);
    let mut tx = begin_write_as::<Code>(state.pool(), standing(&state)?, &caller).await?;
    // Who gives locks this row too, so nobody gives towards a goal that ended.
    let choose = "UPDATE payments.payees SET total_public = $2 \
                  WHERE account = $1 AND stated_at IS NOT NULL \
                  RETURNING payee, state = 'enabled' AND NOT suspended";
    let choose = sqlx::query_as::<_, (Uuid, bool)>(choose).bind(&caller.as_bytes()[..]);
    let chosen = choose.bind(input.total_public).fetch_optional(&mut *tx);
    let (payee, able) = chosen.await?.ok_or_else(not_started)?;
    match id.zip(input.goal.as_ref()) {
        Some((id, goal)) => {
            let is_offered = service.opens(SupportKind::Goals);
            open(&mut tx, (payee, able, is_offered), id, goal.amount, now).await?;
        }
        None => {
            let end = "UPDATE payments.goals SET ended_at = $2 \
                       WHERE payee = $1 AND ended_at IS NULL";
            let end = sqlx::query(end).bind(payee).bind(now);
            end.execute(&mut *tx).await?;
        }
    }
    let words = input.goal.as_ref();
    let words = words.map(|goal| (goal.words.as_deref(), goal.public));
    let saved = service.goal_words.save(&mut tx, &caller, words).await?;
    saved.map_err(|refused| match refused {
        GoalWordsRefused::Invalid(why) => Failure::refuse(Code::GoalWordsInvalid, why),
        GoalWordsRefused::Removed => {
            Failure::refuse(Code::GoalWordsRemoved, "Write other words for it.")
        }
    })?;
    let raising = own(&mut tx, service, &caller, now).await?;
    tx.commit().await?;
    Ok(Json(raising))
}

fn not_started() -> Failure {
    Failure::refuse(Code::NotStarted, "It begins with the statement.")
}

/// Opens the goal `id` over `amount`, unless it is the open one. The caller
/// holds the row of the payee.
async fn open(
    conn: &mut PgConnection,
    (payee, able, is_offered): (Uuid, bool, bool),
    id: Uuid,
    amount: u32,
    now: i64,
) -> Result<(), Failure> {
    let refuse = |code, detail| Err(Failure::refuse(code, detail));
    let open = "SELECT id, amount FROM payments.goals WHERE payee = $1 AND ended_at IS NULL";
    let open = sqlx::query_as::<_, (Uuid, i64)>(open).bind(payee);
    match open.fetch_optional(&mut *conn).await? {
        Some(open) if open == (id, amount.into()) => return Ok(()),
        Some(_) => return refuse(Code::GoalOpen, "Another goal is open."),
        None if !is_offered => {
            return refuse(Code::PaymentsOff, "The hub is not open for goals.");
        }
        None if !able => return refuse(Code::CannotReceive, "No money can arrive now."),
        None if amount < SMALLEST => {
            return refuse(Code::AmountTooSmall, "A goal starts at 100.00 euros.");
        }
        None => {}
    }
    let add = "INSERT INTO payments.goals (id, payee, amount, set_at) VALUES ($1, $2, $3, $4) \
               ON CONFLICT (id) DO NOTHING";
    let add = sqlx::query(add).bind(id).bind(payee);
    let add = add.bind(i64::from(amount)).bind(now).execute(conn);
    if add.await?.rows_affected() == 0 {
        return refuse(Code::GoalEnded, "This goal ended.");
    }
    Ok(())
}

/// Read what an account raises.
///
/// As of the start of the day in UTC, and in steps. It does not say how many
/// people gave, or who. With few of them a step tells roughly how much came
/// in about a week before, and somebody who gives small sums can work out a
/// lone gift to the cent.
#[utoipa::path(
    get, path = "/goals/{account}", tag = "payments",
    params(("account" = String, Path, description = "The account id, 32 lowercase hex digits.")),
    security((), ("whitespace_reading_pass" = [])),
    responses(
        (status = 200, description = "The goal and the total, as far as the account shows them.",
            body = ShownRaising),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "`sign_in_required`: the account shows what it publishes \
            only to people who are signed in. `reading_pass_refused`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`nothing_shown`: the account shows neither, there is no \
            such account, or it can receive no money now. The hub does not say which.",
            body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`payments_off`: the hub has no payment provider.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn read_shown(
    State(state): State<AppState>,
    reader: Reader,
    path: PathId,
) -> Result<Response, Failure> {
    let service = service(&state)?;
    let account = path_id(path, "An account id is 32 lowercase hex digits.")?;
    let account = AccountId::from_bytes(account);
    let now = seconds(clock(state.pool()).await?);
    let nothing = || Failure::refuse(Code::NothingShown, "There is nothing to see.");
    let mut conn = state.pool().acquire().await?;
    let hidden = standing(&state)?.hidden(&mut conn, std::slice::from_ref(&account));
    if !hidden.await?.is_empty() {
        return Err(nothing());
    }
    if !reader.may_read(&mut conn, &account).await? {
        return Ok(sign_in_required());
    }
    let found = find(&mut conn, &account).await?.ok_or_else(nothing)?;
    let shown = found.shown(&mut conn, service, &account, now).await?;
    Ok(Json(shown.ok_or_else(nothing)?).into_response())
}

/// What the hub keeps about what one person raises.
struct Found {
    payee: Uuid,
    able: bool,
    total_public: Option<bool>,
    /// The open goal and its amount.
    goal: Option<(Uuid, i64)>,
}

async fn find(conn: &mut PgConnection, account: &AccountId) -> Result<Option<Found>, sqlx::Error> {
    let find = "SELECT p.payee, state = 'enabled' AND NOT suspended, total_public, g.id, g.amount \
                FROM payments.payees p \
                LEFT JOIN payments.goals g ON g.payee = p.payee AND g.ended_at IS NULL \
                WHERE account = $1 AND stated_at IS NOT NULL";
    type Row = (Uuid, bool, Option<bool>, Option<Uuid>, Option<i64>);
    let row = sqlx::query_as::<_, Row>(find).bind(&account.as_bytes()[..]);
    let row = row.fetch_optional(conn).await?;
    Ok(row.map(|(payee, able, total_public, goal, amount)| Found {
        payee,
        able,
        total_public,
        goal: goal.zip(amount),
    }))
}

impl Found {
    /// What arrived before `until` for the open goal and in all, less what
    /// went back before it. A payment counts once it is transferred to the
    /// recipient, and one that went back whole counts nothing.
    async fn raised(&self, conn: &mut PgConnection, until: i64) -> Result<(i64, i64), sqlx::Error> {
        let raised = "SELECT coalesce(sum(kept) FILTER (WHERE goal = $2), 0)::bigint, \
                             coalesce(sum(kept), 0)::bigint \
             FROM (SELECT s.goal, greatest(p.amount - moved.back, 0) AS kept \
                 FROM payments.payments p JOIN payments.support s ON s.payment = p.id \
                 CROSS JOIN LATERAL (SELECT bool_or(kind = 'transfer') AS arrived, \
                         sum(CASE WHEN kind IN ('refund', 'dispute') THEN amount \
                             WHEN kind = 'dispute_won' THEN -amount ELSE 0 END) AS back \
                     FROM payments.entries WHERE payment_id = p.id AND entered_at < $3) moved \
                 WHERE p.payee = $1 AND moved.arrived) counted";
        let raised = sqlx::query_as(raised).bind(self.payee);
        let raised = raised.bind(self.goal.map(|(id, _)| id)).bind(until);
        raised.fetch_one(conn).await
    }

    /// What others see at `now`, or `None` if they see nothing.
    async fn shown(
        &self,
        conn: &mut PgConnection,
        service: &PaymentService,
        account: &AccountId,
        now: i64,
    ) -> Result<Option<ShownRaising>, Failure> {
        let words = service.goal_words.read(conn, account).await?;
        let words = words.filter(|words| words.shown && service.opens(SupportKind::Goals));
        let goal = self.goal.zip(words);
        let total_public = self.total_public == Some(true);
        if !self.able || goal.is_none() && !total_public {
            return Ok(None);
        }
        let midnight = now.saturating_sub(now.rem_euclid(DAY));
        let (raised, total) = self.raised(conn, midnight).await?;
        Ok(Some(ShownRaising {
            goal: goal.map(|((id, amount), words)| ShownGoal {
                id: hex(id.as_bytes()),
                amount,
                words: words.words,
                percent: tenths(raised, amount).saturating_mul(10),
            }),
            total_at_least: total_public.then(|| step(total)),
        }))
    }
}

/// What the owner reads at `now`.
async fn own(
    conn: &mut PgConnection,
    service: &PaymentService,
    account: &AccountId,
    now: i64,
) -> Result<Raising, Failure> {
    let found = find(conn, account).await?.ok_or_else(not_started)?;
    let words = service.goal_words.read(conn, account).await?;
    let (raised, total) = found.raised(conn, i64::MAX).await?;
    let goal = found.goal.map(|(id, amount)| OwnGoal {
        id: hex(id.as_bytes()),
        amount,
        public: words.as_ref().is_some_and(|words| words.public),
        removed: words.as_ref().is_some_and(|words| words.removed),
        words: words.map(|words| words.words),
        raised,
    });
    Ok(Raising {
        goal,
        goals_open: service.opens(SupportKind::Goals),
        total,
        total_public: found.total_public,
        shown: found.shown(conn, service, account, now).await?,
    })
}

/// How many whole tenths of `amount` are raised, at most ten.
fn tenths(raised: i64, amount: i64) -> i64 {
    let tenths = raised.saturating_mul(10).checked_div(amount);
    tenths.unwrap_or(0).min(10)
}

/// The largest of 10, 20, 50, 100 euros and so on that `total` reaches, in
/// cents, or 0.
fn step(total: i64) -> i64 {
    let tens = std::iter::successors(Some(1_000_i64), |ten| ten.checked_mul(10));
    let steps = tens.flat_map(|ten| [1, 2, 5].map(|times| ten.saturating_mul(times)));
    let reached = steps.take_while(|step| *step <= total);
    reached.last().unwrap_or(0)
}
