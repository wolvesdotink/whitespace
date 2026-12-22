//! Complaints against decisions, and their decisions.

use sqlx::PgPool;
use ws_core::{
    AccountStanding, StaffAction, StaffCaller, StaffId, StaffLog, StaffLogEntry, StaffResource,
};
use ws_protocol::AccountId;

use super::decisions::{Decision, Restrictions, decision_of, log_decision, refuse_delisting};
use super::reversal::{Removed, Reversal, remove_on_reversal};
use super::{PAGE, Written, begin, content, db_now, id16, lock_active, random_id};
use crate::error::{Code, Failure};
use crate::{ComplaintOutcome, Outcome, Party, hex};

/// A moderator's decision of a complaint.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ComplaintDecided {
    pub(crate) outcome: ComplaintOutcome,
    pub(crate) reasons: String,
    pub(crate) staff: StaffId,
    /// Whether the moderator of the case's decision decided the complaint.
    pub(crate) same_moderator: bool,
    pub(crate) decided_at: i64,
    /// The case whose decision removed the post on this reversal of a
    /// reporter's complaint, if it removed it.
    pub(crate) removal_case: Option<[u8; 16]>,
}

/// The columns of a complaint's decision: outcome, reasons, staff, same
/// moderator and time, all null while it is open, and the case whose
/// decision names the complaint.
type ComplaintDecidedRow = (
    Option<String>,
    Option<String>,
    Option<Vec<u8>>,
    Option<bool>,
    Option<i64>,
    Option<Vec<u8>>,
);

pub(super) fn complaint_decided(
    (outcome, reasons, staff, same_moderator, decided_at, removal): ComplaintDecidedRow,
) -> Result<Option<ComplaintDecided>, Failure> {
    let inconsistent = || Failure::Internal("a stored complaint decision is inconsistent");
    match (outcome, reasons, staff, same_moderator, decided_at) {
        (None, None, None, None, None) => Ok(None),
        (Some(outcome), Some(reasons), Some(staff), Some(same_moderator), Some(decided_at)) => {
            Ok(Some(ComplaintDecided {
                outcome: ComplaintOutcome::parse(&outcome).ok_or_else(inconsistent)?,
                reasons,
                staff: StaffId::from_bytes(id16(staff)?),
                same_moderator,
                decided_at,
                removal_case: removal.map(id16).transpose()?,
            }))
        }
        _ => Err(inconsistent()),
    }
}

/// A complaint the hub holds: its id and when the hub received it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Lodged {
    pub(crate) complaint_id: [u8; 16],
    pub(crate) received_at: i64,
}

/// The decision a complaint names, by what the complainant holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Contested {
    /// The case id of a statement of reasons: the author's complaint.
    Case([u8; 16]),
    /// The report id of the complainant's report: the reporter's
    /// complaint against the decision of its case.
    Report([u8; 16]),
}

/// Takes the complaint of `complainant` against the decision `contested`
/// names, or finds their earlier complaint against it. A decision that is
/// not the complainant's to contest is refused as one that does not exist.
pub(crate) async fn complain(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    complainant: &AccountId,
    contested: Contested,
    explanation: &str,
) -> Result<Written<Lodged>, Failure> {
    let mut tx = begin(pool).await?;
    lock_active(&mut tx, standing, complainant, &[]).await?;
    let (party, id, sql) = match contested {
        Contested::Case(case_id) => (
            Party::Author,
            case_id,
            "SELECT d.case_id
             FROM moderation.decisions d JOIN moderation.cases c USING (case_id)
             WHERE d.case_id = $1 AND c.author = $2 AND d.withheld",
        ),
        Contested::Report(report_id) => (
            Party::Reporter,
            report_id,
            "SELECT d.case_id
             FROM moderation.reports r JOIN moderation.decisions d USING (case_id)
             WHERE r.report_id = $1 AND r.reporter = $2",
        ),
    };
    let found: Option<Vec<u8>> = sqlx::query_scalar(sql)
        .bind(&id[..])
        .bind(&complainant.as_bytes()[..])
        .fetch_optional(&mut *tx)
        .await?;
    let Some(case_id) = found else {
        return Err(Failure::refuse(
            Code::DecisionNotFound,
            "No decision with this id is yours to complain about.",
        ));
    };
    let now = db_now(&mut tx).await?;
    let inserted: Option<(Vec<u8>, i64)> = sqlx::query_as(
        "INSERT INTO moderation.complaints
             (complaint_id, case_id, party, complainant, received_at, explanation, state)
         VALUES ($1, $2, $3, $4, $5, $6, 'open')
         ON CONFLICT (case_id, party, complainant) DO NOTHING
         RETURNING complaint_id, received_at",
    )
    .bind(&random_id()?[..])
    .bind(&case_id)
    .bind(party.as_str())
    .bind(&complainant.as_bytes()[..])
    .bind(now)
    .bind(explanation)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((id, received_at)) = inserted {
        tx.commit().await?;
        return Ok(Written::New(Lodged {
            complaint_id: id16(id)?,
            received_at,
        }));
    }
    let (id, received_at): (Vec<u8>, i64) = sqlx::query_as(
        "SELECT complaint_id, received_at FROM moderation.complaints
         WHERE case_id = $1 AND party = $2 AND complainant = $3",
    )
    .bind(&case_id)
    .bind(party.as_str())
    .bind(&complainant.as_bytes()[..])
    .fetch_one(&mut *tx)
    .await?;
    Ok(Written::Existing(Lodged {
        complaint_id: id16(id)?,
        received_at,
    }))
}

/// An open complaint as staff list it: its id, its case, who lodged it,
/// when, and its place in the order received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpenComplaint {
    pub(crate) complaint_id: [u8; 16],
    pub(crate) case_id: [u8; 16],
    pub(crate) party: Party,
    pub(crate) received_at: i64,
    pub(crate) seq: i64,
}

/// Up to [`PAGE`] open complaints after the seq `after`, oldest first.
pub(crate) async fn open_complaints(
    pool: &PgPool,
    after: Option<i64>,
) -> Result<Vec<OpenComplaint>, Failure> {
    // Complaint id, case id, party, time received and seq.
    type Row = (Vec<u8>, Vec<u8>, String, i64, i64);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT complaint_id, case_id, party, received_at, seq FROM moderation.complaints
         WHERE state = 'open' AND seq > $1 ORDER BY seq LIMIT $2",
    )
    .bind(after.unwrap_or(0))
    .bind(PAGE)
    .fetch_all(pool)
    .await?;
    rows.into_iter()
        .map(|(complaint_id, case_id, party, received_at, seq)| {
            Ok(OpenComplaint {
                complaint_id: id16(complaint_id)?,
                case_id: id16(case_id)?,
                party: Party::parse(&party)
                    .ok_or(Failure::Internal("a stored party is unknown"))?,
                received_at,
                seq,
            })
        })
        .collect()
}

/// What a moderator decides of a complaint, as the route checked it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ComplaintRuling {
    pub(crate) outcome: ComplaintOutcome,
    pub(crate) reasons: String,
    /// The removal of the post that a reversal of a reporter's complaint
    /// against no action makes, checked as a case's removal.
    pub(crate) removal: Option<Decision>,
}

/// Attempts of [`decide_complaint`]: one retries only when a report or a
/// decision of no action changed the post's open case between the read
/// and the post id lock, which a second attempt sees. After the last the
/// moderator is told to ask again.
const ATTEMPTS: usize = 3;

/// Decides the complaint `complaint_id` for `caller`, on one transaction:
/// for a reversal of the author's complaint lifts the case's withholding
/// of the post or the comment through `with`; for a reversal of a
/// reporter's complaint against no action removes the post or the
/// comment as a case's decision does (see
/// [`remove_on_reversal`]); then stores the decision and appends the
/// staff log entries, `complaint_decide` last. A reporter's complaint
/// against a removal is refused a reversal with `reversal_not_built`. If
/// the complaint is decided already, answers that decision when `caller`
/// sent the same one, and refuses with `complaint_decided` otherwise,
/// changing nothing, whatever the ruling would do to an open complaint.
/// Answers [`Failure::Busy`] when the post's open case changed on every
/// attempt.
pub(crate) async fn decide_complaint(
    pool: &PgPool,
    with: &Restrictions<'_>,
    log: &dyn StaffLog,
    caller: StaffCaller,
    complaint_id: [u8; 16],
    ruling: &ComplaintRuling,
) -> Result<Written<ComplaintDecided>, Failure> {
    for _ in 0..ATTEMPTS {
        let decided = decide_complaint_once(pool, with, log, caller, complaint_id, ruling).await?;
        if let Some(decided) = decided {
            return Ok(decided);
        }
    }
    Err(Failure::Busy)
}

/// One attempt of [`decide_complaint`], or `None` to try again.
async fn decide_complaint_once(
    pool: &PgPool,
    with: &Restrictions<'_>,
    log: &dyn StaffLog,
    caller: StaffCaller,
    complaint_id: [u8; 16],
    ruling: &ComplaintRuling,
) -> Result<Option<Written<ComplaintDecided>>, Failure> {
    let mut tx = begin(pool).await?;
    // What a complaint names never changes, so it is read before the locks.
    // Case id, party, the case's content, the moderator and outcome of its
    // decision, and whether the complaint is decided, which never changes
    // back.
    type Row = (
        Vec<u8>,
        String,
        String,
        Vec<u8>,
        Vec<u8>,
        Option<Vec<u8>>,
        Vec<u8>,
        String,
        bool,
    );
    let row: Option<Row> = sqlx::query_as(
        "SELECT k.case_id, k.party, c.kind, c.author, c.content_id, c.post_id, d.staff, d.outcome,
                k.state = 'decided'
         FROM moderation.complaints k JOIN moderation.decisions d USING (case_id)
              JOIN moderation.cases c USING (case_id)
         WHERE k.complaint_id = $1",
    )
    .bind(&complaint_id[..])
    .fetch_optional(&mut *tx)
    .await?;
    let Some((case_id, party, kind, author, content_id, post_id, first_staff, contested, decided)) =
        row
    else {
        return Err(Failure::refuse(
            Code::ComplaintNotFound,
            "No complaint has this id.",
        ));
    };
    let case_id = id16(case_id)?;
    let content = content(&kind, author, &content_id, post_id)?;
    let party = Party::parse(&party).ok_or(Failure::Internal("a stored party is unknown"))?;
    let contested =
        Outcome::parse(&contested).ok_or(Failure::Internal("a stored outcome is unknown"))?;
    // The post id or the comment's row before the case and complaint rows,
    // as a decision of a case takes it before the case row. A decision that does not commit
    // lifts and withholds nothing. A decided complaint goes straight to the
    // complaint row, which answers the repeat or refuses.
    let removal = match (ruling.outcome, party, contested, &ruling.removal) {
        _ if decided => None,
        (ComplaintOutcome::Upheld, _, _, None) => None,
        (ComplaintOutcome::Reversed, Party::Reporter, Outcome::Removed, _) => {
            return Err(Failure::refuse(
                Code::ReversalNotBuilt,
                "A reporter's complaint against a removal can only be upheld: reversing it \
                 changes the ground of a removal that stands, which this version does not build.",
            ));
        }
        (ComplaintOutcome::Reversed, Party::Reporter, Outcome::NoAction, removal) => {
            if let Some(removal) = removal {
                refuse_delisting(&content, removal, "/removal/delist_media")?;
            }
            let reversal = Reversal {
                complaint_id,
                case_id,
                content: &content,
                removal: removal.as_ref(),
            };
            match remove_on_reversal(&mut tx, with, caller, &reversal).await? {
                Removed::Now(removal) => Some(removal),
                Removed::Before => None,
                Removed::Changed => return Ok(None),
            }
        }
        // An author's complaint is always against a removal that withheld
        // the post or the comment.
        (ComplaintOutcome::Reversed, Party::Author, _, None) => {
            match content.comment_id {
                Some(comment_id) => with.comments.lift(&mut tx, &comment_id, case_id).await?,
                None => with.posts.lift(&mut tx, &content.post_id, case_id).await?,
            }
            None
        }
        (ComplaintOutcome::Upheld, _, _, Some(_))
        | (ComplaintOutcome::Reversed, Party::Author, _, Some(_)) => {
            return Err(Failure::invalid_decision(
                "/removal",
                "Only a reversal of a reporter's complaint against no action removes the content.",
            ));
        }
        (
            ComplaintOutcome::Reversed,
            Party::Reporter,
            Outcome::AppealUpheld | Outcome::AppealRejected,
            _,
        ) => {
            return Err(Failure::Internal(
                "a reporter's complaint against an appeal decision should not exist",
            ));
        }
    };
    /// The complainant and the decision columns of a locked complaint.
    type Locked = (
        Option<Vec<u8>>,
        Option<String>,
        Option<String>,
        Option<Vec<u8>>,
        Option<bool>,
        Option<i64>,
        Option<Vec<u8>>,
    );
    let (complainant, c_outcome, c_reasons, c_staff, c_same_mod, c_at, c_removal): Locked =
        sqlx::query_as(
            "SELECT k.complainant, k.outcome, k.reasons, k.staff, k.same_moderator, k.decided_at, r.case_id
             FROM moderation.complaints k
                  LEFT JOIN moderation.cases r ON r.complaint_id = k.complaint_id
             WHERE k.complaint_id = $1 FOR UPDATE OF k",
        )
        .bind(&complaint_id[..])
        .fetch_one(&mut *tx)
        .await?;
    let earlier: ComplaintDecidedRow = (c_outcome, c_reasons, c_staff, c_same_mod, c_at, c_removal);
    if let Some(earlier) = complaint_decided(earlier)? {
        let same_removal = match (earlier.removal_case, &ruling.removal) {
            (Some(case), Some(removal)) => decision_of(&mut tx, case)
                .await?
                .is_some_and(|made| made.decision == *removal),
            (None, None) => true,
            (Some(_), None) | (None, Some(_)) => false,
        };
        if earlier.staff == caller.staff()
            && earlier.outcome == ruling.outcome
            && earlier.reasons == ruling.reasons
            && same_removal
        {
            return Ok(Some(Written::Existing(earlier)));
        }
        return Err(Failure::refuse(
            Code::ComplaintDecided,
            "A moderator decided this complaint before.",
        ));
    }
    let same_moderator = first_staff == caller.staff().as_bytes();
    let decided_at: i64 = sqlx::query_scalar(
        "UPDATE moderation.complaints
         SET state = 'decided', outcome = $2, reasons = $3, staff = $4, same_moderator = $5,
             decided_at = floor(extract(epoch FROM now()))::bigint
         WHERE complaint_id = $1
         RETURNING decided_at",
    )
    .bind(&complaint_id[..])
    .bind(ruling.outcome.as_str())
    .bind(&ruling.reasons)
    .bind(&caller.staff().as_bytes()[..])
    .bind(same_moderator)
    .fetch_one(&mut *tx)
    .await?;
    if let Some(complainant) = &complainant {
        let event = ws_core::ComplaintDecided {
            complaint_id: hex(&complaint_id),
            complainant: hex(complainant),
        };
        ws_core::publish(&mut tx, &event)
            .await
            .map_err(|_| Failure::Internal("publishing an event failed"))?;
    }
    if let Some(made) = &removal {
        log_decision(&mut tx, log, caller, made.case_id, made.delisted).await?;
    }
    let entry = StaffLogEntry {
        action: StaffAction::ComplaintDecide,
        resource: StaffResource::Case(case_id),
    };
    log.append(&mut tx, caller, entry).await?;
    tx.commit().await?;
    Ok(Some(Written::New(ComplaintDecided {
        outcome: ruling.outcome,
        reasons: ruling.reasons.clone(),
        staff: caller.staff(),
        same_moderator,
        decided_at,
        removal_case: removal.map(|made| made.case_id),
    })))
}
