//! The explore sample: the draw of a period and the pages of the stored
//! sample. The README gives the rule and its reasons.

use std::collections::HashSet;

use sqlx::{PgConnection, PgPool, Row as _};
use ws_core::{HubDirectory, KeyDirectory, ManifestRecords};
use ws_protocol::{AccountId, ContentId, UnixTime};

use super::{
    Audience, MAX_BATCH, Page, Row, begin, begin_page, begin_read, page_of, published_accounts,
    row, servable, topic_from_db,
};
use crate::env::Env;
use crate::error::Failure;
use crate::hooks::hook;
use crate::ordering::{
    EXPLORE_ENOUGH, EXPLORE_MAX_SAMPLE, EXPLORE_PERIOD_SECS, EXPLORE_POSTS_PER_ACCOUNT,
    EXPLORE_REDRAW_SECS, EXPLORE_WINDOW_SECS, OrderingInput, PostAttributes, Rule, explore_hour,
    explore_period,
};
use crate::text;

/// The first key of the advisory lock of a draw, "expl" in ASCII. The
/// second is the hour, so requests that find a draw due at once draw once.
const EXPLORE_LOCK_CLASS: i32 = 0x6578_706c;

/// The candidates of a draw, no highlight among them: from the posts published at `$1` or later, the
/// newest `$2` of each account.
const WINDOW_SQL: &str = "SELECT p.post_id, p.account, p.seq, p.published_at, p.topic
     FROM (
         SELECT q.post_id, q.account, q.seq, q.published_at, q.topic,
                ROW_NUMBER() OVER (PARTITION BY q.account ORDER BY q.seq DESC) AS rn
         FROM posts.posts q
         WHERE q.published_at >= $1 AND NOT q.deleted AND q.withheld_by IS NULL
             AND NOT q.highlight
     ) p
     WHERE p.rn <= $2";

/// The candidates of a small sample: the newest `$1` posts of any age that
/// are among the newest `$2` of their account. It walks back by publication
/// time and stops at the last one it needs. Postgres looks the oldest place
/// of an account up once and keeps it, so an account with many posts costs
/// one read of each. On a busy window it is slower than [`WINDOW_SQL`].
const NEWEST_SQL: &str = "SELECT p.post_id, p.account, p.seq, p.published_at, p.topic
     FROM posts.posts p
     LEFT JOIN LATERAL (
         SELECT n.seq FROM posts.posts n
         WHERE n.account = p.account AND NOT n.deleted AND n.withheld_by IS NULL
             AND NOT n.highlight
         ORDER BY n.seq DESC OFFSET $2 - 1 LIMIT 1
     ) oldest ON true
     WHERE NOT p.deleted AND p.withheld_by IS NULL AND NOT p.highlight AND p.seq >= COALESCE(oldest.seq, 0)
     ORDER BY p.published_at DESC, p.seq DESC
     LIMIT $1";

/// The latest period of the hour that starts with the period `$1`, unless a
/// draw is due in the period `$2`: its sample is small, it is of an earlier
/// minute, and the hub published a post since.
const CURRENT_SQL: &str = "SELECT d.period
     FROM (SELECT period, small_at FROM posts.explore_draws
           WHERE period >= $1 ORDER BY period DESC LIMIT 1) d
     WHERE d.period >= $2 OR d.small_at IS NULL
         OR d.small_at = (SELECT value FROM posts.publication_counter)";

fn period_to_db(period: u64) -> Result<i64, Failure> {
    i64::try_from(period).map_err(|_| Failure::Internal("the explore period does not fit in i64"))
}

async fn current(conn: &mut PgConnection, now: i64, hour: i64) -> Result<Option<u64>, Failure> {
    let period: Option<i64> = sqlx::query_scalar(CURRENT_SQL)
        .bind(hour)
        .bind(now)
        .fetch_optional(conn)
        .await?;
    Ok(period.map(i64::unsigned_abs))
}

/// `post_id`, `account`, `seq`, `published_at`, `topic`.
type CandidateRow = (Vec<u8>, Vec<u8>, i64, i64, Option<String>);

async fn candidates(
    conn: &mut PgConnection,
    sql: &'static str,
    first: i64,
) -> Result<Vec<PostAttributes>, Failure> {
    let found: Vec<CandidateRow> = sqlx::query_as(sql)
        .bind(first)
        .bind(i64::from(EXPLORE_POSTS_PER_ACCOUNT))
        .fetch_all(conn)
        .await?;
    found
        .into_iter()
        .map(|(post_id, account, seq, published_at, topic)| {
            Ok(PostAttributes {
                post_id: text::post_id_from_db(&post_id)?,
                account: text::account_from_db(&account)?,
                pages: [None, None],
                topic: topic_from_db(topic),
                published_at: UnixTime::from_secs(text::time_from_db(published_at)?),
                seq: text::seq_from_db(seq)?,
            })
        })
        .collect()
}

/// Draws the explore sample if a draw is due, and returns the current
/// period. Only a request that finds a draw due takes the hour's lock. It
/// then looks again, draws, and deletes the periods before the last hour.
pub(crate) async fn draw_explore(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    audience: &Audience<'_>,
    env: &Env,
) -> Result<u64, Failure> {
    let mut tx = begin_read(pool).await?;
    let now = directory.peek_hub_clock(&mut tx).await?;
    let period = explore_period(now.as_secs());
    let period_db = period_to_db(period)?;
    let hour = period_to_db(explore_hour(period))?;
    let drawn = current(&mut tx, period_db, hour).await?;
    tx.commit().await?;
    if let Some(drawn) = drawn {
        return Ok(drawn);
    }

    let mut tx = begin(pool).await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(EXPLORE_LOCK_CLASS)
        .bind(i32::try_from(hour & 0x7FFF_FFFF).unwrap_or(0))
        .execute(&mut *tx)
        .await?;
    if let Some(drawn) = current(&mut tx, period_db, hour).await? {
        tx.commit().await?;
        return Ok(drawn);
    }

    // Read before the posts: a publication that commits between the two is
    // drawn once more, and never missed.
    let published: i64 = sqlx::query_scalar("SELECT value FROM posts.publication_counter")
        .fetch_one(&mut *tx)
        .await?;
    let from = text::time_to_db(now.as_secs().saturating_sub(EXPLORE_WINDOW_SECS))?;
    let mut posts = candidates(&mut tx, WINDOW_SQL, from).await?;
    let small = posts.len() < usize::try_from(EXPLORE_ENOUGH).unwrap_or(usize::MAX);
    if small {
        posts = candidates(&mut tx, NEWEST_SQL, i64::from(EXPLORE_ENOUGH)).await?;
    }

    // Used once and dropped: the seed is not stored, logged or served.
    let seed: [u8; 32] =
        ws_crypto::random_bytes().map_err(|_| Failure::Internal("the random source failed"))?;
    let ordered = Rule::ExploreSample.order(OrderingInput {
        posts,
        follows: None,
        seed,
    });

    // The first posts of the order that everyone reads somewhere and whose
    // account the hub did not delete. A closed one is left out of each page instead, so that its posts are back
    // at once if a complaint opens it.
    // Asked for a sample's worth of posts at a time, so that a draw does
    // not look up every account that posted in the window.
    let most = usize::try_from(EXPLORE_MAX_SAMPLE).unwrap_or(usize::MAX);
    let mut chosen: Vec<Vec<u8>> = Vec::with_capacity(most);
    for posts in ordered.chunks(most) {
        let accounts: Vec<AccountId> = posts.iter().map(|post| post.account).collect();
        let gone = audience.standing.deleted(&mut tx, &accounts).await?;
        let ids: Vec<ContentId> = posts.iter().map(|post| post.post_id).collect();
        let public = published_accounts(&mut tx, &audience.pages, &ids, None).await?;
        let public: HashSet<ContentId> = public.into_iter().map(|(post_id, _)| post_id).collect();
        chosen.extend(
            posts
                .iter()
                .filter(|post| !gone.contains(&post.account) && public.contains(&post.post_id))
                .map(|post| post.post_id.to_bytes().to_vec()),
        );
        if chosen.len() >= most {
            break;
        }
    }
    chosen.truncate(most);

    hook!(env, ExploreChosen);
    sqlx::query("INSERT INTO posts.explore_draws (period, small_at) VALUES ($1, $2)")
        .bind(period_db)
        .bind(small.then_some(published))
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
        .bind(period_to_db(explore_hour(
            period.saturating_sub(EXPLORE_PERIOD_SECS / EXPLORE_REDRAW_SECS),
        ))?)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(period)
}

/// The query of a page: the columns that [`row`] reads, then the position.
const PAGE_SQL: &str = "SELECT p.post_id, p.account, p.received_at, p.published_at, p.seq,
            p.envelope, p.signer_key_id, p.record, p.manifest_id, p.organisation, p.project,
            p.on_timeline, p.highlight, p.author_left, p.topic, p.area, p.marked_as_ad,
            s.position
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
/// and what the `audience` does not read,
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
    audience: &Audience<'_>,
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
        let selected = sqlx::query(PAGE_SQL)
            .bind(period)
            .bind(from)
            .bind(batch)
            .fetch_all(&mut *tx)
            .await?;
        let ended = i64::try_from(selected.len()).unwrap_or(i64::MAX) < batch;
        let mut read = Vec::with_capacity(selected.len());
        for found in &selected {
            let post = row(found)?;
            let position: i32 = found.try_get("position")?;
            positions.push((post.post_id, position.unsigned_abs()));
            from = i64::from(position) + 1;
            read.push(post);
        }
        let read = audience.keep(&mut tx, read).await?;
        rows.extend(servable(&mut tx, directory, hub, records, read).await?);
        if rows.len() > take || ended {
            break;
        }
        batch = (batch * 2).min(MAX_BATCH);
    }
    let page = page_of(
        &mut tx,
        directory,
        hub,
        records,
        &audience.pages,
        rows,
        take,
    )
    .await?;
    tx.commit().await?;
    let last = page.next().and_then(|_| page.served.posts.last());
    let last = last.and_then(|post| {
        positions
            .iter()
            .find(|(post_id, _)| *post_id == post.post_id)
            .map(|(_, position)| *position)
    });
    Ok((page, last))
}
