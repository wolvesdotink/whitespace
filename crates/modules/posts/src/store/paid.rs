//! Who paid for a post, beside its author's label: section 6 of
//! `docs/decisions/0011-collaborations.md`.

use sqlx::{PgConnection, PgPool};
use ws_core::{AppState, Pages, public_pages};
use ws_protocol::{AccountId, ContentId};

use super::{begin, in_batches};
use crate::error::Failure;
use crate::text;

/// Notes that `payer` paid for the post `post_id`, which the transaction of
/// `conn` publishes, unless the hub deleted `payer`.
///
/// The table's lock comes first: either [`forget`] waits for the caller's
/// commit and finds the row, or the deletion that it follows is seen here.
pub(super) async fn note(
    state: &AppState,
    conn: &mut PgConnection,
    post_id: &ContentId,
    payer: &AccountId,
) -> Result<(), Failure> {
    let missing = Failure::Internal("the app has no account standing");
    let standing = state.account_standing().ok_or(missing)?;
    sqlx::query("LOCK TABLE posts.paid IN ROW EXCLUSIVE MODE")
        .execute(&mut *conn)
        .await?;
    if standing.deleted(conn, &[*payer]).await?.is_empty() {
        sqlx::query("INSERT INTO posts.paid (post_id, paid_by) VALUES ($1, $2)")
            .bind(&post_id.to_bytes()[..])
            .bind(&payer.as_bytes()[..])
            .execute(conn)
            .await?;
    }
    Ok(())
}

/// Those of `posts` that an organisation paid for, each with its id, while
/// everyone reads the page of the organisation.
pub(super) async fn of(
    conn: &mut PgConnection,
    pages: &[&dyn Pages],
    posts: &[ContentId],
) -> Result<Vec<(ContentId, AccountId)>, Failure> {
    let ids: Vec<Vec<u8>> = posts.iter().map(|id| id.to_bytes().to_vec()).collect();
    let rows: Vec<(Vec<u8>, Vec<u8>)> =
        sqlx::query_as("SELECT post_id, paid_by FROM posts.paid WHERE post_id = ANY($1)")
            .bind(ids)
            .fetch_all(&mut *conn)
            .await?;
    let paid = rows
        .iter()
        .map(|(post, payer)| Ok((text::post_id_from_db(post)?, text::account_from_db(payer)?)));
    let mut paid = paid.collect::<Result<Vec<_>, Failure>>()?;
    let payers: Vec<AccountId> = paid.iter().map(|(_, payer)| *payer).collect();
    let public = public_pages(pages, conn, &payers).await?;
    paid.retain(|(_, payer)| public.contains(payer));
    Ok(paid)
}

/// Forgets what `account`, which the hub deleted, paid for.
pub(super) async fn forget(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    sqlx::query("LOCK TABLE posts.paid IN SHARE MODE")
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    let sql = "DELETE FROM posts.paid WHERE post_id IN (
                   SELECT post_id FROM posts.paid WHERE paid_by = $1 LIMIT $2)";
    in_batches(pool, sql, account).await
}
