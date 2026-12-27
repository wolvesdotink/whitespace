//! Lists in pages, by keyset: a cursor holds the time and the id of the last
//! row of a page, and the next page starts after it.

use time::OffsetDateTime;
use ws_protocol::identity::CanonicalQuery;

use crate::request::query;
use crate::{Failure, RefusalCode, SearchTextError, SignedRequest, hex, parse_hex, search_text};

/// How many entries a page holds when the request names no `limit`.
pub const DEFAULT_PAGE_LIMIT: usize = 50;

/// How many entries a page holds at most.
pub const MAX_PAGE_LIMIT: usize = 100;

/// The time and the id of a row, by which a list is ordered.
pub type Position = (OffsetDateTime, [u8; 16]);

/// The values of the filters of a list, the position and the page size.
pub type FilteredPage<'a, const N: usize> = ([Option<&'a [u8]>; N], Option<Position>, usize);

/// One page of a list, and the cursor of the next page.
#[derive(Debug, Clone)]
pub struct Page<T> {
    /// The rows of this page.
    pub items: Vec<T>,
    /// The cursor to read on, or `None` on the last page.
    pub next: Option<String>,
}

impl<T> Page<T> {
    /// The first `limit` of `rows`, with a cursor after the last of them
    /// when there are more. Read [`one_more`] rows to know.
    ///
    /// `list` starts the cursors of this list, so that [`page_query`]
    /// refuses the cursor of another.
    pub fn new(
        mut rows: Vec<T>,
        limit: usize,
        list: char,
        position: impl Fn(&T) -> Position,
    ) -> Self {
        let more = rows.len() > limit;
        rows.truncate(limit);
        let next = rows
            .last()
            .filter(|_| more)
            .map(|row| encode_cursor(list, position(row)));
        Self { items: rows, next }
    }
}

/// How many rows to read to know whether a page of `limit` has a next one.
pub fn one_more(limit: usize) -> i64 {
    i64::try_from(limit).unwrap_or(i64::MAX).saturating_add(1)
}

/// The position and the page size of a request for a page of `list`.
/// Refuses any parameter but one `cursor` and one `limit`.
pub fn page_query<C: RefusalCode>(
    signed: &SignedRequest,
    list: char,
) -> Result<(Option<Position>, usize), Failure<C>> {
    let [cursor, limit] = query(signed.query_pairs(), [b"cursor", b"limit"])?;
    position_and_limit(list, cursor, limit)
}

/// As [`page_query`], for a list with filters: also the value of each of
/// `filters` that the request names, at most once.
pub fn filtered_page_query<'a, C: RefusalCode, const N: usize>(
    signed: &'a SignedRequest,
    list: char,
    filters: [&'static [u8]; N],
) -> Result<FilteredPage<'a, N>, Failure<C>> {
    let of_page = |pair: &&(Vec<u8>, Vec<u8>)| matches!(&pair.0[..], b"cursor" | b"limit");
    let pairs = signed.query_pairs().iter();
    let [cursor, limit] = query(pairs.clone().filter(of_page), [b"cursor", b"limit"])?;
    let values = query(pairs.filter(|pair| !of_page(pair)), filters)?;
    let (after, limit) = position_and_limit(list, cursor, limit)?;
    Ok((values, after, limit))
}

/// As [`page_query`], for a route that reads through
/// [`reading_account`](crate::reading_account): it also takes `organisation`.
pub fn organisation_page_query<C: RefusalCode>(
    signed: &SignedRequest,
    list: char,
) -> Result<(Option<Position>, usize), Failure<C>> {
    let allowed = [&b"organisation"[..], b"cursor", b"limit"];
    let [_, cursor, limit] = query(signed.query_pairs(), allowed)?;
    position_and_limit(list, cursor, limit)
}

/// The text `q`, the position and the page size of an unsigned request for a
/// page of the search `list`. Refuses any parameter but one of each, and a
/// text that [`search_text`] refuses as `refuse` says.
pub fn search_page_query<C: RefusalCode>(
    raw_query: Option<&str>,
    list: char,
    refuse: impl Fn(SearchTextError) -> Failure<C>,
) -> Result<(String, Option<Position>, usize), Failure<C>> {
    let parsed = CanonicalQuery::parse(raw_query.unwrap_or_default())
        .map_err(|_| Failure::refuse(C::MALFORMED, "The query does not parse."))?;
    let [q, cursor, limit] = query(parsed.pairs(), [b"q", b"cursor", b"limit"])?;
    let text = search_text(q).map_err(refuse)?;
    let (after, limit) = position_and_limit(list, cursor, limit)?;
    Ok((text, after, limit))
}

/// The order of a search that a person chooses, by the time of each match.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SearchOrder {
    /// The newest first, which is the default.
    Newest,
    /// The oldest first.
    Oldest,
}

impl SearchOrder {
    /// The order that the parameter `sort` names.
    pub fn parse<C: RefusalCode>(sort: Option<&[u8]>) -> Result<Self, Failure<C>> {
        match sort {
            None | Some(b"newest") => Ok(Self::Newest),
            Some(b"oldest") => Ok(Self::Oldest),
            Some(_) => Err(Failure::refuse(C::MALFORMED, "sort is newest or oldest.")),
        }
    }

    /// The `list` of [`Page::new`] for matches in this order.
    pub fn list(self) -> char {
        match self {
            Self::Newest => 'n',
            Self::Oldest => 'o',
        }
    }
}

/// The text `q`, the order, the position and the page size of an unsigned
/// request for a page of a search that refuses no text. Refuses any parameter
/// but one of each, and a `q` that is missing or not UTF-8.
pub fn ordered_search_query<C: RefusalCode>(
    raw_query: Option<&str>,
) -> Result<(String, SearchOrder, Option<Position>, usize), Failure<C>> {
    let parsed = CanonicalQuery::parse(raw_query.unwrap_or_default())
        .map_err(|_| Failure::refuse(C::MALFORMED, "The query does not parse."))?;
    let allowed = [&b"q"[..], b"sort", b"cursor", b"limit"];
    let [q, sort, cursor, limit] = query(parsed.pairs(), allowed)?;
    let text = q
        .and_then(|q| std::str::from_utf8(q).ok())
        .ok_or(Failure::refuse(C::MALFORMED, "q is a text."))?;
    let order = SearchOrder::parse(sort)?;
    let (after, limit) = position_and_limit(order.list(), cursor, limit)?;
    Ok((text.to_owned(), order, after, limit))
}

/// The position and the page size of an unsigned request for a page of `list`.
/// Refuses any parameter but one `cursor` and one `limit`.
pub fn unsigned_page_query<C: RefusalCode>(
    raw_query: Option<&str>,
    list: char,
) -> Result<(Option<Position>, usize), Failure<C>> {
    let parsed = CanonicalQuery::parse(raw_query.unwrap_or_default())
        .map_err(|_| Failure::refuse(C::MALFORMED, "The query does not parse."))?;
    let [cursor, limit] = query(parsed.pairs(), [b"cursor", b"limit"])?;
    position_and_limit(list, cursor, limit)
}

fn position_and_limit<C: RefusalCode>(
    list: char,
    cursor: Option<&[u8]>,
    limit: Option<&[u8]>,
) -> Result<(Option<Position>, usize), Failure<C>> {
    let limit = match limit {
        None => DEFAULT_PAGE_LIMIT,
        Some(value) => parse_limit(value).ok_or(Failure::refuse(
            C::INVALID_LIMIT,
            "limit is a whole number from 1 to 100.",
        ))?,
    };
    let position = cursor
        .map(|value| {
            decode_cursor(list, value)
                .ok_or(Failure::refuse(C::INVALID_CURSOR, "cursor is malformed."))
        })
        .transpose()?;
    Ok((position, limit))
}

fn parse_digits<T: std::str::FromStr>(text: &str) -> Option<T> {
    // `parse` alone also takes a sign.
    text.bytes()
        .all(|b| b.is_ascii_digit())
        .then(|| text.parse().ok())?
}

fn parse_limit(value: &[u8]) -> Option<usize> {
    let text = std::str::from_utf8(value).ok().filter(|t| t.len() <= 3)?;
    parse_digits(text).filter(|limit| (1..=MAX_PAGE_LIMIT).contains(limit))
}

fn encode_cursor(list: char, (at, id): Position) -> String {
    let micros = at.unix_timestamp_nanos().checked_div(1_000).unwrap_or(0);
    format!("{list}{micros}:{}", hex(&id))
}

fn decode_cursor(list: char, value: &[u8]) -> Option<Position> {
    let text = std::str::from_utf8(value).ok()?.strip_prefix(list)?;
    let (micros, id) = text.split_once(':')?;
    let nanos = i128::from(parse_digits::<i64>(micros)?).checked_mul(1_000)?;
    let at = OffsetDateTime::from_unix_timestamp_nanos(nanos).ok()?;
    Some((at, parse_hex(id.as_bytes())?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cursor_reads_back_only_as_one_of_its_list() {
        let at = OffsetDateTime::from_unix_timestamp_nanos(1_781_524_800_000_100_000).unwrap();
        let cursor = encode_cursor('m', (at, [7; 16]));
        assert_eq!(decode_cursor('m', cursor.as_bytes()), Some((at, [7; 16])));
        assert_eq!(decode_cursor('i', cursor.as_bytes()), None);
        let id = "0".repeat(32);
        for refused in [
            String::new(),
            "m1".to_owned(),
            format!("m:{id}"),
            format!("m-1:{id}"),
            format!("m+1:{id}"),
            format!("m1:{}", &id[1..]),
            format!("m1:{}A", &id[1..]),
            // Past the year 9999, and past the range of the number.
            format!("m253402300800000000:{id}"),
            format!("m9223372036854775807:{id}"),
            format!("m18446744073709551615:{id}"),
        ] {
            assert_eq!(decode_cursor('m', refused.as_bytes()), None, "{refused}");
        }
    }

    #[test]
    fn a_limit_is_a_whole_number_from_1_to_100() {
        for (value, limit) in [("1", Some(1)), ("100", Some(100)), ("050", Some(50))] {
            assert_eq!(parse_limit(value.as_bytes()), limit, "{value}");
        }
        for refused in ["", "0", "101", "+5", "-1", "5 ", "0001"] {
            assert_eq!(parse_limit(refused.as_bytes()), None, "{refused}");
        }
    }
}
