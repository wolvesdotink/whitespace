//! The explore sample: the draw of a period and the pages of the stored
//! sample. The README gives the rule and its reasons.

use sqlx::postgres::PgRow;
use sqlx::{FromRow, PgConnection, PgPool, Row as _};
use ws_core::{AccountStanding, HubDirectory, KeyDirectory, ManifestRecords, Reader};
use ws_protocol::{AccountId, ContentId, UnixTime};

use super::{
    DbRow, Eligibility, MAX_BATCH, Page, Row, begin, begin_page, begin_read, media_data, row,
    servable, served,
};
use crate::env::Env;
use crate::error::Failure;
use crate::hooks::hook;
use crate::ordering::{
    EXPLORE_MAX_SAMPLE, EXPLORE_PERIOD_SECS, EXPLORE_POSTS_PER_ACCOUNT, EXPLORE_WINDOW_SECS,
    OrderingInput, PostAttributes, Rule, explore_period,
};
use crate::text;

/// The first key of the advisory lock of a draw, "expl" in ASCII. The
/// second is the period, so the first requests of one period draw once.
const EXPLORE_LOCK_CLASS: i32 = 0x6578_706c;

/// The candidates of a draw: from the posts published in `[$1, $2)`, the
/// newest `$3` of each account.
const CANDIDATES_SQL: &str = "SELECT p.post_id, p.account, p.seq, p.published_at
     FROM (
         SELECT q.post_id, q.account, q.seq, q.published_at,
                ROW_NUMBER() OVER (PARTITION BY q.account ORDER BY q.seq DESC) AS rn
         FROM posts.posts q
         WHERE q.published_at >= $1 AND q.published_at < $2
             AND NOT q.deleted AND q.withheld_by IS NULL
     ) p
     WHERE p.rn <= $3";

fn period_to_db(period: u64) -> Result<i64, Failure> {
    i64::try_from(period).map_err(|_| Failure::Internal("the explore period does not fit in i64"))
}

async fn is_drawn(conn: &mut PgConnection, period: i64) -> Result<bool, Failure> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM posts.explore_draws WHERE period = $1)")
            .bind(period)
            .fetch_one(conn)
            .await?,
    )
}

/// Draws the explore sample of the current period unless it is drawn, and
/// returns the period. Only a request that finds no draw takes the
/// period's lock. It then looks again, draws, and deletes the periods
/// before the last one.
pub(crate) async fn draw_explore(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    standing: &dyn AccountStanding,
    env: &Env,
) -> Result<u64, Failure> {
    let mut tx = begin_read(pool).await?;
    let now = directory.peek_hub_clock(&mut tx).await?;
    let period = explore_period(now.as_secs());
    let period_db = period_to_db(period)?;
    let drawn = is_drawn(&mut tx, period_db).await?;
    tx.commit().await?;
    if drawn {
        return Ok(period);
    }

    let mut tx = begin(pool).await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(EXPLORE_LOCK_CLASS)
        .bind(i32::try_from(period & 0x7FFF_FFFF).unwrap_or(0))
        .execute(&mut *tx)
        .await?;
    if is_drawn(&mut tx, period_db).await? {
        tx.commit().await?;
        return Ok(period);
    }

    let until = period.saturating_mul(EXPLORE_PERIOD_SECS);
    let candidates: Vec<(Vec<u8>, Vec<u8>, i64, i64)> = sqlx::query_as(CANDIDATES_SQL)
        .bind(text::time_to_db(until.saturating_sub(EXPLORE_WINDOW_SECS))?)
        .bind(text::time_to_db(until)?)
        .bind(i64::from(EXPLORE_POSTS_PER_ACCOUNT))
        .fetch_all(&mut *tx)
        .await?;
    let posts: Vec<PostAttributes> = candidates
        .into_iter()
        .map(|(post_id, account, seq, published_at)| {
            Ok(PostAttributes {
                post_id: text::post_id_from_db(&post_id)?,
                account: text::account_from_db(&account)?,
                published_at: UnixTime::from_secs(text::time_from_db(published_at)?),
                seq: text::seq_from_db(seq)?,
            })
        })
        .collect::<Result<_, Failure>>()?;

    // Used once and dropped: the seed is not stored, logged or served.
    let seed: [u8; 32] =
        ws_crypto::random_bytes().map_err(|_| Failure::Internal("the random source failed"))?;
    let ordered = Rule::ExploreSample.order(OrderingInput {
        posts,
        follows: None,
        seed,
    });

    // The first posts of the order whose account the hub did not delete. A
    // closed one is left out of each page instead, so that its posts are back
    // at once if a complaint opens it.
    // Asked for a sample's worth of posts at a time, so that a draw does
    // not look up every account that posted in the window.
    let most = usize::try_from(EXPLORE_MAX_SAMPLE).unwrap_or(usize::MAX);
    let mut chosen: Vec<Vec<u8>> = Vec::with_capacity(most);
    for posts in ordered.chunks(most) {
        let accounts: Vec<AccountId> = posts.iter().map(|post| post.account).collect();
        let gone = standing.deleted(&mut tx, &accounts).await?;
        chosen.extend(
            posts
                .iter()
                .filter(|post| !gone.contains(&post.account))
                .map(|post| post.post_id.to_bytes().to_vec()),
        );
        if chosen.len() >= most {
            break;
        }
    }
    chosen.truncate(most);

    hook!(env, ExploreChosen);
    sqlx::query("INSERT INTO posts.explore_draws (period) VALUES ($1)")
        .bind(period_db)
        .execute(&mut *tx)
        .await?;
    // An erasure may have removed a chosen post since, or hold its row
    // now. Such a post is left out: the lock keeps the others until the
    // commit, and skipping a held row never waits for the erasure, which
    // locks its rows in another order.
    sqlx::query(
        "INSERT INTO posts.explore_sample (period, position, post_id)
         SELECT $1, c.position - 1, c.post_id
         FROM unnest($2::bytea[]) WITH ORDINALITY AS c (post_id, position)
         JOIN (SELECT post_id FROM posts.posts WHERE post_id = ANY($2)
               FOR KEY SHARE SKIP LOCKED) AS kept USING (post_id)",
    )
    .bind(period_db)
    .bind(&chosen)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM posts.explore_draws WHERE period < $1")
        .bind(period_db.saturating_sub(1))
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(period)
}

/// The query of a page: the columns of a [`DbRow`], then the position.
const PAGE_SQL: &str = "SELECT p.post_id, p.account, p.received_at, p.published_at, p.seq,
            p.envelope, p.signer_key_id, p.record, p.manifest_id, s.position
     FROM posts.explore_sample s
     JOIN posts.posts p ON p.post_id = s.post_id
        AND NOT p.deleted AND p.withheld_by IS NULL
     WHERE s.period = $1 AND s.position >= $2
     ORDER BY s.position
     LIMIT $3";

/// One page of at most `limit` posts of the sample of `period`, from the
/// position `from` on, and the position of its last post if the sample
/// goes on after it.
///
/// It leaves out what the hub may not serve, as every public read does,
/// and the posts that accounts keep from `reader`,
/// and reads on in batches as [`page`](super::page) does. So a page is
/// short only at the end of the sample.
#[expect(
    clippy::too_many_arguments,
    reason = "one per collaborator: pool, records, page"
)]
pub(crate) async fn explore_page(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    records: &dyn ManifestRecords,
    standing: &dyn AccountStanding,
    reader: &Reader,
    period: u64,
    from: u32,
    limit: u32,
) -> Result<(Page, Option<u32>), Failure> {
    let period = period_to_db(period)?;
    let take = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut batch = i64::from(limit) + 1;
    let mut from = i64::from(from);
    let mut rows: Vec<Row> = Vec::with_capacity(take + 1);
    let mut positions: Vec<(ContentId, u32)> = Vec::with_capacity(take + 1);
    let mut tx = begin_page(pool).await?;
    loop {
        let selected: Vec<PgRow> = sqlx::query(PAGE_SQL)
            .bind(period)
            .bind(from)
            .bind(batch)
            .fetch_all(&mut *tx)
            .await?;
        let ended = i64::try_from(selected.len()).unwrap_or(i64::MAX) < batch;
        let mut read = Vec::with_capacity(selected.len());
        for found in &selected {
            let post = row(DbRow::from_row(found)?)?;
            let position: i32 = found.try_get("position")?;
            positions.push((post.post_id, position.unsigned_abs()));
            from = i64::from(position) + 1;
            read.push(post);
        }
        let accounts: Vec<AccountId> = read.iter().map(|post| post.account).collect();
        let gone = standing.hidden(&mut tx, &accounts).await?;
        let closed = reader.closed_to(&mut tx, &accounts).await?;
        read.retain(|post| !gone.contains(&post.account) && !closed.contains(&post.account));
        rows.extend(servable(&mut tx, directory, hub, records, read).await?);
        if rows.len() > take || ended {
            break;
        }
        batch = (batch * 2).min(MAX_BATCH);
    }
    let following = rows.get(take).map(|row| row.seq);
    let following_post = rows.get(take).map(Eligibility::of);
    rows.truncate(take);
    let last = rows.last().filter(|_| following.is_some()).and_then(|row| {
        positions
            .iter()
            .find(|(post_id, _)| *post_id == row.post_id)
            .map(|(_, position)| *position)
    });
    let media = media_data(&mut tx, records, &rows).await?;
    tx.commit().await?;
    let page = Page {
        served: served(rows, &media)?,
        following,
        following_post,
    };
    Ok((page, last))
}
