//! What becomes of a removal once no order of an authority holds that it rested
//! on (`docs/decisions/0009-orders-of-authorities.md`, section 4).

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{
    RemovalFell, StaffAction, StaffCaller, StaffLog, StaffLogEntry, StaffResource, parse_hex,
    publish_all,
};
use ws_protocol::AccountId;

use super::decisions::{Restrictions, decision_of};
use super::orders::one;
use super::preserved::{release, release_unordered};
use super::{Content, Named, Which, author, begin, case_content, db_now, orders};
use crate::error::{Code, Failure};
use crate::{OrderEnded, OrderView, hex};

/// Records that the order `order_id` no longer holds, for the reason `ended`,
/// and shows again what was removed for it alone, see [`fall`]. With `keep` the
/// copies of terrorist content stay for their time. Writes `order_end` to the
/// staff log. Once somebody said so, it changes nothing.
pub(crate) async fn end_order(
    pool: &PgPool,
    with: &Restrictions<'_>,
    log: &dyn StaffLog,
    caller: StaffCaller,
    order_id: [u8; 16],
    (ended, keep): (OrderEnded, bool),
) -> Result<OrderView, Failure> {
    let mut tx = begin(pool).await?;
    let found: Option<(bool, bool)> = sqlx::query_as(
        "SELECT not_an_order, ended IS NOT NULL FROM moderation.orders
         WHERE order_id = $1 FOR UPDATE",
    )
    .bind(&order_id[..])
    .fetch_optional(&mut *tx)
    .await?;
    let (forged, said) = found.ok_or(Failure::refuse(
        Code::OrderNotFound,
        "No order has this id.",
    ))?;
    if forged {
        let detail = "No authority ordered this, so there is nothing to end.";
        return Err(Failure::invalid_order("/ended", detail));
    }
    if !said {
        let now = db_now(&mut tx).await?;
        sqlx::query(
            "UPDATE moderation.orders SET ended = $2, ended_at = $3, ended_by = $4
             WHERE order_id = $1",
        )
        .bind(&order_id[..])
        .bind(ended.as_str())
        .bind(now)
        .bind(&caller.staff().as_bytes()[..])
        .execute(&mut *tx)
        .await?;
        fall(&mut tx, with, &order_id, keep).await?;
        let entry = StaffLogEntry {
            action: StaffAction::OrderEnd,
            resource: StaffResource::Order(order_id),
        };
        log.append(&mut tx, caller, entry).await?;
    }
    let view = one(orders(&mut tx, Which::One(&order_id)).await?)?;
    tx.commit().await?;
    Ok(view)
}

/// Undoes each removal that rested on the order `order_id`, which the caller
/// locked and which no longer holds, as a reversal of the author's complaint
/// does, unless another order holds, the pictures are those that a list knows,
/// or a complaint reversed it. Ends the keeping that no order asks for any more,
/// unless `keep`, and tells the author.
pub(super) async fn fall(
    tx: &mut Transaction<'static, Postgres>,
    with: &Restrictions<'_>,
    order_id: &[u8; 16],
    keep: bool,
) -> Result<(), Failure> {
    // In the order in which the entry of another order takes them.
    let mut pieces = one(orders(tx, Which::One(order_id)).await?)?.content;
    pieces.sort_by(|a, b| a.named.cmp(&b.named));
    for case_id in pieces.into_iter().filter_map(|piece| piece.case_id) {
        let case_id = parse_hex(case_id.as_bytes())
            .ok_or(Failure::Internal("a stored case id does not parse"))?;
        let falls = rested_on_orders(tx, case_id).await?;
        let (mut content, _) = case_content(tx, case_id).await?;
        if falls {
            with.lift(tx, &content, case_id).await?;
        }
        // Under this row a moderator decides the case, or another order joins it.
        // An account deletion may have taken the author off since the first read.
        let locked = "SELECT author FROM moderation.cases WHERE case_id = $1 FOR UPDATE";
        let locked = sqlx::query_scalar(locked).bind(&case_id[..]);
        content.author = author(locked.fetch_one(&mut **tx).await?)?;
        if rested_on_orders(tx, case_id).await? != falls {
            return Err(Failure::Busy);
        }
        if falls {
            undo(tx, with, case_id, &content).await?;
        }
        match (keep, falls) {
            (true, _) => {}
            (false, true) => release(tx, with.delisting, case_id).await?,
            (false, false) => release_unordered(tx, with.delisting, case_id).await?,
        }
    }
    Ok(())
}

/// Whether the removal of the case `case_id` stands, was made for an order, and
/// no order that names its content holds.
async fn rested_on_orders(conn: &mut PgConnection, case_id: [u8; 16]) -> Result<bool, Failure> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT FROM moderation.decisions d
             WHERE d.case_id = $1 AND d.outcome = 'removed' AND d.matched IS NOT TRUE
               AND EXISTS (SELECT FROM moderation.ordered n
                           WHERE n.case_id = d.case_id AND n.rests)
               AND NOT EXISTS (SELECT FROM moderation.ordered n
                               JOIN moderation.orders o USING (order_id)
                               WHERE n.case_id = d.case_id AND o.holds)
               AND NOT EXISTS (SELECT FROM moderation.reversals r WHERE r.case_id = d.case_id))",
    )
    .bind(&case_id[..])
    .fetch_one(conn)
    .await?)
}

/// Ends what the removal of `case_id`, whose content is lifted, did besides.
async fn undo(
    tx: &mut Transaction<'static, Postgres>,
    with: &Restrictions<'_>,
    case_id: [u8; 16],
    content: &Content,
) -> Result<(), Failure> {
    with.suspension.lift(tx, case_id).await?;
    let untold: bool = sqlx::query_scalar(
        "UPDATE moderation.decisions
         SET fell_at = greatest(decided_at, floor(extract(epoch FROM now()))::bigint)
         WHERE case_id = $1 RETURNING untold",
    )
    .bind(&case_id[..])
    .fetch_one(&mut **tx)
    .await?;
    // Of a removal that nobody read yet they read the end with it, later.
    if untold {
        return Ok(());
    }
    tell_fallen(tx, with, case_id, content).await
}

/// Tells the author of the content of `case_id`, or whoever has the page, that
/// its removal no longer holds, if it had restricted anything.
pub(super) async fn tell_fallen(
    tx: &mut Transaction<'static, Postgres>,
    with: &Restrictions<'_>,
    case_id: [u8; 16],
    content: &Content,
) -> Result<(), Failure> {
    let made = decision_of(tx, case_id).await?;
    let restricted = made.is_some_and(|made| {
        made.withheld.any || made.decision.ruling.sanction_columns() != (None, None)
    });
    if !restricted {
        return Ok(());
    }
    let told = whom_it_concerns(tx, with, content).await?;
    let events: Vec<_> = told
        .iter()
        .map(|account| RemovalFell {
            case_id: hex(&case_id),
            account: hex(account.as_bytes()),
        })
        .collect();
    publish_all(tx, &events)
        .await
        .map(drop)
        .map_err(|_| Failure::Internal("publishing an event failed"))
}

/// Who reads the statement of a decision about `content`: its author, or whoever
/// has the page.
pub(super) async fn whom_it_concerns(
    tx: &mut Transaction<'static, Postgres>,
    with: &Restrictions<'_>,
    content: &Content,
) -> Result<Vec<AccountId>, Failure> {
    Ok(match &content.named {
        Named::Page { of, id, .. } => with.whom_to_tell(tx, *of, id).await?,
        Named::Post(_)
        | Named::Comment { .. }
        | Named::Story(_)
        | Named::Profile(_)
        | Named::Request { .. }
        | Named::Messages(_) => content.author.into_iter().collect(),
    })
}
