//! The calls of the moderation module, behind [`ws_core::PublishedComments`].

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{AppState, CommentOf, CommentStanding, ContentCases, DecidedComment, HeldComment};
use ws_protocol::{AccountId, ContentId, UnixTime};

use super::write::tombstone;
use super::{State, begin, lock_switch_shared, not_taken, publish_comment, publish_decided};
use crate::error::Failure;
use crate::text;

/// A row that names a published comment: its writer, post and project.
type OfRow = (Vec<u8>, Vec<u8>, Option<Vec<u8>>);

fn comment_of((writer, post_id, project): OfRow) -> Result<CommentOf, Failure> {
    let project = project.map(|id| text::account_from_db(&id)).transpose()?;
    Ok(CommentOf {
        writer: text::account_from_db(&writer)?,
        post_id: text::id_from_db(&post_id)?,
        project,
    })
}

/// The comment `id` if it is published, with `lock` under a shared lock of its
/// row, for [`ws_core::PublishedComments`].
pub(crate) async fn published(
    conn: &mut PgConnection,
    id: &ContentId,
    lock: bool,
) -> Result<Option<CommentOf>, Failure> {
    if lock {
        sqlx::query("SELECT FROM comments.comments WHERE comment_id = $1 FOR SHARE")
            .bind(&id.to_bytes()[..])
            .execute(&mut *conn)
            .await?;
    }
    let row: Option<OfRow> = sqlx::query_as(
        "SELECT account, post_id, project FROM comments.comments
         WHERE comment_id = $1 AND state = 'published'",
    )
    .bind(&id.to_bytes()[..])
    .fetch_optional(conn)
    .await?;
    row.map(comment_of).transpose()
}

/// For [`ws_core::PublishedComments::recent_writers`]. Locks nothing.
pub(crate) async fn recent_writers(
    conn: &mut PgConnection,
    author: &AccountId,
    post_ids: &[ContentId],
) -> Result<Vec<CommentOf>, Failure> {
    let post_ids: Vec<Vec<u8>> = post_ids.iter().map(|id| id.to_bytes().to_vec()).collect();
    let rows: Vec<OfRow> = sqlx::query_as(
        "SELECT DISTINCT newest.account, asked.post_id, newest.project
         FROM unnest($2::bytea[]) AS asked (post_id) CROSS JOIN LATERAL (
             SELECT account, project FROM comments.comments
             WHERE post_id = asked.post_id AND state = 'published' AND account <> $1
             ORDER BY position DESC LIMIT 50) AS newest",
    )
    .bind(&author.as_bytes()[..])
    .bind(&post_ids)
    .fetch_all(conn)
    .await?;
    rows.into_iter().map(comment_of).collect()
}

/// For [`ws_core::PublishedComments::decided_comments`]. Only an upheld
/// appeal publishes a comment that a review did not. Locks nothing.
pub(crate) async fn decided(
    conn: &mut PgConnection,
    writer: &AccountId,
    ids: &[ContentId],
) -> Result<Vec<DecidedComment>, Failure> {
    let ids: Vec<Vec<u8>> = ids.iter().map(|id| id.to_bytes().to_vec()).collect();
    let rows: Vec<(Vec<u8>, Vec<u8>, bool)> = sqlx::query_as(
        "SELECT comment_id, post_id,
                state IN ('published', 'hidden') OR COALESCE(appeal = 'rejected', false)
         FROM comments.comments
         WHERE comment_id = ANY($1) AND account = $2
           AND state IN ('rephrase', 'held', 'unreviewable', 'published', 'hidden')",
    )
    .bind(&ids)
    .bind(&writer.as_bytes()[..])
    .fetch_all(conn)
    .await?;
    rows.into_iter()
        .map(|(comment_id, post_id, on_appeal)| {
            Ok(DecidedComment {
                comment_id: text::id_from_db(&comment_id)?,
                post_id: text::id_from_db(&post_id)?,
                on_appeal,
            })
        })
        .collect()
}

/// The comment `id` in any state a moderator can read, without a lock, for
/// [`ws_core::PublishedComments::held_comment`].
pub(crate) async fn held(
    conn: &mut PgConnection,
    id: &ContentId,
) -> Result<Option<HeldComment>, Failure> {
    // State, whether only a case keeps it, envelope, record, signer, media
    // key, publication time, reason.
    type HeldRow = (
        String,
        bool,
        Vec<u8>,
        Vec<u8>,
        Vec<u8>,
        Vec<u8>,
        Option<i64>,
        Option<String>,
    );
    let row: Option<HeldRow> = sqlx::query_as(
        "SELECT state, kept_as IS NOT NULL, envelope, record, signer_key_id, media_key_id,
                published_at, reason
         FROM comments.comments WHERE comment_id = $1 AND state <> 'deleted'",
    )
    .bind(&id.to_bytes()[..])
    .fetch_optional(conn)
    .await?;
    let Some((state, kept, envelope, record, signer, media, published_at, reason)) = row else {
        return Ok(None);
    };
    let standing = match State::from_db(&state)? {
        _ if kept => CommentStanding::Deleted,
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
/// hidden, and one withheld before, or kept for a case, stays as it is.
/// Returns whether the comment is withheld now. Takes the comment's row.
pub(crate) async fn withhold(
    conn: &mut PgConnection,
    id: &ContentId,
    case_id: [u8; 16],
) -> Result<bool, Failure> {
    let withheld = sqlx::query(
        "UPDATE comments.comments
         SET state = 'withheld', withheld_by = coalesce(withheld_by, $2),
             withheld_hidden = coalesce(withheld_hidden, state = 'hidden')
         WHERE comment_id = $1 AND state IN ('published', 'hidden', 'withheld')",
    )
    .bind(&id.to_bytes()[..])
    .bind(&case_id[..])
    .execute(conn)
    .await?
    .rows_affected();
    Ok(withheld > 0)
}

/// Lifts the withholding of the comment `id` by the case `case_id`, on
/// the caller's transaction, see [`ws_core::PublishedComments::lift`]: a
/// comment that case withholds returns to the state `withheld_hidden`
/// kept, with its position and times. Any other comment stays as it is, and
/// so does one its writer deleted since.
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
         WHERE comment_id = $1 AND withheld_by = $2 AND kept_as IS NULL",
    )
    .bind(&id.to_bytes()[..])
    .bind(&case_id[..])
    .execute(conn)
    .await?;
    Ok(())
}

/// Keeps those of the comments `ids` that a case of `cases` needs and that
/// were published, as gone for everybody but moderators, on the caller's
/// transaction, which holds their rows and deletes the others: `kept_as` is
/// `deleted` for one its writer deletes, `gone` for one that goes with its
/// post. Returns how many it kept.
pub(super) async fn keep(
    conn: &mut PgConnection,
    cases: &dyn ContentCases,
    ids: &[Vec<u8>],
    kept_as: &str,
) -> Result<u64, Failure> {
    let asked = ids
        .iter()
        .map(|id| text::id_from_db(id))
        .collect::<Result<Vec<_>, _>>()?;
    let mut kept = 0u64;
    for (id, case_id) in cases.needed(conn, &asked, true).await? {
        let rows = sqlx::query(
            "UPDATE comments.comments
             SET state = 'withheld', withheld_by = coalesce(withheld_by, $2),
                 withheld_hidden = coalesce(withheld_hidden, state = 'hidden'), kept_as = $3
             WHERE comment_id = $1 AND state IN ('published', 'hidden', 'withheld')",
        )
        .bind(&id.to_bytes()[..])
        .bind(&case_id[..])
        .bind(kept_as)
        .execute(&mut *conn)
        .await?
        .rows_affected();
        kept = kept.saturating_add(rows);
    }
    Ok(kept)
}

/// One round of the module's task: finishes the deletion of each comment
/// that [`keep`] kept and that no case of `cases` needs any more.
pub(crate) async fn release(pool: &PgPool, cases: &dyn ContentCases) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    let rows: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT comment_id FROM comments.comments WHERE kept_as IS NOT NULL
         ORDER BY comment_id FOR UPDATE",
    )
    .fetch_all(&mut *tx)
    .await?;
    let ids = rows
        .iter()
        .map(|id| text::id_from_db(id))
        .collect::<Result<Vec<_>, _>>()?;
    let needed = cases.needed(&mut tx, &ids, true).await?;
    for id in ids.iter().filter(|id| needed.iter().all(|(n, _)| n != *id)) {
        let gone =
            sqlx::query("DELETE FROM comments.comments WHERE comment_id = $1 AND kept_as = 'gone'")
                .bind(&id.to_bytes()[..])
                .execute(&mut *tx)
                .await?
                .rows_affected();
        if gone == 0 {
            tombstone(&mut tx, id).await?;
        }
    }
    tx.commit().await?;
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
/// a pass of the review would: takes the switch lock shared, locks the
/// comment row, checks that the post takes a comment of its writer
/// ([`not_taken`]), then calls [`publish_comment`]. The caller checked the post and standings.
/// Publishes `comments.comment_decided`.
/// See [`ws_core::PublishedComments::publish_on_appeal`].
pub(crate) async fn publish_appealed(
    conn: &mut Transaction<'static, Postgres>,
    state: &AppState,
    id: &ContentId,
    post_id: &ContentId,
) -> Result<bool, Failure> {
    let directory = state
        .key_directory()
        .ok_or(Failure::Internal("the app has no key directory"))?;
    lock_switch_shared(&mut *conn, post_id).await?;
    let row: Option<(String, i64, Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT state, received_at, account, post_account FROM comments.comments
         WHERE comment_id = $1 FOR UPDATE",
    )
    .bind(&id.to_bytes()[..])
    .fetch_optional(&mut **conn)
    .await?;
    let Some((held, received_at, writer, author)) = row else {
        return Ok(false);
    };
    let held = State::from_db(&held)?;
    if held != State::Held && held != State::Rephrase {
        return Ok(false);
    }
    let (author, by) = (
        text::account_from_db(&author)?,
        text::account_from_db(&writer)?,
    );
    let refused = not_taken(&mut *conn, state, post_id, &author, &by).await?;
    if refused.is_some() {
        return Ok(false);
    }
    let received_at = UnixTime::from_secs(text::u64_from_db(received_at)?);
    publish_comment(&mut *conn, directory, id, received_at).await?;
    publish_decided(conn, id, &writer).await?;
    Ok(true)
}

/// Marks the comment `id` as having the appeal state `appeal`, which the
/// writer's view shows. Changes only a comment in `held` or `rephrase`,
/// since the migration's check forbids `appeal` on other states. Publishes
/// `comments.comment_decided` for a rejection.
pub(crate) async fn set_appeal(
    tx: &mut Transaction<'static, Postgres>,
    id: &ContentId,
    appeal: &str,
) -> Result<(), Failure> {
    let writer: Option<Vec<u8>> = sqlx::query_scalar(
        "UPDATE comments.comments SET appeal = $2
         WHERE comment_id = $1 AND state IN ('held', 'rephrase') RETURNING account",
    )
    .bind(&id.to_bytes()[..])
    .bind(appeal)
    .fetch_optional(&mut **tx)
    .await?;
    match writer {
        Some(writer) if appeal == "rejected" => publish_decided(tx, id, &writer).await,
        _ => Ok(()),
    }
}
