//! The search for organisations by name.

use sqlx::PgPool;
use time::OffsetDateTime;
use ws_core::{AccountStanding, Page, Position, name_tsquery};

use crate::error::Failure;
use crate::store::with_open_owner;
use crate::text::refused_search;

/// The cursor prefix of the matches of a search.
pub(crate) const CURSOR: char = 's';

/// One organisation that everyone who is signed in can open: its id and name,
/// its website and, for its place in the list, when that was verified.
pub(crate) type Match = ([u8; 16], String, String, OffsetDateTime);

/// The public pages whose name has every word of `text` as the start of a
/// word, the newest verification first. Steps over those without an open
/// owner in batches that double, so in few queries.
pub(crate) async fn search(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    text: &str,
    mut after: Option<Position>,
    limit: usize,
) -> Result<Page<Match>, Failure> {
    let mut conn = pool.acquire().await?;
    let words = name_tsquery(&mut conn, text)
        .await?
        .map_err(refused_search)?;
    if words.is_empty() {
        return Ok(Page {
            items: Vec::new(),
            next: None,
        });
    }
    let mut found: Vec<Match> = Vec::new();
    let mut batch = ws_core::one_more(limit);
    // MATERIALIZED makes the index of the names come first: Postgres takes
    // every word prefix for a common one and would else read all verified
    // organisations for a name that nobody has.
    let query = "WITH named AS MATERIALIZED (
             SELECT id, name FROM organisations.organisations
             WHERE to_tsvector('simple', name) @@ $1::tsquery AND removed_by = '{}')
         SELECT v.organisation, named.name, v.website, v.verified_at
         FROM named JOIN organisations.verified_websites v ON v.organisation = named.id
         WHERE $2::timestamptz IS NULL OR (v.verified_at, v.organisation) < ($2, $3::bytea)
         ORDER BY v.verified_at DESC, v.organisation DESC
         LIMIT $4";
    loop {
        let rows: Vec<Match> = sqlx::query_as(query)
            .bind(&words)
            .bind(after.map(|(at, _)| at))
            .bind(after.map(|(_, org)| org))
            .bind(batch)
            .fetch_all(&mut *conn)
            .await?;
        let ended = ws_core::one_more(rows.len()) <= batch;
        after = rows.last().map(|&(org, _, _, at)| (at, org));
        let orgs: Vec<_> = rows.iter().map(|row| row.0).collect();
        let open = with_open_owner(&mut conn, standing, &orgs).await?;
        found.extend(rows.into_iter().filter(|row| open.contains(&row.0)));
        if ended || found.len() > limit {
            break;
        }
        batch = batch.saturating_mul(2);
    }
    Ok(Page::new(found, limit, CURSOR, |&(org, _, _, at)| {
        (at, org)
    }))
}
