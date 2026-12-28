//! The account export, an account deletion, and the end of the time the hub
//! keeps a reporter's contact data.

use sqlx::{PgConnection, PgPool};
use ws_protocol::AccountId;

use super::cases::{COMPLAINT_SECS, CaseReport, case_report};
use super::{Content, content, content_columns, messages};
use crate::error::Failure;

/// Reports a page of the export holds.
pub(crate) const BATCH: i64 = 100;

/// The reports of `account` after the report id `after`, by report id, at
/// most [`BATCH`], each with what its case names.
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    account: &AccountId,
    after: &[u8],
) -> Result<Vec<(CaseReport, Content)>, Failure> {
    let rows = sqlx::query(concat!(
        "SELECT ",
        content_columns!(),
        ", r.report_id, r.received_at, r.category, r.ground, r.explanation, r.name,
                    r.email, r.unfounded, r.set_aside_until, r.unfounded_lifted_at,
                    false AS without_account
             FROM moderation.reports r JOIN moderation.cases c USING (case_id)
             WHERE r.reporter = $1 AND r.report_id > $2
             ORDER BY r.report_id LIMIT $3",
    ))
    .bind(&account.as_bytes()[..])
    .bind(after)
    .bind(BATCH)
    .fetch_all(&mut *conn)
    .await?;
    rows.iter()
        .map(|row| Ok((case_report(row)?, content(row)?)))
        .collect()
}

/// The columns of a complaint as its complainant exports it: id, time,
/// party, text, the case id for the author or the report id for a
/// reporter, and the outcome, the reasons and the time of its decision.
pub(crate) type ComplaintRow = (
    Vec<u8>,
    i64,
    String,
    String,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<String>,
    Option<String>,
    Option<i64>,
);

/// The complaints of `account` after the complaint id `after`, by
/// complaint id, at most [`BATCH`]. A reporter's complaint names their
/// report, never the case.
pub(crate) async fn export_complaints(
    conn: &mut PgConnection,
    account: &AccountId,
    after: &[u8],
) -> Result<Vec<ComplaintRow>, Failure> {
    Ok(sqlx::query_as(
        "SELECT k.complaint_id, k.received_at, k.party, k.explanation,
                CASE WHEN k.party = 'author' THEN k.case_id END, r.report_id,
                k.outcome, k.reasons, k.decided_at
         FROM moderation.complaints k LEFT JOIN moderation.reports r
              ON k.party = 'reporter' AND r.case_id = k.case_id AND r.reporter = k.complainant
         WHERE k.complainant = $1 AND k.complaint_id > $2
         ORDER BY k.complaint_id LIMIT $3",
    )
    .bind(&account.as_bytes()[..])
    .bind(after)
    .bind(BATCH)
    .fetch_all(&mut *conn)
    .await?)
}

/// The columns of an appeal as its writer exports it: the case id, the
/// time of the appeal, the comment id, the post id, and the outcome, the
/// explanation and the time of its decision.
pub(crate) type AppealRow = (
    Vec<u8>,
    i64,
    Vec<u8>,
    Vec<u8>,
    Option<String>,
    Option<String>,
    Option<i64>,
);

/// The appeals of `account` after the case id `after`, by case id, at
/// most [`BATCH`]. Only a comment's writer can appeal, so an appeal case's
/// author is who appealed.
pub(crate) async fn export_appeals(
    conn: &mut PgConnection,
    account: &AccountId,
    after: &[u8],
) -> Result<Vec<AppealRow>, Failure> {
    Ok(sqlx::query_as(
        "SELECT c.case_id, c.opened_at, c.content_id, c.post_id,
                d.outcome, d.explanation, d.decided_at
         FROM moderation.cases c LEFT JOIN moderation.decisions d USING (case_id)
         WHERE c.author = $1 AND c.started_by = 'appeal' AND c.case_id > $2
         ORDER BY c.case_id LIMIT $3",
    )
    .bind(&account.as_bytes()[..])
    .bind(after)
    .bind(BATCH)
    .fetch_all(&mut *conn)
    .await?)
}

/// The columns of a removed profile as its owner exports it: the case id,
/// the handle, the display name, the bio, the goal, the links, the title, the
/// legal notice, the content id of the picture, the names of the fields the decision withheld and its time.
pub(crate) type RemovedProfileRow = (
    Vec<u8>,
    String,
    String,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<Vec<u8>>,
    Vec<String>,
    i64,
);

/// The words of `account`'s profile in each case decided with a removal, also
/// one that withheld nothing, as in the account's statements, after the case id
/// `after`, by case id, at most [`BATCH`]. A case without a removal is left out,
/// since it would tell the account of a report.
pub(crate) async fn export_removed_profiles(
    conn: &mut PgConnection,
    account: &AccountId,
    after: &[u8],
) -> Result<Vec<RemovedProfileRow>, Failure> {
    Ok(sqlx::query_as(
        "SELECT c.case_id, c.handle, c.display_name, c.bio, c.goal, c.links, c.title,
                c.legal_notice, c.picture,
                d.withheld_fields, d.decided_at
         FROM moderation.cases c JOIN moderation.decisions d USING (case_id)
         WHERE c.author = $1 AND c.kind = 'profile' AND d.fields <> '{}'
           AND NOT d.untold AND c.case_id > $2
         ORDER BY c.case_id LIMIT $3",
    )
    .bind(&account.as_bytes()[..])
    .bind(after)
    .bind(BATCH)
    .fetch_all(&mut *conn)
    .await?)
}

/// A removal that names an owner, as they export it: the case id, the kind of
/// what went, the organisation, null once its account is gone, and the time.
pub(crate) type OwnedRemovalRow = (Vec<u8>, String, Option<Vec<u8>>, i64);

/// The removals whose decisions name `account` as an owner of the organisation,
/// after the case id `after`, by case id, at most [`BATCH`].
pub(crate) async fn export_owned_removals(
    conn: &mut PgConnection,
    account: &AccountId,
    after: &[u8],
) -> Result<Vec<OwnedRemovalRow>, Failure> {
    Ok(sqlx::query_as(
        "SELECT c.case_id, c.kind, coalesce(c.author, c.organisation), d.decided_at
         FROM moderation.cases c JOIN moderation.decisions d USING (case_id)
         WHERE d.owners <> '{}' AND $1 = ANY(d.owners) AND NOT d.untold AND c.case_id > $2
         ORDER BY c.case_id LIMIT $3",
    )
    .bind(&account.as_bytes()[..])
    .bind(after)
    .bind(BATCH)
    .fetch_all(&mut *conn)
    .await?)
}

/// Takes the account off the cases about its content, with the words of its
/// profile, those it wrote in requests to work together and the messages it
/// sent, off its reports, off its complaints, off the decisions about an
/// organisation it owned and off the orders that name its profile, in batches,
/// each its own transaction. The rows stay. A second run finds nothing to change.
pub(crate) async fn unlink(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    messages::drop_of(pool, account).await?;
    for sql in [
        "UPDATE moderation.cases
         SET author = NULL, handle = NULL, display_name = NULL, bio = NULL, goal = NULL,
             links = NULL, title = NULL, legal_notice = NULL, picture = NULL,
             request_words = NULL,
             content_id = CASE WHEN kind IN ('profile', 'request') THEN NULL ELSE content_id END
         WHERE case_id IN (
             SELECT case_id FROM moderation.cases WHERE author = $1
             ORDER BY seq LIMIT $2 FOR UPDATE)",
        "UPDATE moderation.reports SET reporter = NULL WHERE report_id IN (
             SELECT report_id FROM moderation.reports WHERE reporter = $1
             ORDER BY report_id LIMIT $2 FOR UPDATE)",
        "UPDATE moderation.complaints SET complainant = NULL WHERE complaint_id IN (
             SELECT complaint_id FROM moderation.complaints WHERE complainant = $1
             ORDER BY complaint_id LIMIT $2 FOR UPDATE)",
        "UPDATE moderation.decisions SET owners = array_remove(owners, $1) WHERE case_id IN (
             SELECT case_id FROM moderation.decisions WHERE owners <> '{}' AND $1 = ANY(owners)
             ORDER BY case_id LIMIT $2 FOR UPDATE)",
        "UPDATE moderation.ordered SET named = '{}' WHERE ctid = ANY(ARRAY(
             SELECT ctid FROM moderation.ordered WHERE named ->> 'account' = encode($1, 'hex')
             LIMIT $2 FOR UPDATE))",
        "UPDATE moderation.information_given SET account = NULL WHERE ctid = ANY(ARRAY(
             SELECT ctid FROM moderation.information_given WHERE account = $1
             ORDER BY order_id LIMIT $2 FOR UPDATE))",
    ] {
        loop {
            let count = sqlx::query(sql)
                .bind(&account.as_bytes()[..])
                .bind(BATCH)
                .execute(pool)
                .await?
                .rows_affected();
            if count < BATCH.unsigned_abs() {
                break;
            }
        }
    }
    Ok(())
}

/// Forgets who owned the organisation at each removal older than a decision can
/// be contested, [`COMPLAINT_SECS`] since they could read of it.
pub(crate) async fn clear_owners(pool: &PgPool) -> Result<(), Failure> {
    sqlx::query(
        "UPDATE moderation.decisions SET owners = '{}'
         WHERE owners <> '{}' AND NOT untold
           AND coalesce(told_at, decided_at) < floor(extract(epoch FROM now()))::bigint - $1",
    )
    .bind(COMPLAINT_SECS)
    .execute(pool)
    .await?;
    Ok(())
}

/// Clears the name and email address of every report whose case was decided
/// more than `keep_secs` ago, and told if an authority kept it silent, unless a complaint against that decision, or
/// against the removal that such a complaint brought, is open or was decided
/// since, in batches, each its own transaction. The rest of the report stays. Returns how many reports it changed.
pub(crate) async fn clear_contacts(pool: &PgPool, keep_secs: i64) -> Result<u64, Failure> {
    let mut cleared: u64 = 0;
    loop {
        let count = sqlx::query(
            "WITH ends AS (SELECT floor(extract(epoch FROM now()))::bigint - $1 AS at)
             UPDATE moderation.reports SET name = NULL, email = NULL WHERE report_id IN (
                 SELECT r.report_id
                 FROM ends, moderation.reports r JOIN moderation.decisions d USING (case_id)
                 WHERE r.name IS NOT NULL AND NOT d.silenced
                   AND CASE WHEN d.silent THEN d.told_at ELSE d.decided_at END < ends.at
                   AND NOT EXISTS (
                       SELECT FROM moderation.complaints k
                       LEFT JOIN moderation.cases removal USING (complaint_id)
                       LEFT JOIN moderation.complaints a ON a.case_id = removal.case_id
                       WHERE k.case_id = r.case_id
                         AND (k.state = 'open' OR k.decided_at >= ends.at
                              OR a.state = 'open' OR a.decided_at >= ends.at))
                 ORDER BY r.report_id LIMIT $2 FOR UPDATE OF r)",
        )
        .bind(keep_secs)
        .bind(BATCH)
        .execute(pool)
        .await?
        .rows_affected();
        cleared = cleared.saturating_add(count);
        if count < BATCH.unsigned_abs() {
            return Ok(cleared);
        }
    }
}
