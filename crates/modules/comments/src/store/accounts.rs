//! The account export, and the deletion of an account or a post.

use sqlx::{PgConnection, PgPool};
use ws_core::ContentCases;
use ws_protocol::{AccountId, ContentId, UnixTime};

use super::moderation::keep;
use super::read::MinePlace;
use super::{Own, OwnRow, begin, own};
use crate::error::Failure;
use crate::text;

/// How many rows one batch of [`erase`] or [`remove_post`] deletes at
/// most.
pub(crate) const ERASE_BATCH: i64 = 100;

/// Runs `sql`, a deletion of at most [`ERASE_BATCH`] rows that match
/// `key`, until it deletes nothing. Each batch is its own transaction and
/// only deletes, so a handler that stops in between goes on with the
/// rows that are left on its next delivery.
async fn delete_in_batches(pool: &PgPool, sql: &'static str, key: &[u8]) -> Result<(), Failure> {
    loop {
        let deleted = sqlx::query(sql)
            .bind(key)
            .bind(ERASE_BATCH)
            .execute(pool)
            .await?
            .rows_affected();
        if deleted == 0 {
            return Ok(());
        }
    }
}

/// Removes every comment of `account`, in every state, its deleted ones
/// included, what the review decided of them, every comment on its posts, the
/// positions of its posts, and its closed-comments rows.
pub(crate) async fn erase(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    let id = &account.as_bytes()[..];
    for sql in [
        "DELETE FROM comments.comments WHERE comment_id IN (
             SELECT comment_id FROM comments.comments WHERE account = $1 LIMIT $2)",
        "DELETE FROM comments.review_decisions WHERE comment_id IN (
             SELECT comment_id FROM comments.review_decisions WHERE account = $1 LIMIT $2)",
        "DELETE FROM comments.comments WHERE comment_id IN (
             SELECT comment_id FROM comments.comments WHERE post_account = $1 LIMIT $2)",
        "DELETE FROM comments.commented_posts WHERE post_id IN (
             SELECT post_id FROM comments.commented_posts WHERE post_account = $1 LIMIT $2)",
        "DELETE FROM comments.closed_posts WHERE post_id IN (
             SELECT post_id FROM comments.closed_posts WHERE post_account = $1 LIMIT $2)",
    ] {
        delete_in_batches(pool, sql, id).await?;
    }
    Ok(())
}

/// Removes every comment on the post `post_id`, in every state, the
/// post's positions, and its closed-comments row. A comment that a case of
/// `cases` needs stays for moderators alone, see [`release`](super::release).
pub(crate) async fn remove_post(
    pool: &PgPool,
    cases: &dyn ContentCases,
    post_id: &ContentId,
) -> Result<(), Failure> {
    let id = &post_id.to_bytes()[..];
    loop {
        let mut tx = begin(pool).await?;
        let ids: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT comment_id FROM comments.comments
             WHERE post_id = $1 AND kept_as IS DISTINCT FROM 'gone'
             ORDER BY comment_id LIMIT $2 FOR UPDATE",
        )
        .bind(id)
        .bind(ERASE_BATCH)
        .fetch_all(&mut *tx)
        .await?;
        if ids.is_empty() {
            break;
        }
        keep(&mut tx, cases, &ids, "gone").await?;
        sqlx::query(
            "DELETE FROM comments.comments
             WHERE comment_id = ANY($1) AND kept_as IS DISTINCT FROM 'gone'",
        )
        .bind(&ids)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
    }
    sqlx::query("DELETE FROM comments.commented_posts WHERE post_id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    sqlx::query("DELETE FROM comments.closed_posts WHERE post_id = $1")
        .bind(id)
        .execute(pool)
        .await?;
    Ok(())
}

/// One comment of the export: the writer's view, or what the row of a
/// deleted one keeps about it.
pub(crate) enum Exported {
    Kept(Own),
    Deleted {
        comment_id: ContentId,
        post_id: ContentId,
        received_at: UnixTime,
    },
}

/// How many rows one page of the export holds.
const EXPORT_PAGE: i64 = 100;

/// The next page of the posts of `account` whose comments are limited, after
/// the id `after`, each with whether its followers may still comment.
pub(crate) async fn limits_page(
    conn: &mut PgConnection,
    account: &AccountId,
    after: &[u8],
) -> Result<Vec<(ContentId, bool)>, Failure> {
    let rows: Vec<(Vec<u8>, bool)> = sqlx::query_as(
        "SELECT post_id, open_to_followers FROM comments.closed_posts
         WHERE post_account = $1 AND post_id > $2 ORDER BY post_id LIMIT $3",
    )
    .bind(&account.as_bytes()[..])
    .bind(after)
    .bind(EXPORT_PAGE)
    .fetch_all(conn)
    .await?;
    let read = |(id, followers): (Vec<u8>, bool)| Ok((text::id_from_db(&id)?, followers));
    rows.into_iter().map(read).collect()
}

/// One page of the comments of `account` for the export, oldest first,
/// after the place `after`, with the place of the last one if the list
/// goes on.
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    account: &AccountId,
    after: Option<MinePlace>,
) -> Result<(Vec<Exported>, Option<MinePlace>), Failure> {
    let (at, id) = match after {
        Some((at, id)) => (text::u64_to_db(at.as_secs())?, id.to_bytes().to_vec()),
        None => (-1, Vec::new()),
    };
    let rows: Vec<OwnRow> = sqlx::query_as(concat!(
        "SELECT ",
        own_columns!(),
        " FROM comments.comments
         WHERE account = $1 AND (received_at, comment_id) > ($2, $3)
           AND kept_as IS DISTINCT FROM 'gone'
         ORDER BY received_at, comment_id
         LIMIT $4"
    ))
    .bind(&account.as_bytes()[..])
    .bind(at)
    .bind(id)
    .bind(EXPORT_PAGE)
    .fetch_all(&mut *conn)
    .await?;
    let full = i64::try_from(rows.len()).unwrap_or(i64::MAX) == EXPORT_PAGE;
    let mut list = Vec::with_capacity(rows.len());
    let mut last = None;
    for row in rows {
        let comment_id = text::id_from_db(&row.0)?;
        let post_id = text::id_from_db(&row.1)?;
        let received_at = UnixTime::from_secs(text::u64_from_db(row.4)?);
        last = Some((received_at, comment_id));
        list.push(match own(row)? {
            Some(view) => Exported::Kept(view),
            None => Exported::Deleted {
                comment_id,
                post_id,
                received_at,
            },
        });
    }
    Ok((list, last.filter(|_| full)))
}
