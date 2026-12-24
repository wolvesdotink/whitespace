//! Appeals against the reviewer's verdict on a comment.

use sqlx::PgPool;
use ws_core::{AccountStanding, PublishedComments};
use ws_protocol::{AccountId, ContentId};

use super::{Written, begin, db_now, id16, lock_active, random_id};
use crate::error::{Code, Failure};

/// Takes the appeal of `appellant` for the comment `comment_id`: checks
/// whether the account has an appealable comment, opens a case, marks the
/// comment and answers the case id. The 404 for every other comment tells
/// nothing about comments that are not the caller's own held ones. A
/// repeat by the same account answers the first case, unchanged.
pub(crate) async fn appeal(
    pool: &PgPool,
    comments: &dyn PublishedComments,
    standing: &dyn AccountStanding,
    appellant: &AccountId,
    comment_id: &ContentId,
) -> Result<Written<AppealReceived>, Failure> {
    let mut tx = begin(pool).await?;
    lock_active(&mut tx, standing, Some(appellant), &[]).await?;
    let found = comments
        .appealable_comment(&mut tx, comment_id, appellant)
        .await?;
    let Some(post_id) = found else {
        return Err(Failure::refuse(
            Code::CommentNotFound,
            "No comment of this account that the review did not publish has this id.",
        ));
    };
    let now = db_now(&mut tx).await?;
    let new_id = random_id()?;
    // One appeal per comment, ever: the unique index on (kind,
    // content_id) WHERE started_by = 'appeal' catches both open and
    // closed cases, so a second appeal answers the first unchanged.
    // DO NOTHING so the insert takes no row lock on the existing case,
    // which a concurrent decision holds in the other order.
    let case_id: Option<Vec<u8>> = sqlx::query_scalar(
        "INSERT INTO moderation.cases
             (case_id, kind, author, content_id, post_id, state, opened_at, started_by)
         VALUES ($1, 'comment', $2, $3, $4, 'open', $5, 'appeal')
         ON CONFLICT (kind, content_id) WHERE started_by = 'appeal'
         DO NOTHING
         RETURNING case_id",
    )
    .bind(&new_id[..])
    .bind(&appellant.as_bytes()[..])
    .bind(&comment_id.to_bytes()[..])
    .bind(&post_id.to_bytes()[..])
    .bind(now)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(case_id) = case_id {
        let case_id = id16(case_id)?;
        comments.set_appeal(&mut tx, comment_id, "open").await?;
        tx.commit().await?;
        Ok(Written::New(AppealReceived {
            case_id,
            received_at: now,
        }))
    } else {
        let row: (Vec<u8>, i64) = sqlx::query_as(
            "SELECT case_id, opened_at FROM moderation.cases
             WHERE kind = 'comment' AND content_id = $1 AND started_by = 'appeal'",
        )
        .bind(&comment_id.to_bytes()[..])
        .fetch_one(&mut *tx)
        .await?;
        let case_id = id16(row.0)?;
        Ok(Written::Existing(AppealReceived {
            case_id,
            received_at: row.1,
        }))
    }
}

/// An appeal the hub accepted: the case id and when.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct AppealReceived {
    pub(crate) case_id: [u8; 16],
    pub(crate) received_at: i64,
}
