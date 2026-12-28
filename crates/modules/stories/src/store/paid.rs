//! Who paid for a story, beside its author's label: section 6 of
//! `docs/decisions/0011-collaborations.md`.

use sqlx::{PgConnection, PgPool};
use ws_core::AppState;
use ws_protocol::{AccountId, ContentId};

use super::{BATCH, begin};
use crate::error::Failure;

/// Notes that `payer` paid for the story `story_id`, whose row the transaction
/// of `conn` holds, unless the hub deleted `payer`.
///
/// The table's lock comes first: either [`forget`] waits for the caller's
/// commit and finds the row, or the deletion that it follows is seen here.
pub(super) async fn note(
    state: &AppState,
    conn: &mut PgConnection,
    story_id: &ContentId,
    payer: &AccountId,
) -> Result<(), Failure> {
    let missing = Failure::Internal("the app has no account standing");
    let standing = state.account_standing().ok_or(missing)?;
    sqlx::query("LOCK TABLE stories.paid IN ROW EXCLUSIVE MODE")
        .execute(&mut *conn)
        .await?;
    if standing.deleted(conn, &[*payer]).await?.is_empty() {
        sqlx::query("INSERT INTO stories.paid (story_id, paid_by) VALUES ($1, $2)")
            .bind(&story_id.to_bytes()[..])
            .bind(&payer.as_bytes()[..])
            .execute(conn)
            .await?;
    }
    Ok(())
}

/// Forgets what `account`, which the hub deleted, paid for.
pub(super) async fn forget(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    sqlx::query("LOCK TABLE stories.paid IN SHARE MODE")
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    loop {
        let gone = sqlx::query(
            "DELETE FROM stories.paid WHERE story_id IN (
                 SELECT story_id FROM stories.paid WHERE paid_by = $1 LIMIT $2)",
        )
        .bind(&account.as_bytes()[..])
        .bind(BATCH)
        .execute(pool)
        .await?
        .rows_affected();
        if gone < BATCH.unsigned_abs() {
            return Ok(());
        }
    }
}
