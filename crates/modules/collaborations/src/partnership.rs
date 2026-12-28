//! A partnership whose terms hold: where its months stand, how a side ends it,
//! how the payer confirms a month, what counts for one, and which pages show it.
//! Section 9 of `docs/decisions/0011-collaborations.md`.

use std::collections::HashMap;

use sqlx::{PgConnection, Postgres, Transaction};
use ws_core::{
    ActingRole, AppState, CollaborationChange, ForPartnership, MonthMoney, MonthsMoney, NextMonth,
    PaidMonth, PaidMonths, PartStage, SignedRequest, acting_account_on, begin_write, public_pages,
};
use ws_protocol::terms::{Monthly, PartKind, Side};
use ws_protocol::{AccountId, ContentId, UnixTime};

use crate::drafts::{DAY, read_id, stamp};
use crate::error::{Code, Failure};
use crate::objections::{self, Objection};
use crate::prices;
use crate::store::{Others, not_found, reading, tell};
use crate::terms::{held, other_side, read_side, side_of, sides};

/// Where a partnership stands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Stand {
    /// No month was paid yet.
    NotPaid,
    /// The hub asks for a month after the newest one.
    Running,
    /// The charge for the month after the newest one failed, and is tried again.
    Waiting,
    /// The newest month runs, and none follows.
    Ending,
    /// No month runs, or the money of the newest went back, and none follows.
    Over,
}

/// A partnership as both sides read it.
pub(crate) struct Partnership {
    /// The number of the version that holds.
    pub(crate) number: u32,
    pub(crate) stand: Stand,
    /// Whether the payer can pay a first month now.
    pub(crate) is_payable: bool,
    /// Who ended it.
    pub(crate) ended_by: Option<Side>,
    pub(crate) paid: PaidMonths,
    /// What counts for each month of `paid`, the newest first.
    pub(crate) posts: Vec<Vec<Counted>>,
    /// What the payer has against a month, by its key, with the time when its
    /// money goes back without a decision of staff.
    pub(crate) objections: HashMap<[u8; 32], (Objection, Option<i64>)>,
    /// Whether the page of the side that reads shows the partnership.
    pub(crate) is_shown: bool,
}

/// A post or story that counts for a month.
pub(crate) struct Counted {
    pub(crate) id: ContentId,
    pub(crate) kind: PartKind,
    pub(crate) at: i64,
}

/// How many posts and stories of the months one answer has, the newest.
const COUNTED: i64 = 1000;
/// How many partnerships a page shows at most.
const SHOWN: usize = 20;

fn months(state: &AppState) -> Result<&dyn MonthMoney, Failure> {
    let missing = Failure::Internal("the app has no money of partnerships");
    let MonthsMoney(money) = state.extension::<MonthsMoney>().ok_or(missing)?;
    Ok(&**money)
}

async fn hub_now(state: &AppState, conn: &mut PgConnection) -> Result<UnixTime, Failure> {
    let missing = Failure::Internal("the app has no key directory");
    let directory = state.key_directory().ok_or(missing)?;
    Ok(directory.peek_hub_clock(conn).await?)
}

/// Whether a month can begin on `day`.
pub(crate) fn begins_on(monthly: &Monthly, day: u64) -> bool {
    monthly.last_start.is_none_or(|last| u64::from(last) >= day)
}

/// The partnership that holds, with the number of its version.
async fn agreed(conn: &mut PgConnection, request: &[u8; 16]) -> Result<(u32, Monthly), Failure> {
    let held = held(conn, request).await?;
    let held = held.and_then(|(number, terms)| Some((number, terms.fields().monthly?)));
    held.ok_or(Failure::refuse(
        Code::PartnershipNotFound,
        "The terms that hold are no partnership.",
    ))
}

/// The side that ended the partnership of the version `number`.
pub(crate) async fn ended_by(
    conn: &mut PgConnection,
    request: &[u8; 16],
    number: u32,
) -> Result<Option<Side>, Failure> {
    let side: Option<i16> = sqlx::query_scalar(
        "SELECT side FROM collaborations.partnership_ends WHERE request = $1 AND number = $2",
    )
    .bind(&request[..])
    .bind(i64::from(number))
    .fetch_optional(conn)
    .await?;
    side.map(read_side).transpose()
}

/// Who ended which version of `request`, and when, for the export.
pub(crate) async fn ends(
    conn: &mut PgConnection,
    request: &[u8; 16],
) -> Result<Vec<(i32, Side, i64)>, Failure> {
    let ends: Vec<(i32, i16, i64)> = sqlx::query_as(
        "SELECT number, side, ended_at FROM collaborations.partnership_ends
         WHERE request = $1 ORDER BY number",
    )
    .bind(&request[..])
    .fetch_all(conn)
    .await?;
    let read = |(number, side, at)| Ok((number, read_side(side)?, at));
    ends.into_iter().map(read).collect()
}

/// Whether a paid month runs at `now`, or the newest is over and the charge for
/// the next one, which the hub asked for, did not come or fail yet.
fn is_paid(paid: &PaidMonths, now: i64) -> bool {
    let newest = paid.months.first();
    let newest = newest.filter(|month| month.stage != PartStage::Back);
    newest.is_some_and(|month| {
        paid.next == Some(NextMonth::Asked) || month.ends_at.is_none_or(|at| at > now)
    })
}

/// [`ws_core::CollaborationDrafts::counts_for_partnership`].
pub(crate) async fn count(
    state: &AppState,
    conn: &mut PgConnection,
    post: ForPartnership<'_>,
) -> Result<Option<AccountId>, Failure> {
    let Some((_, terms)) = held(conn, post.request).await? else {
        return Ok(None);
    };
    let delivers = prices::partner(&terms).filter(|partner| partner == post.author);
    let Some(monthly) = terms.fields().monthly.filter(|_| delivers.is_some()) else {
        return Ok(None);
    };
    let paid = months(state)?.months(conn, post.request).await?;
    let at = stamp(post.at)?;
    if !is_paid(&paid, at) {
        return Ok(None);
    }
    sqlx::query(
        "INSERT INTO collaborations.partnership_posts
             (content_id, request, author, kind, published_at)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(&post.content.to_bytes()[..])
    .bind(&post.request[..])
    .bind(&post.author.as_bytes()[..])
    .bind(i16::from(post.kind.code()))
    .bind(at)
    .execute(conn)
    .await?;
    Ok(Some(terms.account(monthly.payer)))
}

/// What counts for each of `months`, which are the newest first: a post for the
/// first month that ends after it. One from the time between the end of a month
/// and the next charge therefore counts for the month that this charge pays,
/// also if it failed at first. If none comes through it counts for no month.
async fn counted(
    conn: &mut PgConnection,
    request: &[u8; 16],
    months: &[PaidMonth],
) -> Result<Vec<Vec<Counted>>, Failure> {
    let mut of_months: Vec<Vec<Counted>> = months.iter().map(|_| Vec::new()).collect();
    let Some(oldest) = months.last() else {
        return Ok(of_months);
    };
    let posts: Vec<CountedRow> = sqlx::query_as(
        "SELECT content_id, kind, published_at FROM collaborations.partnership_posts
         WHERE request = $1 AND published_at >= $2
         ORDER BY published_at DESC, content_id LIMIT $3",
    )
    .bind(&request[..])
    .bind(oldest.begins_at)
    .bind(COUNTED)
    .fetch_all(conn)
    .await?;
    for (content, kind, at) in posts {
        let ends_after = |month: &PaidMonth| month.ends_at.is_none_or(|end| end > at);
        let month = months.iter().rposition(ends_after);
        if let Some(posts) = month.and_then(|month| of_months.get_mut(month)) {
            posts.push(read_counted((content, kind, at))?);
        }
    }
    Ok(of_months)
}

/// The columns of a [`Counted`].
type CountedRow = (Vec<u8>, i16, i64);

fn read_counted((content, kind, at): CountedRow) -> Result<Counted, Failure> {
    let code = u8::try_from(kind).ok();
    let kind = code.and_then(|code| PartKind::from_code(code).ok());
    Ok(Counted {
        id: read_id(&content)?,
        kind: kind.ok_or(Failure::Internal("a kind has an unknown code"))?,
        at,
    })
}

/// What counts for the partnership `request`, for the export.
pub(crate) async fn all_counted(
    conn: &mut PgConnection,
    request: &[u8; 16],
) -> Result<Vec<Counted>, Failure> {
    let posts: Vec<CountedRow> = sqlx::query_as(
        "SELECT content_id, kind, published_at FROM collaborations.partnership_posts
         WHERE request = $1 ORDER BY published_at, content_id",
    )
    .bind(&request[..])
    .fetch_all(conn)
    .await?;
    posts.into_iter().map(read_counted).collect()
}

/// Whether the page of `account` shows the partnership `request` while it runs.
pub(crate) async fn is_shown(
    conn: &mut PgConnection,
    request: &[u8; 16],
    account: &AccountId,
) -> Result<bool, Failure> {
    let shown = sqlx::query_scalar(
        "SELECT EXISTS (SELECT FROM collaborations.partnership_pages
                        WHERE account = $1 AND request = $2)",
    )
    .bind(&account.as_bytes()[..])
    .bind(&request[..]);
    Ok(shown.fetch_one(conn).await?)
}

/// A side chooses whether its own page shows the partnership while it runs.
pub(crate) async fn show(
    state: &AppState,
    signed: &SignedRequest,
    request: &[u8; 16],
    is_shown: bool,
) -> Result<(), Failure> {
    let mut acting = acting(state, signed, request).await?;
    let account = acting.account();
    let set = if is_shown {
        "INSERT INTO collaborations.partnership_pages (account, request) VALUES ($1, $2)
         ON CONFLICT DO NOTHING"
    } else {
        "DELETE FROM collaborations.partnership_pages WHERE account = $1 AND request = $2"
    };
    sqlx::query(set)
        .bind(&account.as_bytes()[..])
        .bind(&request[..])
        .execute(&mut *acting.tx)
        .await?;
    acting.tx.commit().await?;
    Ok(())
}

/// The accounts that the page of `account` names as those of its partnerships
/// now, for the account that `signed` acts for. Leaves out what that one cannot
/// see: a closed account, a page that is not public, and a block.
pub(crate) async fn partners(
    state: &AppState,
    signed: &SignedRequest,
    account: &AccountId,
) -> Result<Vec<AccountId>, Failure> {
    let others = Others::of(state)?;
    let (mut tx, reader) = reading(state, signed).await?;
    let shown: Vec<([u8; 16], [u8; 16])> = sqlx::query_as(
        "SELECT id, CASE WHEN sender = $1 THEN recipient ELSE sender END
         FROM collaborations.partnership_pages JOIN collaborations.requests ON id = request
         WHERE account = $1 AND removed_by = '{}' ORDER BY id",
    )
    .bind(&account.as_bytes()[..])
    .fetch_all(&mut *tx)
    .await?;
    if shown.is_empty() {
        return Ok(Vec::new());
    }
    let with = shown.iter().map(|(_, other)| AccountId::from_bytes(*other));
    let everybody: Vec<_> = with.chain([*account]).collect();
    let hidden = others.standing.hidden(&mut tx, &everybody).await?;
    let blocks = others.blocks;
    let blocked = blocks.blocked_among(&mut tx, &reader, &everybody).await?;
    // One of the two is the organisation that pays.
    let public = public_pages(&state.pages(), &mut tx, &everybody).await?;
    let is_seen = |account: &AccountId| !hidden.contains(account) && !blocked.contains(account);
    let now = stamp(hub_now(state, &mut tx).await?)?;
    let mut partners = Vec::new();
    for (request, other) in shown {
        if partners.len() == SHOWN {
            break;
        }
        let other = AccountId::from_bytes(other);
        if !is_seen(account)
            || !is_seen(&other)
            || !(public.contains(account) || public.contains(&other))
            || partners.contains(&other)
        {
            continue;
        }
        let paid = months(state)?.months(&mut tx, &request).await?;
        if is_paid(&paid, now) {
            partners.push(other);
        }
    }
    Ok(partners)
}

/// The month `key` of `request` with what counts for it. `None` if it is none of
/// the newest, which [`MonthMoney`] answers.
pub(crate) async fn month(
    state: &AppState,
    conn: &mut PgConnection,
    request: &[u8; 16],
    key: &[u8; 32],
) -> Result<Option<(PaidMonth, Vec<Counted>)>, Failure> {
    let months = months(state)?.months(conn, request).await?.months;
    let posts = counted(conn, request, &months).await?;
    let mut months = months.into_iter().zip(posts);
    Ok(months.find(|(month, _)| month.key == *key))
}

/// The partnership of `request` for the side that `signed` acts for. Both read
/// the same, except for whether their own page shows it, and for what the other
/// side wrote once the request is removed or that side is deleted.
pub(crate) async fn read(
    state: &AppState,
    signed: &SignedRequest,
    request: &[u8; 16],
) -> Result<Partnership, Failure> {
    let (mut tx, account) = reading(state, signed).await?;
    let (sides, _, is_removed, _) = sides(&mut tx, request).await?.ok_or_else(not_found)?;
    let side = side_of(&sides, &account).ok_or_else(not_found)?;
    let (number, monthly) = agreed(&mut tx, request).await?;
    let ended_by = ended_by(&mut tx, request, number).await?;
    let paid = months(state)?.months(&mut tx, request).await?;
    let now = hub_now(state, &mut tx).await?;
    let can_begin = ended_by.is_none() && !is_removed && begins_on(&monthly, now.as_secs() / DAY);
    let (newest, now) = (paid.months.first(), stamp(now)?);
    let runs = newest.is_some_and(|month| month.ends_at.is_none_or(|at| at > now));
    // None follows one whose money went back, also before the hub ends it.
    let is_back = newest.is_some_and(|month| month.stage == PartStage::Back);
    let stand = match paid.next {
        None if can_begin => Stand::NotPaid,
        Some(NextMonth::Asked) if !is_back => Stand::Running,
        Some(NextMonth::Failed) if !is_back => Stand::Waiting,
        Some(NextMonth::Ended(_)) if runs && !is_back => Stand::Ending,
        None | Some(_) => Stand::Over,
    };
    // The payments module begins no other partnership before both hold.
    let is_free = !runs && !matches!(paid.next, Some(NextMonth::Asked | NextMonth::Failed));
    let posts = counted(&mut tx, request, &paid.months).await?;
    let standing = Others::of(state)?.standing;
    let other = [other_side(&sides, side)];
    let is_gone = !standing.deleted(&mut tx, &other).await?.is_empty();
    let hides = is_removed || is_gone;
    let mut objections = HashMap::new();
    for (key, objection) in objections::of(&mut tx, request).await? {
        let decide_by = objections::waits(state, &mut tx, &objection).await?;
        let objection = if hides {
            objection.without_other(side)
        } else {
            objection
        };
        objections.insert(key, (objection, decide_by));
    }
    Ok(Partnership {
        number,
        stand,
        is_payable: is_free && can_begin && !is_gone && prices::open(state).is_ok(),
        ended_by,
        paid,
        posts,
        objections,
        is_shown: is_shown(&mut tx, request, &account).await?,
    })
}

/// A side about to end a partnership or to confirm a month, with the request
/// locked.
struct Acting {
    tx: Transaction<'static, Postgres>,
    sides: [AccountId; 2],
    side: Side,
    number: u32,
    monthly: Monthly,
}

impl Acting {
    fn account(&self) -> AccountId {
        let [first, second] = self.sides;
        match self.side {
            Side::First => first,
            Side::Second => second,
        }
    }
}

/// Locks both accounts and `request`. It asks neither for a block nor for the
/// standing of the other side: neither is a reason to go on paying, or to keep
/// money that was earned.
async fn acting(
    state: &AppState,
    signed: &SignedRequest,
    request: &[u8; 16],
) -> Result<Acting, Failure> {
    let mut tx = begin_write(state.pool()).await?;
    let sides = sides(&mut tx, request).await?.map(|(sides, ..)| sides);
    let locked = sides.as_ref().map_or(&[][..], |sides| &sides[..]);
    let me = acting_account_on(state, &mut tx, signed, ActingRole::Admin, locked).await?;
    let sides = sides.ok_or_else(not_found)?;
    let side = side_of(&sides, &me).ok_or_else(not_found)?;
    sqlx::query("SELECT 1 FROM collaborations.requests WHERE id = $1 FOR NO KEY UPDATE")
        .bind(&request[..])
        .execute(&mut *tx)
        .await?;
    let (number, monthly) = agreed(&mut tx, request).await?;
    Ok(Acting {
        tx,
        sides,
        side,
        number,
        monthly,
    })
}

/// A side ends the partnership that holds: no month follows the paid one. A
/// repeat changes nothing, also of the other side. The other side hears it also
/// if the hub told both before that no month follows: that can have been about an
/// older version.
pub(crate) async fn end(
    state: &AppState,
    signed: &SignedRequest,
    request: &[u8; 16],
) -> Result<(), Failure> {
    let mut acting = acting(state, signed, request).await?;
    let now = hub_now(state, &mut acting.tx).await?;
    let ended = sqlx::query(
        "INSERT INTO collaborations.partnership_ends (request, number, side, ended_at)
         VALUES ($1, $2, $3, $4) ON CONFLICT DO NOTHING",
    )
    .bind(&request[..])
    .bind(i64::from(acting.number))
    .bind(i16::from(acting.side.code()))
    .bind(stamp(now)?)
    .execute(&mut *acting.tx)
    .await?;
    if ended.rows_affected() == 0 {
        return Ok(());
    }
    months(state)?.end(&mut acting.tx, request).await?;
    let other = other_side(&acting.sides, acting.side);
    let change = CollaborationChange::PartnershipEnded;
    tell(&mut acting.tx, request, &other, change).await?;
    acting.tx.commit().await?;
    Ok(())
}

/// The payer confirms the month `key` once it is over, so its money goes out
/// without waiting for the days to object. A repeat changes nothing.
pub(crate) async fn confirm(
    state: &AppState,
    signed: &SignedRequest,
    request: &[u8; 16],
    key: &[u8; 32],
) -> Result<(), Failure> {
    let refuse = |code, detail| Err(Failure::refuse(code, detail));
    let mut acting = acting(state, signed, request).await?;
    let paid = months(state)?.months(&mut acting.tx, request).await?;
    let mut paid = paid.months.iter();
    let month = paid.find(|month| month.key == *key && acting.side == acting.monthly.payer);
    let Some(month) = month else {
        return refuse(Code::MonthNotFound, "The caller paid for no such month.");
    };
    if month.stage == PartStage::Done {
        return Ok(());
    }
    if month.stage == PartStage::Back {
        return refuse(Code::PartNotPaid, "The money of this month went back.");
    }
    if month.stage == PartStage::Objected {
        return Err(prices::objected());
    }
    if month.asks_since.is_some() {
        return refuse(
            Code::PartDisputed,
            "The bank of whoever paid asks for the money.",
        );
    }
    let now = stamp(hub_now(state, &mut acting.tx).await?)?;
    if month.ends_at.is_none_or(|at| at > now) {
        return refuse(Code::MonthOpen, "The month is not over.");
    }
    let money = prices::money(state)?;
    // The payments module may not have seen yet that the month is over.
    for stage in [PartStage::Live, PartStage::Done] {
        if !money
            .move_to(&mut acting.tx, request, key, stage, None)
            .await?
        {
            return refuse(Code::PartNotPaid, "The money of this month is not there.");
        }
    }
    acting.tx.commit().await?;
    Ok(())
}
