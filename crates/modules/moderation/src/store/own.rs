//! What an author and a reporter read of the decisions that concern them.

use std::collections::HashMap;

use sqlx::PgPool;
use ws_protocol::AccountId;

use super::complaints::{ComplaintDecided, Lodged, complaint_decided};
use super::decisions::{Decided, decided};
use super::{Content, PAGE, Received, content, id16, received};
use crate::error::Failure;
use crate::{Complaint, Ground, Outcome, Party, StartedBy, hex};

/// A decision that restricts content of its author, with what it names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Statement {
    pub(crate) case_id: [u8; 16],
    pub(crate) content: Content,
    pub(crate) decided: Decided,
    pub(crate) complaint: Complaint,
    /// When a moderator reversed the decision on a complaint, if one did.
    pub(crate) reversed_at: Option<i64>,
}

/// A position in a list that runs newest first: a time and an id, the
/// list sorted by the first, then the second. An author's statements use
/// the decision's time and its case id, a reporter's reports the time
/// received and the report id.
pub(crate) type TimePosition = (i64, [u8; 16]);

/// Up to [`PAGE`] decisions that restrict content `author` wrote, after
/// `after`, newest first: a removal that withheld their post or comment.
/// A decision of no action restricts nothing, and a removal of content
/// that was gone before it restricted nothing the author had not removed
/// themselves.
/// Reads the decisions and the cases, never the reports, and writes
/// nothing.
pub(crate) async fn statements(
    pool: &PgPool,
    author: &AccountId,
    after: Option<TimePosition>,
) -> Result<Vec<Statement>, Failure> {
    // Kind, content id, post id and case id, then the columns of a
    // decision but `withheld`, which the query asks to be true.
    type StatementRow = (
        String,
        Vec<u8>,
        Option<Vec<u8>>,
        Vec<u8>,
        String,
        Option<String>,
        Option<String>,
        Option<String>,
        String,
        String,
        bool,
        String,
        Option<i64>,
        Vec<u8>,
        i64,
        bool,
    );
    let (decided_at, case_id) = after.unzip();
    let rows: Vec<StatementRow> = sqlx::query_as(
        "SELECT c.kind, c.content_id, c.post_id, d.case_id, d.outcome, d.ground, d.law, d.rule,
                d.explanation, d.started_by, d.automated, d.reach, d.ends_at, d.staff,
                d.decided_at, d.delist_media
         FROM moderation.decisions d JOIN moderation.cases c USING (case_id)
         WHERE c.author = $1 AND (d.withheld OR c.started_by = 'appeal')
           AND ($2::bigint IS NULL OR (d.decided_at, d.case_id) < ($2, $3))
         ORDER BY d.decided_at DESC, d.case_id DESC
         LIMIT $4",
    )
    .bind(&author.as_bytes()[..])
    .bind(decided_at)
    .bind(case_id.as_ref().map(|id| &id[..]))
    .bind(PAGE)
    .fetch_all(pool)
    .await?;
    let case_ids: Vec<Vec<u8>> = rows.iter().map(|row| row.3.clone()).collect();
    let reversed = reversals(pool, &case_ids).await?;
    let lodged = lodged(pool, Party::Author, author, case_ids).await?;
    rows.into_iter()
        .map(
            |(
                kind,
                content_id,
                post_id,
                case_id,
                outcome,
                ground,
                law,
                rule,
                explanation,
                started_by,
                automated,
                reach,
                ends_at,
                staff,
                decided_at,
                delist_media,
            )| {
                let is_appeal = started_by == StartedBy::Appeal.as_str();
                let complaint = if is_appeal {
                    Complaint::NotAvailable
                } else {
                    complaint(lodged.get(&case_id).cloned())
                };
                let reversed_at = reversed.get(&case_id).copied();
                Ok(Statement {
                    reversed_at,
                    case_id: id16(case_id)?,
                    content: content(&kind, author.as_bytes().to_vec(), &content_id, post_id)?,
                    complaint,
                    decided: decided((
                        outcome,
                        ground,
                        law,
                        rule,
                        explanation,
                        started_by,
                        automated,
                        reach,
                        ends_at,
                        staff,
                        decided_at,
                        delist_media,
                        true,
                    ))?,
                })
            },
        )
        .collect()
}

/// What a reporter learns of their report's case: its decision, without
/// the law, the rule, the explanation, the delisting or the moderator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// No action.
    NoAction,
    /// The moderator decided that the content is removed, on this
    /// ground, also when it was gone before the decision.
    Removed(Ground),
}

impl Verdict {
    /// The verdict of a stored outcome and ground.
    fn parse(outcome: &str, ground: Option<String>) -> Result<Self, Failure> {
        let inconsistent = || Failure::Internal("a stored decision is inconsistent");
        let ground = ground
            .map(|g| Ground::parse(&g).ok_or_else(inconsistent))
            .transpose()?;
        match (Outcome::parse(outcome), ground) {
            (Some(Outcome::NoAction), None) => Ok(Self::NoAction),
            (Some(Outcome::Removed), Some(ground)) => Ok(Self::Removed(ground)),
            _ => Err(inconsistent()),
        }
    }
}

/// The decision that holds in place of a reporter's decision of no action
/// that a complaint reversed: the removal the reversal made, when, and
/// when a complaint reversed that in turn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Replacement {
    pub(crate) verdict: Verdict,
    pub(crate) decided_at: i64,
    pub(crate) reversed_at: Option<i64>,
}

/// The decision of a report's case as its reporter reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OwnDecision {
    pub(crate) verdict: Verdict,
    pub(crate) automated: bool,
    pub(crate) decided_at: i64,
    /// Where the reporter's own complaint against it stands.
    pub(crate) complaint: Complaint,
    /// When a complaint reversed it, if one did.
    pub(crate) reversed_at: Option<i64>,
    pub(crate) replaced_by: Option<Replacement>,
}

/// A report as its reporter reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OwnReport {
    pub(crate) received: Received,
    /// What the report named; its author is not the reporter's to read.
    pub(crate) content: Content,
    /// The decision of the report's case, or `None` while the case is
    /// open.
    pub(crate) decision: Option<OwnDecision>,
}

/// Up to [`PAGE`] reports `reporter` sent, after `after`, newest first,
/// each with the decision of its own case. Reads no other report, and
/// writes nothing.
pub(crate) async fn own_reports(
    pool: &PgPool,
    reporter: &AccountId,
    after: Option<TimePosition>,
) -> Result<Vec<OwnReport>, Failure> {
    // Report id, time received, case id, what the case names, then
    // outcome, ground, automated and time of the decision, if any.
    type OwnRow = (
        Vec<u8>,
        i64,
        Vec<u8>,
        String,
        Vec<u8>,
        Vec<u8>,
        Option<Vec<u8>>,
        Option<String>,
        Option<String>,
        Option<bool>,
        Option<i64>,
    );
    let (received_at, report_id) = after.unzip();
    let rows: Vec<OwnRow> = sqlx::query_as(
        "SELECT r.report_id, r.received_at, r.case_id,
                c.kind, c.author, c.content_id, c.post_id,
                d.outcome, d.ground, d.automated, d.decided_at
         FROM moderation.reports r JOIN moderation.cases c USING (case_id)
              LEFT JOIN moderation.decisions d USING (case_id)
         WHERE r.reporter = $1
           AND ($2::bigint IS NULL OR (r.received_at, r.report_id) < ($2, $3))
         ORDER BY r.received_at DESC, r.report_id DESC
         LIMIT $4",
    )
    .bind(&reporter.as_bytes()[..])
    .bind(received_at)
    .bind(report_id.as_ref().map(|id| &id[..]))
    .bind(PAGE)
    .fetch_all(pool)
    .await?;
    let case_ids: Vec<Vec<u8>> = rows.iter().map(|row| row.2.clone()).collect();
    let reversed = reversals(pool, &case_ids).await?;
    let replaced = replacements(pool, &case_ids).await?;
    let lodged = lodged(pool, Party::Reporter, reporter, case_ids).await?;
    let inconsistent = || Failure::Internal("a stored decision is inconsistent");
    rows.into_iter()
        .map(
            |(
                id,
                at,
                case_id,
                kind,
                author,
                content_id,
                post_id,
                outcome,
                ground,
                automated,
                decided_at,
            )| {
                let decision = match (outcome, automated, decided_at) {
                    (None, None, None) if ground.is_none() => None,
                    (Some(outcome), Some(automated), Some(at)) => Some(OwnDecision {
                        verdict: Verdict::parse(&outcome, ground)?,
                        automated,
                        decided_at: at,
                        complaint: complaint(lodged.get(&case_id).cloned()),
                        reversed_at: reversed.get(&case_id).copied(),
                        replaced_by: replaced.get(&case_id).copied(),
                    }),
                    _ => return Err(inconsistent()),
                };
                Ok(OwnReport {
                    received: received((id, at))?,
                    content: content(&kind, author, &content_id, post_id)?,
                    decision,
                })
            },
        )
        .collect()
}

/// The removal a reversal made in place of the decision of each of
/// `case_ids`, by case id; a decision no reversal replaced is left out.
/// Says nothing of who complained.
async fn replacements(
    pool: &PgPool,
    case_ids: &[Vec<u8>],
) -> Result<HashMap<Vec<u8>, Replacement>, Failure> {
    // The contested case id, the removal's case id, outcome, ground and
    // time.
    type Row = (Vec<u8>, Vec<u8>, String, Option<String>, i64);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT k.case_id, d.case_id, d.outcome, d.ground, d.decided_at
         FROM moderation.complaints k
              JOIN moderation.cases r ON r.complaint_id = k.complaint_id
              JOIN moderation.decisions d ON d.case_id = r.case_id
         WHERE k.case_id = ANY($1)",
    )
    .bind(case_ids)
    .fetch_all(pool)
    .await?;
    let removals: Vec<Vec<u8>> = rows.iter().map(|row| row.1.clone()).collect();
    let reversed = reversals(pool, &removals).await?;
    rows.into_iter()
        .map(|(contested, removal, outcome, ground, decided_at)| {
            let replacement = Replacement {
                verdict: Verdict::parse(&outcome, ground)?,
                decided_at,
                reversed_at: reversed.get(&removal).copied(),
            };
            Ok((contested, replacement))
        })
        .collect()
}

/// Where the reader's complaint about a decision stands: decided once a
/// moderator decided it, lodged before, possible if they lodged none. The
/// hub takes a complaint against a decision at any time.
pub(crate) fn complaint(lodged: Option<(Lodged, Option<ComplaintDecided>)>) -> Complaint {
    match lodged {
        Some((lodged, None)) => Complaint::Lodged {
            complaint_id: hex(&lodged.complaint_id),
            lodged_at: lodged.received_at,
        },
        Some((lodged, Some(decided))) => Complaint::Decided {
            complaint_id: hex(&lodged.complaint_id),
            lodged_at: lodged.received_at,
            outcome: decided.outcome,
            decided_at: decided.decided_at,
            reasons: decided.reasons,
        },
        None => Complaint::Possible,
    }
}

/// The complaints of `party` by `complainant` against the decisions of
/// `case_ids`, by case id, each with its decision once made.
async fn lodged(
    pool: &PgPool,
    party: Party,
    complainant: &AccountId,
    case_ids: Vec<Vec<u8>>,
) -> Result<HashMap<Vec<u8>, (Lodged, Option<ComplaintDecided>)>, Failure> {
    type Row = (
        Vec<u8>,
        Vec<u8>,
        i64,
        Option<String>,
        Option<String>,
        Option<Vec<u8>>,
        Option<bool>,
        Option<i64>,
    );
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT case_id, complaint_id, received_at, outcome, reasons, staff, same_moderator, decided_at
         FROM moderation.complaints
         WHERE party = $1 AND complainant = $2 AND case_id = ANY($3)",
    )
    .bind(party.as_str())
    .bind(&complainant.as_bytes()[..])
    .bind(case_ids)
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|(case_id, id, received_at, o, r, s, m, d)| {
            let lodged = Lodged {
                complaint_id: id16(id)?,
                received_at,
            };
            Ok((case_id, (lodged, complaint_decided((o, r, s, m, d, None))?)))
        })
        .collect()
}

/// When a moderator reversed the decision of each of `case_ids` on a
/// complaint, by case id; a decision that stands is left out. Says
/// nothing of who complained.
async fn reversals(pool: &PgPool, case_ids: &[Vec<u8>]) -> Result<HashMap<Vec<u8>, i64>, Failure> {
    let rows: Vec<(Vec<u8>, i64)> = sqlx::query_as(
        "SELECT case_id, min(decided_at) FROM moderation.complaints
         WHERE outcome = 'reversed' AND case_id = ANY($1) GROUP BY case_id",
    )
    .bind(case_ids)
    .fetch_all(pool)
    .await?;
    Ok(rows.into_iter().collect())
}
