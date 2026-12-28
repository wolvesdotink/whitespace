//! Orders of authorities for information about a person, which owners of the hub
//! alone enter and read, and what the person reads of them once an owner says so.

use sqlx::types::Json;
use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{
    DataGiven, StaffAction, StaffCaller, StaffLog, StaffLogEntry, StaffResource, publish_all,
};
use ws_protocol::AccountId;

use super::notice::SILENCE_SECS;
use super::{PAGE, Written, begin, db_now, id16, random_id};
use crate::error::{Code, Failure};
use crate::{Disclosure, InformationOrder, InformationOrderView, hex};

/// Refuses an end `until` of a silence that is over or lies too far ahead.
fn refuse_silence(until: i64, now: i64) -> Result<(), Failure> {
    let detail = if until > now.saturating_add(SILENCE_SECS) {
        "Silence ends at most 184 days from now. Ask the authority again before it does."
    } else if until < now.saturating_sub(86_400) {
        "Silence ends today or later."
    } else {
        return Ok(());
    };
    Err(Failure::invalid_order("/silent_until", detail))
}

/// Records `order`, as the route checked it. The same order again finds the
/// first, and another with its country, reference and time of receipt is refused.
/// Writes `information_enter` to the staff log if it is new.
pub(crate) async fn enter_information(
    pool: &PgPool,
    log: &dyn StaffLog,
    caller: StaffCaller,
    (order, silent_until): (&InformationOrder, Option<i64>),
) -> Result<Written<InformationOrderView>, Failure> {
    let mut tx = begin(pool).await?;
    let now = db_now(&mut tx).await?;
    if order.received_at > now {
        let detail = "An order is received before it is entered.";
        return Err(Failure::invalid_order("/order/received_at", detail));
    }
    if let Some(until) = silent_until {
        refuse_silence(until, now)?;
    }
    let order_id = random_id()?;
    let new = sqlx::query(
        "INSERT INTO moderation.information_orders
             (order_id, authority, country, reference, legal_basis, received_at, deadline_at,
              redress, staff, entered_at, silent_until)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11)
         ON CONFLICT (country, reference, received_at) DO NOTHING",
    )
    .bind(&order_id[..])
    .bind(&order.authority)
    .bind(&order.country)
    .bind(&order.reference)
    .bind(&order.legal_basis)
    .bind(order.received_at)
    .bind(order.deadline_at)
    .bind(&order.redress)
    .bind(&caller.staff().as_bytes()[..])
    .bind(now)
    .bind(silent_until)
    .execute(&mut *tx)
    .await?;
    if new.rows_affected() == 1 {
        let view = written(tx, log, caller, order_id, StaffAction::InformationEnter).await?;
        return Ok(Written::New(view));
    }
    let first: Vec<u8> = sqlx::query_scalar(
        "SELECT order_id FROM moderation.information_orders
         WHERE country = $1 AND reference = $2 AND received_at = $3",
    )
    .bind(&order.country)
    .bind(&order.reference)
    .bind(order.received_at)
    .fetch_one(&mut *tx)
    .await?;
    let held = held(&mut tx, id16(first)?).await?;
    if held.order != *order || silent_until.is_some() && silent_until != held.silent_until {
        return Err(Failure::refuse(
            Code::OrderEntered,
            "Another order with this country, reference and time of receipt was entered before.",
        ));
    }
    Ok(Written::Existing(held))
}

/// Records that the authority has the answer to the order `order_id`, after
/// which nothing more is given out for it, or with `not_an_order` that no
/// authority ordered this. That is for another owner than who entered it, also
/// after an answer, and refused once something was given out: whoever got it, the
/// person has to hear of it. Writes `information_answer` to the staff log unless
/// it was said before.
pub(crate) async fn answer_information(
    pool: &PgPool,
    log: &dyn StaffLog,
    caller: StaffCaller,
    order_id: [u8; 16],
    not_an_order: bool,
) -> Result<InformationOrderView, Failure> {
    let mut tx = begin(pool).await?;
    let held = locked(&mut tx, order_id).await?;
    if held.not_an_order || held.answered_at.is_some() && !not_an_order {
        return Ok(held);
    }
    let refused = |detail| Err(Failure::invalid_order("/not_an_order", detail));
    if not_an_order && held.staff == hex(caller.staff().as_bytes()) {
        return refused(
            "Another owner than who entered the order says that no authority ordered this.",
        );
    }
    if not_an_order && !held.given.is_empty() {
        return refused("Data was given out for this order, and the person has to be told.");
    }
    let now = db_now(&mut tx).await?;
    sqlx::query(
        "UPDATE moderation.information_orders
         SET answered_at = $2, answered_by = $3, not_an_order = $4 WHERE order_id = $1",
    )
    .bind(&order_id[..])
    .bind(now)
    .bind(&caller.staff().as_bytes()[..])
    .bind(not_an_order)
    .execute(&mut *tx)
    .await?;
    written(tx, log, caller, order_id, StaffAction::InformationAnswer).await
}

/// Sets the end of the silence of the order `order_id` to `until`, which the
/// authority wrote with `reference`: later, or earlier, today included. A time
/// that is over ends it now, and an owner can tell the person. Refused once they
/// did. Writes `information_silence` to the staff log unless nothing changes.
pub(crate) async fn silence_information(
    pool: &PgPool,
    log: &dyn StaffLog,
    caller: StaffCaller,
    order_id: [u8; 16],
    (until, reference): (i64, &str),
) -> Result<InformationOrderView, Failure> {
    let mut tx = begin(pool).await?;
    let held = locked(&mut tx, order_id).await?;
    if held.silent_until == Some(until) && held.silence_reference.as_deref() == Some(reference) {
        return Ok(held);
    }
    if held.not_an_order || held.told_at.is_some() {
        let detail = "No authority ordered this, or the person was told.";
        return Err(Failure::invalid_order("/silent_until", detail));
    }
    let now = db_now(&mut tx).await?;
    refuse_silence(until, now)?;
    sqlx::query(
        "UPDATE moderation.information_orders SET silent_until = $2, silence_reference = $3
         WHERE order_id = $1",
    )
    .bind(&order_id[..])
    .bind(until)
    .bind(reference)
    .execute(&mut *tx)
    .await?;
    written(tx, log, caller, order_id, StaffAction::InformationSilence).await
}

/// Lets each person whose data was given out for the order `order_id` read what,
/// to whom and why, and notifies them. Only once the order is answered, so that
/// they read all of it, and not while the authority forbids it. Nothing but this
/// tells them. Writes `information_tell` to the staff log unless somebody did
/// before.
pub(crate) async fn tell_information(
    pool: &PgPool,
    log: &dyn StaffLog,
    caller: StaffCaller,
    order_id: [u8; 16],
) -> Result<InformationOrderView, Failure> {
    let mut tx = begin(pool).await?;
    let held = locked(&mut tx, order_id).await?;
    if held.told_at.is_some() {
        return Ok(held);
    }
    let now = db_now(&mut tx).await?;
    if held.silent_until.is_some_and(|until| until > now) {
        return Err(Failure::refuse(
            Code::OrderSilent,
            "The authority forbids to tell the person until the day of the order.",
        ));
    }
    // An account deletion took its row off first, or waits for the event.
    let told: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT account FROM moderation.information_given
         WHERE order_id = $1 AND account IS NOT NULL ORDER BY account FOR UPDATE",
    )
    .bind(&order_id[..])
    .fetch_all(&mut *tx)
    .await?;
    if held.answered_at.is_none() || told.is_empty() {
        return Err(Failure::refuse(
            Code::NobodyToTell,
            "The order is not answered yet, or nothing was given about somebody who still has an \
             account.",
        ));
    }
    sqlx::query(
        "UPDATE moderation.information_orders SET told_at = $2, told_by = $3 WHERE order_id = $1",
    )
    .bind(&order_id[..])
    .bind(now)
    .bind(&caller.staff().as_bytes()[..])
    .execute(&mut *tx)
    .await?;
    let events: Vec<_> = told
        .iter()
        .map(|account| DataGiven {
            order_id: hex(&order_id),
            account: hex(account),
        })
        .collect();
    publish_all(&mut tx, &events)
        .await
        .map_err(|_| Failure::Internal("publishing an event failed"))?;
    written(tx, log, caller, order_id, StaffAction::InformationTell).await
}

/// Writes `action` on the order to the staff log, commits, and reads it again.
async fn written(
    mut tx: Transaction<'static, Postgres>,
    log: &dyn StaffLog,
    caller: StaffCaller,
    order_id: [u8; 16],
    action: StaffAction,
) -> Result<InformationOrderView, Failure> {
    let view = held(&mut tx, order_id).await?;
    let resource = StaffResource::Order(order_id);
    let entry = StaffLogEntry { action, resource };
    log.append(&mut tx, caller, entry).await?;
    tx.commit().await?;
    Ok(view)
}

/// The order `order_id`, whose row the transaction holds from then on. A command
/// that gives something out for it waits.
async fn locked(
    tx: &mut Transaction<'static, Postgres>,
    order_id: [u8; 16],
) -> Result<InformationOrderView, Failure> {
    sqlx::query("SELECT FROM moderation.information_orders WHERE order_id = $1 FOR UPDATE")
        .bind(&order_id[..])
        .execute(&mut **tx)
        .await?;
    held(tx, order_id).await
}

async fn held(
    conn: &mut PgConnection,
    order_id: [u8; 16],
) -> Result<InformationOrderView, Failure> {
    let mut found = information(conn, None, Some(&order_id)).await?;
    found.pop().ok_or(Failure::refuse(
        Code::OrderNotFound,
        "No order has this id.",
    ))
}

/// An order `o` as [`InformationOrder`] reads it.
macro_rules! information_json {
    () => {
        "jsonb_build_object('authority', o.authority, 'country', o.country,
             'reference', o.reference, 'legal_basis', o.legal_basis,
             'received_at', o.received_at, 'deadline_at', o.deadline_at, 'redress', o.redress)"
    };
}

/// The orders before the number `before`, or the one with the id `order_id`,
/// the one entered last first, at most [`PAGE`].
pub(crate) async fn information(
    conn: &mut PgConnection,
    before: Option<i64>,
    order_id: Option<&[u8; 16]>,
) -> Result<Vec<InformationOrderView>, Failure> {
    let rows: Vec<Json<InformationOrderView>> = sqlx::query_scalar(concat!(
        "SELECT jsonb_build_object(
                    'order_id', encode(o.order_id, 'hex'), 'seq', o.seq,
                    'staff', encode(o.staff, 'hex'), 'entered_at', o.entered_at,
                    'answered_at', o.answered_at, 'answered_by', encode(o.answered_by, 'hex'),
                    'not_an_order', o.not_an_order,
                    'silent_until', o.silent_until, 'silence_reference', o.silence_reference,
                    'told_at', o.told_at, 'told_by', encode(o.told_by, 'hex'),
                    'order', ",
        information_json!(),
        ", 'given', (SELECT coalesce(jsonb_agg(jsonb_build_object(
                         'account', encode(g.account, 'hex'), 'sections', g.sections,
                         'given_at', g.given_at) ORDER BY g.given_at, g.account), '[]')
                     FROM moderation.information_given g WHERE g.order_id = o.order_id))
         FROM moderation.information_orders o
         WHERE ($1::bigint IS NULL OR o.seq < $1) AND ($2::bytea IS NULL OR o.order_id = $2)
         ORDER BY o.seq DESC LIMIT $3",
    ))
    .bind(before)
    .bind(order_id.map(|id| &id[..]))
    .bind(PAGE)
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(|Json(view)| view).collect())
}

/// What was given to authorities about `account` and an owner told them of, the
/// one told last first, at most [`PAGE`] after the first `skipped`.
pub(crate) async fn disclosures(
    conn: &mut PgConnection,
    account: &AccountId,
    skipped: i64,
) -> Result<Vec<Disclosure>, Failure> {
    let rows: Vec<Json<Disclosure>> = sqlx::query_scalar(concat!(
        "SELECT jsonb_build_object('order_id', encode(o.order_id, 'hex'), 'order', ",
        information_json!(),
        ", 'sections', g.sections, 'given_at', g.given_at, 'told_at', o.told_at)
         FROM moderation.information_given g JOIN moderation.information_orders o USING (order_id)
         WHERE g.account = $1 AND o.told_at IS NOT NULL
         ORDER BY o.told_at DESC, o.seq DESC LIMIT $2 OFFSET $3",
    ))
    .bind(&account.as_bytes()[..])
    .bind(PAGE)
    .bind(skipped)
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(|Json(row)| row).collect())
}
