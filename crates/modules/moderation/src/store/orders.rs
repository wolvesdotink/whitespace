//! Orders of authorities against content: the record of each, apart from the
//! cases it opens or joins.

use axum::http::StatusCode;
use sqlx::types::Json;
use sqlx::{Connection, PgConnection, PgPool, Postgres, Transaction};
use ws_core::{StaffAction, StaffCaller, StaffLog, StaffLogEntry, StaffResource};

use super::decisions::{Basis, Restrictions, Ruling};
use super::fallen::fall;
use super::notice::refuse_silence;
use super::preserved::preserve;
use super::reports::shown;
use super::{
    PAGE, PageOf, Reported, Reporting, Written, begin, case_content, db_now, id16, open_case,
    random_id,
};
use crate::error::{Code, Failure};
use crate::{
    Category, ContentKind, NamedContent, NotFollowed, Order, OrderEffect, OrderKind, OrderView,
    StartedBy,
};

/// Records `order`, as the route checked it, with what it names: each of
/// `named` once, with its case, see [`case_of`]. The same order again finds the
/// first, and only what has no case by now, or one whose removal a complaint
/// reversed, gets one; another with its country, reference and time of receipt
/// is refused, and one that no longer holds opens nothing. With `silent_until`
/// nobody is told of a removal before then, see [`super::set_silence`], and the
/// same order without it keeps the time it has. Writes `order_enter` to the
/// staff log unless nothing changed.
pub(crate) async fn enter_order(
    pool: &PgPool,
    with: Reporting<'_>,
    keep: &Restrictions<'_>,
    log: &dyn StaffLog,
    caller: StaffCaller,
    (order, silent_until): (&Order, Option<i64>),
    named: &[(NamedContent, Reported)],
) -> Result<Written<OrderView>, Failure> {
    let mut tx = begin(pool).await?;
    let now = db_now(&mut tx).await?;
    if order.received_at > now {
        let detail = "An order is received before it is entered.";
        return Err(Failure::invalid_order("/order/received_at", detail));
    }
    if let Some(until) = silent_until {
        refuse_silence(order.kind, order.received_at, None, until, now)?;
        if until <= now {
            let detail = "Silence ends after the entry of the order.";
            return Err(Failure::invalid_order("/silent_until", detail));
        }
    }
    let order_id = random_id()?;
    let new = sqlx::query(
        "INSERT INTO moderation.orders
             (order_id, kind, authority, country, cross_border, reference, legal_basis,
              received_at, deadline_at, category, territory, redress, staff, entered_at,
              silent_until)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14, $15)
         ON CONFLICT (country, reference, received_at) DO NOTHING",
    )
    .bind(&order_id[..])
    .bind(order.kind.as_str())
    .bind(&order.authority)
    .bind(&order.country)
    .bind(order.cross_border)
    .bind(&order.reference)
    .bind(&order.legal_basis)
    .bind(order.received_at)
    .bind(order.deadline_at)
    .bind(order.category.map(Category::as_str))
    .bind(&order.territory)
    .bind(&order.redress)
    .bind(&caller.staff().as_bytes()[..])
    .bind(now)
    .bind(silent_until)
    .execute(&mut *tx)
    .await?;
    let new = new.rows_affected() == 1;
    if new {
        for (name, _) in named {
            sqlx::query("INSERT INTO moderation.ordered VALUES ($1, $2, NULL)")
                .bind(&order_id[..])
                .bind(Json(name))
                .execute(&mut *tx)
                .await?;
        }
    }
    let order_id: Vec<u8> = sqlx::query_scalar(
        "SELECT order_id FROM moderation.orders
         WHERE country = $1 AND reference = $2 AND received_at = $3 FOR UPDATE",
    )
    .bind(&order.country)
    .bind(&order.reference)
    .bind(order.received_at)
    .fetch_one(&mut *tx)
    .await?;
    let order_id = id16(order_id)?;
    let held = one(orders(&mut tx, Which::One(&order_id)).await?)?;
    let mut names: Vec<_> = held.content.iter().map(|content| &content.named).collect();
    names.sort();
    let same_order = held.order == *order
        && names.into_iter().eq(named.iter().map(|(name, _)| name))
        && (silent_until.is_none() || silent_until == held.silent_until);
    if !new && same_order && held.ended.is_some() {
        return Ok(Written::Existing(held));
    }
    if !same_order {
        return Err(Failure::refuse(
            Code::OrderEntered,
            "Another order with this country, reference and time of receipt was entered before.",
        ));
    }
    let without = |name: &NamedContent| {
        held.content.iter().any(|piece| {
            piece.named == *name
                && matches!(piece.effect, OrderEffect::NoCase | OrderEffect::ShownAgain)
        })
    };
    let mut changed = new;
    for (name, reported) in named {
        if !without(name) {
            continue;
        }
        let Some(case_id) = case_of(&mut tx, &with, keep, order.kind, reported).await? else {
            continue;
        };
        sqlx::query(
            "UPDATE moderation.ordered SET case_id = $3, rests = CASE WHEN EXISTS (
                 SELECT FROM moderation.decisions WHERE case_id = $3) THEN false END
             WHERE order_id = $1 AND named = $2",
        )
        .bind(&order_id[..])
        .bind(Json(name))
        .bind(&case_id[..])
        .execute(&mut *tx)
        .await?;
        changed = true;
    }
    if !changed {
        return Ok(Written::Existing(held));
    }
    if !new {
        // What the authority was told no longer holds.
        sqlx::query(
            "UPDATE moderation.orders
             SET answered_at = NULL, answered_by = NULL, not_an_order = false
             WHERE order_id = $1",
        )
        .bind(&order_id[..])
        .execute(&mut *tx)
        .await?;
    }
    let entered = one(orders(&mut tx, Which::One(&order_id)).await?)?;
    let entry = StaffLogEntry {
        action: StaffAction::OrderEnter,
        resource: StaffResource::Order(order_id),
    };
    log.append(&mut tx, caller, entry).await?;
    tx.commit().await?;
    Ok(if new {
        Written::New(entered)
    } else {
        Written::Existing(entered)
    })
}

/// The case of what an order of `kind` names as `reported`: content that is
/// shown to people opens one or joins the open one, by the check of a report.
/// Of other content it is the case that withholds it ([`withheld_by`]).
///
/// A look at content that is withheld locks nothing, so the end of its removal
/// can commit before the cases are read. It is shown then, and the second look
/// finds it.
async fn case_of(
    tx: &mut Transaction<'static, Postgres>,
    with: &Reporting<'_>,
    keep: &Restrictions<'_>,
    kind: OrderKind,
    reported: &Reported,
) -> Result<Option<[u8; 16]>, Failure> {
    for _ in 0..2 {
        match shown(tx, with, None, reported).await {
            Ok((content, sent_at, _)) => {
                let (id, by) = (random_id()?, StartedBy::Order);
                return open_case(tx, id, &content, by, None, sent_at)
                    .await
                    .map(Some);
            }
            Err(Failure::Refused { code, .. }) if code.status() == StatusCode::NOT_FOUND => {}
            Err(error) => return Err(error),
        }
        if let Some(case_id) = withheld_by(tx, keep, kind, reported).await? {
            return Ok(Some(case_id));
        }
    }
    Ok(None)
}

/// The open case that withholds what `reported` names for a known picture
/// ([`super::hold`]), or the case whose removal withholds it and stands, if one
/// does, and an order against terrorist content starts the keeping there if it
/// does not run ([`preserve`]). Without one it keeps no lock.
async fn withheld_by(
    tx: &mut Transaction<'static, Postgres>,
    keep: &Restrictions<'_>,
    kind: OrderKind,
    reported: &Reported,
) -> Result<Option<[u8; 16]>, Failure> {
    let (of, id) = match *reported {
        Reported::Post(id) => (ContentKind::Post, id.to_bytes().to_vec()),
        Reported::Comment { comment_id, .. } => {
            (ContentKind::Comment, comment_id.to_bytes().to_vec())
        }
        Reported::Story(id) => (ContentKind::Story, id.to_bytes().to_vec()),
        Reported::Profile(account) => (ContentKind::Profile, account.as_bytes().to_vec()),
        Reported::Page(PageOf::Organisation, id) => (ContentKind::Organisation, id.to_vec()),
        Reported::Page(PageOf::Project, id) => (ContentKind::Project, id.to_vec()),
        Reported::Request(_) | Reported::Messages(_) => {
            return Err(Failure::Internal("an order names no request or messages"));
        }
    };
    // Its end gives the locks back, so that whoever looks again takes them in order.
    let mut locks = tx.begin().await?;
    let waits: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT case_id FROM moderation.cases c
         WHERE kind = $1 AND content_id = $2 AND state = 'open'
           AND EXISTS (SELECT FROM moderation.known_images k WHERE k.case_id = c.case_id)
         FOR NO KEY UPDATE",
    )
    .bind(of.as_str())
    .bind(&id)
    .fetch_optional(&mut *locks)
    .await?;
    if let Some(case_id) = waits {
        locks.commit().await?;
        return id16(case_id).map(Some);
    }
    // A reversal and another order wait for these rows, or committed before the
    // next statement: so no copy outlives a reversal, and one order starts the
    // keeping. The case of an open appeal is not among them: its decision takes
    // that row before the post, which this holds.
    let named = "SELECT case_id FROM moderation.cases
                 WHERE kind = $1 AND state = 'closed' AND $2 = CASE kind WHEN 'profile' THEN author
                     WHEN 'organisation' THEN organisation WHEN 'project' THEN project
                     ELSE content_id END
                 ORDER BY case_id FOR NO KEY UPDATE";
    let cases: Vec<Vec<u8>> = sqlx::query_scalar(named)
        .bind(of.as_str())
        .bind(id)
        .fetch_all(&mut *locks)
        .await?;
    // The first of several is the one that withholds the content. A removal
    // that names fields hides nothing else, unless it is the handle.
    let stands: Option<(Vec<u8>, i64, bool)> = sqlx::query_as(
        "SELECT d.case_id, d.decided_at,
                EXISTS (SELECT FROM moderation.preserved p WHERE p.case_id = d.case_id)
         FROM moderation.decisions d
         WHERE d.case_id = ANY($1) AND d.outcome = 'removed' AND d.withheld
           AND (d.withheld_fields = '{}' OR 'handle' = ANY(d.withheld_fields))
           AND NOT EXISTS (SELECT FROM moderation.reversals k
                           WHERE k.case_id = d.case_id)
         ORDER BY d.decided_at, d.case_id LIMIT 1",
    )
    .bind(cases)
    .fetch_optional(&mut *locks)
    .await?;
    let Some((case_id, decided_at, kept)) = stands else {
        locks.rollback().await?;
        return Ok(None);
    };
    locks.commit().await?;
    let case_id = id16(case_id)?;
    if kind == OrderKind::Terrorist && !kept {
        let (content, _) = case_content(tx, case_id).await?;
        preserve(tx, keep, case_id, &content, decided_at).await?;
    }
    Ok(Some(case_id))
}

const ANOTHER_SAYS_SO: &str =
    "Somebody else than who entered the order says that no authority ordered this.";

/// What the decision `ruling` of the case `case_id` leaves unanswered of the
/// orders of authorities that name its content and hold: the member at fault and why. No
/// action says why they are not followed, and `not_an_order` not by who entered
/// one, since it takes a real order too out of what the hub tells of them. A
/// removal is one of illegal content, and one as terrorist content where an
/// order says so, so that the copy is kept, and then delists nothing: that has
/// no way back, and the authority of another country can be found wrong.
pub(super) async fn unanswered(
    conn: &mut PgConnection,
    case_id: [u8; 16],
    caller: StaffCaller,
    ruling: &Ruling,
) -> Result<Option<(&'static str, &'static str)>, Failure> {
    let (own, terrorist): (Option<bool>, Option<bool>) = sqlx::query_as(
        "SELECT bool_or(o.staff = $2), bool_or(o.kind = 'terrorist')
         FROM moderation.ordered n JOIN moderation.orders o USING (order_id)
         WHERE n.case_id = $1 AND o.holds",
    )
    .bind(&case_id[..])
    .bind(&caller.staff().as_bytes()[..])
    .fetch_one(conn)
    .await?;
    let reason = ruling.not_followed();
    let (Some(own), Some(terrorist)) = (own, terrorist) else {
        let detail = "No order names the content.";
        return Ok(reason.map(|_| ("/not_followed", detail)));
    };
    Ok(match ruling {
        Ruling::NoAction(None) => Some((
            "/not_followed",
            "An order names the content: say why it is not followed.",
        )),
        Ruling::NoAction(Some(NotFollowed::NotAnOrder)) if own => {
            Some(("/not_followed", ANOTHER_SAYS_SO))
        }
        Ruling::TopicRemoved(..) => Some((
            "/outcome",
            "An order names the content: taking its topic off does not answer it.",
        )),
        Ruling::AreaRemoved(..) => Some((
            "/outcome",
            "An order names the content: taking its place off does not answer it.",
        )),
        Ruling::MarkedAsAd => Some((
            "/outcome",
            "An order names the content: marking it as an advertisement does not answer it.",
        )),
        Ruling::Removed(Basis::Guideline(_), _) => Some((
            "/ground",
            "An order names the content: a removal is of illegal content, by the law of the order.",
        )),
        Ruling::Removed(..) if terrorist && !ruling.terrorist() => Some((
            "/terrorist",
            "An order says that this is terrorist content, of which the hub keeps a copy.",
        )),
        Ruling::Removed(..) if terrorist && ruling.delists_media() => Some((
            "/delist_media",
            "Media removed by an order against terrorist content may have to come back.",
        )),
        Ruling::NoAction(Some(_))
        | Ruling::Removed(..)
        // No order names messages, see `NewOrder`.
        | Ruling::Warned(..)
        | Ruling::AppealUpheld
        | Ruling::AppealRejected => None,
    })
}

/// Records that `caller` sent the authority the answer to the order `order_id`,
/// and writes `order_answer` to the staff log, or finds that somebody did.
/// With `not_an_order` it records that no authority ordered this, also after an
/// answer, and undoes what was removed for this order alone, see [`fall`]. That is for
/// somebody else than who entered it, as in [`unanswered`], and not of an order
/// that ended, of which somebody said that an authority gave it. Refuses both while a
/// case of the order is open: the answer says what became of each piece.
pub(crate) async fn answer_order(
    pool: &PgPool,
    with: &Restrictions<'_>,
    log: &dyn StaffLog,
    caller: StaffCaller,
    order_id: [u8; 16],
    not_an_order: bool,
) -> Result<OrderView, Failure> {
    let mut tx = begin(pool).await?;
    // The same order entered again clears the answer by this row.
    let found: Option<(bool, bool, bool)> = sqlx::query_as(
        "SELECT staff = $2, ended IS NOT NULL, not_an_order OR (answered_at IS NOT NULL AND NOT $3)
         FROM moderation.orders WHERE order_id = $1 FOR UPDATE",
    )
    .bind(&order_id[..])
    .bind(&caller.staff().as_bytes()[..])
    .bind(not_an_order)
    .fetch_optional(&mut *tx)
    .await?;
    let (own, ended, said) = found.ok_or(Failure::refuse(
        Code::OrderNotFound,
        "No order has this id.",
    ))?;
    if !said {
        if own && not_an_order {
            return Err(Failure::invalid_order("/not_an_order", ANOTHER_SAYS_SO));
        }
        if ended && not_an_order {
            let detail =
                "Somebody said already that an authority gave this order and that it ended.";
            return Err(Failure::invalid_order("/not_an_order", detail));
        }
        let undecided: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT FROM moderation.ordered n JOIN moderation.cases c USING (case_id)
                            WHERE n.order_id = $1 AND c.state = 'open')",
        )
        .bind(&order_id[..])
        .fetch_one(&mut *tx)
        .await?;
        if undecided {
            return Err(Failure::refuse(
                Code::OrderUndecided,
                "A case of this order is open: decide it, then answer the authority.",
            ));
        }
        let now = db_now(&mut tx).await?;
        sqlx::query(
            "UPDATE moderation.orders SET answered_at = $2, answered_by = $3, not_an_order = $4
             WHERE order_id = $1",
        )
        .bind(&order_id[..])
        .bind(now)
        .bind(&caller.staff().as_bytes()[..])
        .bind(not_an_order)
        .execute(&mut *tx)
        .await?;
        if not_an_order {
            fall(&mut tx, with, &order_id, false).await?;
        }
        let entry = StaffLogEntry {
            action: StaffAction::OrderAnswer,
            resource: StaffResource::Order(order_id),
        };
        log.append(&mut tx, caller, entry).await?;
    }
    let view = one(orders(&mut tx, Which::One(&order_id)).await?)?;
    tx.commit().await?;
    Ok(view)
}

pub(super) fn one(mut found: Vec<OrderView>) -> Result<OrderView, Failure> {
    found
        .pop()
        .ok_or(Failure::Internal("an entered order is gone"))
}

/// An order `o` as [`Order`](crate::Order) reads it, without what the hub adds.
macro_rules! order_json {
    () => {
        "to_jsonb(o) - '{order_id,seq,staff,entered_at,answered_at,answered_by,not_an_order,\
         silent_until,silence_extended,silence_reference,ended,ended_at,ended_by,holds}'::text[]"
    };
}
pub(super) use order_json;

/// Which orders [`orders`] reads.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Which<'a> {
    /// The page before this seq.
    Before(i64),
    /// Those that opened or joined this case.
    OfCase(&'a [u8; 16]),
    /// The one with this id.
    One(&'a [u8; 16]),
}

/// The orders `which` names, the one entered last first, at most [`PAGE`].
pub(crate) async fn orders(
    conn: &mut PgConnection,
    which: Which<'_>,
) -> Result<Vec<OrderView>, Failure> {
    let (before, case_id, order_id) = match which {
        Which::Before(seq) => (Some(seq), None, None),
        Which::OfCase(case_id) => (None, Some(&case_id[..]), None),
        Which::One(order_id) => (None, None, Some(&order_id[..])),
    };
    let rows: Vec<(Json<OrderView>,)> = sqlx::query_as(concat!(
        "SELECT jsonb_build_object(
                    'order_id', encode(o.order_id, 'hex'), 'seq', o.seq,
                    'staff', encode(o.staff, 'hex'), 'entered_at', o.entered_at,
                    'answered_at', o.answered_at, 'answered_by', encode(o.answered_by, 'hex'),
                    'not_an_order', o.not_an_order,
                    'silent_until', o.silent_until, 'silence_reference', o.silence_reference,
                    'ended', o.ended, 'ended_at', o.ended_at,
                    'ended_by', encode(o.ended_by, 'hex'),
                    'order', ",
        order_json!(),
        ",
                    'content', (SELECT jsonb_agg(jsonb_build_object(
                                    'named', n.named, 'case_id', encode(n.case_id, 'hex'),
                                    'not_followed', d.not_followed, 'decided_at', d.decided_at,
                                    'withheld_fields', coalesce(to_jsonb(d.withheld_fields), '[]'),
                                    'effect', CASE
                                        WHEN n.case_id IS NULL THEN 'no_case'
                                        WHEN d.case_id IS NULL THEN 'undecided'
                                        WHEN d.outcome = 'no_action' THEN 'not_followed'
                                        WHEN EXISTS (SELECT FROM moderation.reversals k
                                                     WHERE k.case_id = d.case_id)
                                            THEN 'shown_again'
                                        WHEN NOT d.withheld THEN 'gone'
                                        WHEN n.rests IS NOT TRUE THEN 'removed_before'
                                        ELSE 'removed' END)
                                    ORDER BY n.named::text)
                                FROM moderation.ordered n
                                -- By its case, or by the removal that a complaint
                                -- against that decision made.
                                LEFT JOIN LATERAL (
                                    SELECT d.* FROM moderation.decisions d
                                    WHERE d.case_id = n.case_id OR d.case_id IN (
                                        SELECT r.case_id FROM moderation.cases r
                                        JOIN moderation.complaints k USING (complaint_id)
                                        WHERE k.case_id = n.case_id)
                                    ORDER BY d.case_id = n.case_id LIMIT 1) d ON true
                                WHERE n.order_id = o.order_id))
         FROM moderation.orders o
         WHERE ($1::bigint IS NULL OR o.seq < $1)
           AND ($2::bytea IS NULL OR o.order_id IN (SELECT order_id FROM moderation.ordered
                                                    WHERE case_id = $2))
           AND ($3::bytea IS NULL OR o.order_id = $3)
         ORDER BY o.seq DESC LIMIT $4",
    ))
    .bind(before)
    .bind(case_id)
    .bind(order_id)
    .bind(PAGE)
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(|(Json(view),)| view).collect())
}
