//! The search for organisations by name.

use sqlx::PgPool;
use time::OffsetDateTime;
use ws_core::{Page, Position, name_tsquery};

use crate::error::Failure;
use crate::text::refused_search;

/// The cursor prefix of the matches of a search.
pub(crate) const CURSOR: char = 's';

/// One match: the organisation's id and name, its website and when that was
/// verified.
pub(crate) type Match = ([u8; 16], String, String, OffsetDateTime);

/// The public pages whose name has every word of `text` as the start of a
/// word, the newest verification first.
pub(crate) async fn search(
    pool: &PgPool,
    text: &str,
    after: Option<Position>,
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
    // MATERIALIZED makes the index of the
    // names come first: Postgres takes every word prefix for a common one and
    // would else read all verified organisations for a name that nobody has.
    let rows: Vec<Match> = sqlx::query_as(
        "WITH named AS MATERIALIZED (
             SELECT id, name FROM organisations.organisations
             WHERE to_tsvector('simple', name) @@ $1::tsquery AND removed_by = '{}')
         SELECT v.organisation, named.name, v.website, v.verified_at
         FROM named JOIN organisations.verified_websites v ON v.organisation = named.id
         WHERE $2::timestamptz IS NULL OR (v.verified_at, v.organisation) < ($2, $3::bytea)
         ORDER BY v.verified_at DESC, v.organisation DESC
         LIMIT $4",
    )
    .bind(words)
    .bind(after.map(|(at, _)| at))
    .bind(after.map(|(_, org)| org))
    .bind(ws_core::one_more(limit))
    .fetch_all(&mut *conn)
    .await?;
    Ok(Page::new(rows, limit, CURSOR, |&(org, _, _, at)| (at, org)))
}
