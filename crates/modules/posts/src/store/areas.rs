//! Which places have posts.

use std::collections::HashSet;

use sqlx::PgPool;
use ws_core::Area;

use super::{AREA_SQL, Audience, MAX_BATCH, Row, TOP, begin, begin_page, row};
use crate::error::Failure;
use crate::text;

/// How many posts a place has at least for the list to say that it has some.
const AREA_POSTS: usize = 10;
/// How many accounts these posts are from at least, so that the answer is about
/// a place and not about a person.
const AREA_ACCOUNTS: usize = 4;

/// Whether `area` and the places inside it have enough posts that the
/// `audience` reads, among the newest [`MAX_BATCH`]: one account with a long
/// history there makes nobody read all of it.
async fn has_posts(pool: &PgPool, audience: &Audience<'_>, area: Area) -> Result<bool, Failure> {
    let areas: Vec<&str> = area.with_all_inside().map(Area::id).collect();
    let (mut posts, mut accounts) = (0, HashSet::new());
    let (mut below, mut batch, mut read) = (TOP, 32, 0);
    let mut tx = begin_page(pool).await?;
    while read < MAX_BATCH {
        let selected = sqlx::query(AREA_SQL)
            .bind(&areas)
            .bind(text::seq_to_db(below)?)
            .bind(batch)
            .fetch_all(&mut *tx)
            .await?;
        let ended = i64::try_from(selected.len()).unwrap_or(i64::MAX) < batch;
        let selected: Vec<Row> = selected.iter().map(row).collect::<Result<_, _>>()?;
        if let Some(last) = selected.last() {
            below = last.seq;
        }
        for post in audience.keep(&mut tx, selected).await? {
            posts += 1;
            accounts.insert(post.account);
        }
        if posts >= AREA_POSTS && accounts.len() >= AREA_ACCOUNTS {
            return Ok(true);
        }
        if ended {
            break;
        }
        read += batch;
        batch = (batch * 2).min(MAX_BATCH - read);
    }
    Ok(false)
}

/// Finds the places with enough posts that the `audience` reads, and keeps them
/// in the place of those found before. Two rounds at once end with the union of
/// both, which the next one puts right.
pub(crate) async fn find_with_posts(pool: &PgPool, audience: &Audience<'_>) -> Result<(), Failure> {
    let mut found = Vec::new();
    for area in Area::all() {
        if has_posts(pool, audience, area).await? {
            found.push(area.id());
        }
    }
    let mut tx = begin(pool).await?;
    sqlx::query("DELETE FROM posts.areas_with_posts WHERE area <> ALL($1)")
        .bind(&found)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO posts.areas_with_posts (area) SELECT unnest($1::text[])
         ON CONFLICT DO NOTHING",
    )
    .bind(&found)
    .execute(&mut *tx)
    .await?;
    Ok(tx.commit().await?)
}

/// The ids that [`find_with_posts`] found last, in their order, without those
/// that left the list since.
pub(crate) async fn with_posts(pool: &PgPool) -> Result<Vec<String>, Failure> {
    let mut found: Vec<String> =
        sqlx::query_scalar("SELECT area FROM posts.areas_with_posts ORDER BY area COLLATE \"C\"")
            .fetch_all(pool)
            .await?;
    found.retain(|id| Area::from_id(id).is_some());
    Ok(found)
}
