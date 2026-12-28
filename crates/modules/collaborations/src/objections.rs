//! When the side that paid for a part objects to it: what both sides write, and
//! what staff decide about the money. Section 8 of
//! `docs/decisions/0011-collaborations.md`.
//!
//! An objection goes by its request and the key of the part in the payments
//! module. That module knows who paid, for how long somebody can object, and when
//! the money goes back without a decision.

use std::collections::HashMap;

use sqlx::{PgConnection, Postgres, Transaction};
use ws_core::{
    AppState, CollaborationChange, PaidMonth, PartStage, SignedRequest, StaffAction, StaffCaller,
    StaffLog, StaffLogEntry, StaffResource, begin_write,
};
use ws_protocol::terms::Side;
use ws_protocol::{AccountId, ContentId};

use crate::answers::Answer;
use crate::drafts::{DAY, Draft, PartKey, drafts_of, keys, stamp};
use crate::error::{Code, Failure};
use crate::partnership::{self, Counted};
use crate::prices;
use crate::store::{Others, tell};
use crate::submitted::Submitted;
use crate::terms::{Version, account_of, acting_side, held, read_side, sides, stored, versions};

/// For how many seconds the other side can answer an objection. Then staff
/// decide without its answer.
const ANSWER_FOR: i64 = 7 * 86_400;
/// How long ago the charge of a part is at most whose money still waits.
pub(crate) const WAITS_FOR: u64 = 90 * DAY;
/// How many objections staff read at once.
const LISTED: usize = 100;

/// What staff decided about the money.
#[derive(Clone)]
pub(crate) struct Decision {
    /// Whether it goes back to the side that paid.
    pub(crate) returned: bool,
    pub(crate) reason: String,
    pub(crate) at: i64,
}

/// An objection to a part.
pub(crate) struct Objection {
    pub(crate) id: [u8; 16],
    pub(crate) request: [u8; 16],
    /// The key of the part in the payments module.
    pub(crate) part: [u8; 32],
    /// The side that paid.
    pub(crate) by: Side,
    /// `None` once its writer is deleted, as `statement`.
    pub(crate) text: Option<String>,
    pub(crate) objected_at: i64,
    pub(crate) statement: Option<String>,
    pub(crate) stated_at: Option<i64>,
    pub(crate) decision: Option<Decision>,
}

/// The columns of an [`Objection`].
type Row = (
    [u8; 16],
    [u8; 16],
    [u8; 32],
    i16,
    Option<String>,
    i64,
    Option<String>,
    Option<i64>,
    Option<bool>,
    Option<String>,
    Option<i64>,
);

macro_rules! select {
    ($rest:literal) => {
        concat!(
            "SELECT id, request, part, side, text, objected_at, statement, stated_at,
                    returned, reason, decided_at
             FROM collaborations.objections ",
            $rest
        )
    };
}

impl Objection {
    fn from_row(row: Row) -> Result<Self, Failure> {
        let (id, request, part, side, text, objected_at, statement, stated_at, returned, why, at) =
            row;
        let decision = returned.zip(why).zip(at);
        Ok(Self {
            id,
            request,
            part,
            by: read_side(side)?,
            text,
            objected_at,
            statement,
            stated_at,
            decision: decision.map(|((returned, reason), at)| Decision {
                returned,
                reason,
                at,
            }),
        })
    }

    /// Until when the other side can answer.
    pub(crate) const fn answer_by(&self) -> i64 {
        self.objected_at.saturating_add(ANSWER_FOR)
    }

    /// Whether staff can decide at `now`: the other side has written, or its time
    /// is over.
    pub(crate) const fn is_ready(&self, now: i64) -> bool {
        self.stated_at.is_some() || now > self.answer_by()
    }

    /// The same without what the other side of `side` wrote.
    pub(crate) fn without_other(self, side: Side) -> Self {
        let own = self.by == side;
        Self {
            text: self.text.filter(|_| own),
            statement: self.statement.filter(|_| !own),
            ..self
        }
    }
}

/// The objections to parts and months of `request`, by the key of the part.
pub(crate) async fn of(
    conn: &mut PgConnection,
    request: &[u8; 16],
) -> Result<HashMap<[u8; 32], Objection>, Failure> {
    let rows: Vec<Row> = sqlx::query_as(select!("WHERE request = $1"))
        .bind(&request[..])
        .fetch_all(conn)
        .await?;
    let read = |row| Objection::from_row(row).map(|objection| (objection.part, objection));
    rows.into_iter().map(read).collect()
}

fn cannot(detail: &'static str) -> Failure {
    Failure::refuse(Code::CannotObject, detail)
}

fn closed() -> Failure {
    Failure::refuse(
        Code::ObjectionClosed,
        "It is answered or decided already, or its time is over. Read it again.",
    )
}

fn not_found() -> Failure {
    Failure::refuse(Code::ObjectionNotFound, "There is no such objection.")
}

/// Tells those of `accounts` that the hub did not delete.
async fn tell_all(
    state: &AppState,
    tx: &mut Transaction<'_, Postgres>,
    request: &[u8; 16],
    accounts: &[AccountId],
    change: CollaborationChange,
) -> Result<(), Failure> {
    let gone = Others::of(state)?.standing.deleted(tx, accounts).await?;
    for account in accounts.iter().filter(|account| !gone.contains(account)) {
        tell(tx, request, account, change).await?;
    }
    Ok(())
}

/// The side that paid for the part `part` objects to it with `text`: to one that
/// is live, or to a draft for which it can ask for no more changes. The money
/// waits for staff then. It asks neither for a block nor for the standing of the
/// other side. A repeat changes nothing.
pub(crate) async fn object(
    state: &AppState,
    signed: &SignedRequest,
    request: &[u8; 16],
    part: &[u8; 32],
    text: &str,
) -> Result<(), Failure> {
    let mut tx = begin_write(state.pool()).await?;
    let ((me, side), other, _) = acting_side(state, &mut tx, signed, request).await?;
    if let Some(earlier) = of(&mut tx, request).await?.remove(part) {
        let same = earlier.by == side && earlier.text.as_deref() == Some(text);
        return if same { Ok(()) } else { Err(closed()) };
    }
    let paid = prices::paid(state, &mut tx, request).await?;
    let paid = paid.get(part).filter(|paid| paid.payer == Some(me));
    let paid = paid.ok_or_else(|| cannot("The caller did not pay for such a part."))?;
    let directory = state
        .key_directory()
        .ok_or(Failure::Internal("the app has no key directory"))?;
    let now = directory.peek_hub_clock(&mut tx).await?;
    let at = stamp(now)?;
    let live = prices::live_parts(&mut tx, request).await?;
    let live = live.get(part).copied();
    if paid.stage == PartStage::Waits && live.is_none() {
        refuse_draft(&mut tx, request, part, at).await?;
    }
    let until = prices::object_until(paid, live);
    let is_late = until.is_some_and(|until| at >= until);
    let money = prices::money(state)?;
    let to = PartStage::Objected;
    if is_late || !money.move_to(&mut tx, request, part, to, None).await? {
        return Err(cannot("The time to object is over, or the money is gone."));
    }
    let mut id = [0u8; 16];
    getrandom::fill(&mut id).map_err(|_| Failure::Internal("the random source failed"))?;
    sqlx::query(
        "INSERT INTO collaborations.objections (id, request, part, side, text, objected_at)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(&id[..])
    .bind(&request[..])
    .bind(&part[..])
    .bind(i16::from(side.code()))
    .bind(text)
    .bind(stamp(now)?)
    .execute(&mut *tx)
    .await?;
    directory.hub_clock_at_least(&mut tx, now).await?;
    let change = CollaborationChange::PartObjected;
    tell_all(state, &mut tx, request, &[other], change).await?;
    tx.commit().await?;
    Ok(())
}

/// Ends the draft of the part `part` that waits for the side that objects,
/// unless that side can still ask for changes.
async fn refuse_draft(
    conn: &mut PgConnection,
    request: &[u8; 16],
    part: &[u8; 32],
    now: i64,
) -> Result<(), Failure> {
    let nothing = || cannot("Nothing is live, and no draft waits for the caller.");
    let waiting: Vec<([u8; 32], i16, Vec<u8>, i64)> = sqlx::query_as(
        "SELECT part, nth, content_id,
                (SELECT count(*) FROM collaborations.drafts e
                 WHERE (e.request, e.part, e.nth) = (d.request, d.part, d.nth) AND e.answer = $2)
         FROM collaborations.drafts d
         WHERE request = $1 AND answer IS NULL AND envelope IS NOT NULL",
    )
    .bind(&request[..])
    .bind(Answer::Changes as i16)
    .fetch_all(&mut *conn)
    .await?;
    let mut waiting = waiting.into_iter();
    let draft = waiting.find(|(words, nth, ..)| {
        let key = PartKey {
            words: *words,
            nth: *nth,
        };
        key.of_money() == *part
    });
    let (.., draft, rounds) = draft.ok_or_else(nothing)?;
    let (_, terms) = held(conn, request).await?.ok_or_else(nothing)?;
    if rounds < i64::from(terms.fields().change_rounds) {
        return Err(cannot("The caller can still ask for changes."));
    }
    sqlx::query(
        "UPDATE collaborations.drafts SET answer = $2, answered_at = $3 WHERE content_id = $1",
    )
    .bind(draft)
    .bind(Answer::Objected as i16)
    .bind(now)
    .execute(conn)
    .await?;
    Ok(())
}

/// Whether the money of `objection` still waits for a decision, and until when.
pub(crate) async fn waits(
    state: &AppState,
    conn: &mut PgConnection,
    objection: &Objection,
) -> Result<Option<i64>, Failure> {
    let paid = prices::paid(state, conn, &objection.request).await?;
    let paid = paid.get(&objection.part);
    let paid = paid.filter(|paid| paid.stage == PartStage::Objected);
    Ok(paid.and_then(|paid| paid.until))
}

/// The side that delivered the part `part` answers the objection with `text`,
/// once. A repeat changes nothing.
pub(crate) async fn answer(
    state: &AppState,
    signed: &SignedRequest,
    request: &[u8; 16],
    part: &[u8; 32],
    text: &str,
) -> Result<(), Failure> {
    let mut tx = begin_write(state.pool()).await?;
    let ((_, side), ..) = acting_side(state, &mut tx, signed, request).await?;
    let objection = of(&mut tx, request).await?.remove(part);
    let objection = objection.filter(|objection| objection.by != side);
    let objection = objection.ok_or_else(not_found)?;
    if objection.stated_at.is_some() {
        let same = objection.statement.as_deref() == Some(text);
        return if same { Ok(()) } else { Err(closed()) };
    }
    let directory = state
        .key_directory()
        .ok_or(Failure::Internal("the app has no key directory"))?;
    let now = directory.peek_hub_clock(&mut tx).await?;
    if objection.is_ready(stamp(now)?) || waits(state, &mut tx, &objection).await?.is_none() {
        return Err(closed());
    }
    sqlx::query(
        "UPDATE collaborations.objections SET statement = $2, stated_at = $3 WHERE id = $1",
    )
    .bind(&objection.id[..])
    .bind(text)
    .bind(stamp(now)?)
    .execute(&mut *tx)
    .await?;
    directory.hub_clock_at_least(&mut tx, now).await?;
    tx.commit().await?;
    Ok(())
}

/// The objections about which staff can or soon can decide, the oldest first,
/// each with the time when its money goes back without a decision.
pub(crate) async fn undecided(state: &AppState) -> Result<Vec<(Objection, i64)>, Failure> {
    let conn = &mut *state.pool().acquire().await?;
    let directory = state
        .key_directory()
        .ok_or(Failure::Internal("the app has no key directory"))?;
    let now = directory.peek_hub_clock(conn).await?.as_secs();
    let since = i64::try_from(now.saturating_sub(WAITS_FOR)).unwrap_or(i64::MAX);
    let rows: Vec<Row> = sqlx::query_as(select!(
        "WHERE decided_at IS NULL AND objected_at > $1 ORDER BY objected_at, id"
    ))
    .bind(since)
    .fetch_all(&mut *conn)
    .await?;
    let mut open = Vec::new();
    for row in rows {
        let objection = Objection::from_row(row)?;
        if let Some(until) = waits(state, conn, &objection).await? {
            open.push((objection, until));
        }
        if open.len() == LISTED {
            break;
        }
    }
    Ok(open)
}

/// The objection with the id `id`.
async fn with_id(conn: &mut PgConnection, id: &[u8; 16]) -> Result<Objection, Failure> {
    let row: Option<Row> = sqlx::query_as(select!("WHERE id = $1"))
        .bind(&id[..])
        .fetch_optional(conn)
        .await?;
    Objection::from_row(row.ok_or_else(not_found)?)
}

/// What staff read to decide about an objection.
pub(crate) struct Case {
    pub(crate) objection: Objection,
    /// Until when they can decide, while the money waits for them.
    pub(crate) decide_by: Option<i64>,
    /// Whether they can decide now.
    pub(crate) is_ready: bool,
    /// The sender of the request, then who was asked. `None` for one that the hub
    /// deleted.
    pub(crate) sides: [Option<AccountId>; 2],
    /// The terms that hold.
    pub(crate) terms: Option<Version>,
    /// The place of the part in them.
    pub(crate) index: Option<usize>,
    /// The month of the partnership that it is, with what counts for it.
    pub(crate) month: Option<(PaidMonth, Vec<Counted>)>,
    /// Its last day if the bank of whoever paid moved it, also once it is over.
    pub(crate) last_day: Option<u32>,
    /// The drafts of the part, the newest first, each with what was signed if the
    /// hub holds it.
    pub(crate) drafts: Vec<(Draft, Option<Submitted>)>,
}

fn staff_log(state: &AppState) -> Result<&dyn StaffLog, Failure> {
    let log = state.staff_log();
    log.ok_or(Failure::Internal("the app has no staff log"))
}

/// The objection `id` with what both sides signed and showed, for `caller`, whose
/// read the staff log has once this answers.
pub(crate) async fn read(
    state: &AppState,
    caller: StaffCaller,
    id: &[u8; 16],
) -> Result<Case, Failure> {
    let standing = Others::of(state)?.standing;
    let directory = state
        .key_directory()
        .ok_or(Failure::Internal("the app has no key directory"))?;
    let mut tx = begin_write(state.pool()).await?;
    let objection = with_id(&mut tx, id).await?;
    let request = &objection.request;
    let missing = Failure::Internal("an objection has no request");
    let (accounts, ..) = sides(&mut tx, request).await?.ok_or(missing)?;
    let payer = account_of(&accounts, objection.by);
    let signed = versions(&mut tx, standing, &payer, request, false).await?;
    let holds = signed.holds;
    let mut signed = signed.versions.into_iter();
    let terms = signed.find(|version| holds == Some(version.number));
    let of_part = |key: &PartKey| key.of_money() == objection.part;
    let now = directory.peek_hub_clock(&mut tx).await?;
    let (mut index, mut last_day) = (None, None);
    if let Some(version) = &terms {
        let terms = stored(&version.terms)?;
        index = keys(&terms).iter().position(of_part);
        let part = index.and_then(|index| terms.fields().parts.get(index));
        let paid = prices::paid(state, &mut tx, request).await?;
        let paid = paid.get(&objection.part);
        last_day = part.and_then(|part| prices::moved_day(part, paid, now));
    }
    let month = match index {
        Some(_) => None,
        None => partnership::month(state, &mut tx, request, &objection.part).await?,
    };
    let envelopes: Vec<(i16, Vec<u8>)> = sqlx::query_as(
        "SELECT kind, envelope FROM collaborations.drafts
         WHERE request = $1 AND envelope IS NOT NULL",
    )
    .bind(&request[..])
    .fetch_all(&mut *tx)
    .await?;
    let mut shown = HashMap::<ContentId, Submitted>::new();
    for (kind, envelope) in envelopes {
        let content = Submitted::stored(kind, &envelope, None)?;
        shown.insert(content.id(), content);
    }
    let drafts = drafts_of(&mut tx, request, None).await?;
    let drafts = drafts.into_iter().find(|(key, _)| of_part(key));
    let drafts = drafts.map(|(_, drafts)| drafts).unwrap_or_default();
    let drafts = drafts.into_iter().map(|draft| {
        let content = shown.remove(&draft.id);
        (draft, content)
    });
    let drafts = drafts.collect();
    let gone = standing.deleted(&mut tx, &accounts).await?;
    let decide_by = match &objection.decision {
        Some(_) => None,
        None => waits(state, &mut tx, &objection).await?,
    };
    let entry = StaffLogEntry {
        action: StaffAction::ObjectionRead,
        resource: StaffResource::Objection(*id),
    };
    staff_log(state)?.append(&mut tx, caller, entry).await?;
    tx.commit().await?;
    Ok(Case {
        decide_by,
        is_ready: decide_by.is_some() && objection.is_ready(stamp(now)?),
        sides: accounts.map(|account| Some(account).filter(|account| !gone.contains(account))),
        terms,
        index,
        last_day,
        month,
        drafts,
        objection,
    })
}

/// Staff decide about the objection `id`: with `returned` the money goes back to
/// the side that paid, otherwise it goes to the other one. The entry in the staff
/// log commits with it, before anybody asks the provider. A repeat of the same
/// member changes nothing.
pub(crate) async fn decide(
    state: &AppState,
    caller: StaffCaller,
    id: &[u8; 16],
    returned: bool,
    reason: &str,
) -> Result<(), Failure> {
    let directory = state
        .key_directory()
        .ok_or(Failure::Internal("the app has no key directory"))?;
    let mut tx = begin_write(state.pool()).await?;
    let request = with_id(&mut tx, id).await?.request;
    sqlx::query("SELECT 1 FROM collaborations.requests WHERE id = $1 FOR NO KEY UPDATE")
        .bind(&request[..])
        .execute(&mut *tx)
        .await?;
    // Again, under the lock.
    let objection = with_id(&mut tx, id).await?;
    let staff = caller.staff();
    if let Some(earlier) = &objection.decision {
        let by: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT staff FROM collaborations.objections WHERE id = $1")
                .bind(&id[..])
                .fetch_one(&mut *tx)
                .await?;
        let same = by.as_deref() == Some(&staff.as_bytes()[..])
            && (earlier.returned, earlier.reason.as_str()) == (returned, reason);
        return if same { Ok(()) } else { Err(closed()) };
    }
    let now = directory.peek_hub_clock(&mut tx).await?;
    if waits(state, &mut tx, &objection).await?.is_none() {
        return Err(closed());
    }
    if !objection.is_ready(stamp(now)?) {
        return Err(Failure::refuse(
            Code::ObjectionWaits,
            "The other side can still write what it says to this.",
        ));
    }
    let to = if returned {
        PartStage::Back
    } else {
        PartStage::Done
    };
    let money = prices::money(state)?;
    if !money
        .move_to(&mut tx, &request, &objection.part, to, None)
        .await?
    {
        return Err(closed());
    }
    sqlx::query(
        "UPDATE collaborations.objections
         SET returned = $2, reason = $3, staff = $4, decided_at = $5 WHERE id = $1",
    )
    .bind(&id[..])
    .bind(returned)
    .bind(reason)
    .bind(&staff.as_bytes()[..])
    .bind(stamp(now)?)
    .execute(&mut *tx)
    .await?;
    let missing = Failure::Internal("an objection has no request");
    let (accounts, ..) = sides(&mut tx, &request).await?.ok_or(missing)?;
    let change = CollaborationChange::ObjectionDecided;
    tell_all(state, &mut tx, &request, &accounts, change).await?;
    directory.hub_clock_at_least(&mut tx, now).await?;
    let entry = StaffLogEntry {
        action: StaffAction::ObjectionDecide,
        resource: StaffResource::Objection(*id),
    };
    staff_log(state)?.append(&mut tx, caller, entry).await?;
    tx.commit().await?;
    Ok(())
}
