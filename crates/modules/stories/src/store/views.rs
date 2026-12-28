//! How often a story was viewed. Nothing here learns who viewed it but
//! [`counted`], which writes nothing and forgets it when it returns.
//!
//! [`add`], [`forget`] and the erasure of an account lock rows of
//! `stories.views` in the order of their ids, so none waits for another in a
//! cycle, and no read waits for any.

use std::collections::BTreeMap;

use sqlx::{PgConnection, PgPool};
use ws_core::{AccountStanding, AppState, BlockCheck, KeyDirectory};
use ws_protocol::{AccountId, ContentId, UnixTime};

use super::{account_from_db, begin, content_id_from_db, ended_by, read::shown};
use crate::error::Failure;

fn db_ids(ids: &[ContentId]) -> Vec<Vec<u8>> {
    ids.iter().map(|id| id.to_bytes().to_vec()).collect()
}

/// Those of `story_ids` that get a view because `viewer` saw them: the stories
/// the hub serves to everyone that have not ended, so the number of an ended
/// story stands still, and one for the members of a project has none. None that `viewer` wrote or published for an organisation, and none of
/// an account with a block between the two. Writes nothing.
pub(crate) async fn counted(
    state: &AppState,
    directory: &dyn KeyDirectory,
    standing: &dyn AccountStanding,
    blocks: &dyn BlockCheck,
    viewer: &AccountId,
    story_ids: &[ContentId],
) -> Result<Vec<ContentId>, Failure> {
    let mut tx = begin(state.pool()).await?;
    let now = directory.peek_hub_clock(&mut tx).await?;
    let rows: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT story_id, account FROM stories.stories
         WHERE story_id = ANY($1) AND NOT deleted AND withheld_by IS NULL
               AND NOT for_members AND NOT taken_off AND published_at > $2
               AND account <> $3 AND published_by IS DISTINCT FROM $3",
    )
    .bind(db_ids(story_ids))
    .bind(ended_by(now)?)
    .bind(&viewer.as_bytes()[..])
    .fetch_all(&mut *tx)
    .await?;
    let accounts = rows.iter().map(|(_, account)| account_from_db(account));
    let accounts = accounts.collect::<Result<Vec<_>, _>>()?;
    let mut shown = shown(&mut tx, state, standing, accounts).await?;
    let blocked = blocks.blocked_among(&mut tx, viewer, &shown).await?;
    tx.commit().await?;
    shown.retain(|account| !blocked.contains(account));
    let viewed = rows.iter().filter(|(_, account)| {
        shown
            .iter()
            .any(|shown| shown.as_bytes()[..] == account[..])
    });
    viewed.map(|(story, _)| content_id_from_db(story)).collect()
}

/// Adds the views of every reader to the numbers, in one transaction, with the
/// locks in the order of the ids. A story that is gone since has no number, and
/// gets none.
pub(crate) async fn add(pool: &PgPool, views: BTreeMap<ContentId, i64>) -> Result<(), Failure> {
    if views.is_empty() {
        return Ok(());
    }
    let (stories, views): (Vec<ContentId>, Vec<i64>) = views.into_iter().unzip();
    let mut tx = begin(pool).await?;
    sqlx::query(
        "WITH locked AS (
             SELECT story_id, a.views FROM stories.views v
             JOIN unnest($1::bytea[], $2::bigint[]) AS a (story_id, views) USING (story_id)
             ORDER BY story_id FOR UPDATE OF v)
         UPDATE stories.views v SET views = v.views + locked.views
         FROM locked WHERE v.story_id = locked.story_id",
    )
    .bind(db_ids(&stories))
    .bind(views)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// The views of those of `story_ids` that are stories of `author` which they
/// did not delete, and with `now` of those alone that have not ended by then.
pub(crate) async fn of(
    conn: &mut PgConnection,
    author: &AccountId,
    story_ids: &[ContentId],
    now: Option<UnixTime>,
) -> Result<Vec<(ContentId, u64)>, Failure> {
    let rows: Vec<(Vec<u8>, i64)> = sqlx::query_as(
        "SELECT v.story_id, v.views FROM stories.views v JOIN stories.stories s USING (story_id)
         WHERE v.story_id = ANY($1) AND s.account = $2 AND s.published_at > $3",
    )
    .bind(db_ids(story_ids))
    .bind(&author.as_bytes()[..])
    .bind(now.map_or(Ok(-1), ended_by)?)
    .fetch_all(&mut *conn)
    .await?;
    let count = |(id, views): (Vec<u8>, i64)| {
        let views =
            u64::try_from(views).map_err(|_| Failure::Internal("a negative number of views"))?;
        Ok((content_id_from_db(&id)?, views))
    };
    rows.into_iter().map(count).collect()
}

/// How often each of `stories`, which end now, was viewed: `None` for one that
/// its author deleted, that a moderator withholds or that was taken off its
/// project.
pub(super) async fn last(
    conn: &mut PgConnection,
    stories: &[Vec<u8>],
) -> Result<Vec<(ContentId, Option<u64>)>, Failure> {
    let rows: Vec<(Vec<u8>, Option<i64>)> = sqlx::query_as(
        "SELECT s.story_id, CASE WHEN s.withheld_by IS NULL AND NOT s.taken_off THEN v.views END
         FROM stories.stories s LEFT JOIN stories.views v USING (story_id)
         WHERE s.story_id = ANY($1)",
    )
    .bind(stories)
    .fetch_all(conn)
    .await?;
    let last = |(id, views): (Vec<u8>, Option<i64>)| {
        let views = views.map(u64::try_from).transpose();
        let views = views.map_err(|_| Failure::Internal("a negative number of views"))?;
        Ok((content_id_from_db(&id)?, views))
    };
    rows.into_iter().map(last).collect()
}

/// Forgets the views of `stories`, which their authors delete or which ended.
pub(super) async fn forget(conn: &mut PgConnection, stories: &[Vec<u8>]) -> Result<(), Failure> {
    sqlx::query(
        "DELETE FROM stories.views WHERE story_id IN (
             SELECT story_id FROM stories.views WHERE story_id = ANY($1)
             ORDER BY story_id FOR UPDATE)",
    )
    .bind(stories)
    .execute(&mut *conn)
    .await?;
    Ok(())
}
