//! The words of posts, and the search for posts by them. The README says what
//! finds what and what a search reads.

use sqlx::PgPool;
use ws_core::{HubDirectory, KeyDirectory, ManifestRecords, plain_text, words_tsquery};
use ws_protocol::post::{Block, Post, SignedPost};

use super::{Audience, Page, Row, begin_read, page_of, row, servable};
use crate::error::Failure;
use crate::ordering::Rule;
use crate::text;

/// The languages whose word forms find each other, as Postgres names them.
/// Every post is read in both, whatever language it names.
const LANGUAGES: [&str; 2] = ["german", "english"];

/// How many characters of a post the search knows: twice as many as a post of
/// plain letters may have. A character can carry marks beyond counting, and
/// Postgres refuses the words of a text of more than a megabyte.
const MAX_INDEXED: usize = 10_000;

/// After how many matches a search ends that has not filled its page, as the
/// search for people does: the accounts it leaves out cannot make one request
/// read everything.
const MAX_MATCHES: i64 = 1000;

/// The words of the text `$parameter`, which [`indexed_text`] made: each as it
/// stands and its stem in each of [`LANGUAGES`]. Without their places, so that
/// nothing can be ranked by them.
macro_rules! words {
    ($parameter:literal) => {
        concat!(
            "strip(to_tsvector('simple', ",
            $parameter,
            ") || to_tsvector('german', ",
            $parameter,
            ") || to_tsvector('english', ",
            $parameter,
            "))"
        )
    };
}
pub(super) use words;

/// What the search knows of `post`: its text blocks. Neither the text beside
/// an image nor the title of a recording.
pub(super) fn indexed_text(post: &Post) -> String {
    let texts = post.blocks().iter().filter_map(|block| match block {
        Block::Text(text) => Some(text.text()),
        _ => None,
    });
    let text = plain_text(&texts.collect::<Vec<_>>().join(" "));
    text.chars().take(MAX_INDEXED).collect()
}

/// Stores the words of every post that has none, in the order the hub
/// published them. Each is one statement that locks one row and looks again
/// once it holds it: a deletion that came first leaves the post without words,
/// and one that comes later clears them.
pub(crate) async fn index(pool: &PgPool) -> Result<(), Failure> {
    let mut after = 0_i64;
    loop {
        let rows: Vec<(Vec<u8>, i64, Vec<u8>)> = sqlx::query_as(
            "SELECT post_id, seq, envelope FROM posts.posts
             WHERE words IS NULL AND NOT deleted AND seq > $1 ORDER BY seq LIMIT 100",
        )
        .bind(after)
        .fetch_all(pool)
        .await?;
        let Some(&(_, last, _)) = rows.last() else {
            return Ok(());
        };
        after = last;
        for (post_id, _, envelope) in rows {
            let post = SignedPost::from_bytes(&envelope)
                .and_then(|signed| signed.read_stored())
                .map_err(|_| Failure::Internal("a stored post does not parse"))?;
            sqlx::query(concat!(
                "UPDATE posts.posts SET words = ",
                words!("$2"),
                " WHERE post_id = $1 AND words IS NULL AND NOT deleted"
            ))
            .bind(post_id)
            .bind(indexed_text(&post))
            .execute(pool)
            .await?;
        }
    }
}

/// The place of a post in the order of a search: when the hub published it,
/// and its sequence number.
pub(crate) type Place = (u64, u64);

/// The query of one batch: the posts that match the tsquery `$1` after the
/// place `$2` and `$3`, at most `$4`, as the columns that [`row`] reads.
///
/// `near` looks among `ahead`, the next 1000 posts of the order, which fills
/// a page of a common word. If it does not and more posts follow, the index of
/// the words gives every match. `OFFSET 0` keeps that branch from walking the
/// order, which Postgres chooses for a rare word when it cannot tell that it
/// is rare, and which then reads every post.
macro_rules! search_sql {
    ($after:literal, $order:literal) => {
        concat!(
            "WITH ahead AS MATERIALIZED (
                 SELECT post_id, published_at, seq, words FROM posts.posts
                 WHERE NOT deleted AND withheld_by IS NULL
                     AND ($2::bigint IS NULL OR (published_at, seq) ",
            $after,
            " ($2, $3::bigint))
                 ORDER BY published_at ",
            $order,
            ", seq ",
            $order,
            " LIMIT 1000),
             near AS MATERIALIZED (
                 SELECT post_id FROM ahead WHERE words @@ $1::tsquery
                 ORDER BY published_at ",
            $order,
            ", seq ",
            $order,
            " LIMIT $4)
             SELECT post_id, account, received_at, published_at, seq, envelope,
                    signer_key_id, record, manifest_id, organisation, project, on_timeline,
                    highlight, author_left, topic, area, marked_as_ad
             FROM posts.posts JOIN (
                 SELECT post_id FROM near
                 UNION
                 (SELECT post_id FROM (
                      SELECT post_id, published_at, seq FROM posts.posts
                      WHERE words @@ $1::tsquery AND NOT deleted AND withheld_by IS NULL
                          AND NOT EXISTS (SELECT FROM near OFFSET $4 - 1)
                          AND EXISTS (SELECT FROM ahead OFFSET 999) OFFSET 0) AS matching
                  WHERE $2::bigint IS NULL OR (published_at, seq) ",
            $after,
            " ($2, $3::bigint)
                  ORDER BY published_at ",
            $order,
            ", seq ",
            $order,
            " LIMIT $4)
             ) AS found USING (post_id)
             ORDER BY published_at ",
            $order,
            ", seq ",
            $order,
            " LIMIT $4"
        )
    };
}

/// One page of at most `limit` posts that have every word of `text`, in the
/// order of `rule` after the place `after`, and the place of its last post if
/// the search goes on after it.
///
/// It leaves out what the hub may not serve and what the `audience` does not
/// read, and reads on in batches as [`page`](super::page) does, up to
/// [`MAX_MATCHES`]. So a page is short only at the end of a search.
#[expect(
    clippy::too_many_arguments,
    reason = "one per collaborator: pool, records, page"
)]
pub(crate) async fn search_page(
    pool: &PgPool,
    directory: &dyn KeyDirectory,
    hub: &dyn HubDirectory,
    records: &dyn ManifestRecords,
    audience: &Audience<'_>,
    text: &str,
    rule: Rule,
    after: Option<Place>,
    limit: u32,
) -> Result<(Page, Option<Place>), Failure> {
    let sql = match rule {
        Rule::NewestFirst => search_sql!("<", "DESC"),
        Rule::OldestFirst => search_sql!(">", "ASC"),
        Rule::ExploreSample | Rule::ChosenByStaff => {
            return Err(Failure::Internal("no search has this order"));
        }
    };
    let mut after = match after {
        Some((at, seq)) => Some((text::time_to_db(at)?, text::seq_to_db(seq)?)),
        None => None,
    };
    let take = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut batch = i64::from(limit) + 1;
    let mut read = 0;
    let mut rows: Vec<Row> = Vec::with_capacity(take + 1);
    // Not `begin_page`: the index of the words answers only a bitmap scan.
    let mut tx = begin_read(pool).await?;
    let words = words_tsquery(&mut tx, text, &LANGUAGES).await?;
    if words.is_empty() {
        return Ok((Page::default(), None));
    }
    loop {
        // Not a prepared statement: Postgres plans each search for its words.
        let selected = sqlx::query(sql)
            .bind(&words)
            .bind(after.map(|(at, _)| at))
            .bind(after.map(|(_, seq)| seq))
            .bind(batch)
            .persistent(false)
            .fetch_all(&mut *tx)
            .await?;
        read += batch;
        let ended =
            i64::try_from(selected.len()).unwrap_or(i64::MAX) < batch || read >= MAX_MATCHES;
        let selected: Vec<Row> = selected.iter().map(row).collect::<Result<_, _>>()?;
        if let Some(last) = selected.last() {
            let at = text::time_to_db(last.published_at.as_secs())?;
            after = Some((at, text::seq_to_db(last.seq)?));
        }
        let selected = audience.keep(&mut tx, selected).await?;
        rows.extend(servable(&mut tx, directory, hub, records, selected).await?);
        if rows.len() > take || ended {
            break;
        }
        batch = (batch * 2).min(MAX_MATCHES - read);
    }
    let last = rows.get(take).and(rows.get(take.saturating_sub(1)));
    let last = last.map(|row| (row.published_at.as_secs(), row.seq));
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
    Ok((page, last))
}
