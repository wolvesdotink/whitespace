//! How often a post was viewed. Nothing here learns who viewed it but
//! [`counted`], which writes nothing and forgets it when it returns.
//!
//! [`add`] locks rows of `posts.views` alone, in the order of their ids, as
//! the erasure of an account does. So neither waits for the other in a cycle, and
//! no read waits for either.

use std::collections::BTreeMap;

use sqlx::{PgConnection, PgPool};
use ws_core::{AccountStanding, BlockCheck, Pages};
use ws_protocol::{AccountId, ContentId};

use super::{begin, begin_read, published_accounts, published_by};
use crate::error::Failure;
use crate::text;

fn db_ids(ids: &[ContentId]) -> Vec<Vec<u8>> {
    ids.iter().map(|id| id.to_bytes().to_vec()).collect()
}

/// Those of `post_ids` that get a view because `viewer` saw them: the posts
/// that everyone reads somewhere, but none that `viewer` wrote or published for
/// an organisation, none of an account that a moderator closed, and none of an
/// account with a block between the two. Writes nothing.
pub(crate) async fn counted(
    pool: &PgPool,
    pages: &[&dyn Pages],
    standing: &dyn AccountStanding,
    blocks: &dyn BlockCheck,
    viewer: &AccountId,
    post_ids: &[ContentId],
) -> Result<Vec<ContentId>, Failure> {
    let mut tx = begin_read(pool).await?;
    let mut found = published_accounts(&mut tx, pages, post_ids, None).await?;
    let authors: Vec<AccountId> = found.iter().map(|(_, author)| *author).collect();
    let hidden = standing.hidden(&mut tx, &authors).await?;
    let blocked = blocks.blocked_among(&mut tx, viewer, &authors).await?;
    let own = published_by(&mut tx, viewer, post_ids).await?;
    tx.commit().await?;
    found.retain(|(post, author)| {
        author != viewer
            && !hidden.contains(author)
            && !blocked.contains(author)
            && !own.contains(post)
    });
    Ok(found.into_iter().map(|(post, _)| post).collect())
}

/// Adds the views of every reader to the numbers, in one transaction. A post
/// that its author deleted since has no number, and gets none.
pub(crate) async fn add(pool: &PgPool, views: BTreeMap<ContentId, i64>) -> Result<(), Failure> {
    if views.is_empty() {
        return Ok(());
    }
    let (posts, views): (Vec<ContentId>, Vec<i64>) = views.into_iter().unzip();
    let mut tx = begin(pool).await?;
    sqlx::query(
        "WITH locked AS (
             SELECT post_id, a.views FROM posts.views v
             JOIN unnest($1::bytea[], $2::bigint[]) AS a (post_id, views) USING (post_id)
             ORDER BY post_id FOR UPDATE OF v)
         UPDATE posts.views v SET views = v.views + locked.views
         FROM locked WHERE v.post_id = locked.post_id",
    )
    .bind(db_ids(&posts))
    .bind(views)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// The views of those of `post_ids` that are posts of `author` and that they
/// did not delete. `withheld` says whether those that a moderator withholds are
/// among them.
pub(crate) async fn of(
    conn: &mut PgConnection,
    author: &AccountId,
    post_ids: &[ContentId],
    withheld: bool,
) -> Result<Vec<(ContentId, u64)>, Failure> {
    let rows: Vec<(Vec<u8>, i64)> = sqlx::query_as(
        "SELECT v.post_id, v.views FROM posts.views v JOIN posts.posts p USING (post_id)
         WHERE v.post_id = ANY($1) AND p.account = $2 AND ($3 OR p.withheld_by IS NULL)",
    )
    .bind(db_ids(post_ids))
    .bind(&author.as_bytes()[..])
    .bind(withheld)
    .fetch_all(&mut *conn)
    .await?;
    let count = |(id, views): (Vec<u8>, i64)| {
        let views =
            u64::try_from(views).map_err(|_| Failure::Internal("a negative number of views"))?;
        Ok((text::post_id_from_db(&id)?, views))
    };
    rows.into_iter().map(count).collect()
}

/// Forgets the views of a post its author deletes.
pub(crate) async fn forget(conn: &mut PgConnection, post_id: &ContentId) -> Result<(), Failure> {
    sqlx::query("DELETE FROM posts.views WHERE post_id = $1")
        .bind(&post_id.to_bytes()[..])
        .execute(&mut *conn)
        .await?;
    Ok(())
}
