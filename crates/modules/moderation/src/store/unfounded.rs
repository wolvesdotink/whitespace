//! Reports that are manifestly unfounded, and what follows for who sent them
//! (article 23(2) of the Digital Services Act). The README says why each step
//! needs the one before.

use std::collections::{BTreeMap, HashMap};

use sqlx::postgres::PgRow;
use sqlx::{PgConnection, Row};
use ws_core::Problem;
use ws_protocol::{AccountId, UnixTime};

use super::cases::COMPLAINT_SECS;
use super::id16;
use crate::error::{Code, Failure};
use crate::{Category, ReporterRecord, Unfounded, UnfoundedMeasure};

/// The reports of a case that its decision calls unfounded, by report id.
pub(crate) type Marks = BTreeMap<[u8; 16], UnfoundedMeasure>;

/// How long the hub sets the reports of an account aside. One length for
/// everybody, as the README says.
const SET_ASIDE_SECS: i64 = 30 * 86_400;

/// What the columns of a row of `moderation.reports` say.
pub(super) fn unfounded(row: &PgRow) -> Result<Option<Unfounded>, Failure> {
    let Some(measure) = row.try_get::<Option<&str>, _>("unfounded")? else {
        return Ok(None);
    };
    Ok(Some(Unfounded {
        measure: UnfoundedMeasure::parse(measure)
            .ok_or(Failure::Internal("a stored measure is unknown"))?,
        until: row.try_get("set_aside_until")?,
        lifted_at: row.try_get("unfounded_lifted_at")?,
    }))
}

/// What counts for and against the reporter of each report of the case
/// `case_id` that can be called unfounded: neither one in an urgent category,
/// so that nobody hesitates to report a danger, nor one whose reporter has no
/// account, nor any while an order of an authority that holds names the content.
/// Other cases count for as long as they can be contested. What a complaint
/// lifted counts no more. A warning counts against what was sent after it, in
/// whole seconds.
pub(super) async fn records(
    conn: &mut PgConnection,
    case_id: [u8; 16],
) -> Result<HashMap<[u8; 16], ReporterRecord>, Failure> {
    let urgent = Category::ALL.iter().filter(|category| category.urgent());
    let rows: Vec<(Vec<u8>, i64, i64, bool)> = sqlx::query_as(
        "SELECT r.report_id, count(e.report_id), count(e.unfounded),
                coalesce(min(e.decided_at) FILTER (WHERE e.unfounded <> 'counted')
                         < r.received_at, false)
         FROM moderation.reports r LEFT JOIN (
                  SELECT o.report_id, o.reporter, o.case_id, d.decided_at,
                         CASE WHEN o.unfounded_lifted_at IS NULL THEN o.unfounded END AS unfounded
                  FROM moderation.reports o JOIN moderation.decisions d USING (case_id)
              ) e ON e.reporter = r.reporter AND e.case_id <> r.case_id
                     AND e.decided_at >= floor(extract(epoch FROM now()))::bigint - $2
         WHERE r.case_id = $1 AND r.reporter IS NOT NULL AND r.category <> ALL($3)
           AND NOT EXISTS (SELECT FROM moderation.ordered n JOIN moderation.orders o USING (order_id)
                           WHERE n.case_id = r.case_id AND o.holds)
         GROUP BY r.report_id",
    )
    .bind(&case_id[..])
    .bind(COMPLAINT_SECS)
    .bind(urgent.map(|category| category.as_str()).collect::<Vec<_>>())
    .fetch_all(conn)
    .await?;
    let record = |(report_id, reports, unfounded, warned)| {
        let possible = [
            (true, UnfoundedMeasure::Counted),
            (unfounded > 0, UnfoundedMeasure::Warned),
            (warned, UnfoundedMeasure::SetAside),
        ];
        let possible = possible.into_iter().filter(|(possible, _)| *possible);
        let record = ReporterRecord {
            reports,
            unfounded,
            measures: possible.map(|(_, measure)| measure).collect(),
        };
        Ok((id16(report_id)?, record))
    };
    rows.into_iter().map(record).collect()
}

/// Calls reports of the case `case_id` unfounded, as `marks` says. Refuses at
/// `/unfounded` what [`records`] does not allow. The reports and what their
/// reporters were told before are locked before that look, so a complaint that
/// lifts a warning commits first and counts, or waits.
pub(super) async fn mark(
    conn: &mut PgConnection,
    case_id: [u8; 16],
    marks: &Marks,
) -> Result<(), Failure> {
    if marks.is_empty() {
        return Ok(());
    }
    let ids: Vec<&[u8]> = marks.keys().map(|id| &id[..]).collect();
    sqlx::query(
        "SELECT FROM moderation.reports
         WHERE report_id IN (
             SELECT unnest($1::bytea[])
             UNION ALL
             SELECT e.report_id FROM moderation.reports r
                  JOIN moderation.reports e ON e.reporter = r.reporter
             WHERE r.report_id = ANY($1) AND e.unfounded IS NOT NULL)
         ORDER BY report_id FOR UPDATE",
    )
    .bind(ids)
    .execute(&mut *conn)
    .await?;
    let records = records(conn, case_id).await?;
    for (report_id, measure) in marks {
        let detail = match records.get(report_id) {
            Some(record) if record.measures.contains(measure) => {
                sqlx::query(
                    "UPDATE moderation.reports SET unfounded = $2, set_aside_until =
                         CASE $2 WHEN 'set_aside'
                         THEN floor(extract(epoch FROM now()))::bigint + $3 END
                     WHERE report_id = $1",
                )
                .bind(&report_id[..])
                .bind(measure.as_str())
                .bind(SET_ASIDE_SECS)
                .execute(&mut *conn)
                .await?;
                continue;
            }
            Some(_) => {
                "A warning takes an earlier report of the same account that was unfounded, and \
                 setting its reports aside a warning from before it sent this one."
            }
            None => {
                "Only a report of this case that came with an account and in no urgent category \
                 can be unfounded, and none while an order of an authority names the content."
            }
        };
        return Err(Failure::invalid_decision("/unfounded", detail));
    }
    Ok(())
}

/// The reports of the case `case_id` that its decision called unfounded.
pub(super) async fn marks_of(conn: &mut PgConnection, case_id: [u8; 16]) -> Result<Marks, Failure> {
    let rows: Vec<(Vec<u8>, String)> = sqlx::query_as(
        "SELECT report_id, unfounded FROM moderation.reports
         WHERE case_id = $1 AND unfounded IS NOT NULL",
    )
    .bind(&case_id[..])
    .fetch_all(conn)
    .await?;
    let mark = |(report_id, measure): (_, String)| {
        let measure = UnfoundedMeasure::parse(&measure);
        let measure = measure.ok_or(Failure::Internal("a stored measure is unknown"))?;
        Ok((id16(report_id)?, measure))
    };
    rows.into_iter().map(mark).collect()
}

/// Lifts what the decision of the case `case_id` said of its unfounded
/// reports, or of that of `reporter` alone, and what followed. Returns whether
/// there was any.
pub(super) async fn lift(
    conn: &mut PgConnection,
    case_id: &[u8; 16],
    reporter: Option<&[u8]>,
) -> Result<bool, Failure> {
    let lifted = sqlx::query(
        "UPDATE moderation.reports
         SET unfounded_lifted_at = floor(extract(epoch FROM now()))::bigint
         WHERE report_id IN (
             SELECT report_id FROM moderation.reports
             WHERE case_id = $1 AND ($2::bytea IS NULL OR reporter = $2)
               AND unfounded IS NOT NULL AND unfounded_lifted_at IS NULL
             ORDER BY report_id FOR UPDATE)",
    )
    .bind(&case_id[..])
    .bind(reporter)
    .execute(conn)
    .await?;
    Ok(lifted.rows_affected() > 0)
}

/// Lifts what earlier decisions said of unfounded reports of the content that
/// the case `case_id` removes now, and what followed: it had a ground after
/// all. Content whose words changed since is other content. Locks the reports
/// of all these cases at once, by report id.
pub(super) async fn lift_of_removed(
    conn: &mut PgConnection,
    case_id: &[u8; 16],
) -> Result<(), Failure> {
    sqlx::query(
        "WITH same AS (
             SELECT r.report_id
             FROM moderation.cases removed
                  JOIN moderation.cases c USING (kind, content_id)
                  JOIN moderation.reports r ON r.case_id = c.case_id
             WHERE removed.case_id = $1 ORDER BY r.report_id FOR UPDATE OF r)
         UPDATE moderation.reports
         SET unfounded_lifted_at = floor(extract(epoch FROM now()))::bigint
         WHERE report_id IN (SELECT report_id FROM same)
           AND unfounded IS NOT NULL AND unfounded_lifted_at IS NULL",
    )
    .bind(&case_id[..])
    .execute(conn)
    .await?;
    Ok(())
}

/// Refuses a new report of `reporter` in `category` with `reports_set_aside`
/// while the hub sets their reports aside. One in an urgent category always
/// goes through.
pub(super) async fn refuse_set_aside(
    conn: &mut PgConnection,
    reporter: Option<&AccountId>,
    category: Category,
) -> Result<(), Failure> {
    let Some(reporter) = reporter.filter(|_| !category.urgent()) else {
        return Ok(());
    };
    let until: Option<i64> = sqlx::query_scalar(
        "SELECT max(set_aside_until) FROM moderation.reports
         WHERE reporter = $1 AND unfounded_lifted_at IS NULL
           AND set_aside_until > floor(extract(epoch FROM now()))::bigint",
    )
    .bind(&reporter.as_bytes()[..])
    .fetch_one(conn)
    .await?;
    let Some(until) = until.and_then(|until| u64::try_from(until).ok()) else {
        return Ok(());
    };
    Err(Failure::Problem(
        Problem::new(Code::ReportsSetAside.status())
            .with_code(Code::ReportsSetAside.as_str())
            .with_detail(
                "A moderator set the reports of this account aside until the time in until. A \
                 report of child sexual abuse, of violence or a threat of it, or of self-harm \
                 still goes through.",
            )
            .with_until(UnixTime::from_secs(until)),
    ))
}
