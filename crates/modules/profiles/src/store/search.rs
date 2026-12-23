//! Search over profiles by handle and display name. The README says what
//! matches and what each branch of the query reads.

use sqlx::{PgConnection, PgPool};
use ws_core::{AccountStanding, Reader};
use ws_protocol::AccountId;

use super::{
    Profile, ProfileRow, lookup_failure, profile_from_row, removed, shown, shown_columns, to_db,
};
use crate::error::{Code, Failure};
use crate::fields::Handle;
use crate::text;

/// The largest page a search returns.
pub(crate) const MAX_SEARCH_PAGE: u32 = 50;

/// The default page size.
pub(crate) const DEFAULT_SEARCH_PAGE: u32 = 20;

/// The shortest query the search accepts, in characters.
pub(crate) const MIN_QUERY_LEN: usize = 2;

/// The longest query the search accepts, in characters.
pub(crate) const MAX_QUERY_LEN: usize = 100;

/// The most lexemes the search accepts. One word without spaces, such as
/// a URL, can give many, so the length alone does not bound the tsquery.
const MAX_LEXEMES: i64 = 8;

/// The most rows one batch of [`search`] reads.
const MAX_SEARCH_BATCH: i64 = 1024;

/// After how many matches a search ends for a reader without a pass.
const MAX_STRANGER_MATCHES: i64 = 1000;

/// The sort orders a search caller may choose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchSort {
    /// Newest profile first, by `created_at` descending then `account`
    /// descending.
    Newest,
    /// By handle from a to z.
    HandleAsc,
}

/// The place after a profile in a search result, one variant per sort
/// order. Decoding refuses every value that no profile could have.
#[derive(Debug, Clone)]
pub(crate) enum SearchCursor {
    /// After this `(created_at, account)` pair, newest first.
    Newest { created_at: u64, account: AccountId },
    /// After this handle, A to Z.
    HandleAsc { handle: Handle },
}

impl SearchCursor {
    /// The place after `profile` in the order `sort`.
    fn of(profile: &Profile, sort: SearchSort) -> Result<Self, Failure> {
        Ok(match sort {
            SearchSort::Newest => Self::Newest {
                created_at: profile.created_at,
                account: profile.account,
            },
            SearchSort::HandleAsc => Self::HandleAsc {
                handle: Handle::parse(&profile.handle)
                    .map_err(|_| Failure::Internal("a stored handle does not parse"))?,
            },
        })
    }

    /// The cursor as lowercase hex: a kind byte, then the time as 8 bytes
    /// and the account, or the length of the handle and the handle.
    pub(crate) fn encode(&self) -> String {
        let mut bytes = Vec::with_capacity(32);
        match self {
            Self::Newest {
                created_at,
                account,
            } => {
                bytes.push(0x01);
                bytes.extend_from_slice(&created_at.to_be_bytes());
                bytes.extend_from_slice(account.as_bytes());
            }
            Self::HandleAsc { handle } => {
                let handle = handle.as_str().as_bytes();
                bytes.push(0x02);
                bytes.push(u8::try_from(handle.len()).unwrap_or(u8::MAX));
                bytes.extend_from_slice(handle);
            }
        }
        text::hex(&bytes)
    }

    /// Decodes a cursor of `sort`, or `None` if it is not one.
    pub(crate) fn decode(hex: &[u8], sort: SearchSort) -> Option<Self> {
        let bytes = text::parse_hex_vec(hex)?;
        match (sort, bytes.split_first()?) {
            (SearchSort::Newest, (0x01, rest)) => {
                let (created_at, account) = rest.split_first_chunk::<8>()?;
                let account: [u8; 16] = account.try_into().ok()?;
                Some(Self::Newest {
                    created_at: u64::try_from(i64::from_be_bytes(*created_at)).ok()?,
                    account: AccountId::from_bytes(account),
                })
            }
            (SearchSort::HandleAsc, (0x02, rest)) => {
                let (length, handle) = rest.split_first()?;
                if usize::from(*length) != handle.len() {
                    return None;
                }
                let handle = Handle::parse(std::str::from_utf8(handle).ok()?).ok()?;
                Some(Self::HandleAsc { handle })
            }
            _ => None,
        }
    }
}

/// Whether `query` can start a handle: ASCII only, starts with a
/// letter or digit, and every character is in the handle alphabet.
fn can_be_handle_prefix(query: &str) -> bool {
    let bytes = query.as_bytes();
    bytes.first().is_some_and(u8::is_ascii_alphanumeric)
        && bytes
            .iter()
            .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.')
}

/// Searches profiles whose handle starts with `query` or whose display
/// name contains every word of `query` as a word prefix, without regard
/// to case. Returns a page and the cursor of the next one.
///
/// Leaves out deleted and closed accounts, and those that keep their profile from
/// `reader`, before it chooses the page: it reads the
/// matches in batches, each twice the one before, until it holds
/// `limit + 1` live profiles or the matches end. So a page is short only
/// at the end of the matches, and its cursor names a profile the page
/// shows, never one it left out. The profile of a deleted account stays only
/// until [`erase`](super::erase) has run. For a reader without a pass the
/// matches end after [`MAX_STRANGER_MATCHES`], so accounts that keep their
/// profile cannot make one request read them all.
pub(crate) async fn search(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    reader: &Reader,
    query: &str,
    sort: SearchSort,
    mut after: Option<SearchCursor>,
    limit: u32,
) -> Result<(Vec<Profile>, Option<SearchCursor>), Failure> {
    let mut conn = pool.acquire().await?;
    let mut prefix = query.to_ascii_lowercase();
    if !can_be_handle_prefix(&prefix) {
        prefix.clear();
    }
    let words = name_tsquery(&mut conn, query).await?;

    let take = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut batch = i64::from(limit) + 1;
    let mut read = 0;
    let mut live: Vec<Profile> = Vec::with_capacity(take + 1);
    loop {
        let found = matches(&mut conn, &prefix, &words, sort, after.as_ref(), batch).await?;
        read += batch;
        let ended = i64::try_from(found.len()).unwrap_or(i64::MAX) < batch
            || (read >= MAX_STRANGER_MATCHES && !reader.is_signed_in());
        if let Some(last) = found.last() {
            after = Some(SearchCursor::of(last, sort)?);
        }
        let accounts: Vec<AccountId> = found.iter().map(|profile| profile.account).collect();
        let hidden = standing
            .hidden(&mut conn, &accounts)
            .await
            .map_err(lookup_failure)?;
        let closed = reader.closed_to(&mut conn, &accounts).await;
        let closed = closed.map_err(lookup_failure)?;
        live.extend(found.into_iter().filter(|profile| {
            !hidden.contains(&profile.account) && !closed.contains(&profile.account)
        }));
        if live.len() > take || ended {
            break;
        }
        batch = (batch * 2).min(MAX_SEARCH_BATCH);
    }

    let more = live.len() > take;
    live.truncate(take);
    let next = live
        .last()
        .filter(|_| more)
        .map(|last| SearchCursor::of(last, sort))
        .transpose()?;
    Ok((live, next))
}

/// The query of one batch, of profiles as others see them: those whose
/// handle starts with `$1` and those whose shown name matches the tsquery `$2`,
/// where an empty one matches none, after the place `$after`, in the order
/// `$order`, at most `$3`.
macro_rules! search_sql {
    ($after:literal, $order:literal) => {
        concat!(
            "SELECT ",
            shown_columns!(),
            " FROM (
                 (SELECT * FROM profiles.profiles
                  WHERE $1 <> '' AND handle ^@ $1 AND ",
            shown!(),
            " AND ",
            $after,
            " ORDER BY ",
            $order,
            " LIMIT $3)
                 UNION
                 (SELECT * FROM profiles.profiles
                  WHERE $2 <> '' AND to_tsvector('simple', display_name) @@ $2::tsquery AND NOT ",
            removed!("display_name"),
            " AND ",
            shown!(),
            " AND ",
            $after,
            " ORDER BY ",
            $order,
            " LIMIT $3)
             ) AS profiles ORDER BY ",
            $order,
            " LIMIT $3"
        )
    };
}

/// The query of the order `newest`, after the time `$4` and account `$5`.
const NEWEST_ORDER_SQL: &str = search_sql!(
    "($4::bigint IS NULL OR (created_at, account) < ($4, $5::bytea))",
    "created_at DESC, account DESC"
);

/// The query of the order `handle`, after the handle `$4`. It compares
/// handles byte by byte (`~<~`, `~>~`), the order of the index
/// `profiles_handle_pattern`: so one index seeks to a prefix and gives the
/// order, whatever the database's collation is.
pub(crate) const HANDLE_ORDER_SQL: &str =
    search_sql!("($4::text IS NULL OR handle ~>~ $4)", "handle USING ~<~");

/// Up to `batch` matches after `after`, deleted accounts included.
/// Not a prepared statement: Postgres plans each search for its values, as
/// the right index depends on how many profiles match.
async fn matches(
    conn: &mut PgConnection,
    prefix: &str,
    words: &str,
    sort: SearchSort,
    after: Option<&SearchCursor>,
    batch: i64,
) -> Result<Vec<Profile>, Failure> {
    let sql = match sort {
        SearchSort::Newest => NEWEST_ORDER_SQL,
        SearchSort::HandleAsc => HANDLE_ORDER_SQL,
    };
    let query = sqlx::query_as(sql).bind(prefix).bind(words).bind(batch);
    let query = match (sort, after) {
        (
            SearchSort::Newest,
            Some(SearchCursor::Newest {
                created_at,
                account,
            }),
        ) => query
            .bind(to_db(*created_at)?)
            .bind(account.as_bytes().to_vec()),
        (SearchSort::Newest, _) => query.bind(None::<i64>).bind(None::<Vec<u8>>),
        (SearchSort::HandleAsc, Some(SearchCursor::HandleAsc { handle })) => {
            query.bind(handle.as_str())
        }
        (SearchSort::HandleAsc, _) => query.bind(None::<&str>),
    };
    let rows: Vec<ProfileRow> = query.persistent(false).fetch_all(conn).await?;
    rows.into_iter().map(profile_from_row).collect()
}

/// The tsquery that matches a name with every word of `query` as a word
/// prefix, from the lexemes the `simple` parser finds, without those of
/// one character. Empty if none is left. `quote_literal` keeps every
/// character of a lexeme out of the tsquery syntax. Refuses more than
/// [`MAX_LEXEMES`].
async fn name_tsquery(conn: &mut PgConnection, query: &str) -> Result<String, Failure> {
    let (tsquery, lexemes): (Option<String>, i64) = sqlx::query_as(
        // internal count: how many lexemes the parser found, to bound the
        // tsquery size; never leaves the module.
        "SELECT string_agg(quote_literal(lexeme) || ':*', ' & ')
                    FILTER (WHERE length(lexeme) >= 2),
                count(*)
         FROM unnest(to_tsvector('simple', $1))",
    )
    .bind(query)
    .fetch_one(conn)
    .await?;
    if lexemes > MAX_LEXEMES {
        return Err(Failure::refuse(
            Code::Malformed,
            format!("The query must have at most {MAX_LEXEMES} terms."),
        ));
    }
    Ok(tsquery.unwrap_or_default())
}
