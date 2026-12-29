//! What a path, a query and a cursor may hold, and its refusal otherwise.

use axum::extract::rejection::PathRejection;
use axum::extract::{Path, RawQuery};
use ws_protocol::identity::CanonicalQuery;
use ws_protocol::{ContentId, KeyId, UnixTime};

use crate::error::{Code, Failure};
use crate::store::{Listed, MinePlace};
use crate::text;

/// How many comments a page holds when the request names no `limit`.
pub const DEFAULT_PAGE_LIMIT: u32 = 20;

/// How many comments a page holds at most.
pub const MAX_PAGE_LIMIT: u32 = 50;

pub(super) fn malformed(detail: &'static str) -> Failure {
    Failure::refuse(Code::Malformed, detail)
}

/// A path parameter as axum extracted it or failed to. A handler takes it
/// as a `Result`, so that a parameter axum cannot extract gets the
/// module's own `malformed`, and on a signed route only after the
/// signature check.
pub(super) type PathParam = Result<Path<String>, PathRejection>;

pub(super) fn path_id(path: PathParam, what: &'static str) -> Result<ContentId, Failure> {
    let Ok(Path(text)) = path else {
        return Err(malformed(what));
    };
    text::parse_content_id(&text).ok_or_else(|| malformed(what))
}

pub(super) const COMMENT_ID: &str =
    "A comment id is 66 lowercase hex digits with a known hash algorithm.";

pub(super) const POST_ID: &str =
    "A post id is 66 lowercase hex digits with a known hash algorithm.";

/// The values of the names in `allowed`, from query pairs that have no
/// other name and each name at most once.
pub(super) fn pick<'a, const N: usize>(
    pairs: &'a [(Vec<u8>, Vec<u8>)],
    allowed: [&'static [u8]; N],
) -> Result<[Option<&'a [u8]>; N], Failure> {
    let refused =
        || malformed("The query has a parameter this endpoint does not take, or one twice.");
    if pairs.len() > N {
        return Err(refused());
    }
    let mut values = [None; N];
    for (name, value) in pairs {
        let index = allowed
            .iter()
            .position(|allowed| allowed == name)
            .ok_or_else(refused)?;
        let slot = values.get_mut(index).ok_or_else(refused)?;
        if slot.replace(value.as_slice()).is_some() {
            return Err(refused());
        }
    }
    Ok(values)
}

/// The query of an unsigned request, decoded as a signed request's query
/// is (section 10.4 of docs/protocol/identity.md).
pub(super) fn unsigned_query(raw: &RawQuery) -> Result<CanonicalQuery, Failure> {
    CanonicalQuery::parse(raw.0.as_deref().unwrap_or_default())
        .map_err(|_| malformed("The query does not parse."))
}

/// A page limit: a whole number from 1 to 50 in decimal digits.
pub(super) fn page_limit(value: Option<&[u8]>) -> Result<u32, Failure> {
    let Some(value) = value else {
        return Ok(DEFAULT_PAGE_LIMIT);
    };
    let refused = || Failure::refuse(Code::InvalidLimit, "limit is a whole number from 1 to 50.");
    if value.is_empty() || value.len() > 3 || !value.iter().all(u8::is_ascii_digit) {
        return Err(refused());
    }
    let text = std::str::from_utf8(value).map_err(|_| refused())?;
    let limit: u32 = text.parse().map_err(|_| refused())?;
    if (1..=MAX_PAGE_LIMIT).contains(&limit) {
        Ok(limit)
    } else {
        Err(refused())
    }
}

/// The key id of a device in the query.
pub(super) fn device_key(value: &[u8]) -> Result<KeyId, Failure> {
    let bytes = text::parse_hex(value);
    bytes
        .map(KeyId::from_bytes)
        .ok_or_else(|| malformed("A device is named by 64 lowercase hex digits."))
}

/// Refuses a body on a signed route that takes none.
pub(super) fn no_body(body: &[u8]) -> Result<(), Failure> {
    if body.is_empty() {
        Ok(())
    } else {
        Err(malformed("This route takes no body."))
    }
}

// A cursor of a post's comments names the position of the last comment a
// page served: the number of comments the hub had published under the post
// up to and including it, counting those deleted or withheld since. Where a
// page ended early, it is the one the hub came to, which it may not serve. A
// cursor of the caller's own list names the receipt time and the id of the
// last comment a page served. The first byte says which list a cursor is
// for, so one is refused where the other is expected. Any well-formed
// cursor of the right kind is accepted, one the caller made up included: it
// only moves the caller through a list it may read anyway.

/// The first byte of a cursor of a post's published comments.
const POST_CURSOR: u8 = 0x01;

/// The first byte of a cursor of the caller's own list.
const MINE_CURSOR: u8 = 0x02;

/// The first byte of a cursor of the comments hidden under a post.
const HIDDEN_CURSOR: u8 = 0x03;

/// The first byte of a cursor of the list of a post that `listed` names.
fn post_cursor_kind(listed: Listed) -> u8 {
    match listed {
        Listed::Published => POST_CURSOR,
        Listed::HiddenFor(_) => HIDDEN_CURSOR,
    }
}

/// The largest position or time a cursor carries: the largest value of a
/// `bigint` column.
const LARGEST: u64 = i64::MAX.unsigned_abs();

pub(super) fn invalid_cursor() -> Failure {
    Failure::refuse(
        Code::InvalidCursor,
        "The cursor is malformed, or it belongs to another list.",
    )
}

pub(super) fn post_cursor(listed: Listed, position: u64) -> String {
    let mut out = vec![post_cursor_kind(listed)];
    out.extend_from_slice(&position.to_be_bytes());
    text::hex(&out)
}

pub(super) fn read_post_cursor(listed: Listed, value: Option<&[u8]>) -> Result<u64, Failure> {
    let Some(value) = value else {
        return Ok(0);
    };
    let bytes = text::parse_hex::<9>(value).ok_or_else(invalid_cursor)?;
    let (kind, rest) = bytes.split_first().ok_or_else(invalid_cursor)?;
    let position = u64::from_be_bytes(rest.try_into().map_err(|_| invalid_cursor())?);
    if *kind != post_cursor_kind(listed) || position > LARGEST {
        return Err(invalid_cursor());
    }
    Ok(position)
}

pub(super) fn mine_cursor((at, id): MinePlace) -> String {
    let mut out = vec![MINE_CURSOR];
    out.extend_from_slice(&at.as_secs().to_be_bytes());
    out.extend_from_slice(&id.to_bytes());
    text::hex(&out)
}

pub(super) fn read_mine_cursor(value: Option<&[u8]>) -> Result<Option<MinePlace>, Failure> {
    let Some(value) = value else {
        return Ok(None);
    };
    let bytes = text::parse_hex::<42>(value).ok_or_else(invalid_cursor)?;
    let (kind, rest) = bytes.split_first().ok_or_else(invalid_cursor)?;
    let (at, id) = rest.split_at_checked(8).ok_or_else(invalid_cursor)?;
    let at = u64::from_be_bytes(at.try_into().map_err(|_| invalid_cursor())?);
    let id = ContentId::from_bytes(id).map_err(|_| invalid_cursor())?;
    if *kind != MINE_CURSOR || at > LARGEST {
        return Err(invalid_cursor());
    }
    Ok(Some((UnixTime::from_secs(at), id)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cursors_read_back_and_refuse_the_other_kind() {
        let (published, hidden) = (
            Listed::Published,
            Listed::HiddenFor(ws_protocol::AccountId::from_bytes([7; 16])),
        );
        let post = post_cursor(published, 41);
        assert_eq!(
            read_post_cursor(published, Some(post.as_bytes())).ok(),
            Some(41)
        );
        assert!(read_post_cursor(hidden, Some(post.as_bytes())).is_err());
        let of_hidden = post_cursor(hidden, 41);
        assert_eq!(
            read_post_cursor(hidden, Some(of_hidden.as_bytes())).ok(),
            Some(41)
        );
        assert!(read_post_cursor(published, Some(of_hidden.as_bytes())).is_err());
        let id = ContentId::of(b"a comment");
        let mine = mine_cursor((UnixTime::from_secs(7), id));
        assert_eq!(
            read_mine_cursor(Some(mine.as_bytes())).ok().flatten(),
            Some((UnixTime::from_secs(7), id))
        );
        assert!(read_post_cursor(published, Some(mine.as_bytes())).is_err());
        assert!(read_mine_cursor(Some(post.as_bytes())).is_err());
        let mut forged = post.clone().into_bytes();
        forged[2] = b'8';
        assert!(read_post_cursor(published, Some(&forged)).is_err());
        assert!(read_post_cursor(published, Some(b"01")).is_err());
    }

    #[test]
    fn limits_are_whole_numbers_from_one_to_fifty() {
        assert_eq!(page_limit(None).ok(), Some(DEFAULT_PAGE_LIMIT));
        assert_eq!(page_limit(Some(b"1")).ok(), Some(1));
        assert_eq!(page_limit(Some(b"50")).ok(), Some(50));
        for bad in [&b"0"[..], b"51", b"", b"-1", b"1000", b"a"] {
            assert!(page_limit(Some(bad)).is_err(), "{bad:?}");
        }
    }
}
