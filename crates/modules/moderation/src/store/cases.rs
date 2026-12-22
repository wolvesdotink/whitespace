//! What staff read: the queue, a case, and the comment a case names.

use sqlx::{PgConnection, PgPool};
use ws_core::{
    AccountStanding, CommentStanding, HeldComment, PublishedComments, StaffAction, StaffCaller,
    StaffLog, StaffLogEntry, StaffResource,
};
use ws_protocol::AccountId;

use super::complaints::{ComplaintDecided, complaint_decided};
use super::decisions::{Decided, decision_of};
use super::{Content, PAGE, begin, content, id16};
use crate::error::{Code, Failure};
use crate::{CaseState, Category, Ground, Party, StartedBy};

/// A case as the queue lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Queued {
    pub(crate) case_id: [u8; 16],
    pub(crate) content: Content,
    pub(crate) started_by: StartedBy,
    pub(crate) opened_at: i64,
    pub(crate) reports: i64,
    pub(crate) illegal: bool,
    pub(crate) seq: i64,
}

/// A position in the queue: whether the case has an `illegal` report, and
/// its seq. The queue sorts by the first, `illegal` before the rest, then
/// by the second.
pub(crate) type Position = (bool, i64);

/// The columns of a queued case.
type QueuedRow = (
    Vec<u8>,
    String,
    Vec<u8>,
    Vec<u8>,
    Option<Vec<u8>>,
    String,
    i64,
    i64,
    bool,
    i64,
);

/// Up to [`PAGE`] open cases after `after`, in the queue's order.
pub(crate) async fn queue(pool: &PgPool, after: Option<Position>) -> Result<Vec<Queued>, Failure> {
    // Each half walks the open cases in the order of `seq` and stops at a
    // full page, so no page sorts the whole queue. An appeal's case has no
    // reports and stands in the second half.
    let (illegal, seq) = after.unwrap_or((true, 0));
    let rows: Vec<QueuedRow> = sqlx::query_as(
        "WITH page AS (
             (SELECT c.*, true AS illegal FROM moderation.cases c
              WHERE c.state = 'open' AND $1 AND c.seq > $2
                AND EXISTS (SELECT FROM moderation.reports r
                            WHERE r.case_id = c.case_id AND r.ground = 'illegal')
              ORDER BY c.seq LIMIT $3)
             UNION ALL
             (SELECT c.*, false FROM moderation.cases c
              WHERE c.state = 'open' AND c.seq > CASE WHEN $1 THEN 0 ELSE $2 END
                AND NOT EXISTS (SELECT FROM moderation.reports r
                                WHERE r.case_id = c.case_id AND r.ground = 'illegal')
              ORDER BY c.seq LIMIT $3))
         SELECT case_id, kind, author, content_id, post_id, started_by, opened_at,
                (SELECT count(*) FROM moderation.reports r WHERE r.case_id = page.case_id),
                illegal, seq
         FROM page ORDER BY NOT illegal, seq LIMIT $3",
    )
    .bind(illegal)
    .bind(seq)
    .bind(PAGE)
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(
            |(
                case_id,
                kind,
                author,
                content_id,
                post_id,
                started_by,
                opened_at,
                reports,
                illegal,
                seq,
            )| {
                Ok(Queued {
                    case_id: id16(case_id)?,
                    content: content(&kind, author, &content_id, post_id)?,
                    started_by: StartedBy::parse(&started_by)
                        .ok_or(Failure::Internal("a stored started_by is unknown"))?,
                    opened_at,
                    reports,
                    illegal,
                    seq,
                })
            },
        )
        .collect()
}

/// A case with its reports, as a moderator reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Case {
    pub(crate) case_id: [u8; 16],
    pub(crate) content: Content,
    pub(crate) started_by: StartedBy,
    pub(crate) state: CaseState,
    pub(crate) opened_at: i64,
    pub(crate) reports: Vec<CaseReport>,
    pub(crate) decision: Option<Decided>,
    /// The complaints against the decision, without the complainant's
    /// account.
    pub(crate) complaints: Vec<CaseComplaint>,
}

/// A complaint as a moderator reads it in its case.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CaseComplaint {
    pub(crate) complaint_id: [u8; 16],
    pub(crate) party: Party,
    pub(crate) received_at: i64,
    pub(crate) explanation: String,
    pub(crate) decided: Option<ComplaintDecided>,
}

/// A report of a case, without the reporter's account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CaseReport {
    pub(crate) report_id: [u8; 16],
    pub(crate) received_at: i64,
    pub(crate) category: Category,
    pub(crate) ground: Ground,
    pub(crate) explanation: String,
    pub(crate) contact: Option<(String, String)>,
}

/// The columns of a report: id, time, category, ground, explanation, name
/// and email address.
pub(crate) type ReportRow = (
    Vec<u8>,
    i64,
    String,
    String,
    String,
    Option<String>,
    Option<String>,
);

pub(crate) fn case_report(
    (report_id, received_at, category, ground, explanation, name, email): ReportRow,
) -> Result<CaseReport, Failure> {
    Ok(CaseReport {
        report_id: id16(report_id)?,
        received_at,
        category: Category::parse(&category)
            .ok_or(Failure::Internal("a stored category is unknown"))?,
        ground: Ground::parse(&ground).ok_or(Failure::Internal("a stored ground is unknown"))?,
        explanation,
        contact: name.zip(email),
    })
}

/// The case `case_id` with its reports, oldest first, or `None`. Writes
/// the entry `case_read` with `caller` to the staff log in the same
/// transaction, so the read is answered only once its entry committed.
pub(crate) async fn read_case(
    pool: &PgPool,
    log: &dyn StaffLog,
    caller: StaffCaller,
    case_id: [u8; 16],
) -> Result<Option<Case>, Failure> {
    let mut tx = begin(pool).await?;
    type CaseRow = (
        String,
        Vec<u8>,
        Vec<u8>,
        Option<Vec<u8>>,
        String,
        String,
        i64,
    );
    let row: Option<CaseRow> = sqlx::query_as(
        "SELECT kind, author, content_id, post_id, started_by, state, opened_at
         FROM moderation.cases WHERE case_id = $1",
    )
    .bind(&case_id[..])
    .fetch_optional(&mut *tx)
    .await?;
    let Some((kind, author, content_id, post_id, started_by, state, opened_at)) = row else {
        return Ok(None);
    };
    let reports: Vec<ReportRow> = sqlx::query_as(
        "SELECT report_id, received_at, category, ground, explanation, name, email
         FROM moderation.reports WHERE case_id = $1 ORDER BY seq",
    )
    .bind(&case_id[..])
    .fetch_all(&mut *tx)
    .await?;
    let case = Case {
        case_id,
        content: content(&kind, author, &content_id, post_id)?,
        started_by: StartedBy::parse(&started_by)
            .ok_or(Failure::Internal("a stored started_by is unknown"))?,
        state: CaseState::parse(&state).ok_or(Failure::Internal("a stored state is unknown"))?,
        opened_at,
        reports: reports
            .into_iter()
            .map(case_report)
            .collect::<Result<_, _>>()?,
        decision: decision_of(&mut tx, case_id).await?,
        complaints: complaints_of(&mut tx, case_id).await?,
    };
    let entry = StaffLogEntry {
        action: StaffAction::CaseRead,
        resource: StaffResource::Case(case_id),
    };
    log.append(&mut tx, caller, entry).await?;
    tx.commit().await?;
    Ok(Some(case))
}

/// The comment the case `case_id` names, with its writer, as the comments
/// module holds it now, `None` when it is gone or its writer's account was
/// deleted. A held or sent-back comment is answered for an appeal alone.
/// Writes the entry `case_read` with `caller` to the staff log in
/// the same transaction, as [`read_case`] does. Refuses an unknown case
/// with `case_not_found` and a case of a post with `comment_not_found`,
/// and then writes nothing.
pub(crate) async fn read_case_comment(
    pool: &PgPool,
    log: &dyn StaffLog,
    comments: &dyn PublishedComments,
    standing: &dyn AccountStanding,
    caller: StaffCaller,
    case_id: [u8; 16],
) -> Result<(AccountId, Option<HeldComment>), Failure> {
    let mut tx = begin(pool).await?;
    type CaseRow2 = (String, Vec<u8>, Vec<u8>, Option<Vec<u8>>, String);
    let row: Option<CaseRow2> = sqlx::query_as(
        "SELECT kind, author, content_id, post_id, started_by
         FROM moderation.cases WHERE case_id = $1",
    )
    .bind(&case_id[..])
    .fetch_optional(&mut *tx)
    .await?;
    let (kind, author, content_id, post_id, started_by) =
        row.ok_or(Failure::refuse(Code::CaseNotFound, "No case has this id."))?;
    let named = content(&kind, author, &content_id, post_id)?;
    let comment_id = named.comment_id.ok_or(Failure::refuse(
        Code::CommentNotFound,
        "The case names a post, not a comment.",
    ))?;
    let of_appeal = started_by == StartedBy::Appeal.as_str();
    let writer_deleted = !standing.deleted(&mut tx, &[named.author]).await?.is_empty();
    let held = match writer_deleted {
        true => None,
        false => comments
            .held_comment(&mut tx, &comment_id)
            .await?
            .filter(|held| match held.standing {
                CommentStanding::Published
                | CommentStanding::Hidden
                | CommentStanding::Withheld => true,
                CommentStanding::Held | CommentStanding::Rephrase => of_appeal,
            }),
    };
    let entry = StaffLogEntry {
        action: StaffAction::CaseRead,
        resource: StaffResource::Case(case_id),
    };
    log.append(&mut tx, caller, entry).await?;
    tx.commit().await?;
    Ok((named.author, held))
}

/// The complaints against the decision of `case_id`, in the order
/// received, each with its decision once a moderator made it.
async fn complaints_of(
    conn: &mut PgConnection,
    case_id: [u8; 16],
) -> Result<Vec<CaseComplaint>, Failure> {
    type Row = (
        Vec<u8>,
        String,
        i64,
        String,
        Option<String>,
        Option<String>,
        Option<Vec<u8>>,
        Option<bool>,
        Option<i64>,
        Option<Vec<u8>>,
    );
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT k.complaint_id, k.party, k.received_at, k.explanation, k.outcome, k.reasons,
                k.staff, k.same_moderator, k.decided_at, r.case_id
         FROM moderation.complaints k
              LEFT JOIN moderation.cases r ON r.complaint_id = k.complaint_id
         WHERE k.case_id = $1 ORDER BY k.seq",
    )
    .bind(&case_id[..])
    .fetch_all(conn)
    .await?;
    rows.into_iter()
        .map(|(id, party, received_at, explanation, o, r, s, m, d, c)| {
            Ok(CaseComplaint {
                complaint_id: id16(id)?,
                party: Party::parse(&party)
                    .ok_or(Failure::Internal("a stored party is unknown"))?,
                received_at,
                explanation,
                decided: complaint_decided((o, r, s, m, d, c))?,
            })
        })
        .collect()
}
