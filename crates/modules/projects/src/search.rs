//! The search for public projects by name.

use sqlx::PgPool;
use time::OffsetDateTime;
use ws_core::{Page, Position, SearchOrder, words_tsquery};

use crate::error::Failure;

/// One project that everyone who is signed in can open: its id, its name and
/// description and, for its place in the list, since when it is public.
pub(crate) type Match = ([u8; 16], String, String, OffsetDateTime);

/// The page of matches after `$2` and `$3`, compared by `$after`.
macro_rules! search_sql {
    ($after:literal, $order:literal) => {
        concat!(
            "SELECT id, name, description, public_at FROM projects.projects
             WHERE words @@ nullif($1, '')::tsquery AND removed_by = '{}' AND public_at <= now()
               AND ($2::timestamptz IS NULL OR (public_at, id) ",
            $after,
            " ($2, $3::bytea))
             ORDER BY public_at ",
            $order,
            ", id ",
            $order,
            " LIMIT $4"
        )
    };
}

/// The public pages whose name has every word of `text` as the start of a
/// word.
pub(crate) async fn search(
    pool: &PgPool,
    text: &str,
    order: SearchOrder,
    after: Option<Position>,
    limit: usize,
) -> Result<Page<Match>, Failure> {
    let mut conn = pool.acquire().await?;
    let words = words_tsquery(&mut conn, text, &[]).await?;
    let sql = match order {
        SearchOrder::Newest => search_sql!("<", "DESC"),
        SearchOrder::Oldest => search_sql!(">", "ASC"),
    };
    let found: Vec<Match> = sqlx::query_as(sql)
        .bind(words)
        .bind(after.map(|(at, _)| at))
        .bind(after.map(|(_, project)| project))
        .bind(ws_core::one_more(limit))
        .fetch_all(&mut *conn)
        .await?;
    Ok(Page::new(found, limit, order.list(), |found| {
        (found.3, found.0)
    }))
}
