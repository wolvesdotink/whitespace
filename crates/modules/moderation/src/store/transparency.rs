//! The transparency numbers of a year: counted from the module's rows and
//! the reviewer's counter, and the published ones.

use std::collections::HashMap;

use sqlx::types::Json;
use sqlx::{PgConnection, PgPool};
use ws_core::{
    PublishedComments, StaffAction, StaffCaller, StaffLog, StaffLogEntry, StaffResource,
};

use super::{Written, begin};
use crate::error::{Code, Failure};
use crate::transparency::{Tally, TransparencyNumbers};
use crate::{NotCounted, TransparencyYear};

/// The published years, the newest first, or `year` alone.
pub(crate) async fn published(
    conn: &mut PgConnection,
    year: Option<i32>,
) -> Result<Vec<TransparencyYear>, Failure> {
    let rows: Vec<(i32, Json<TransparencyNumbers>, i64)> = sqlx::query_as(
        "SELECT year, numbers, published_at FROM moderation.transparency_years
         WHERE $1 IS NULL OR year = $1 ORDER BY year DESC",
    )
    .bind(year)
    .fetch_all(conn)
    .await?;
    let view = |(year, Json(numbers), published_at)| TransparencyYear {
        year,
        numbers,
        published_at,
    };
    Ok(rows.into_iter().map(view).collect())
}

/// Every number of the UTC year `year`.
///
/// All but the reviewer's verdicts are counted from the rows of what happened.
/// An account deletion only takes the account off them. A removal that an
/// authority forbade to tell of counts in the year in which the hub told of it.
/// A change that deletes
/// such rows must first keep the numbers of their years.
pub(crate) async fn numbers(
    conn: &mut PgConnection,
    comments: &dyn PublishedComments,
    year: i32,
) -> Result<TransparencyNumbers, Failure> {
    let Some(review) = comments.review_counts(&mut *conn, year).await? else {
        let detail = "The year ended before the hub began to count, or it has not begun.";
        return Err(Failure::refuse(Code::YearNotCounted, detail));
    };
    // A row for each kind of each tally, and one without a kind for the tally.
    let rows: Vec<(String, Option<String>, i64, Option<i64>)> = sqlx::query_as(
        "WITH span AS (
             SELECT extract(epoch FROM make_timestamptz($1, 1, 1, 0, 0, 0, 'UTC'))::bigint AS first,
                    extract(epoch FROM make_timestamptz($1 + 1, 1, 1, 0, 0, 0, 'UTC'))::bigint AS next
         ), decided AS (
             SELECT d.*, d.decided_at - c.opened_at AS took,
                    EXISTS (SELECT FROM moderation.reports r WHERE r.case_id = c.case_id) AS reported
             FROM moderation.decisions d JOIN moderation.cases c USING (case_id), span
             WHERE CASE WHEN d.silent THEN d.told_at ELSE d.decided_at END >= first
               AND CASE WHEN d.silent THEN d.told_at ELSE d.decided_at END < next
         ), real AS (
             -- An order that no authority wrote is none, also if each of its
             -- cases was closed as such. One that forbids to tell of it counts
             -- once that is over, with all that became of it. Here and below the
             -- decision of the order's own case counts, not the removal that a
             -- reporter's complaint against it brings later.
             SELECT o.*, coalesce('content_' || category, kind) AS what,
                    coalesce(silent_until, 0) AS silent
             FROM moderation.orders o
             WHERE NOT not_an_order
               AND (SELECT bool_and(d.not_followed IS NOT DISTINCT FROM 'not_an_order')
                    FROM moderation.ordered n LEFT JOIN moderation.decisions d USING (case_id)
                    WHERE n.order_id = o.order_id AND n.case_id IS NOT NULL) IS NOT TRUE
         ), asked AS (
             SELECT i.*, EXISTS (SELECT FROM moderation.information_given g
                                 WHERE g.order_id = i.order_id) AS given
             FROM moderation.information_orders i WHERE answered_at IS NOT NULL AND NOT not_an_order
         ), about_orders (tally, kind, took, at) AS (
             SELECT 'orders', what, NULL::bigint, greatest(entered_at, silent) FROM real
             UNION ALL
             SELECT 'orders', 'information', NULL, answered_at FROM asked
             UNION ALL
             SELECT 'order_countries', country, NULL, greatest(entered_at, silent) FROM real
             UNION ALL
             SELECT 'order_countries', country, NULL, answered_at FROM asked
             UNION ALL
             SELECT 'order_effects', effect,
                    CASE effect WHEN 'removed' THEN decided_at - received_at END,
                    greatest(decided_at, entered_at, silent)
             FROM (SELECT o.received_at, o.entered_at, o.silent, d.decided_at,
                          CASE WHEN n.case_id IS NULL THEN 'not_removed_gone'
                               WHEN d.outcome = 'no_action'
                                   THEN concat_ws('_', 'not_removed', d.not_followed)
                               WHEN NOT d.withheld THEN 'not_removed_gone'
                               WHEN n.rests THEN 'removed'
                               ELSE 'removed_before' END AS effect
                   FROM real o JOIN moderation.ordered n USING (order_id)
                   LEFT JOIN moderation.decisions d USING (case_id)
                   -- Not what nobody decided yet, nor what somebody decided once the
                   -- order was over.
                   WHERE (n.case_id IS NULL OR d.case_id IS NOT NULL AND n.rests IS NOT NULL)
                     AND d.not_followed IS DISTINCT FROM 'not_an_order') e
             UNION ALL
             SELECT 'order_effects', CASE WHEN given THEN 'given' ELSE 'nothing_to_give' END,
                    CASE WHEN given THEN answered_at - received_at END, answered_at
             FROM asked
             UNION ALL
             SELECT 'order_answers', what, answered_at - received_at, greatest(answered_at, silent)
             FROM real WHERE answered_at IS NOT NULL
             UNION ALL
             SELECT 'order_answers', 'information', answered_at - received_at, answered_at
             FROM asked
             UNION ALL
             SELECT 'orders_ended', ended, NULL, greatest(ended_at, silent)
             FROM real WHERE ended IS NOT NULL
             UNION ALL
             SELECT 'content_back', NULL, NULL, greatest(d.fell_at, max(o.silent))
             FROM moderation.decisions d JOIN moderation.ordered n USING (case_id)
             JOIN real o USING (order_id)
             WHERE d.fell_at IS NOT NULL AND d.withheld AND n.rests GROUP BY d.case_id
             UNION ALL
             -- The report of a case that a silent order opened waits with the order.
             -- That of one which turns out to be none does too, so that the case
             -- stays in one year.
             SELECT 'crime_reports', NULL, NULL,
                    greatest(noted, (SELECT max(o.silent_until)
                                     FROM moderation.ordered n JOIN moderation.orders o USING (order_id)
                                     WHERE n.case_id = r.case_id AND o.entered_at <= noted))
             FROM (SELECT case_id, min(noted_at) AS noted
                   FROM moderation.crime_reports GROUP BY case_id) r
         ), counted (tally, kind, took) AS (
             SELECT tally, kind, took FROM about_orders, span WHERE at >= first AND at < next
             UNION ALL
             SELECT 'reports', ground || '_' || category, NULL::bigint
             FROM moderation.reports, span WHERE received_at >= first AND received_at < next
             UNION ALL
             SELECT 'decisions', concat_ws('_', outcome, ground, rule), took
             FROM decided WHERE reported
             UNION ALL
             SELECT 'known_images', CASE WHEN matched THEN 'confirmed' ELSE 'refuted' END, took
             FROM decided d
             WHERE EXISTS (SELECT FROM moderation.known_images k WHERE k.case_id = d.case_id)
             UNION ALL
             SELECT 'measures', coalesce('closed_' || closed, 'suspended_' || ground), NULL
             FROM decided WHERE closed IS NOT NULL OR suspended_until IS NOT NULL
             UNION ALL
             SELECT 'measures',
                    CASE unfounded WHEN 'warned' THEN 'reports_warned' ELSE 'reports_set_aside' END,
                    NULL
             FROM decided JOIN moderation.reports USING (case_id)
             WHERE unfounded IN ('warned', 'set_aside')
             UNION ALL
             SELECT 'complaints', party, NULL
             FROM moderation.complaints, span WHERE received_at >= first AND received_at < next
             UNION ALL
             SELECT 'complaint_decisions',
                    party || CASE outcome WHEN 'upheld' THEN '_stands' ELSE '_' || outcome END,
                    decided_at - received_at
             FROM moderation.complaints, span WHERE decided_at >= first AND decided_at < next
             UNION ALL
             SELECT 'appeals', 'comment', NULL FROM moderation.cases, span
             WHERE started_by = 'appeal' AND opened_at >= first AND opened_at < next
             UNION ALL
             SELECT 'appeal_decisions',
                    CASE outcome WHEN 'appeal_upheld' THEN 'reversed' ELSE 'stands' END, took
             FROM decided WHERE outcome IN ('appeal_upheld', 'appeal_rejected')
             UNION ALL
             -- One that the author may not read of yet counts once they can.
             SELECT 'taken_back', NULL, NULL FROM moderation.decisions, span
             WHERE NOT untold AND greatest(taken_back_at, told_at) >= first
               AND greatest(taken_back_at, told_at) < next AND taken_back_at IS NOT NULL
         )
         SELECT tally, kind, count(*), percentile_disc(0.5) WITHIN GROUP (ORDER BY took)
         FROM counted GROUP BY GROUPING SETS ((tally, kind), (tally))",
    )
    .bind(year)
    .fetch_all(conn)
    .await?;
    let mut tallies: HashMap<String, Tally> = HashMap::new();
    for (tally, kind, count, median) in rows {
        let tally = tallies.entry(tally).or_default();
        if let Some(kind) = kind {
            tally.kinds.insert(kind, count);
        } else {
            (tally.total, tally.median_seconds) = (Some(count), median);
        }
    }
    let mut take = |tally: &str| {
        let none = Tally {
            total: Some(0),
            ..Tally::default()
        };
        tallies.remove(tally).unwrap_or(none)
    };
    let verdicts = review.verdicts.iter().map(|(_, count)| *count);
    let verdicts = verdicts.fold(0, i64::saturating_add);
    Ok(TransparencyNumbers {
        reports: take("reports"),
        decisions: take("decisions"),
        known_images: take("known_images"),
        measures: take("measures"),
        complaints: take("complaints"),
        complaint_decisions: take("complaint_decisions"),
        taken_back: take("taken_back"),
        appeals: take("appeals"),
        appeal_decisions: take("appeal_decisions"),
        reviewer: Tally {
            total: Some(verdicts),
            kinds: review.verdicts.into_iter().collect(),
            median_seconds: None,
        },
        orders: take("orders"),
        order_countries: take("order_countries"),
        order_effects: take("order_effects"),
        order_answers: take("order_answers"),
        orders_ended: take("orders_ended"),
        content_back: take("content_back"),
        crime_reports: take("crime_reports"),
        reviewer_counted_from: review.counted_from,
        not_counted: NotCounted::ALL
            .iter()
            .copied()
            .filter(|what| *what != NotCounted::AuthorityOrders)
            .collect(),
    })
}

/// Publishes the numbers of `year`, for good, with the staff log's entry:
/// another call gets the first. A year counts as over one day after its end,
/// when every transaction that began in it has ended.
pub(crate) async fn publish_year(
    pool: &PgPool,
    comments: &dyn PublishedComments,
    log: &dyn StaffLog,
    caller: StaffCaller,
    (year, digits): (i32, [u8; 2]),
) -> Result<Written<TransparencyYear>, Failure> {
    let mut tx = begin(pool).await?;
    let over = "SELECT now() >= make_timestamptz($1 + 1, 1, 2, 0, 0, 0, 'UTC')";
    let over = sqlx::query_scalar(over).bind(year);
    if !over.fetch_one(&mut *tx).await? {
        let detail = "A year can be published from 2 January after it, in UTC.";
        return Err(Failure::refuse(Code::YearNotOver, detail));
    }
    if let Some(stored) = published(&mut tx, Some(year)).await?.pop() {
        return Ok(Written::Existing(stored));
    }
    let numbers = numbers(&mut tx, comments, year).await?.published();
    let new = sqlx::query(
        "INSERT INTO moderation.transparency_years (year, numbers, published_at)
         VALUES ($1, $2, floor(extract(epoch FROM now()))::bigint)
         ON CONFLICT (year) DO NOTHING",
    )
    .bind(year)
    .bind(Json(numbers));
    let new = new.execute(&mut *tx).await?.rows_affected() > 0;
    let stored = published(&mut tx, Some(year)).await?.pop();
    let stored = stored.ok_or(Failure::Internal("a published year is gone"))?;
    if !new {
        return Ok(Written::Existing(stored));
    }
    let entry = StaffLogEntry {
        action: StaffAction::TransparencyPublish,
        resource: StaffResource::Year(digits),
    };
    log.append(&mut tx, caller, entry).await?;
    tx.commit().await?;
    Ok(Written::New(stored))
}
