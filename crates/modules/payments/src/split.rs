//! The split of a project's money: what its owner declares, what its members
//! accept, and which of it counts for a charge. Section 4 of
//! `docs/decisions/0006-money.md`. The book divides the money by it.

use std::collections::BTreeMap;

use axum::Json;
use axum::extract::State;
use serde::{Deserialize, Serialize};
use sqlx::types::Json as Jsonb;
use sqlx::{PgConnection, Postgres, Transaction};
use utoipa::{IntoResponses, ToSchema};
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use uuid::Uuid;
use ws_core::{
    AppState, FundRecord, LimitClass, LookupError, LookupFuture, OfferedShares, PathId, Problem,
    ProjectMember, ShareOffered, SignedRequest, Standing, begin_read_as, hex, limited,
    organisation_query, parse_hex, path_id, publish,
};
use ws_protocol::AccountId;

use crate::book;
use crate::error::{Code, Failure};
use crate::onboarding::{Refusals, opened, standing};
use crate::payees::payees_of;
use crate::store::Error;
use crate::{PaymentService, Recipient, SupportKind, recipients, supporters};

/// The largest share, so that whole percents and finer ones fit.
const LARGEST: i64 = 10_000;

/// What the hub says of a path that names no project.
pub(crate) const NOT_A_PROJECT: &str = "A project id is 32 lowercase hex digits.";

/// The first key of the advisory lock of a project's split, "splt" in ASCII.
const LOCK_CLASS: i32 = 0x7370_6c74;

pub(crate) fn routes() -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        .routes(limited(LimitClass::AccountRead, routes!(read_split)))
        .routes(limited(LimitClass::PaymentSetup, routes!(set_split)))
        .routes(limited(LimitClass::PaymentSetup, routes!(accept_share)))
}

/// What the owner declares.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct SplitInput {
    /// The share of the project's own purpose, 0 to 10000. It goes to the
    /// owner, marked as the project's fund.
    fund: i64,
    /// The shares of members, each once.
    shares: Vec<ShareInput>,
    /// Whether supporters do not see the split.
    hidden: bool,
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct ShareInput {
    /// The member's account, 32 lowercase hex digits.
    member: String,
    /// Their share, 1 to 10000. They get it out of the sum of all shares.
    share: i64,
}

/// The share a member read and accepts.
#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
struct AcceptInput {
    share: i64,
    /// The sum of all shares, with the fund's.
    of: i64,
}

#[derive(Serialize, ToSchema)]
struct SplitView {
    /// The declared share of the project's fund. The fund also gets every
    /// share that is not accepted, and the cents that rounding leaves.
    fund: i64,
    /// The sum of all shares, with the fund's.
    of: i64,
    shares: Vec<ShareView>,
    /// Whether supporters do not see it.
    hidden: bool,
    /// Whether staff hold back the project's money. Then nobody gets any of it,
    /// and nobody can support the project.
    held: bool,
    /// What the owner says the fund is for and was spent on.
    fund_record: FundRecord,
    /// Whether nobody can begin to support the project before the owner says
    /// what the fund is for, since it gets a share, or one that waits to be
    /// accepted.
    purpose_missing: bool,
    /// Whether everybody reads who supports the project, of those who chose it.
    /// `null` on a hub that is not open for such lists.
    supporters_shown: Option<bool>,
}

#[derive(Serialize, ToSchema)]
struct ShareView {
    /// The member's account, 32 lowercase hex digits, or `null` for who left.
    member: Option<String>,
    share: i64,
    /// Whether the member accepted it, so that they get it.
    accepted: bool,
}

/// How a project's money is divided now, as a supporter reads it.
#[derive(Serialize, ToSchema)]
pub(crate) struct SupportSplit {
    /// The sum of all shares. It is 0 while the owner declared none, and then
    /// all of the money goes to the fund.
    of: i64,
    /// What the project's fund gets, which its owner is paid: its own share
    /// and `not_accepted`.
    fund: i64,
    /// The shares of members who did not accept them yet. Until they do, the
    /// fund gets them.
    not_accepted: i64,
    /// The shares of members who accepted them.
    shares: Vec<SupportShare>,
    /// What the owner says the fund is for and was spent on.
    fund_record: FundRecord,
}

#[derive(Serialize, ToSchema)]
struct SupportShare {
    /// The member's account, 32 lowercase hex digits, or `null` for one whom
    /// the project's page does not show either.
    member: Option<String>,
    share: i64,
}

/// What each route for a project's members can refuse.
#[derive(IntoResponses)]
#[expect(dead_code, reason = "it only describes the answers")]
pub(crate) enum NoSplit {
    /// `project_not_found`: the caller is in no such project.
    /// `organisation_not_found`: they own no organisation that the query names,
    /// on a route that takes one.
    #[response(status = 404, content_type = "application/problem+json")]
    Unknown(Problem),
    /// `payments_off`: the hub has no payment provider, or, for the split, is not
    /// open for support to projects.
    #[response(status = 503, content_type = "application/problem+json")]
    Off(Problem),
}

/// A split as the table holds it.
#[derive(Default, Deserialize)]
struct Declared {
    fund: i64,
    shares: BTreeMap<Uuid, Share>,
    hidden: bool,
}

#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
struct Share {
    share: i64,
    accepted_at: Option<i64>,
}

/// A member of a project, and the payee they are if they are one.
pub(crate) type Member = (ProjectMember, Option<Uuid>);

impl Declared {
    fn of(&self) -> i64 {
        let shares = self.shares.values();
        shares.fold(self.fund, |of, s| of.saturating_add(s.share))
    }

    /// The members in `members` who get their share: they accepted it since
    /// they belong to the project.
    fn accepted(&self, members: &[Member]) -> BTreeMap<Uuid, i64> {
        let counts = members.iter().filter_map(|(member, payee)| {
            let (payee, share) = self.shares.get_key_value(payee.as_ref()?)?;
            (share.accepted_at? >= member.since).then_some((*payee, share.share))
        });
        counts.collect()
    }

    /// Whether the fund gets more than the cents that rounding leaves: a share
    /// of its own, or one that waits to be accepted.
    fn feeds_fund(&self, members: &[Member]) -> bool {
        let accepted = self.accepted(members);
        let of = self.of();
        let rest = accepted
            .values()
            .fold(of, |rest, s| rest.saturating_sub(*s));
        of == 0 || rest > 0
    }

    async fn view(
        &self,
        conn: &mut PgConnection,
        service: &PaymentService,
        project: Uuid,
        members: &[Member],
    ) -> Result<SplitView, LookupError> {
        let accepted = self.accepted(members);
        let mut left = self.shares.clone();
        let shares = members.iter().filter_map(|(member, payee)| {
            let payee = payee.as_ref()?;
            Some(ShareView {
                member: Some(hex(member.account.as_bytes())),
                share: left.remove(payee)?.share,
                accepted: accepted.contains_key(payee),
            })
        });
        let mut shares: Vec<_> = shares.collect();
        shares.extend(left.into_values().map(|share| ShareView {
            member: None,
            share: share.share,
            accepted: false,
        }));
        let recipient = Recipient::Project(*project.as_bytes());
        let fund_record = service.projects.fund(conn, project.as_bytes()).await?;
        Ok(SplitView {
            purpose_missing: fund_record.purpose.is_empty() && self.feeds_fund(members),
            fund_record,
            fund: self.fund,
            of: self.of(),
            shares,
            hidden: self.hidden,
            held: is_held(conn, project).await?,
            supporters_shown: supporters::is_shown(conn, service, recipient).await?,
        })
    }
}

/// The split of `project` at `at`, or the newest one. A project without one
/// has no shares, so all of its money is the fund's.
async fn load(
    conn: &mut PgConnection,
    project: Uuid,
    at: Option<i64>,
) -> Result<Declared, sqlx::Error> {
    let split: Option<Jsonb<Declared>> = sqlx::query_scalar(
        "SELECT to_jsonb(s) FROM payments.splits s \
         WHERE project = $1 AND ($2 IS NULL OR since <= $2) ORDER BY version DESC LIMIT 1",
    )
    .bind(project)
    .bind(at)
    .fetch_optional(conn)
    .await?;
    Ok(split.map(|Jsonb(split)| split).unwrap_or_default())
}

/// The shares that count for a charge made at `at`, or `None` if nobody owns
/// the project, so nobody can get its fund.
pub(crate) async fn in_force(
    conn: &mut PgConnection,
    service: &PaymentService,
    project: Uuid,
    at: i64,
) -> Result<Option<book::Split>, Error> {
    let members = members(conn, service, project).await?;
    let split = load(conn, project, Some(at)).await?;
    let has_owner = members.iter().any(|(member, _)| member.owner);
    Ok(has_owner.then(|| book::Split {
        declared: split.of(),
        accepted: split.accepted(&members),
    }))
}

/// Whether `project` says what its fund is for, or the fund gets no share.
pub(crate) async fn says_enough(
    conn: &mut PgConnection,
    service: &PaymentService,
    project: [u8; 16],
) -> Result<bool, Failure> {
    if service.projects.has_fund_purpose(conn, &project).await? {
        return Ok(true);
    }
    let project = Uuid::from_bytes(project);
    let split = load(conn, project, None).await?;
    let members = members(conn, service, project).await?;
    Ok(!split.feeds_fund(&members))
}

/// The split of `project` for somebody who can support it, or `None` if its
/// owner hides it.
pub(crate) async fn for_supporters(
    state: &AppState,
    conn: &mut PgConnection,
    service: &PaymentService,
    project: Uuid,
) -> Result<Option<SupportSplit>, Failure> {
    let split = load(conn, project, None).await?;
    if split.hidden {
        return Ok(None);
    }
    let members = members(conn, service, project).await?;
    let accounts: Vec<AccountId> = members.iter().map(|(m, _)| m.account).collect();
    let mut hidden = standing(state)?.hidden(conn, &accounts).await?;
    for (member, _) in members.iter().filter(|(member, _)| member.is_organisation) {
        let owners = recipients::owners_if_open(state, conn, &member.account).await?;
        hidden.extend(owners.is_none().then_some(member.account));
    }
    let accepted = split.accepted(&members);
    let shares = members.iter().filter_map(|(member, payee)| {
        let share = *accepted.get(payee.as_ref()?)?;
        let is_shown = !hidden.contains(&member.account);
        let member = is_shown.then(|| hex(member.account.as_bytes()));
        Some(SupportShare { member, share })
    });
    let of = split.of();
    let fund = accepted
        .values()
        .fold(of, |rest, s| rest.saturating_sub(*s));
    Ok(Some(SupportSplit {
        of,
        fund,
        not_accepted: fund.saturating_sub(split.fund),
        shares: shares.collect(),
        fund_record: service.projects.fund(conn, project.as_bytes()).await?,
    }))
}

async fn members(
    conn: &mut PgConnection,
    service: &PaymentService,
    project: Uuid,
) -> Result<Vec<Member>, LookupError> {
    let members = service.projects.members(conn, project.as_bytes()).await?;
    let ids: Vec<&[u8]> = members.iter().map(|m| &m.account.as_bytes()[..]).collect();
    let rows = "SELECT account, payee FROM payments.payees WHERE account = ANY($1)";
    let rows = sqlx::query_as(rows).bind(ids).fetch_all(conn).await?;
    let payees: BTreeMap<[u8; 16], Uuid> = rows.into_iter().collect();
    let payee = |m: &ProjectMember| (*m, payees.get(m.account.as_bytes()).copied());
    Ok(members.iter().map(payee).collect())
}

/// Read a project's split.
///
/// Every member of the project sees the whole split at all times.
#[utoipa::path(
    get, path = "/projects/{id}/split", tag = "payments",
    params(
        ("id" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "An organisation the caller owns, in whose name they ask, 32 lowercase hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The split. `of` is 0 until the owner declared one.",
            body = SplitView),
        Refusals,
        NoSplit,
    ),
)]
async fn read_split(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<SplitView>, Failure> {
    let service = opened(&state, SupportKind::Projects)?;
    let project = project_id(path, &signed)?;
    let caller = recipients::reading(&state, &signed).await?;
    let mut tx = begin_read_as::<Code>(state.pool(), standing(&state)?, &caller).await?;
    let (_, members) = member(&mut tx, service, project, &caller).await?;
    let split = load(&mut tx, project, None).await?;
    let view = split.view(&mut tx, service, project, &members).await?;
    Ok(Json(view))
}

/// Declare a project's split.
///
/// It holds for money that arrives from now on. A member who accepted the same
/// part of the whole before need not accept it again, and until the others
/// accept theirs, their shares go to the project's fund. A new device cannot.
#[utoipa::path(
    put, path = "/projects/{id}/split", tag = "payments",
    request_body = SplitInput,
    params(
        ("id" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "An organisation the caller owns, in whose name they ask, 32 lowercase hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The split as it is now.", body = SplitView),
        (status = 403, description = "`not_the_owner`: only the project's owner declares it. \
            `device_too_new`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`not_a_member`: a share is for somebody else.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
        NoSplit,
    ),
)]
async fn set_split(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<SplitView>, Failure> {
    let service = opened(&state, SupportKind::Projects)?;
    let project = project_id(path, &signed)?;
    let input = serde_json::from_slice::<SplitInput>(signed.body()).ok();
    let Some((fund, shares, hidden)) = input.and_then(checked) else {
        return Err(Failure::refuse(Code::Malformed, "The body is no split."));
    };
    let accounts: Vec<AccountId> = shares.keys().copied().collect();
    let (mut tx, caller) = recipients::begin_on(&state, &signed, &accounts).await?;
    // The projects module may not have heard yet that an account is deleted.
    let standings = standing(&state)?.lock_standing(&mut tx, &accounts).await?;
    lock(&mut tx, project).await?;
    let (me, team) = member(&mut tx, service, project, &caller).await?;
    if !me.0.owner {
        return Err(Failure::refuse(Code::NotTheOwner, "The owner declares it."));
    }
    let belongs = |account: &AccountId| team.iter().any(|(member, _)| member.account == *account);
    if standings.contains(&Standing::Deleted) || !accounts.iter().all(belongs) {
        let detail = "Only a member can have a share.";
        return Err(Failure::refuse(Code::NotAMember, detail));
    }
    let before = load(&mut tx, project, None).await?;
    let of = shares
        .values()
        .fold(fund, |of, share| of.saturating_add(*share));
    let payees = payees_of(&mut tx, &accounts).await?;
    let shares = payees.iter().filter_map(|(account, payee)| {
        let share = *shares.get(account)?;
        let same = before.shares.get(payee).filter(|earlier| {
            earlier.share.saturating_mul(of) == share.saturating_mul(before.of())
        });
        let accepted_at = same.and_then(|same| same.accepted_at);
        Some((*payee, Share { share, accepted_at }))
    });
    let shares = shares.collect();
    let split = Declared {
        fund,
        shares,
        hidden,
    };
    store(&mut tx, project, &split).await?;
    let team = members(&mut tx, service, project).await?;
    tell_of_shares(&mut tx, project, &caller, (&before, &split), &team).await?;
    let view = split.view(&mut tx, service, project, &team).await?;
    tx.commit().await?;
    Ok(Json(view))
}

/// Tells each member of `team` but `caller`, who declares `now`, that a share
/// waits for their yes, unless one waited in the split `before` already.
async fn tell_of_shares(
    tx: &mut Transaction<'_, Postgres>,
    project: Uuid,
    caller: &AccountId,
    (before, now): (&Declared, &Declared),
    team: &[Member],
) -> Result<(), Failure> {
    let (earlier, accepted) = (before.accepted(team), now.accepted(team));
    let waited = |payee| before.shares.contains_key(payee) && !earlier.contains_key(payee);
    for (member, payee) in team {
        let Some(payee) = payee.as_ref().filter(|p| now.shares.contains_key(p)) else {
            continue;
        };
        if accepted.contains_key(payee) || waited(payee) || member.account == *caller {
            continue;
        }
        let offered = ShareOffered {
            project: hex(project.as_bytes()),
            account: hex(member.account.as_bytes()),
        };
        let told = publish(tx, &offered).await;
        told.map_err(|_| Failure::Internal("publishing an event failed"))?;
    }
    Ok(())
}

impl OfferedShares for PaymentService {
    fn offered_shares<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        projects: &'a [[u8; 16]],
    ) -> LookupFuture<'a, Vec<[u8; 16]>> {
        Box::pin(async move {
            // Nobody can accept a share while the hub is closed for projects.
            if !self.opens(SupportKind::Projects) {
                return Ok(Vec::new());
            }
            let ids: Vec<Uuid> = projects.iter().map(|id| Uuid::from_bytes(*id)).collect();
            let shares: Vec<(Uuid, Option<i64>)> = sqlx::query_as(
                "SELECT s.project, (s.shares -> payee::text ->> 'accepted_at')::bigint \
                 FROM payments.payees, LATERAL (SELECT DISTINCT ON (project) project, shares \
                     FROM payments.splits WHERE project = ANY($2) \
                     ORDER BY project, version DESC) s \
                 WHERE account = $1 AND s.shares ? payee::text",
            )
            .bind(&account.as_bytes()[..])
            .bind(ids)
            .fetch_all(&mut *conn)
            .await?;
            let mut waiting = Vec::new();
            for (project, accepted_at) in shares {
                let project = project.into_bytes();
                let members = self.projects.members(conn, &project).await?;
                let me = members.iter().find(|member| member.account == *account);
                // Nor can an organisation while the hub is closed for them.
                let me =
                    me.filter(|me| !me.is_organisation || self.opens(SupportKind::Organisations));
                if me.is_some_and(|me| accepted_at.is_none_or(|at| at < me.since)) {
                    waiting.push(project);
                }
            }
            Ok(waiting)
        })
    }

    fn has_share<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        project: &'a [u8; 16],
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            let project = Uuid::from_bytes(*project);
            let mut members = members(conn, self, project).await?;
            members.retain(|(member, _)| member.account == *account);
            let split = load(conn, project, None).await?;
            Ok(!split.accepted(&members).is_empty())
        })
    }
}

/// Accept the caller's share of a project's money.
///
/// It counts for money that arrives from now on. The caller names the share
/// they read, so a change by the owner in between is not accepted unread. A new
/// device cannot.
#[utoipa::path(
    post, path = "/projects/{id}/split/acceptance", tag = "payments",
    request_body = AcceptInput,
    params(
        ("id" = String, Path, description = "The project, 32 lowercase hex digits."),
        ("organisation" = Option<String>, Query, description = "An organisation the caller owns, in whose name they ask, 32 lowercase hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The split as it is now.", body = SplitView),
        (status = 403, description = "`device_too_new`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`split_changed`: the caller has another share or none, read \
            the split again. `cannot_receive`: they have to set up to receive money first.",
            body = Problem, content_type = "application/problem+json"),
        Refusals,
        NoSplit,
    ),
)]
async fn accept_share(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<SplitView>, Failure> {
    let service = opened(&state, SupportKind::Projects)?;
    let project = project_id(path, &signed)?;
    // One that is set up to pay for work receives nothing with that.
    if organisation_query::<Code>(&signed)? {
        opened(&state, SupportKind::Organisations)?;
    }
    let Ok(input) = serde_json::from_slice::<AcceptInput>(signed.body()) else {
        return Err(Failure::refuse(Code::Malformed, "The body names no share."));
    };
    let (mut tx, caller) = recipients::begin(&state, &signed).await?;
    lock(&mut tx, project).await?;
    let ((_, payee), members) = member(&mut tx, service, project, &caller).await?;
    let mut split = load(&mut tx, project, None).await?;
    let of = split.of();
    let mine = payee.and_then(|payee| split.shares.get_mut(&payee));
    let Some(mine) = mine.filter(|mine| (mine.share, of) == (input.share, input.of)) else {
        return Err(Failure::refuse(Code::SplitChanged, "Read the split again."));
    };
    let (enabled, now): (bool, i64) = sqlx::query_as(
        "SELECT state = 'enabled', extract(epoch FROM clock_timestamp())::bigint \
         FROM payments.payees WHERE account = $1",
    )
    .bind(&caller.as_bytes()[..])
    .fetch_one(&mut *tx)
    .await?;
    if !enabled {
        let detail = "Set up to receive money.";
        return Err(Failure::refuse(Code::CannotReceive, detail));
    }
    mine.accepted_at = Some(now);
    store(&mut tx, project, &split).await?;
    let view = split.view(&mut tx, service, project, &members).await?;
    tx.commit().await?;
    Ok(Json(view))
}

fn project_id(path: PathId, signed: &SignedRequest) -> Result<Uuid, Failure> {
    organisation_query::<Code>(signed)?;
    let id = path_id(path, NOT_A_PROJECT)?;
    Ok(Uuid::from_bytes(id))
}

/// What the owner declared, if each number and each member fits.
fn checked(input: SplitInput) -> Option<(i64, BTreeMap<AccountId, i64>, bool)> {
    let mut shares = BTreeMap::new();
    for ShareInput { member, share } in input.shares {
        let member = AccountId::from_bytes(parse_hex(member.as_bytes())?);
        if !(1..=LARGEST).contains(&share) || shares.insert(member, share).is_some() {
            return None;
        }
    }
    let least = i64::from(shares.is_empty());
    let fits = (least..=LARGEST).contains(&input.fund);
    fits.then_some((input.fund, shares, input.hidden))
}

/// The caller as a member of the project, and all of its members.
pub(crate) async fn member(
    conn: &mut PgConnection,
    service: &PaymentService,
    project: Uuid,
    caller: &AccountId,
) -> Result<(Member, Vec<Member>), Failure> {
    let members = members(conn, service, project).await?;
    let me = members.iter().find(|(member, _)| member.account == *caller);
    let unknown = Failure::refuse(Code::ProjectNotFound, "The caller is in no such project.");
    Ok((*me.ok_or(unknown)?, members))
}

async fn is_held(conn: &mut PgConnection, project: Uuid) -> Result<bool, sqlx::Error> {
    let held = "SELECT EXISTS (SELECT FROM payments.held_projects WHERE project = $1)";
    sqlx::query_scalar(held).bind(project).fetch_one(conn).await
}

/// Holds back the money of a project, or lets it go. The caller has [`lock`].
pub(crate) async fn hold(
    conn: &mut PgConnection,
    project: Uuid,
    held: bool,
) -> Result<(), sqlx::Error> {
    let hold = if held {
        "INSERT INTO payments.held_projects VALUES ($1) ON CONFLICT DO NOTHING"
    } else {
        "DELETE FROM payments.held_projects WHERE project = $1"
    };
    let hold = sqlx::query(hold).bind(project);
    hold.execute(conn).await.map(|_| ())
}

/// Lets one change of a project's split or of its hold happen at a time, and
/// one payment to it begin. It comes before the lock of a payee.
pub(crate) async fn lock(
    tx: &mut Transaction<'_, Postgres>,
    project: Uuid,
) -> Result<(), sqlx::Error> {
    let lock = "SELECT pg_advisory_xact_lock($1, hashtext($2::text))";
    let lock = sqlx::query(lock).bind(LOCK_CLASS).bind(project);
    lock.execute(&mut **tx).await.map(|_| ())
}

/// Adds a split, which holds from now on. A repeat adds the same again.
async fn store(
    conn: &mut PgConnection,
    project: Uuid,
    split: &Declared,
) -> Result<(), sqlx::Error> {
    sqlx::query(
        "INSERT INTO payments.splits (project, version, since, fund, shares, hidden) \
         SELECT $1, coalesce(max(version), 0) + 1, \
             extract(epoch FROM clock_timestamp())::bigint, $2, $3, $4 \
         FROM payments.splits WHERE project = $1",
    )
    .bind(project)
    .bind(split.fund)
    .bind(Jsonb(&split.shares))
    .bind(split.hidden)
    .execute(conn)
    .await
    .map(|_| ())
}
