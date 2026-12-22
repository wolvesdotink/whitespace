//! The calls of the moderation module, behind [`ws_core::PublishedComments`].

use sqlx::PgConnection;
use ws_core::{CommentStanding, HeldComment, KeyDirectory};
use ws_protocol::{AccountId, ContentId, UnixTime};

use super::{State, is_closed, lock_switch_shared, publish_comment};
use crate::error::Failure;
use crate::text;

/// The writer and the post of `id` if it is published, read without a
/// lock, for [`ws_core::PublishedComments`].
pub(crate) async fn published(
    conn: &mut PgConnection,
    id: &ContentId,
) -> Result<Option<(AccountId, ContentId)>, Failure> {
    let row: Option<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT account, post_id FROM comments.comments
         WHERE comment_id = $1 AND state = 'published'",
    )
    .bind(&id.to_bytes()[..])
    .fetch_optional(conn)
    .await?;
    row.map(|(account, post_id)| {
        Ok((
            text::account_from_db(&account)?,
            text::id_from_db(&post_id)?,
        ))
    })
    .transpose()
}

/// The comment `id` in any state a moderator can read, without a lock, for
/// [`ws_core::PublishedComments::held_comment`].
pub(crate) async fn held(
    conn: &mut PgConnection,
    id: &ContentId,
) -> Result<Option<HeldComment>, Failure> {
    // State, envelope, record, signer, media key, publication time, reason.
    type HeldRow = (
        String,
        Vec<u8>,
        Vec<u8>,
        Vec<u8>,
        Vec<u8>,
        Option<i64>,
        Option<String>,
    );
    let row: Option<HeldRow> = sqlx::query_as(
        "SELECT state, envelope, record, signer_key_id, media_key_id, published_at, reason
         FROM comments.comments WHERE comment_id = $1 AND state <> 'deleted'",
    )
    .bind(&id.to_bytes()[..])
    .fetch_optional(conn)
    .await?;
    let Some((state, envelope, record, signer, media, published_at, reason)) = row else {
        return Ok(None);
    };
    let standing = match State::from_db(&state)? {
        State::Published => CommentStanding::Published,
        State::Hidden => CommentStanding::Hidden,
        State::Withheld => CommentStanding::Withheld,
        State::Held => CommentStanding::Held,
        State::Rephrase => CommentStanding::Rephrase,
        State::Waiting | State::Unreviewable | State::Deleted => return Ok(None),
    };
    Ok(Some(HeldComment {
        standing,
        envelope,
        record,
        signer_key_id: text::key_id_from_db(&signer)?,
        media_key_id: text::key_id_from_db(&media)?,
        published_at: published_at
            .map(|at| text::u64_from_db(at).map(UnixTime::from_secs))
            .transpose()?,
        reason,
    }))
}

/// Withholds the comment `id` for the decision of the case `case_id`, on
/// the caller's transaction, see [`ws_core::PublishedComments::withhold`].
/// A published or hidden comment becomes withheld and keeps whether it was
/// hidden, and one withheld before keeps its first case. Returns when the
/// comment was published, if it is withheld now. Takes the comment's row.
pub(crate) async fn withhold(
    conn: &mut PgConnection,
    id: &ContentId,
    case_id: [u8; 16],
) -> Result<Option<UnixTime>, Failure> {
    let published_at: Option<i64> = sqlx::query_scalar(
        "UPDATE comments.comments
         SET state = 'withheld', withheld_by = coalesce(withheld_by, $2),
             withheld_hidden = coalesce(withheld_hidden, state = 'hidden')
         WHERE comment_id = $1 AND state IN ('published', 'hidden', 'withheld')
         RETURNING published_at",
    )
    .bind(&id.to_bytes()[..])
    .bind(&case_id[..])
    .fetch_optional(conn)
    .await?;
    published_at
        .map(|at| text::u64_from_db(at).map(UnixTime::from_secs))
        .transpose()
}

/// Lifts the withholding of the comment `id` by the case `case_id`, on
/// the caller's transaction, see [`ws_core::PublishedComments::lift`]: a
/// comment that case withholds returns to the state `withheld_hidden`
/// kept, with its position and times. Any other comment stays as it is.
/// Takes the comment's row.
pub(crate) async fn lift(
    conn: &mut PgConnection,
    id: &ContentId,
    case_id: [u8; 16],
) -> Result<(), Failure> {
    sqlx::query(
        "UPDATE comments.comments
         SET state = CASE WHEN withheld_hidden THEN 'hidden' ELSE 'published' END,
             withheld_by = NULL, withheld_hidden = NULL
         WHERE comment_id = $1 AND withheld_by = $2",
    )
    .bind(&id.to_bytes()[..])
    .bind(&case_id[..])
    .execute(conn)
    .await?;
    Ok(())
}

/// The comment `id` if it is `held` or `rephrase` and belongs to
/// `account`, locked for the rest of the caller's transaction. `None` for
/// every other case. See [`ws_core::PublishedComments::appealable_comment`].
pub(crate) async fn appealable(
    conn: &mut PgConnection,
    id: &ContentId,
    account: &AccountId,
) -> Result<Option<ContentId>, Failure> {
    let row: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT post_id FROM comments.comments
         WHERE comment_id = $1 AND account = $2 AND state IN ('held', 'rephrase')
         FOR UPDATE",
    )
    .bind(&id.to_bytes()[..])
    .bind(&account.as_bytes()[..])
    .fetch_optional(conn)
    .await?;
    row.map(|post_id| text::id_from_db(&post_id)).transpose()
}

/// Publishes the comment `id` on a moderator's upheld appeal, exactly as
/// a pass of the review would: takes the switch lock shared, checks that
/// comments are not closed, locks the comment row, then calls
/// [`publish_comment`]. The caller checked the post and standings.
/// See [`ws_core::PublishedComments::publish_on_appeal`].
pub(crate) async fn publish_appealed(
    conn: &mut PgConnection,
    directory: &dyn KeyDirectory,
    id: &ContentId,
    post_id: &ContentId,
) -> Result<bool, Failure> {
    lock_switch_shared(&mut *conn, post_id).await?;
    if is_closed(&mut *conn, post_id).await? {
        return Ok(false);
    }
    let row: Option<(String, i64)> = sqlx::query_as(
        "SELECT state, received_at FROM comments.comments
         WHERE comment_id = $1 FOR UPDATE",
    )
    .bind(&id.to_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    let Some((state, received_at)) = row else {
        return Ok(false);
    };
    let state = State::from_db(&state)?;
    if state != State::Held && state != State::Rephrase {
        return Ok(false);
    }
    let received_at = UnixTime::from_secs(text::u64_from_db(received_at)?);
    publish_comment(&mut *conn, directory, id, received_at).await?;
    Ok(true)
}

/// Marks the comment `id` as having the appeal state `appeal`, which the
/// writer's view shows. Changes only a comment in `held` or `rephrase`,
/// since the migration's check forbids `appeal` on other states.
pub(crate) async fn set_appeal(
    conn: &mut PgConnection,
    id: &ContentId,
    appeal: &str,
) -> Result<(), Failure> {
    sqlx::query(
        "UPDATE comments.comments SET appeal = $2
         WHERE comment_id = $1 AND state IN ('held', 'rephrase')",
    )
    .bind(&id.to_bytes()[..])
    .bind(appeal)
    .execute(conn)
    .await?;
    Ok(())
}
