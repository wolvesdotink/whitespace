//! What a person, an organisation or a project collects money for, and what
//! others see of the money they got: a goal with its bar, and the total raised.
//! The README says when a payment counts, and why others read steps of the day
//! before.

use axum::Json;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use sqlx::{PgConnection, Postgres, Transaction};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;
use ws_core::{
    ActingRole, AppState, Delivery, GoalWordRecords, GoalWordsRefused, LimitClass, PathId, Problem,
    ProjectDeleted, Reader, SignedRequest, Subscription, acting_account, acts_for_none,
    begin_read_as, begin_write, hex, limited, lock_caller, loggable_database_error, may_act_unheld,
    organisation_query, parse_hex, path_id, sign_in_required,
};
use ws_protocol::AccountId;

use crate::error::{Code, Failure};
use crate::onboarding::{NotItsOwner, Refusals, service, standing};
use crate::recipients::{open_to, reading};
use crate::split::{NOT_A_PROJECT, NoSplit, member};
use crate::store::{clock, seconds};
use crate::supporters::NOT_A_RECIPIENT;
use crate::transfers::DAY;
use crate::{PaymentService, Recipient, SupportKind};

/// The smallest goal, in cents. A tenth of a smaller one, which is a step of
/// its bar, would say closely what one supporter gave.
const SMALLEST: u32 = 10_000;

pub(crate) fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(LimitClass::AccountRead, routes!(read_own)))
        .routes(limited(LimitClass::ProfileWrite, routes!(set)))
        .routes(limited(LimitClass::AccountRead, routes!(read_of_project)))
        .routes(limited(LimitClass::ProfileWrite, routes!(set_of_project)))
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

/// What somebody raises, to the cent: for the person, for the owners of the
/// organisation, or for the members of the project.
#[derive(Serialize, ToSchema)]
struct Raising {
    /// The open goal.
    goal: Option<OwnGoal>,
    /// Whether the hub is open for goals. If not, nobody sets a new one, and
    /// nobody else sees the open one.
    goals_open: bool,
    /// Everything people gave that arrived, less what went back, in euro
    /// cents. The shares of its members are in that of a project alone.
    total: i64,
    /// Whether others see the total. `null`, and then they do not, until an
    /// owner first says so.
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
    /// What it is for. `null` once the profile or the page is deleted.
    words: Option<String>,
    /// Whether others may see the goal.
    public: bool,
    /// Whether a moderator's decision removed the words. Others do not see
    /// the goal until it has other words. Always `false` for an organisation
    /// and a project, whose page a decision removes as a whole.
    removed: bool,
    /// What arrived for it, less what went back, in euro cents.
    raised: i64,
}

/// What everybody reads of what somebody raises.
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

/// Read what the caller raises, or an organisation they own.
#[utoipa::path(
    get, path = "/goal", tag = "payments",
    params(("organisation" = Option<String>, Query, description = "An organisation the caller owns, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The goal and the total.", body = Raising),
        (status = 409, description = "`not_started`: nobody has made the statement.",
            body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`payments_off`: the hub has no payment provider.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
        NotItsOwner,
    ),
)]
async fn read_own(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<Raising>, Failure> {
    let service = service(&state)?;
    organisation_query::<Code>(&signed)?;
    let account = reading(&state, &signed).await?;
    let now = seconds(clock(state.pool()).await?);
    let mut tx = begin_read_as::<Code>(state.pool(), standing(&state)?, &account).await?;
    let raiser = Raiser::of(&mut tx, &account).await?;
    let raiser = raiser.ok_or_else(not_started)?;
    Ok(Json(raiser.own(&state, service, &mut tx, now).await?))
}

/// Read what a project raises.
///
/// Its members read it, and of the organisations in it the owners of the one
/// that owns the project. Whoever left it does not.
#[utoipa::path(
    get, path = "/projects/{id}/goal", tag = "payments",
    params(
        ("id" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "An organisation the caller owns, which owns the project, 32 lowercase hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The goal and the total.", body = Raising),
        Refusals,
        NoSplit,
    ),
)]
async fn read_of_project(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<Raising>, Failure> {
    let service = service(&state)?;
    organisation_query::<Code>(&signed)?;
    let project = path_id(path, NOT_A_PROJECT)?;
    let caller = reading(&state, &signed).await?;
    let now = seconds(clock(state.pool()).await?);
    let mut tx = begin_read_as::<Code>(state.pool(), standing(&state)?, &caller).await?;
    let raiser = Raiser::project(project);
    let ((me, _), _) = member(&mut tx, service, raiser.row, &caller).await?;
    if me.is_organisation && !me.owner {
        // It reads the payments of which it gets something, and no more.
        let detail = "The organisation does not own the project.";
        return Err(Failure::refuse(Code::ProjectNotFound, detail));
    }
    Ok(Json(raiser.own(&state, service, &mut tx, now).await?))
}

/// Set, change or end the goal of the caller or of an organisation they own,
/// and choose what others see.
///
/// A repeat changes nothing. The payments to a goal that ended stay with who
/// got them, and monthly support for it goes on without a goal.
#[utoipa::path(
    put, path = "/goal", tag = "payments",
    request_body = RaisingInput,
    params(("organisation" = Option<String>, Query, description = "An organisation the caller owns, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "What it is now.", body = Raising),
        (status = 409, description = "`not_started`: nobody has made the statement. \
            `goal_open`: another goal is open, end it first. `goal_ended`: this one ended, set \
            a new one. `goal_words_removed`: a moderator's decision removed these words. \
            `cannot_receive`: no money can arrive now, so there is no new goal.",
            body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`amount_too_small`. `goal_words_invalid`: the words break \
            a rule of a bio, or there are none.",
            body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`payments_off`: the hub has no payment provider, or \
            the goal is a new one and the hub is not open for goals.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
        NotItsOwner,
    ),
)]
async fn set(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<Raising>, Failure> {
    let service = service(&state)?;
    let wish = Wish::of(&signed)?;
    let now = seconds(clock(state.pool()).await?);
    let (mut tx, account) = begin(&state, &signed).await?;
    let raiser = Raiser::of(&mut tx, &account).await?;
    let raiser = raiser.ok_or_else(not_started)?;
    wish.save(&mut tx, service, &raiser).await?;
    // The caller can have stopped owning it before this held its page.
    let caller = signed.caller().account();
    if account != caller {
        let missing = Failure::Internal("the app does not know who acts for an organisation");
        let roles = state.acts_for().ok_or(missing)?;
        let owns = roles.holds_role(&mut tx, &caller, &account, ActingRole::Owner);
        owns.await?.then_some(()).ok_or_else(acts_for_none)?;
    }
    // Who gives locks this row too, so nobody gives towards a goal that ended.
    let choose = "UPDATE payments.payees SET total_public = $2 WHERE payee = $1";
    let choose = sqlx::query(choose).bind(raiser.row);
    let choose = choose.bind(wish.input.total_public).execute(&mut *tx);
    choose.await?;
    let raising = wish
        .raise(&state, service, &mut tx, (&raiser, None), now)
        .await?;
    tx.commit().await?;
    Ok(Json(raising))
}

/// Set, change or end the goal of a project, and choose what others see.
///
/// Its owner does. The goal stays with the project when it gets another owner.
/// Otherwise as `PUT /payments/goal`.
#[utoipa::path(
    put, path = "/projects/{id}/goal", tag = "payments",
    request_body = RaisingInput,
    params(
        ("id" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "An organisation the caller owns, which owns the project, 32 lowercase hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "What it is now.", body = Raising),
        (status = 403, description = "`not_the_owner`: only the project's owner does.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`goal_open`: another goal is open, end it first. \
            `goal_ended`: this one ended, set a new one. `cannot_receive`: the project takes no \
            money now, so it gets no new goal.",
            body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`amount_too_small`. `goal_words_invalid`: the words break \
            a rule of a description, or there are none.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
        NoSplit,
        (status = 503, description = "`payments_off`: the hub has no payment provider, or \
            the goal is a new one and the hub is not open for goals.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn set_of_project(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<Raising>, Failure> {
    let service = service(&state)?;
    let project = path_id(path, NOT_A_PROJECT)?;
    let wish = Wish::of(&signed)?;
    let now = seconds(clock(state.pool()).await?);
    let mut tx = begin_write(state.pool()).await?;
    let caller = acting_account(&state, &mut tx, &signed, ActingRole::Owner).await?;
    if caller == signed.caller().account() {
        lock_caller(&mut tx, standing(&state)?, &caller).await?;
    }
    let raiser = Raiser::project(project);
    owns(&mut tx, service, &raiser, &caller).await?;
    // Who gives holds the page too, so nobody gives towards a goal that ended.
    wish.save(&mut tx, service, &raiser).await?;
    // The project can have got another owner before this held its page.
    owns(&mut tx, service, &raiser, &caller).await?;
    let choose = "INSERT INTO payments.project_totals VALUES ($1, $2) \
                  ON CONFLICT (project) DO UPDATE SET shown = EXCLUDED.shown";
    let choose = sqlx::query(choose).bind(raiser.row);
    let choose = choose.bind(wish.input.total_public).execute(&mut *tx);
    choose.await?;
    let raising = wish.raise(&state, service, &mut tx, (&raiser, Some(caller)), now);
    let raising = raising.await?;
    tx.commit().await?;
    Ok(Json(raising))
}

/// Refuses who does not own the project now.
async fn owns(
    conn: &mut PgConnection,
    service: &PaymentService,
    project: &Raiser,
    caller: &AccountId,
) -> Result<(), Failure> {
    let ((me, _), _) = member(conn, service, project.row, caller).await?;
    let refused = Failure::refuse(Code::NotTheOwner, "The owner sets it.");
    me.owner.then_some(()).ok_or(refused)
}

/// Begins a transaction that sets the goal of the caller or of the
/// organisation the request names, which they own now. It holds the accounts,
/// and not the organisation's page: saving the words needs that alone.
async fn begin(
    state: &AppState,
    signed: &SignedRequest,
) -> Result<(Transaction<'static, Postgres>, AccountId), Failure> {
    let mut tx = begin_write(state.pool()).await?;
    let caller = signed.caller().account();
    let Some(organisation) = signed.query_values(b"organisation").next() else {
        lock_caller(&mut tx, standing(state)?, &caller).await?;
        return Ok((tx, caller));
    };
    let malformed = Failure::refuse(Code::Malformed, "The query names no organisation.");
    let organisation = parse_hex(organisation).ok_or(malformed)?;
    let account = AccountId::from_bytes(organisation);
    let owner = ActingRole::Owner;
    if !may_act_unheld(state, &mut tx, &caller, &account, owner, &[]).await? {
        return Err(acts_for_none().into());
    }
    signed.caller().refuse_suspended()?;
    Ok((tx, account))
}

/// What a request wants, with the id of the goal it wants open.
struct Wish {
    id: Option<Uuid>,
    input: RaisingInput,
}

impl Wish {
    fn of(signed: &SignedRequest) -> Result<Self, Failure> {
        organisation_query::<Code>(signed)?;
        let input = serde_json::from_slice::<RaisingInput>(signed.body()).ok();
        let input = input.and_then(|input| {
            let id = |goal: &GoalInput| parse_hex(goal.id.as_bytes()).map(Uuid::from_bytes);
            let id = input.goal.as_ref().map(id);
            (id != Some(None)).then_some(Self {
                id: id.flatten(),
                input,
            })
        });
        input.ok_or_else(|| Failure::refuse(Code::Malformed, "The body sets no goal."))
    }

    /// Saves the words, which holds the profile or the page.
    async fn save(
        &self,
        conn: &mut PgConnection,
        service: &PaymentService,
        raiser: &Raiser,
    ) -> Result<(), Failure> {
        let words = self.input.goal.as_ref();
        let words = words.map(|goal| (goal.words.as_deref(), goal.public));
        let saved = raiser.words(service).save(conn, &raiser.id, words).await?;
        saved.map_err(|refused| match refused {
            GoalWordsRefused::Invalid(why) => Failure::refuse(Code::GoalWordsInvalid, why),
            GoalWordsRefused::Removed => {
                Failure::refuse(Code::GoalWordsRemoved, "Write other words for it.")
            }
        })
    }

    /// Opens the goal or ends the open one, and answers what stands then.
    /// `set_by` is the account that acts for a project.
    async fn raise(
        &self,
        state: &AppState,
        service: &PaymentService,
        conn: &mut PgConnection,
        (raiser, set_by): (&Raiser, Option<AccountId>),
        now: i64,
    ) -> Result<Raising, Failure> {
        if let Some((id, goal)) = self.id.zip(self.input.goal.as_ref()) {
            let able = raiser.is_able(state, service, conn).await?;
            let is_offered = service.opens(SupportKind::Goals);
            let by = (raiser, set_by);
            open(conn, by, (able, is_offered), (id, goal.amount), now).await?;
        } else {
            let end = "UPDATE payments.goals SET ended_at = $2 \
                       WHERE (payee = $1 OR project = $1) AND ended_at IS NULL";
            let end = sqlx::query(end).bind(raiser.row).bind(now);
            end.execute(&mut *conn).await?;
        }
        raiser.own(state, service, conn, now).await
    }
}

fn not_started() -> Failure {
    Failure::refuse(Code::NotStarted, "It begins with the statement.")
}

/// Opens the goal `id` over `amount`, unless it is the open one. The caller
/// holds the row of the payee or the page of the project.
async fn open(
    conn: &mut PgConnection,
    (raiser, set_by): (&Raiser, Option<AccountId>),
    (able, is_offered): (bool, bool),
    (id, amount): (Uuid, u32),
    now: i64,
) -> Result<(), Failure> {
    let refuse = |code, detail| Err(Failure::refuse(code, detail));
    let open = "SELECT id, amount FROM payments.goals \
                WHERE (payee = $1 OR project = $1) AND ended_at IS NULL";
    let open = sqlx::query_as::<_, (Uuid, i64)>(open).bind(raiser.row);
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
    let add = "INSERT INTO payments.goals (id, payee, project, amount, set_at, set_by) \
               VALUES ($1, CASE WHEN $5 THEN NULL ELSE $2 END, CASE WHEN $5 THEN $2 END, $3, $4, $6) \
               ON CONFLICT (id) DO NOTHING";
    let add = sqlx::query(add).bind(id).bind(raiser.row);
    let add = add.bind(i64::from(amount)).bind(now);
    let add = add.bind(raiser.kind == Kind::Project);
    let add = add.bind(set_by.map(|by| by.as_bytes().to_vec()));
    if add.execute(conn).await?.rows_affected() == 0 {
        return refuse(Code::GoalEnded, "This goal ended.");
    }
    Ok(())
}

/// Read what a person, an organisation or a project raises.
///
/// As of the start of the day in UTC, and in steps. It does not say how many
/// people gave, or who. With few of them a step tells roughly how much came
/// in about a week before, and somebody who gives small sums can work out a
/// lone gift to the cent.
#[utoipa::path(
    get, path = "/goals/{recipient}", tag = "payments",
    params(("recipient" = String, Path, description = "The account or the project, 32 lowercase hex digits.")),
    security((), ("whitespace_reading_pass" = [])),
    responses(
        (status = 200, description = "The goal and the total, as far as others see them.",
            body = ShownRaising),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "`sign_in_required`: the account shows what it publishes \
            only to people who are signed in. `reading_pass_refused`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`nothing_shown`: others see neither, there is no such \
            recipient, or it can receive no money now. The hub does not say which.",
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
    let id = path_id(path, NOT_A_RECIPIENT)?;
    let account = AccountId::from_bytes(id);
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
    let raiser = Raiser::of(&mut conn, &account).await?;
    let raiser = raiser.unwrap_or(Raiser::project(id));
    let shown = raiser.shown(&state, service, &mut conn, now).await?;
    Ok(Json(shown.ok_or_else(nothing)?).into_response())
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Person,
    Organisation,
    Project,
}

/// Who raises money.
struct Raiser {
    /// The account, or the project.
    id: AccountId,
    /// The payee, or the project.
    row: Uuid,
    kind: Kind,
}

/// The open goal and its amount, and whether others see the total.
type Kept = (Option<(Uuid, i64)>, Option<bool>);

impl Raiser {
    const fn project(project: [u8; 16]) -> Self {
        Self {
            id: AccountId::from_bytes(project),
            row: Uuid::from_bytes(project),
            kind: Kind::Project,
        }
    }

    /// The person or the organisation `account`, if somebody made the statement.
    async fn of(conn: &mut PgConnection, account: &AccountId) -> Result<Option<Self>, sqlx::Error> {
        let find = "SELECT payee, organisation FROM payments.payees \
                    WHERE account = $1 AND stated_at IS NOT NULL";
        let find = sqlx::query_as::<_, (Uuid, bool)>(find).bind(&account.as_bytes()[..]);
        let found = find.fetch_optional(conn).await?;
        Ok(found.map(|(row, is_organisation)| Self {
            id: *account,
            row,
            kind: if is_organisation {
                Kind::Organisation
            } else {
                Kind::Person
            },
        }))
    }

    fn words<'a>(&self, service: &'a PaymentService) -> &'a dyn GoalWordRecords {
        match self.kind {
            Kind::Person => &*service.goal_words.people,
            Kind::Organisation => &*service.goal_words.organisations,
            Kind::Project => &*service.goal_words.projects,
        }
    }

    /// Whether they can be given money now.
    async fn is_able(
        &self,
        state: &AppState,
        service: &PaymentService,
        conn: &mut PgConnection,
    ) -> Result<bool, Failure> {
        let recipient = if self.kind == Kind::Project {
            Recipient::Project(*self.id.as_bytes())
        } else {
            Recipient::Account(self.id)
        };
        let open = open_to(state, service, conn, recipient).await?;
        Ok(open.is_some_and(|open| open.able))
    }

    async fn kept(&self, conn: &mut PgConnection) -> Result<Kept, sqlx::Error> {
        let kept = "SELECT g.id, g.amount, coalesce( \
                        (SELECT total_public FROM payments.payees WHERE payee = $1), \
                        (SELECT shown FROM payments.project_totals WHERE project = $1)) \
                    FROM (SELECT) one LEFT JOIN payments.goals g \
                        ON (g.payee = $1 OR g.project = $1) AND g.ended_at IS NULL";
        type Row = (Option<Uuid>, Option<i64>, Option<bool>);
        let kept = sqlx::query_as::<_, Row>(kept).bind(self.row);
        let (goal, amount, total_public) = kept.fetch_one(conn).await?;
        Ok((goal.zip(amount), total_public))
    }

    /// What arrived before `until` for `goal` and in all, less what went back
    /// before it. A payment counts once it is transferred to the recipient, and
    /// one that went back whole counts nothing. One to a project counts whole
    /// from the first transfer to a member or the fund, so nobody learns from
    /// the sum that the part of another still waits.
    async fn raised(
        &self,
        conn: &mut PgConnection,
        goal: Option<(Uuid, i64)>,
        until: i64,
    ) -> Result<(i64, i64), sqlx::Error> {
        let raised = "SELECT coalesce(sum(kept) FILTER (WHERE goal = $2), 0)::bigint, \
                             coalesce(sum(kept), 0)::bigint \
             FROM (SELECT s.goal, greatest(p.amount - moved.back, 0) AS kept \
                 FROM payments.payments p JOIN payments.support s ON s.payment = p.id \
                 CROSS JOIN LATERAL (SELECT bool_or(kind = 'transfer') AS arrived, \
                         sum(CASE WHEN kind IN ('refund', 'dispute') THEN amount \
                             WHEN kind = 'dispute_won' THEN -amount ELSE 0 END) AS back \
                     FROM payments.entries WHERE payment_id = p.id AND entered_at < $3) moved \
                 WHERE (p.payee = $1 OR p.project = $1) AND moved.arrived) counted";
        let raised = sqlx::query_as(raised).bind(self.row);
        let raised = raised.bind(goal.map(|(id, _)| id)).bind(until);
        raised.fetch_one(conn).await
    }

    /// What others see at `now`, or `None` if they see nothing.
    async fn shown(
        &self,
        state: &AppState,
        service: &PaymentService,
        conn: &mut PgConnection,
        now: i64,
    ) -> Result<Option<ShownRaising>, Failure> {
        let (kept, total_public) = self.kept(conn).await?;
        let words = self.words(service).read(conn, &self.id).await?;
        let words = words.filter(|words| words.shown && service.opens(SupportKind::Goals));
        let goal = kept.zip(words);
        let total_public = total_public == Some(true);
        if goal.is_none() && !total_public || !self.is_able(state, service, conn).await? {
            return Ok(None);
        }
        let midnight = now.saturating_sub(now.rem_euclid(DAY));
        let (raised, total) = self.raised(conn, kept, midnight).await?;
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

    /// What they read themselves at `now`.
    async fn own(
        &self,
        state: &AppState,
        service: &PaymentService,
        conn: &mut PgConnection,
        now: i64,
    ) -> Result<Raising, Failure> {
        let (kept, total_public) = self.kept(conn).await?;
        let words = self.words(service).read(conn, &self.id).await?;
        let (raised, total) = self.raised(conn, kept, i64::MAX).await?;
        let goal = kept.map(|(id, amount)| OwnGoal {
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
            total_public,
            shown: self.shown(state, service, conn, now).await?,
        })
    }
}

/// The handler of `projects.deleted`: ends the goal of a project, whose words
/// went with its page.
pub(crate) fn end_with_project() -> Subscription {
    let handler = |state: AppState, delivery: Delivery<ProjectDeleted>| async move {
        let project = delivery.event.page().ok_or("the event names no project")?;
        let end = "WITH total AS (DELETE FROM payments.project_totals WHERE project = $1) \
                   UPDATE payments.goals SET ended_at = $2 WHERE project = $1 AND ended_at IS NULL";
        let end = sqlx::query(end).bind(Uuid::from_bytes(*project.as_bytes()));
        let end = end.bind(delivery.occurred_at.unix_timestamp());
        let ended = end.execute(state.pool()).await.map(|_| ());
        ended.map_err(|error| loggable_database_error(&error).into())
    };
    Subscription::new("end_goal_of_project", handler)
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
