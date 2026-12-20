//! How ids, keys and envelopes appear in JSON, in paths and in the
//! database: account ids as 32 lowercase hex digits, comment and post ids
//! as the text form of a content id, 66 lowercase hex digits, envelopes
//! in base64url without padding.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ws_protocol::{AccountId, ContentId, KeyId};

use crate::error::Failure;

/// Lowercase hex of `bytes`.
pub(crate) fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Parses exactly `2 * N` lowercase hex digits into `N` bytes.
pub(crate) fn parse_hex<const N: usize>(text: &[u8]) -> Option<[u8; N]> {
    fn digit(c: u8) -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c.wrapping_sub(b'0')),
            b'a'..=b'f' => Some(c.wrapping_sub(b'a').wrapping_add(10)),
            _ => None,
        }
    }
    if text.len() != N.saturating_mul(2) {
        return None;
    }
    let mut out = [0u8; N];
    let (pairs, _) = text.as_chunks::<2>();
    for (byte, &[high, low]) in out.iter_mut().zip(pairs) {
        *byte = (digit(high)? << 4) | digit(low)?;
    }
    Some(out)
}

/// Parses a comment or post id: the text form of a content id, 66
/// lowercase hex digits with a known hash algorithm.
pub(crate) fn parse_content_id(text: &str) -> Option<ContentId> {
    ContentId::from_text(text).ok()
}

/// Base64url without padding.
pub(crate) fn base64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Strict base64url without padding.
pub(crate) fn parse_base64(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text).ok()
}

/// An account id as stored in a `bytea` column.
pub(crate) fn account_from_db(bytes: &[u8]) -> Result<AccountId, Failure> {
    <[u8; 16]>::try_from(bytes)
        .map(AccountId::from_bytes)
        .map_err(|_| Failure::Internal("an account id of the wrong length in the database"))
}

/// A key id as stored in a `bytea` column.
pub(crate) fn key_id_from_db(bytes: &[u8]) -> Result<KeyId, Failure> {
    <[u8; 32]>::try_from(bytes)
        .map(KeyId::from_bytes)
        .map_err(|_| Failure::Internal("a key id of the wrong length in the database"))
}

/// A comment or post id as stored in a `bytea` column.
pub(crate) fn id_from_db(bytes: &[u8]) -> Result<ContentId, Failure> {
    ContentId::from_bytes(bytes)
        .map_err(|_| Failure::Internal("a content id that does not parse in the database"))
}

/// A time or position as stored in a `bigint` column.
pub(crate) fn u64_from_db(value: i64) -> Result<u64, Failure> {
    u64::try_from(value).map_err(|_| Failure::Internal("a negative number in the database"))
}

/// A time or position for a `bigint` column.
pub(crate) fn u64_to_db(value: u64) -> Result<i64, Failure> {
    i64::try_from(value).map_err(|_| Failure::Internal("a number beyond the range of the database"))
}
