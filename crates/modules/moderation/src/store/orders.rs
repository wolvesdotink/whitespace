//! Orders of authorities against content: the record of each, apart from the
//! cases it opens or joins.

use axum::http::StatusCode;
use sqlx::types::Json;
use sqlx::{PgConnection, PgPool};
use ws_core::{StaffAction, StaffCaller, StaffLog, StaffLogEntry, StaffResource};

use super::reports::shown;
use super::{PAGE, Reported, Reporting, Written, begin, db_now, open_case, random_id};
use crate::error::{Code, Failure};
use crate::{Category, NamedContent, Order, OrderView, StartedBy};

/// Records `order`, as the route checked it, with what it names: of `named`,
/// each of which it holds once, the content that is shown to people opens its
/// case or joins the open one, by the check of a report, and the rest stays
/// without a case. The same order again finds the first; another with its
/// country, reference and time of receipt is refused. Writes `order_enter` to
/// the staff log.
pub(crate) async fn enter_order(
    pool: &PgPool,
    with: Reporting<'_>,
    log: &dyn StaffLog,
    caller: StaffCaller,
    order: &Order,
    named: &[(NamedContent, Reported)],
) -> Result<Written<OrderView>, Failure> {
    let mut tx = begin(pool).await?;
    let now = db_now(&mut tx).await?;
    if order.received_at > now {
        let detail = "An order is received before it is entered.";
        return Err(Failure::invalid_order("/order/received_at", detail));
    }
    let order_id = random_id()?;
    let new = sqlx::query(
        "INSERT INTO moderation.orders
             (order_id, kind, authority, country, cross_border, reference, legal_basis,
              received_at, deadline_at, category, territory, redress, staff, entered_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14)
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
    .execute(&mut *tx)
    .await?;
    if new.rows_affected() == 0 {
        let key = Which::Same(order);
        let first = one(orders(&mut tx, key).await?)?;
        let names = |view: &OrderView| {
            let mut names: Vec<_> = view.content.iter().map(|c| c.named.clone()).collect();
            names.sort();
            names
        };
        if first.order == *order && names(&first).iter().eq(named.iter().map(|(name, _)| name)) {
            return Ok(Written::Existing(first));
        }
        return Err(Failure::refuse(
            Code::OrderEntered,
            "Another order with this country, reference and time of receipt was entered before.",
        ));
    }
    for (name, reported) in named {
        let case_id = match shown(&mut tx, with, None, *reported).await {
            Ok((content, sent_at)) => {
                let by = StartedBy::Order;
                Some(open_case(&mut tx, random_id()?, &content, by, None, sent_at).await?)
            }
            Err(Failure::Refused { code, .. }) if code.status() == StatusCode::NOT_FOUND => None,
            Err(error) => return Err(error),
        };
        sqlx::query("INSERT INTO moderation.ordered VALUES ($1, $2, $3)")
            .bind(&order_id[..])
            .bind(Json(name))
            .bind(case_id.as_ref().map(|id| &id[..]))
            .execute(&mut *tx)
            .await?;
    }
    let entered = one(orders(&mut tx, Which::Same(order)).await?)?;
    let entry = StaffLogEntry {
        action: StaffAction::OrderEnter,
        resource: StaffResource::Order(order_id),
    };
    log.append(&mut tx, caller, entry).await?;
    tx.commit().await?;
    Ok(Written::New(entered))
}

fn one(mut found: Vec<OrderView>) -> Result<OrderView, Failure> {
    found
        .pop()
        .ok_or(Failure::Internal("an entered order is gone"))
}

/// Which orders [`orders`] reads.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Which<'a> {
    /// The page before this seq.
    Before(i64),
    /// Those that opened or joined this case.
    OfCase(&'a [u8; 16]),
    /// The one with the country, the reference and the time of receipt of this.
    Same(&'a Order),
}

/// The orders `which` names, the one entered last first, at most [`PAGE`].
pub(crate) async fn orders(
    conn: &mut PgConnection,
    which: Which<'_>,
) -> Result<Vec<OrderView>, Failure> {
    let (before, case_id, same) = match which {
        Which::Before(seq) => (Some(seq), None, None),
        Which::OfCase(case_id) => (None, Some(&case_id[..]), None),
        Which::Same(order) => (None, None, Some(order)),
    };
    let rows: Vec<(Json<OrderView>,)> = sqlx::query_as(
        "SELECT jsonb_build_object(
                    'order_id', encode(o.order_id, 'hex'), 'seq', o.seq,
                    'staff', encode(o.staff, 'hex'), 'entered_at', o.entered_at,
                    'order', to_jsonb(o) - '{order_id,seq,staff,entered_at}'::text[],
                    'content', (SELECT jsonb_agg(jsonb_build_object(
                                    'named', n.named, 'case_id', encode(n.case_id, 'hex'),
                                    'not_followed', d.not_followed))
                                FROM moderation.ordered n
                                LEFT JOIN moderation.decisions d USING (case_id)
                                WHERE n.order_id = o.order_id))
         FROM moderation.orders o
         WHERE ($1::bigint IS NULL OR o.seq < $1)
           AND ($2::bytea IS NULL OR o.order_id IN (SELECT order_id FROM moderation.ordered
                                                    WHERE case_id = $2))
           AND ($3::text IS NULL
                OR (o.country = $3 AND o.reference = $4 AND o.received_at = $5))
         ORDER BY o.seq DESC LIMIT $6",
    )
    .bind(before)
    .bind(case_id)
    .bind(same.map(|order| &order.country))
    .bind(same.map(|order| &order.reference))
    .bind(same.map(|order| order.received_at))
    .bind(PAGE)
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(|(Json(view),)| view).collect())
}
