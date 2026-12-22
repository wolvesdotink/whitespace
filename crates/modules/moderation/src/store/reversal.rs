//! The removal that a reversal of a reporter's complaint makes.

use sqlx::{Postgres, Transaction};
use ws_core::StaffCaller;

use super::decisions::{Decision, Restrictions, record_decision};
use super::{Content, id16, lock_author, random_id};
use crate::CaseState;
use crate::error::{Code, Failure};

/// A reversal of a reporter's complaint against a decision of no action.
pub(super) struct Reversal<'a> {
    pub(super) complaint_id: [u8; 16],
    /// The case whose decision of no action the complaint contests.
    pub(super) case_id: [u8; 16],
    pub(super) content: &'a Content,
    pub(super) removal: Option<&'a Decision>,
}

/// A removal a reversal made, for its staff log entries.
pub(super) struct Removal {
    pub(super) case_id: [u8; 16],
    /// Whether it withheld the post and delists its media.
    pub(super) delisted: bool,
}

/// What [`remove_on_reversal`] did.
pub(super) enum Removed {
    /// It recorded the removal on this transaction, or found the one this
    /// complaint made before.
    Now(Removal),
    /// Another complaint reversed the decision and removed the post
    /// before, and that removal stands, so this reversal removes nothing.
    Before,
    /// The post's open case changed since it was read: try again.
    Changed,
}

/// Removes the post or the comment of a reversal as a decision of a case
/// removes it, on `tx`, before the complaint row: withholds it through
/// `with`; for a removal that withheld a post and delists media, lists
/// the media; then decides the content's open case with the removal, or
/// a new case closed at once, which names the complaint. Content that is
/// gone is withheld by nobody, and the removal stands with `withheld`
/// false.
///
/// The first reversal of a decision of no action names the removal, and
/// a later one does not: the content is removed already. Refuses with
/// `reversal_not_built` while another case's removal of the content
/// stands, and once the removal a complaint made on this decision was
/// reversed.
pub(super) async fn remove_on_reversal(
    tx: &mut Transaction<'static, Postgres>,
    with: &Restrictions<'_>,
    caller: StaffCaller,
    reversal: &Reversal<'_>,
) -> Result<Removed, Failure> {
    let content = reversal.content;
    let (kind, content_id) = (
        content.kind().as_str(),
        &content.content_id().to_bytes()[..],
    );
    // The case the removal decides is needed before the post id or the
    // comment's row, which a withholding locks, so it is read first and
    // checked under the lock.
    let open: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT case_id FROM moderation.cases
         WHERE kind = $1 AND content_id = $2 AND state = 'open'",
    )
    .bind(kind)
    .bind(content_id)
    .fetch_optional(&mut **tx)
    .await?;
    let case_id = match &open {
        Some(open) => id16(open.clone())?,
        None => random_id()?,
    };
    // The author's standing is locked after the post id and before the
    // comment's row, for the case a removal may insert below.
    let (withheld, author) = match (reversal.removal, content.comment_id) {
        (Some(_), Some(comment_id)) => {
            let author = lock_author(tx, with.standing, content.author).await?;
            let withheld = with.comments.withhold(tx, &comment_id, case_id).await?;
            (withheld, author)
        }
        (Some(_), None) => {
            let withheld = with.posts.withhold(tx, &content.post_id, case_id).await?;
            let author = lock_author(tx, with.standing, content.author).await?;
            (withheld, author)
        }
        (None, _) => (false, None),
    };
    // A comment that is gone locks nothing in its withholding, so the
    // contested case's row puts two reversals that remove on the same
    // decision one after the other. A post id locks whatever became of
    // the post, and a reversal that names no removal makes none.
    if content.comment_id.is_some() && reversal.removal.is_some() {
        sqlx::query("SELECT 1 FROM moderation.cases WHERE case_id = $1 FOR UPDATE")
            .bind(&reversal.case_id[..])
            .execute(&mut **tx)
            .await?;
    }
    // The removal a complaint of the same case made, by which complaint,
    // and whether the author's complaint reversed it.
    let earlier: Option<(Vec<u8>, Vec<u8>, bool)> = sqlx::query_as(
        "SELECT r.case_id, r.complaint_id,
                EXISTS (SELECT FROM moderation.complaints a
                        WHERE a.case_id = r.case_id AND a.outcome = 'reversed')
         FROM moderation.cases r JOIN moderation.complaints k ON k.complaint_id = r.complaint_id
         WHERE k.case_id = $1",
    )
    .bind(&reversal.case_id[..])
    .fetch_optional(&mut **tx)
    .await?;
    let removal = match (earlier, reversal.removal) {
        (Some((made, by, _)), _) if by == reversal.complaint_id => {
            // A repeat: the complaint row shows what it decided.
            return Ok(Removed::Now(Removal {
                case_id: id16(made)?,
                delisted: false,
            }));
        }
        (Some((_, _, true)), _) => {
            return Err(Failure::refuse(
                Code::ReversalNotBuilt,
                "A moderator reversed the removal another complaint made on this decision, on \
                 the author's complaint: a second removal on the same decision is not built.",
            ));
        }
        (Some(_), None) => return Ok(Removed::Before),
        (Some(_), Some(_)) => {
            return Err(Failure::invalid_decision(
                "/removal",
                "Another complaint reversed this decision and removed the content before: send \
                 the reversal without a removal.",
            ));
        }
        (None, None) => {
            return Err(Failure::invalid_decision(
                "/removal",
                "A reversal of a reporter's complaint against no action names the removal.",
            ));
        }
        (None, Some(removal)) => removal,
    };
    // A removal that stands withholds the content already, and the posts
    // and the comments modules keep one withholding case per post or
    // comment, so this removal would withhold nothing and could stand
    // while that one is reversed and the content served.
    let stands: bool = sqlx::query_scalar(
        "SELECT EXISTS (
             SELECT FROM moderation.decisions d JOIN moderation.cases c USING (case_id)
             WHERE c.kind = $1 AND c.content_id = $2 AND d.withheld
               AND NOT EXISTS (SELECT FROM moderation.complaints k
                               WHERE k.case_id = d.case_id AND k.outcome = 'reversed'))",
    )
    .bind(kind)
    .bind(content_id)
    .fetch_one(&mut **tx)
    .await?;
    if stands {
        return Err(Failure::refuse(
            Code::ReversalNotBuilt,
            "Another case's removal withholds the content: reverse this complaint once that \
             removal is reversed, or uphold it.",
        ));
    }
    let delisted = withheld && removal.ruling.delists_media();
    if delisted {
        with.delisting
            .delist_post_media(tx, &content.post_id)
            .await?;
    }
    // The case row: the open case read above, still open, or a new one
    // when there was none and still is none.
    let locked: Option<Vec<u8>> = match open {
        Some(_) => {
            sqlx::query_scalar(
                "UPDATE moderation.cases SET complaint_id = $2
                 WHERE case_id = $1 AND state = 'open' RETURNING case_id",
            )
            .bind(&case_id[..])
            .bind(&reversal.complaint_id[..])
            .fetch_optional(&mut **tx)
            .await?
        }
        None => {
            sqlx::query_scalar(
                "INSERT INTO moderation.cases
                     (case_id, kind, author, content_id, post_id, state, opened_at, complaint_id)
                 VALUES ($1, $2, $3, $4, $5, $6, floor(extract(epoch FROM now()))::bigint, $7)
                 ON CONFLICT (kind, content_id) WHERE state = 'open' DO NOTHING
                 RETURNING case_id",
            )
            .bind(&case_id[..])
            .bind(kind)
            .bind(author.map(|author| *author.as_bytes()))
            .bind(content_id)
            .bind(content.comment_id.map(|_| content.post_id.to_bytes()))
            .bind(CaseState::Open.as_str())
            .bind(&reversal.complaint_id[..])
            .fetch_optional(&mut **tx)
            .await?
        }
    };
    if locked.is_none() {
        return Ok(Removed::Changed);
    }
    record_decision(tx, caller, case_id, content, removal, withheld).await?;
    Ok(Removed::Now(Removal { case_id, delisted }))
}
