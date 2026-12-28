//! What moderators told the police about a case.

use sqlx::types::Json;
use sqlx::{PgConnection, PgPool};
use ws_core::{StaffAction, StaffCaller, StaffLog, StaffLogEntry, StaffResource};

use super::{Written, begin, db_now};
use crate::error::{Code, Failure};
use crate::{CrimeReport, CrimeReportView};

/// Notes `report` beside the case `case_id` and writes `crime_report` with
/// `caller` to the staff log. The same note again finds the first, whoever
/// wrote it: the case row makes the two wait for each other.
pub(crate) async fn note_crime_report(
    pool: &PgPool,
    log: &dyn StaffLog,
    caller: StaffCaller,
    case_id: [u8; 16],
    report: &CrimeReport,
) -> Result<Written<CrimeReportView>, Failure> {
    let mut tx = begin(pool).await?;
    let case = sqlx::query("SELECT FROM moderation.cases WHERE case_id = $1 FOR UPDATE")
        .bind(&case_id[..])
        .fetch_optional(&mut *tx)
        .await?;
    if case.is_none() {
        return Err(Failure::refuse(Code::CaseNotFound, "No case has this id."));
    }
    let now = db_now(&mut tx).await?;
    if report.reported_at > now {
        let detail = "Something is reported before it is noted.";
        return Err(Failure::invalid("/reported_at", detail));
    }
    let same = |note: &CrimeReportView| note.report == *report;
    if let Some(first) = crime_reports(&mut tx, case_id)
        .await?
        .into_iter()
        .find(same)
    {
        return Ok(Written::Existing(first));
    }
    sqlx::query(
        "INSERT INTO moderation.crime_reports
             (case_id, authority, reference, reported_at, sent, staff, noted_at)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(&case_id[..])
    .bind(&report.authority)
    .bind(&report.reference)
    .bind(report.reported_at)
    .bind(&report.sent)
    .bind(&caller.staff().as_bytes()[..])
    .bind(now)
    .execute(&mut *tx)
    .await?;
    let entry = StaffLogEntry {
        action: StaffAction::CrimeReport,
        resource: StaffResource::Case(case_id),
    };
    log.append(&mut tx, caller, entry).await?;
    tx.commit().await?;
    Ok(Written::New(CrimeReportView {
        staff: crate::hex(caller.staff().as_bytes()),
        noted_at: now,
        report: report.clone(),
    }))
}

/// What was noted of the case `case_id`, the first note first.
pub(super) async fn crime_reports(
    conn: &mut PgConnection,
    case_id: [u8; 16],
) -> Result<Vec<CrimeReportView>, Failure> {
    let rows: Vec<Json<CrimeReportView>> = sqlx::query_scalar(
        "SELECT jsonb_build_object('staff', encode(staff, 'hex'), 'noted_at', noted_at,
                    'report', jsonb_build_object('authority', authority, 'reference', reference,
                                                 'reported_at', reported_at, 'sent', sent))
         FROM moderation.crime_reports WHERE case_id = $1 ORDER BY seq",
    )
    .bind(&case_id[..])
    .fetch_all(conn)
    .await?;
    Ok(rows.into_iter().map(|Json(note)| note).collect())
}
