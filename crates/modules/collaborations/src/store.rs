//! The tables of the module.
//!
//! Locks are taken in this order: the accounts (shared, by the identity
//! module), the rows of `sides` in the order of their ids, a request. Whoever
//! sends a request holds the rows of both sides, so of two at once the second
//! sees the first in every limit and in the rule of one open request between
//! two sides. Whoever answers or withdraws holds the request alone.

use serde::{Deserialize, Serialize};
use sqlx::types::Json;
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use utoipa::ToSchema;
use ws_core::{
    AccountStanding, ActingRole, AppState, BlockCheck, CollaborationChange, CollaborationChanged,
    Event, FollowGraph, Page, Position, RequestPlace, SignedRequest, Standing, ThreadPeopleChanged,
    begin_acting_on, begin_reading, begin_write, hex, one_more, public_organisations, publish,
};
use ws_protocol::AccountId;

use crate::directory;
use crate::error::{Code, Failure};
use crate::figures::{self, Chosen, RequestFigures};
use crate::{shown, thread};

/// How long a request waits for an answer.
const OPEN_DAYS: i32 = 30;
/// How long after a declined request the same sender sends no new one.
const DECLINED_DAYS: i32 = 30;
/// The same after one that the sender took back.
const WITHDRAWN_DAYS: i32 = 7;
/// How long after it was sent a request that a decision removed stands in the
/// way of a new one to the same account.
const REMOVED_DAYS: i32 = 30;
/// How many open requests an account has sent at most.
const OPEN_LIMIT: i64 = 20;
/// How many requests an account sends in 24 hours at most.
const DAILY_LIMIT: i64 = 10;
/// How long a request that led to nothing is kept after it ended.
const KEPT_DAYS: i32 = 184;
/// How many requests one transaction removes.
const REMOVE_BATCH: i64 = 500;
/// The most rows one batch of a list reads.
const MAX_BATCH: i64 = 1024;

/// Who may send an account a request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RequestsFrom {
    /// Every account.
    Everyone,
    /// Organisations that a moderator verified.
    VerifiedOrganisations,
    /// The accounts it follows.
    Following,
    /// No account.
    Nobody,
}

impl RequestsFrom {
    /// What holds for an account that chose nothing: question 1 for the owner
    /// in `docs/decisions/0011-collaborations.md`.
    pub const DEFAULT: Self = Self::VerifiedOrganisations;

    pub(crate) const fn stored(self) -> i16 {
        match self {
            Self::Everyone => 0,
            Self::VerifiedOrganisations => 1,
            Self::Following => 2,
            Self::Nobody => 3,
        }
    }

    fn read(stored: i16) -> Result<Self, Failure> {
        match stored {
            0 => Ok(Self::Everyone),
            1 => Ok(Self::VerifiedOrganisations),
            2 => Ok(Self::Following),
            3 => Ok(Self::Nobody),
            _ => Err(Failure::Internal("a setting has an unknown value")),
        }
    }
}

/// Where a request stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RequestState {
    /// It waits for an answer.
    Open,
    /// The recipient accepted it.
    Accepted,
    /// The recipient declined it.
    Declined,
    /// The sender took it back.
    Withdrawn,
    /// Nobody answered in time.
    Expired,
}

pub(crate) const ACCEPTED: i16 = 1;
const DECLINED: i16 = 2;
const WITHDRAWN: i16 = 3;

impl RequestState {
    /// The state from the stored one, where `4` is an open one that expired.
    fn read(stored: i16) -> Result<Self, Failure> {
        match stored {
            0 => Ok(Self::Open),
            ACCEPTED => Ok(Self::Accepted),
            DECLINED => Ok(Self::Declined),
            WITHDRAWN => Ok(Self::Withdrawn),
            4 => Ok(Self::Expired),
            _ => Err(Failure::Internal("a request has an unknown state")),
        }
    }
}

/// What tells which requests an account may not read.
pub(crate) type Hiding<'a> = (&'a dyn AccountStanding, &'a dyn BlockCheck);

/// What the store asks other modules.
#[derive(Clone, Copy)]
pub(crate) struct Others<'a> {
    pub(crate) standing: &'a dyn AccountStanding,
    pub(crate) blocks: &'a dyn BlockCheck,
    pub(crate) graph: &'a dyn FollowGraph,
}

impl<'a> Others<'a> {
    pub(crate) fn of(state: &'a AppState) -> Result<Self, Failure> {
        Ok(Self {
            standing: state
                .account_standing()
                .ok_or(Failure::Internal("the app has no account standing"))?,
            blocks: state
                .block_check()
                .ok_or(Failure::Internal("the app has no block check"))?,
            graph: state
                .follow_graph()
                .ok_or(Failure::Internal("the app has no follow graph"))?,
        })
    }

    fn hiding(self) -> Hiding<'a> {
        (self.standing, self.blocks)
    }
}

/// One request.
#[derive(Debug, Clone)]
pub(crate) struct Request {
    pub(crate) id: [u8; 16],
    pub(crate) sender: AccountId,
    pub(crate) recipient: AccountId,
    pub(crate) title: String,
    pub(crate) brief: String,
    /// What the sender attached. Nobody reads that of a removed request.
    pub(crate) figures: Option<RequestFigures>,
    pub(crate) state: RequestState,
    pub(crate) sent_at: OffsetDateTime,
    pub(crate) expires_at: OffsetDateTime,
    pub(crate) ended_at: Option<OffsetDateTime>,
    /// Whether both sides signed a version of the terms.
    pub(crate) agreed: bool,
    /// Whether a decision of a moderator withholds it.
    pub(crate) removed: bool,
    sender_is_organisation: bool,
    recipient_is_organisation: bool,
    /// Whether the hub deleted the account of the other side.
    pub(crate) other_gone: bool,
}

impl Request {
    /// Leaves out what its sender wrote and attached.
    fn clear(&mut self) {
        self.title.clear();
        self.brief.clear();
        self.figures = None;
    }
}

/// The columns of a [`Request`], in its order.
type Row = (
    [u8; 16],
    [u8; 16],
    [u8; 16],
    String,
    String,
    Option<Json<RequestFigures>>,
    i16,
    OffsetDateTime,
    OffsetDateTime,
    Option<OffsetDateTime>,
    bool,
    bool,
    bool,
    bool,
);

macro_rules! columns {
    () => {
        "id, sender, recipient, title, brief, figures,
         CASE WHEN state = 0 AND expires_at <= now() THEN 4::smallint ELSE state END,
         sent_at, expires_at, ended_at,
         EXISTS (SELECT 1 FROM collaborations.agreed a WHERE a.request = requests.id),
         removed_by <> '{}', sender_is_organisation, recipient_is_organisation"
    };
}

fn from_row(row: Row) -> Result<Request, Failure> {
    let (
        id,
        sender,
        recipient,
        title,
        brief,
        figures,
        state,
        sent_at,
        expires_at,
        ended_at,
        agreed,
        removed,
        sender_is_organisation,
        recipient_is_organisation,
    ) = row;
    Ok(Request {
        id,
        sender: AccountId::from_bytes(sender),
        recipient: AccountId::from_bytes(recipient),
        title,
        brief,
        figures: figures.filter(|_| !removed).map(|Json(figures)| figures),
        state: RequestState::read(state)?,
        sent_at,
        expires_at,
        ended_at,
        agreed,
        removed,
        sender_is_organisation,
        recipient_is_organisation,
        other_gone: false,
    })
}

pub(crate) fn id(account: &AccountId) -> &[u8] {
    &account.as_bytes()[..]
}

/// Who may send `account` a request, and whether it chose that itself.
async fn setting(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<(RequestsFrom, bool), Failure> {
    let chosen: Option<Option<i16>> =
        sqlx::query_scalar("SELECT requests_from FROM collaborations.sides WHERE account = $1")
            .bind(id(account))
            .fetch_optional(conn)
            .await?;
    match chosen.flatten() {
        Some(stored) => Ok((RequestsFrom::read(stored)?, true)),
        None => Ok((RequestsFrom::DEFAULT, false)),
    }
}

/// A transaction, and the account that acts in it.
type Acting = (Transaction<'static, Postgres>, AccountId);

/// Begins a reading transaction of the caller, or of the organisation the
/// request names.
pub(crate) async fn reading(state: &AppState, signed: &SignedRequest) -> Result<Acting, Failure> {
    begin_reading(state, signed, ActingRole::Admin).await
}

/// Begins a writing transaction of the caller, or of the organisation the
/// request names. The role does not end before the transaction does.
pub(crate) async fn writing(state: &AppState, signed: &SignedRequest) -> Result<Acting, Failure> {
    let caller = signed.caller().account();
    let (tx, account, _) =
        begin_acting_on::<Code>(state, signed, ActingRole::Admin, &caller).await?;
    Ok((tx, account))
}

/// The setting of whoever acts.
pub(crate) async fn read_setting(
    state: &AppState,
    signed: &SignedRequest,
) -> Result<RequestsFrom, Failure> {
    let (mut tx, caller) = reading(state, signed).await?;
    Ok(setting(&mut tx, &caller).await?.0)
}

/// Sets who may send whoever acts a request.
pub(crate) async fn set_setting(
    state: &AppState,
    signed: &SignedRequest,
    from: RequestsFrom,
) -> Result<(), Failure> {
    let (mut tx, caller) = writing(state, signed).await?;
    if from == RequestsFrom::Following && caller != signed.caller().account() {
        return Err(Failure::refuse(
            Code::Malformed,
            "An organisation follows nobody, so it takes requests from everyone, verified_organisations or nobody.",
        ));
    }
    sqlx::query(
        "INSERT INTO collaborations.sides (account, requests_from) VALUES ($1, $2)
         ON CONFLICT (account) DO UPDATE SET requests_from = excluded.requests_from",
    )
    .bind(id(&caller))
    .bind(from.stored())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Whether a request can go to an account that stands so.
const fn takes_requests(standing: Standing) -> bool {
    matches!(standing, Standing::Active | Standing::Organisation)
}

/// Whoever wants to send a request.
pub(crate) struct Sender {
    account: AccountId,
    /// Whether it is an organisation, for which the caller acts.
    is_organisation: bool,
}

impl Sender {
    /// `account`, for which the signer of the request acts.
    pub(crate) fn new(signed: &SignedRequest, account: AccountId) -> Self {
        let is_organisation = account != signed.caller().account();
        Self {
            account,
            is_organisation,
        }
    }
}

/// Those of `to` whom `sender` may send a request, in no particular order,
/// each given with its standing. This is the only place with that rule. An
/// organisation takes part while its page is public, which is while it is
/// verified and no decision withholds the page.
pub(crate) async fn may_send_among(
    conn: &mut PgConnection,
    state: &AppState,
    sender: &Sender,
    to: &[(AccountId, Standing)],
) -> Result<Vec<AccountId>, Failure> {
    let (others, from) = (Others::of(state)?, &sender.account);
    let mut asked: Vec<_> = to.iter().map(|(account, _)| *account).collect();
    asked.push(*from);
    let public = public_organisations(state, conn, &asked).await?;
    if sender.is_organisation && !public.contains(from) {
        return Ok(Vec::new());
    }
    let hidden = others.standing.hidden(conn, &asked).await?;
    let blocked = others.blocks.blocked_among(conn, from, &asked).await?;
    let followed = others.graph.followers_among(conn, from, &asked).await?;
    let chosen: Vec<([u8; 16], i16)> = sqlx::query_as(
        "SELECT account, requests_from FROM collaborations.sides
         WHERE account = ANY($1) AND requests_from IS NOT NULL",
    )
    .bind(asked.iter().map(id).collect::<Vec<_>>())
    .fetch_all(conn)
    .await?;
    let mut reached = Vec::new();
    for (account, standing) in to {
        let own = chosen.iter().find(|(of, _)| of == account.as_bytes());
        let takes = match own.map_or(Ok(RequestsFrom::DEFAULT), |(_, s)| RequestsFrom::read(*s))? {
            RequestsFrom::Everyone => true,
            RequestsFrom::Following => followed.contains(account),
            RequestsFrom::VerifiedOrganisations => sender.is_organisation,
            RequestsFrom::Nobody => false,
        };
        if takes
            && account != from
            && takes_requests(*standing)
            && (*standing != Standing::Organisation || public.contains(account))
            && !hidden.contains(account)
            && !blocked.contains(account)
        {
            reached.push(*account);
        }
    }
    Ok(reached)
}

/// Whether `sender` may send `to` a request, whose standing is `standing`.
async fn may_send(
    conn: &mut PgConnection,
    state: &AppState,
    sender: &Sender,
    to: &AccountId,
    standing: Standing,
) -> Result<bool, Failure> {
    let reached = may_send_among(conn, state, sender, &[(*to, standing)]).await?;
    Ok(!reached.is_empty())
}

/// Begins the transaction of whoever wants to send `to` a request, whose
/// standing it returns.
async fn sending(
    state: &AppState,
    signed: &SignedRequest,
    to: &AccountId,
) -> Result<(Transaction<'static, Postgres>, Sender, Standing), Failure> {
    let (tx, account, standing) =
        begin_acting_on::<Code>(state, signed, ActingRole::Admin, to).await?;
    Ok((tx, Sender::new(signed, account), standing))
}

/// Whether whoever acts may send `to` a request.
pub(crate) async fn reachable(
    state: &AppState,
    signed: &SignedRequest,
    to: &AccountId,
) -> Result<bool, Failure> {
    let (mut tx, sender, standing) = sending(state, signed, to).await?;
    may_send(&mut tx, state, &sender, to, standing).await
}

/// What a sender writes.
pub(crate) struct Draft {
    pub(crate) to: AccountId,
    pub(crate) title: String,
    pub(crate) brief: String,
    pub(crate) figures: Option<Chosen>,
    pub(crate) client_key: [u8; 16],
}

/// The request that `sender` made with `key`.
async fn made_with(
    conn: &mut PgConnection,
    sender: &AccountId,
    key: &[u8; 16],
) -> Result<Option<Request>, Failure> {
    let row: Option<Row> = sqlx::query_as(concat!(
        "SELECT ",
        columns!(),
        " FROM collaborations.requests WHERE sender = $1 AND client_key = $2"
    ))
    .bind(id(sender))
    .bind(&key[..])
    .fetch_optional(conn)
    .await?;
    row.map(from_row).transpose()
}

/// Tells `account` what the other side of `request` did, once `tx` commits.
pub(crate) async fn tell(
    tx: &mut Transaction<'_, Postgres>,
    request: &[u8; 16],
    account: &AccountId,
    change: CollaborationChange,
) -> Result<(), Failure> {
    let event = CollaborationChanged {
        request: hex(request),
        account: hex(account.as_bytes()),
        change,
    };
    announce(tx, &event).await
}

/// Publishes `event`, once `tx` commits.
pub(crate) async fn announce(
    tx: &mut Transaction<'_, Postgres>,
    event: &impl Event,
) -> Result<(), Failure> {
    published(publish(tx, event).await)
}

/// The result of publishing an event.
pub(crate) fn published<T>(result: Result<T, ws_core::Error>) -> Result<(), Failure> {
    match result {
        Ok(_) => Ok(()),
        Err(ws_core::Error::Database(err)) => Err(Failure::Database(err)),
        Err(_) => Err(Failure::Internal("an event could not be published")),
    }
}

/// Whoever acts sends a request. Returns it, and whether it is new. The limits
/// come after [`may_send`], so that they tell nothing about the account.
pub(crate) async fn send(
    state: &AppState,
    signed: &SignedRequest,
    draft: Draft,
) -> Result<(Request, bool), Failure> {
    let to = &draft.to;
    let (mut tx, sender, standing) = sending(state, signed, to).await?;
    let caller = &sender.account;
    if takes_requests(standing) {
        lock_sides(&mut tx, [caller, to]).await?;
    }
    if let Some(request) = made_with(&mut tx, caller, &draft.client_key).await? {
        return Ok((request, false));
    }
    if !may_send(&mut tx, state, &sender, to, standing).await? {
        let own = [*caller];
        if sender.is_organisation && public_organisations(state, &mut tx, &own).await?.is_empty() {
            return Err(page_not_public());
        }
        return Err(Failure::refuse(
            Code::NotReachable,
            "The caller cannot send a request to this account.",
        ));
    }
    let (asked, between, open, today): (bool, bool, i64, i64) = sqlx::query_as(
        "SELECT coalesce(bool_or(sender = $1 AND recipient = $2
                    AND ((state = $3 AND ended_at > now() - make_interval(days => $4))
                      OR (state = $5 AND ended_at > now() - make_interval(days => $6))
                      OR (removed_by <> '{}'
                          AND sent_at > now() - make_interval(days => $7)))), false),
                coalesce(bool_or(live AND (sender = $2 OR recipient = $2)), false),
                count(*) FILTER (WHERE live AND sender = $1),
                count(*) FILTER (WHERE sender = $1 AND sent_at > now() - interval '24 hours')
         FROM (SELECT *, state = 0 AND expires_at > now() AND removed_by = '{}' AS live
               FROM collaborations.requests
               WHERE sender = $1 OR (sender = $2 AND recipient = $1)) r",
    )
    .bind(id(caller))
    .bind(id(to))
    .bind(DECLINED)
    .bind(DECLINED_DAYS)
    .bind(WITHDRAWN)
    .bind(WITHDRAWN_DAYS)
    .bind(REMOVED_DAYS)
    .fetch_one(&mut *tx)
    .await?;
    if between {
        return Err(Failure::refuse(
            Code::RequestOpen,
            "A request between the two accounts is open already.",
        ));
    }
    if asked {
        return Err(Failure::refuse(
            Code::AskedRecently,
            "The account declined a request of the caller less than 30 days ago, the caller took one back less than 7 days ago, or a moderator removed one sent less than 30 days ago.",
        ));
    }
    if open >= OPEN_LIMIT {
        return Err(Failure::refuse(
            Code::OpenRequestLimitReached,
            "20 requests of the caller are open, the most there can be.",
        ));
    }
    if today >= DAILY_LIMIT {
        return Err(Failure::refuse(
            Code::DailyRequestLimitReached,
            "The caller sent 10 requests in the last 24 hours, the most there can be.",
        ));
    }
    let figures = match &draft.figures {
        Some(chosen) => Some(Json(figures::take(state, &mut tx, caller, chosen).await?)),
        None => None,
    };
    let mut new = [0u8; 16];
    getrandom::fill(&mut new).map_err(|_| Failure::Internal("the random source failed"))?;
    sqlx::query(
        "INSERT INTO collaborations.requests
             (id, sender, recipient, client_key, title, brief, expires_at,
              sender_is_organisation, recipient_is_organisation, figures)
         VALUES ($1, $2, $3, $4, $5, $6, now() + make_interval(days => $7), $8, $9, $10)",
    )
    .bind(&new[..])
    .bind(id(caller))
    .bind(id(to))
    .bind(&draft.client_key[..])
    .bind(&draft.title)
    .bind(&draft.brief)
    .bind(OPEN_DAYS)
    .bind(sender.is_organisation)
    .bind(standing == Standing::Organisation)
    .bind(figures)
    .execute(&mut *tx)
    .await?;
    let request = made_with(&mut tx, caller, &draft.client_key).await?;
    let request = request.ok_or(Failure::Internal("a stored request is missing"))?;
    tell(&mut tx, &new, to, CollaborationChange::Requested).await?;
    tx.commit().await?;
    Ok((request, true))
}

/// Locks the rows of `accounts` in `sides`, in the order of their ids, and
/// makes those that are missing.
async fn lock_sides(conn: &mut PgConnection, accounts: [&AccountId; 2]) -> Result<(), Failure> {
    let ids = accounts.map(id);
    sqlx::query(
        "INSERT INTO collaborations.sides (account)
         SELECT account FROM unnest($1::bytea[]) AS a (account) ORDER BY account
         ON CONFLICT DO NOTHING",
    )
    .bind(&ids[..])
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "SELECT 1 FROM collaborations.sides WHERE account = ANY($1) ORDER BY account FOR UPDATE",
    )
    .bind(&ids[..])
    .execute(conn)
    .await?;
    Ok(())
}

pub(crate) fn not_found() -> Failure {
    Failure::refuse(
        Code::RequestNotFound,
        "No request with this id waits for the caller.",
    )
}

pub(crate) fn page_not_public() -> Failure {
    Failure::refuse(
        Code::PageNotPublic,
        "An organisation sends requests, and owns and joins projects, while its page is public.",
    )
}

fn answered() -> Failure {
    Failure::refuse(Code::RequestAnswered, "The request was answered already.")
}

/// Whoever acts accepts or declines a request it received. A repeat converges.
pub(crate) async fn answer(
    state: &AppState,
    signed: &SignedRequest,
    request: &[u8; 16],
    accept: bool,
) -> Result<(), Failure> {
    let hiding = Others::of(state)?.hiding();
    let (mut tx, ref caller) = writing(state, signed).await?;
    let row: Option<Row> = sqlx::query_as(concat!(
        "SELECT ",
        columns!(),
        " FROM collaborations.requests WHERE id = $1 AND recipient = $2 FOR NO KEY UPDATE"
    ))
    .bind(&request[..])
    .bind(id(caller))
    .fetch_optional(&mut *tx)
    .await?;
    let found = row.map(from_row).transpose()?.into_iter().collect();
    let found = without_removed(found);
    let found = without_hidden(&mut tx, hiding, caller, List::Received, found).await?;
    let found = found.first().ok_or_else(not_found)?;
    let (wanted, stored) = if accept {
        (RequestState::Accepted, ACCEPTED)
    } else {
        (RequestState::Declined, DECLINED)
    };
    match found.state {
        RequestState::Open => {
            sqlx::query(
                "UPDATE collaborations.requests SET state = $2, ended_at = now() WHERE id = $1",
            )
            .bind(&request[..])
            .bind(stored)
            .execute(&mut *tx)
            .await?;
            if accept {
                let change = CollaborationChange::Accepted;
                tell(&mut tx, request, &found.sender, change).await?;
            }
            tx.commit().await?;
            Ok(())
        }
        RequestState::Withdrawn | RequestState::Expired => Err(not_found()),
        state if state == wanted => Ok(()),
        RequestState::Accepted | RequestState::Declined => Err(answered()),
    }
}

/// Whoever acts takes back a request it sent, and with it the figures. Succeeds
/// when there is none to take back, also for one that expired or is somebody
/// else's.
pub(crate) async fn withdraw(
    state: &AppState,
    signed: &SignedRequest,
    request: &[u8; 16],
) -> Result<(), Failure> {
    let (mut tx, ref caller) = writing(state, signed).await?;
    let state: Option<i16> = sqlx::query_scalar(
        "SELECT state FROM collaborations.requests WHERE id = $1 AND sender = $2 FOR NO KEY UPDATE",
    )
    .bind(&request[..])
    .bind(id(caller))
    .fetch_optional(&mut *tx)
    .await?;
    if matches!(state, Some(ACCEPTED | DECLINED)) {
        return Err(answered());
    }
    sqlx::query(
        "UPDATE collaborations.requests SET state = $3, ended_at = now(), figures = NULL
         WHERE id = $1 AND sender = $2 AND state = 0 AND expires_at > now()",
    )
    .bind(&request[..])
    .bind(id(caller))
    .bind(WITHDRAWN)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Which of the lists of an account.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum List {
    /// The requests it sent.
    Sent,
    /// The requests it received.
    Received,
    /// Those it received that it can answer no more, as [`batch`] says.
    Ended,
}

impl List {
    /// The cursor prefix of the list.
    pub(crate) const fn cursor(self) -> char {
        match self {
            Self::Sent => 's',
            Self::Received => 'r',
            Self::Ended => 'e',
        }
    }

    /// The other side of `request` for the account whose list this is.
    pub(crate) const fn other(self, request: &Request) -> AccountId {
        match self {
            Self::Sent => request.recipient,
            Self::Received | Self::Ended => request.sender,
        }
    }

    /// Whether [`other`](Self::other) is an organisation.
    pub(crate) const fn other_is_organisation(self, request: &Request) -> bool {
        match self {
            Self::Sent => request.recipient_is_organisation,
            Self::Received | Self::Ended => request.sender_is_organisation,
        }
    }
}

/// `requests` without the open ones that a decision withholds, and without the
/// words of the answered ones.
fn without_removed(requests: Vec<Request>) -> Vec<Request> {
    let mut shown = Vec::new();
    for mut request in requests {
        if request.removed {
            if !matches!(
                request.state,
                RequestState::Accepted | RequestState::Declined
            ) {
                continue;
            }
            request.clear();
        }
        shown.push(request);
    }
    shown
}

/// `requests` of the `list` of `account` without those it may not read. A block
/// and a closed account hide only a received one that is open: an answered one
/// ends in no other way, so its absence would tell of the block. The list of
/// the ended ones then holds it, where it looks like one that was taken back.
/// Of a side that the hub deleted, the other keeps what both signed terms for,
/// without the words and the figures of that side.
async fn without_hidden(
    conn: &mut PgConnection,
    (standing, blocks): Hiding<'_>,
    account: &AccountId,
    list: List,
    requests: Vec<Request>,
) -> Result<Vec<Request>, Failure> {
    let sides: Vec<AccountId> = requests.iter().map(|r| list.other(r)).collect();
    let gone = standing.deleted(conn, &sides).await?;
    let mut hidden = Vec::new();
    if list != List::Sent {
        hidden.extend(standing.hidden(conn, &sides).await?);
        hidden.extend(blocks.blocked_among(conn, account, &sides).await?);
    }
    let mut shown = Vec::new();
    for mut request in requests {
        let other = list.other(&request);
        request.other_gone = gone.contains(&other);
        if request.other_gone && list != List::Sent {
            request.clear();
        }
        let is_hidden = request.state == RequestState::Open && hidden.contains(&other);
        let is_listed = match list {
            List::Sent | List::Received => !is_hidden,
            List::Ended => is_hidden || request.state != RequestState::Open,
        };
        if is_listed && (request.agreed || !request.other_gone) {
            shown.push(request);
        }
    }
    Ok(shown)
}

/// What `account` is to each of the requests `ids`.
pub(crate) async fn places(
    conn: &mut PgConnection,
    hiding: Hiding<'_>,
    account: &AccountId,
    ids: &[[u8; 16]],
) -> Result<Vec<([u8; 16], RequestPlace)>, Failure> {
    let ids: Vec<&[u8]> = ids.iter().map(|id| &id[..]).collect();
    let rows: Vec<Row> = sqlx::query_as(concat!(
        "SELECT ",
        columns!(),
        " FROM collaborations.requests
         WHERE id = ANY($1) AND (sender = $2 OR recipient = $2)"
    ))
    .bind(&ids)
    .bind(id(account))
    .fetch_all(&mut *conn)
    .await?;
    let requests = rows.into_iter().map(from_row);
    let requests = without_removed(requests.collect::<Result<Vec<_>, _>>()?);
    let (sent, received): (Vec<_>, Vec<_>) =
        requests.into_iter().partition(|r| r.sender == *account);
    let mut places = Vec::new();
    for (list, requests) in [(List::Sent, sent), (List::Received, received)] {
        for request in without_hidden(conn, hiding, account, list, requests).await? {
            let place = match request.state {
                RequestState::Accepted => RequestPlace::Side,
                RequestState::Open if list == List::Received => RequestPlace::Asked,
                RequestState::Open
                | RequestState::Declined
                | RequestState::Withdrawn
                | RequestState::Expired => continue,
            };
            places.push((request.id, place));
        }
    }
    Ok(places)
}

/// Up to `batch` requests of `account` after the position `after`, newest
/// first, without those it may not read, and where to read on, or `None` at
/// the end. With `all`, every one it sent, with its own words also after a
/// decision removed them. Without, those that were withdrawn or expired are
/// left out, unless this is the list of them.
///
/// That one holds for 60 days from its sending what was taken back, expired, or
/// is open and hidden, for example behind a block. The reader must not learn
/// which of these it was, so the time it is listed does not count from its end.
pub(crate) async fn batch(
    conn: &mut PgConnection,
    hiding: Hiding<'_>,
    account: &AccountId,
    list: List,
    after: Option<Position>,
    batch: i64,
    all: bool,
) -> Result<(Vec<Request>, Option<Position>), Failure> {
    macro_rules! select {
        ($which:literal) => {
            sqlx::query_as(concat!(
                "SELECT ",
                columns!(),
                " FROM collaborations.requests WHERE ",
                $which,
                " AND (sent_at, id) < (coalesce($2, 'infinity'), coalesce($3, ''::bytea))
                 ORDER BY sent_at DESC, id DESC
                 LIMIT $4"
            ))
        };
    }
    let query = match list {
        List::Sent => select!(
            "sender = $1
             AND ($5 OR state IN (1, 2) OR (state = 0 AND expires_at > now()))"
        ),
        List::Received => select!(
            "recipient = $1
             AND ($5 OR state IN (1, 2) OR (state = 0 AND expires_at > now()))"
        ),
        List::Ended => select!(
            "recipient = $1
             AND ($5 OR state IN (0, 3)) AND sent_at > now() - interval '60 days'"
        ),
    };
    let rows: Vec<Row> = query
        .bind(id(account))
        .bind(after.map(|(at, _)| at))
        .bind(after.map(|(_, key)| key))
        .bind(batch)
        .bind(all)
        .fetch_all(&mut *conn)
        .await?;
    let full = i64::try_from(rows.len()).unwrap_or(i64::MAX) >= batch;
    let requests = rows.into_iter().map(from_row);
    let requests = requests.collect::<Result<Vec<_>, _>>()?;
    let next = requests.last().filter(|_| full).map(|r| (r.sent_at, r.id));
    let requests = if all {
        requests
    } else {
        without_removed(requests)
    };
    let shown = without_hidden(conn, hiding, account, list, requests).await?;
    Ok((shown, next))
}

/// One page of the `list` of whoever acts, newest first. Reads on until it holds
/// one request more than the page, or the rows end, so neither the length of
/// a page nor its cursor tells that a request was left out.
pub(crate) async fn page(
    state: &AppState,
    signed: &SignedRequest,
    list: List,
    mut after: Option<Position>,
    limit: usize,
) -> Result<Page<Request>, Failure> {
    let hiding = Others::of(state)?.hiding();
    let (mut tx, ref caller) = reading(state, signed).await?;
    let mut size = one_more(limit);
    let mut shown = Vec::new();
    loop {
        let (requests, next) = batch(&mut tx, hiding, caller, list, after, size, false).await?;
        shown.extend(requests);
        if shown.len() > limit || next.is_none() {
            break;
        }
        after = next;
        size = size.saturating_mul(2).min(MAX_BATCH);
    }
    Ok(Page::new(shown, limit, list.cursor(), |request| {
        (request.sent_at, request.id)
    }))
}

/// What the export says of the setting of `account`: nothing unless it chose.
pub(crate) async fn chosen(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<RequestsFrom>, Failure> {
    let (from, chosen) = setting(conn, account).await?;
    Ok(chosen.then_some(from))
}

/// Removes what the tables hold of a deleted account, in batches. What both
/// sides signed stays for the other one until its account goes too: the
/// versions with both signatures, without the words of the account beside them.
/// Whoever paid for what the account had live hears that it is gone.
pub(crate) async fn erase(state: &AppState, account: &AccountId) -> Result<(), Failure> {
    let pool = state.pool();
    let standing = state
        .account_standing()
        .ok_or(Failure::Internal("the app has no account standing"))?;
    let mut after = Vec::new();
    loop {
        let mut tx = begin_write(pool).await?;
        let rows: Vec<([u8; 16], [u8; 16], bool, bool)> = sqlx::query_as(
            "SELECT id, CASE WHEN sender = $1 THEN recipient ELSE sender END,
                    EXISTS (SELECT 1 FROM collaborations.agreed a WHERE a.request = requests.id),
                    state = $4
             FROM collaborations.requests
             WHERE (sender = $1 OR recipient = $1) AND id > $2
             ORDER BY id LIMIT $3 FOR UPDATE",
        )
        .bind(id(account))
        .bind(&after)
        .bind(REMOVE_BATCH)
        .bind(ACCEPTED)
        .fetch_all(&mut *tx)
        .await?;
        let Some((last, ..)) = rows.last() else {
            break;
        };
        after = last.to_vec();
        let others: Vec<_> = rows.iter().map(|r| AccountId::from_bytes(r.1)).collect();
        let gone = standing.deleted(&mut tx, &others).await?;
        let (kept, ended): (Vec<_>, Vec<_>) = rows.iter().partition(|(_, other, agreed, _)| {
            *agreed && !gone.contains(&AccountId::from_bytes(*other))
        });
        let ids =
            |rows: Vec<&([u8; 16], _, _, _)>| rows.iter().map(|r| r.0.to_vec()).collect::<Vec<_>>();
        let kept = ids(kept);
        // In the order in which the end of stories locks them, so that neither
        // waits for the other in a cycle.
        sqlx::query(
            "SELECT 1 FROM collaborations.drafts WHERE request = ANY($1)
             ORDER BY content_id FOR UPDATE",
        )
        .bind(ids(rows.iter().collect()))
        .execute(&mut *tx)
        .await?;
        sqlx::query("DELETE FROM collaborations.requests WHERE id = ANY($1)")
            .bind(ids(ended))
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "UPDATE collaborations.requests SET title = '', brief = '', figures = NULL
             WHERE id = ANY($1) AND sender = $2",
        )
        .bind(&kept)
        .bind(id(account))
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "DELETE FROM collaborations.terms WHERE request = ANY($1)
             AND NOT EXISTS (SELECT 1 FROM collaborations.agreed a
                             WHERE a.request = terms.request AND a.number = terms.number)",
        )
        .bind(&kept)
        .execute(&mut *tx)
        .await?;
        let drafts: Vec<shown::Erased> = sqlx::query_as(
            "DELETE FROM collaborations.drafts d USING collaborations.requests r
             WHERE r.id = d.request AND r.id = ANY($1)
               AND d.side = CASE WHEN r.sender = $2 THEN 1 ELSE 2 END
             RETURNING d.request, d.part, d.nth, d.kind,
                 CASE WHEN d.is_watched AND d.gone_at IS NULL THEN d.live_at END",
        )
        .bind(&kept)
        .bind(id(account))
        .fetch_all(&mut *tx)
        .await?;
        shown::tell_of_erased(state, &mut tx, drafts).await?;
        // Those that are left are of the other side, with the notes of this one.
        sqlx::query("UPDATE collaborations.drafts SET note = NULL WHERE request = ANY($1)")
            .bind(&kept)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "UPDATE collaborations.objections o
             SET text = CASE WHEN o.side <> own.side THEN o.text END,
                 statement = CASE WHEN o.side = own.side THEN o.statement END
             FROM (SELECT id, CASE WHEN sender = $2 THEN 1 ELSE 2 END AS side
                   FROM collaborations.requests WHERE id = ANY($1)) own
             WHERE own.id = o.request",
        )
        .bind(&kept)
        .bind(id(account))
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE collaborations.terms t SET note = '' FROM collaborations.requests r
             WHERE r.id = t.request AND r.id = ANY($1)
               AND t.side = CASE WHEN r.sender = $2 THEN 1 ELSE 2 END",
        )
        .bind(&kept)
        .bind(id(account))
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "DELETE FROM collaborations.thread_people p USING collaborations.requests r
             WHERE r.id = p.request AND r.id = ANY($1)
               AND p.side = CASE WHEN r.sender = $2 THEN 1 ELSE 2 END",
        )
        .bind(&kept)
        .bind(id(account))
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "DELETE FROM collaborations.partnership_posts WHERE request = ANY($1) AND author = $2",
        )
        .bind(&kept)
        .bind(id(account))
        .execute(&mut *tx)
        .await?;
        for (request, ..) in rows.iter().filter(|(.., accepted)| *accepted) {
            let request = hex(request);
            announce(&mut tx, &ThreadPeopleChanged { request }).await?;
        }
        tx.commit().await?;
    }
    thread::forget(pool, account).await?;
    sqlx::query(
        "UPDATE collaborations.drafts SET mention = NULL WHERE substr(mention, 1, 16) = $1",
    )
    .bind(id(account))
    .execute(pool)
    .await?;
    for forget in [
        "DELETE FROM collaborations.partnership_pages WHERE account = $1",
        "DELETE FROM collaborations.sides WHERE account = $1",
    ] {
        let forget = sqlx::query(forget).bind(id(account));
        forget.execute(pool).await?;
    }
    directory::remove(&mut *pool.acquire().await?, account).await
}

/// Removes the requests that led to nothing and ended long enough ago, in
/// batches.
pub(crate) async fn remove_old(pool: &PgPool) -> Result<(), sqlx::Error> {
    loop {
        let gone = sqlx::query(
            "DELETE FROM collaborations.requests WHERE id IN (
                 SELECT id FROM collaborations.requests
                 WHERE state <> $1
                   AND coalesce(ended_at, expires_at) < now() - make_interval(days => $2)
                 ORDER BY id LIMIT $3 FOR UPDATE)",
        )
        .bind(ACCEPTED)
        .bind(KEPT_DAYS)
        .bind(REMOVE_BATCH)
        .execute(pool)
        .await?;
        if gone.rows_affected() == 0 {
            return Ok(());
        }
    }
}
