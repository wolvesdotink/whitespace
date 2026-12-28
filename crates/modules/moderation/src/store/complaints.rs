//! Complaints against decisions, and their decisions.

use sqlx::postgres::PgRow;
use sqlx::{PgConnection, PgPool, Postgres, Row, Transaction};
use ws_core::{
    AccountStanding, Permission, StaffAction, StaffCaller, StaffId, StaffLog, StaffLogEntry,
    StaffResource,
};
use ws_protocol::AccountId;

use super::decisions::{
    Decision, Restrictions, decision_of, log_decision, refuse_delisting, refuse_fields,
    refuse_warning,
};
use super::known::{matched, refute};
use super::reversal::{Removed, Reversal, remove_on_reversal};
use super::unfounded::lift;
use super::{
    Content, Named, PAGE, PageSources, Person, Written, begin, content, content_columns, db_now,
    id16, lock_active, pages_of, random_id,
};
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

/// The decision of a complaint, `None` while it is open, from a row of
/// `moderation.complaints` with the case it removed the content on as
/// `removal_case`.
pub(super) fn complaint_decided(row: &PgRow) -> Result<Option<ComplaintDecided>, Failure> {
    let inconsistent = || Failure::Internal("a stored complaint decision is inconsistent");
    let Some(outcome) = row.try_get::<Option<&str>, _>("outcome")? else {
        return Ok(None);
    };
    let removal: Option<Vec<u8>> = row.try_get("removal_case")?;
    Ok(Some(ComplaintDecided {
        outcome: ComplaintOutcome::parse(outcome).ok_or_else(inconsistent)?,
        reasons: row.try_get("reasons")?,
        staff: StaffId::from_bytes(id16(row.try_get("staff")?)?),
        same_moderator: row.try_get("same_moderator")?,
        decided_at: row.try_get("decided_at")?,
        removal_case: removal.map(id16).transpose()?,
    }))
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
/// names, or finds their earlier complaint against it, and commits `tx`, which
/// shows that the caller is or acts for them. A decision that is
/// not the complainant's to contest, or that they may not read yet, is refused as
/// one that does not exist.
pub(crate) async fn complain(
    mut tx: Transaction<'static, Postgres>,
    standing: &dyn AccountStanding,
    sources: PageSources<'_>,
    complainant: &AccountId,
    contested: Contested,
    explanation: &str,
) -> Result<Written<Lodged>, Failure> {
    lock_active(&mut tx, standing, Some(complainant), &[]).await?;
    let (party, query) = match &contested {
        Contested::Case(case_id) => (
            Party::Author,
            sqlx::query_scalar(
                "SELECT d.case_id
                 FROM moderation.decisions d JOIN moderation.cases c USING (case_id)
                 WHERE d.case_id = $1 AND NOT d.untold AND (c.author = $2 OR c.organisation = ANY($3) OR c.project = ANY($3))
                   AND (d.withheld OR d.suspended_until IS NOT NULL OR d.closed IS NOT NULL
                        OR d.fields <> '{}' OR d.topic IS NOT NULL OR d.area IS NOT NULL
                        OR d.terrorist
                        OR d.outcome IN ('warned', 'marked_as_ad'))",
            )
            .bind(&case_id[..])
            .bind(&complainant.as_bytes()[..])
            .bind(pages_of(&mut tx, sources, standing, complainant).await?),
        ),
        Contested::Report(report_id) => (
            Party::Reporter,
            sqlx::query_scalar(
                "SELECT d.case_id
                 FROM moderation.reports r JOIN moderation.decisions d USING (case_id)
                 WHERE r.report_id = $1 AND r.reporter = $2 AND NOT d.silenced",
            )
            .bind(&report_id[..])
            .bind(&complainant.as_bytes()[..]),
        ),
    };
    let found = query.fetch_optional(&mut *tx).await?;
    lodge(
        tx,
        found,
        party,
        &Person::Account(*complainant),
        explanation,
    )
    .await
}

/// Takes the complaint of a `reporter` without an account against the decision
/// on the one report their code stands for, or finds the earlier one. A code
/// that no report has and one whose report is not decided are refused alike.
pub(crate) async fn complain_with_code(
    pool: &PgPool,
    reporter: &Person,
    explanation: &str,
) -> Result<Written<Lodged>, Failure> {
    let mut tx = begin(pool).await?;
    let found = sqlx::query_scalar(
        "SELECT d.case_id
         FROM moderation.reports r JOIN moderation.decisions d USING (case_id)
         WHERE r.code_digest = $1 AND NOT d.silenced",
    )
    .bind(reporter.columns().1)
    .fetch_optional(&mut *tx)
    .await?;
    lodge(tx, found, Party::Reporter, reporter, explanation).await
}

/// Stores the complaint of `complainant` as `party` against the decision of
/// the case `found` and commits, or finds their earlier one.
async fn lodge(
    mut tx: Transaction<'_, Postgres>,
    found: Option<Vec<u8>>,
    party: Party,
    complainant: &Person,
    explanation: &str,
) -> Result<Written<Lodged>, Failure> {
    let Some(case_id) = found else {
        return Err(Failure::refuse(
            Code::DecisionNotFound,
            "No decision with this id is yours to complain about.",
        ));
    };
    let (account, digest) = complainant.columns();
    let now = db_now(&mut tx).await?;
    let inserted: Option<(Vec<u8>, i64)> = sqlx::query_as(
        "INSERT INTO moderation.complaints
             (complaint_id, case_id, party, complainant, received_at, explanation, state,
              code_digest)
         VALUES ($1, $2, $3, $4, $5, $6, 'open', $7)
         ON CONFLICT DO NOTHING
         RETURNING complaint_id, received_at",
    )
    .bind(&random_id()?[..])
    .bind(&case_id)
    .bind(party.as_str())
    .bind(account)
    .bind(now)
    .bind(explanation)
    .bind(digest)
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
         WHERE (case_id = $1 AND party = $2 AND complainant = $3) OR code_digest = $4",
    )
    .bind(&case_id)
    .bind(party.as_str())
    .bind(account)
    .bind(digest)
    .fetch_one(&mut *tx)
    .await?;
    Ok(Written::Existing(Lodged {
        complaint_id: id16(id)?,
        received_at,
    }))
}

/// An open complaint as staff list it: its id, its case and what that
/// names, who lodged it, when, and its place in the order received.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OpenComplaint {
    pub(crate) complaint_id: [u8; 16],
    pub(crate) case_id: [u8; 16],
    pub(crate) content: Content,
    pub(crate) party: Party,
    pub(crate) received_at: i64,
    pub(crate) seq: i64,
}

/// Up to [`PAGE`] open complaints after the seq `after`, oldest first.
pub(crate) async fn open_complaints(
    pool: &PgPool,
    after: Option<i64>,
) -> Result<Vec<OpenComplaint>, Failure> {
    let rows = sqlx::query(concat!(
        "SELECT ",
        content_columns!(),
        ", k.complaint_id, k.case_id, k.party, k.received_at, k.seq
         FROM moderation.complaints k JOIN moderation.cases c USING (case_id)
         WHERE k.state = 'open' AND k.seq > $1 ORDER BY k.seq LIMIT $2",
    ))
    .bind(after.unwrap_or(0))
    .bind(PAGE)
    .fetch_all(pool)
    .await?;
    rows.iter()
        .map(|row| {
            Ok(OpenComplaint {
                complaint_id: id16(row.try_get("complaint_id")?)?,
                case_id: id16(row.try_get("case_id")?)?,
                content: content(row)?,
                party: Party::parse(row.try_get("party")?)
                    .ok_or(Failure::Internal("a stored party is unknown"))?,
                received_at: row.try_get("received_at")?,
                seq: row.try_get("seq")?,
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
/// of the content and its suspension or closure of the author's account through
/// `with`, and ends what the removal kept; for a
/// reversal of a
/// reporter's complaint against no action removes the
/// content as a case's decision does (see
/// [`remove_on_reversal`]); then stores the decision and appends the
/// staff log entries, `complaint_decide` last. A reporter's complaint
/// against a removal is refused a reversal with `reversal_not_built`. A
/// reversal of a reporter's complaint lifts what the decision said of every
/// unfounded report, and `unfounded_lifted` that of the complainant's. If
/// the complaint is decided already, answers that decision when `caller`
/// sent the same one, and refuses with `complaint_decided` otherwise,
/// changing nothing, whatever the ruling would do to an open complaint.
/// Refuses the moderator of the contested decision with `own_decision` while
/// [`left_to`] names anybody.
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

/// Who decides a complaint against a decision of `caller` in their place:
/// every other member who can, and with none of them `caller` decides. Asked
/// after an entry of `caller` was appended on `conn`, so that no change of
/// staff can leave a complaint to nobody.
pub(super) async fn left_to(
    conn: &mut PgConnection,
    log: &dyn StaffLog,
    caller: StaffCaller,
) -> Result<Vec<StaffId>, Failure> {
    Ok(log
        .others_with(conn, caller.staff(), Permission::Moderate)
        .await?)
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
    // What a complaint names never changes, but for the author, which an
    // account deletion clears: so it is read before the locks.
    // Case id, party, the case's content, the moderator and outcome of its
    // decision, and whether the complaint is decided, which never changes
    // back.
    let row = sqlx::query(concat!(
        "SELECT ",
        content_columns!(),
        ", k.case_id, k.party, d.staff, d.outcome, k.state = 'decided' AS decided
         FROM moderation.complaints k JOIN moderation.decisions d USING (case_id)
              JOIN moderation.cases c USING (case_id)
         WHERE k.complaint_id = $1",
    ))
    .bind(&complaint_id[..])
    .fetch_optional(&mut *tx)
    .await?;
    let Some(row) = row else {
        return Err(Failure::refuse(
            Code::ComplaintNotFound,
            "No complaint has this id.",
        ));
    };
    let case_id = id16(row.try_get("case_id")?)?;
    let content = content(&row)?;
    let party = Party::parse(row.try_get("party")?)
        .ok_or(Failure::Internal("a stored party is unknown"))?;
    let contested = Outcome::parse(row.try_get("outcome")?)
        .ok_or(Failure::Internal("a stored outcome is unknown"))?;
    let decided: bool = row.try_get("decided")?;
    // The post id or the row of the comment, the story or the profile before
    // the case and complaint rows, as a decision of a case takes it before the case row. A
    // decision that does not commit lifts and withholds nothing. A decided
    // complaint goes straight to the complaint row, which answers the repeat
    // or refuses.
    let removal = match (ruling.outcome, party, contested, &ruling.removal) {
        _ if decided => None,
        (ComplaintOutcome::Upheld, _, _, None)
        | (ComplaintOutcome::UnfoundedLifted, Party::Reporter, _, None) => None,
        (ComplaintOutcome::UnfoundedLifted, Party::Author, _, _) => return Err(nothing_to_lift()),
        (
            ComplaintOutcome::Reversed,
            Party::Reporter,
            Outcome::Removed
            | Outcome::TopicRemoved
            | Outcome::AreaRemoved
            | Outcome::MarkedAsAd
            | Outcome::Warned,
            _,
        ) => {
            return Err(Failure::refuse(
                Code::ReversalNotBuilt,
                "A reporter's complaint against a removal can only be upheld: reversing it \
                 changes the ground of a removal that stands, which this version does not build.",
            ));
        }
        (ComplaintOutcome::Reversed, Party::Reporter, Outcome::NoAction, removal) => {
            if let Some(removal) = removal {
                refuse_delisting(&content, removal, "/removal/delist_media")?;
                refuse_fields(&content, removal, "/removal/fields")?;
                refuse_warning(&content, removal, "/removal/messages")?;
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
        (ComplaintOutcome::Reversed, Party::Author, Outcome::TopicRemoved, None) => {
            let made = decision_of(&mut tx, case_id).await?;
            let topic = made.as_ref().and_then(|m| m.decision.ruling.topic());
            if let (Named::Post(id), Some(topic)) = (&content.named, topic) {
                with.posts.give_topic(&mut tx, id, topic).await?;
            }
            None
        }
        (ComplaintOutcome::Reversed, Party::Author, Outcome::AreaRemoved, None) => {
            let made = decision_of(&mut tx, case_id).await?;
            let area = made.as_ref().and_then(|m| m.decision.ruling.area());
            if let (Named::Post(id), Some(area)) = (&content.named, area) {
                with.posts.give_area(&mut tx, id, area).await?;
            }
            None
        }
        (ComplaintOutcome::Reversed, Party::Author, Outcome::MarkedAsAd, None) => {
            with.mark_as_ad(&mut tx, &content, false).await?;
            None
        }
        // An author's complaint is against a removal that withheld the
        // content, suspended them or closed their account, or both: each lift undoes what there is.
        // The suspension comes below, after the complaint's row.
        (ComplaintOutcome::Reversed, Party::Author, _, None) => {
            with.lift(&mut tx, &content, case_id).await?;
            // An order that finds the removal standing starts the keeping under
            // this row.
            sqlx::query("SELECT 1 FROM moderation.cases WHERE case_id = $1 FOR UPDATE")
                .bind(&case_id[..])
                .execute(&mut *tx)
                .await?;
            let known = matched(&mut tx, case_id).await?;
            refute(&mut tx, with, case_id, &known).await?;
            None
        }
        (ComplaintOutcome::Upheld | ComplaintOutcome::UnfoundedLifted, _, _, Some(_))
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
    let locked = sqlx::query(
        "SELECT k.complainant, k.outcome, k.reasons, k.staff, k.same_moderator, k.decided_at,
                r.case_id AS removal_case
         FROM moderation.complaints k
              LEFT JOIN moderation.cases r ON r.complaint_id = k.complaint_id
         WHERE k.complaint_id = $1 FOR UPDATE OF k",
    )
    .bind(&complaint_id[..])
    .fetch_one(&mut *tx)
    .await?;
    if let Some(earlier) = complaint_decided(&locked)? {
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
    if (ruling.outcome, party) == (ComplaintOutcome::Reversed, Party::Author) {
        with.suspension.lift(&mut tx, case_id).await?;
    }
    let complainant: Option<&[u8]> = locked.try_get("complainant")?;
    match (ruling.outcome, party, complainant) {
        (ComplaintOutcome::Reversed, Party::Reporter, _) => {
            lift(&mut tx, &case_id, None).await?;
        }
        (ComplaintOutcome::UnfoundedLifted, _, Some(reporter))
            if lift(&mut tx, &case_id, Some(reporter)).await? => {}
        (ComplaintOutcome::UnfoundedLifted, ..) => return Err(nothing_to_lift()),
        (ComplaintOutcome::Upheld, ..) | (ComplaintOutcome::Reversed, Party::Author, _) => {}
    }
    let same_moderator = row.try_get::<&[u8], _>("staff")? == caller.staff().as_bytes();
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
    if let Some(complainant) = complainant {
        let event = ws_core::ComplaintDecided {
            complaint_id: hex(&complaint_id),
            complainant: hex(complainant),
        };
        ws_core::publish(&mut tx, &event)
            .await
            .map_err(|_| Failure::Internal("publishing an event failed"))?;
    }
    if let Some(made) = &removal {
        log_decision(&mut tx, log, caller, made).await?;
    }
    let entry = StaffLogEntry {
        action: StaffAction::ComplaintDecide,
        resource: StaffResource::Case(case_id),
    };
    log.append(&mut tx, caller, entry).await?;
    if same_moderator && !left_to(&mut tx, log, caller).await?.is_empty() {
        return Err(Failure::refuse(
            Code::OwnDecision,
            "You made the decision this complaint contests, and another member can decide it.",
        ));
    }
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

fn nothing_to_lift() -> Failure {
    Failure::invalid_decision(
        "/outcome",
        "The decision does not call a report of this complainant unfounded.",
    )
}
