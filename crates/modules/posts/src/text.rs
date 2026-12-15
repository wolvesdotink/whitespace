//! How ids, keys and envelopes appear in JSON, in paths and in the
//! database.
//!
//! - Account ids: 32 lowercase hex digits. Key ids: 64.
//! - Post ids: the text form of a content id, 66 lowercase hex digits.
//! - Envelopes and verifying keys: base64url without padding, as the
//!   identity module writes certificates.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ws_protocol::{AccountId, ContentId, KeyId};

use crate::error::Failure;

/// Lowercase hex of `bytes`.
pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(char::from(DIGITS[usize::from(b >> 4)]));
        out.push(char::from(DIGITS[usize::from(b & 0x0f)]));
    }
    out
}

/// Parses exactly `2 * N` lowercase hex digits into `N` bytes. The length
/// is checked before any digit is read.
pub(crate) fn parse_hex<const N: usize>(text: &[u8]) -> Option<[u8; N]> {
    let mut out = [0u8; N];
    parse_hex_into(text, &mut out).then_some(out)
}

/// Parses exactly `2 * N` lowercase hex digits into `out`, in place, and
/// returns whether `text` was that. A seed decodes into memory the caller
/// clears, with no copy on the way, also when the text is malformed.
pub(crate) fn parse_hex_into<const N: usize>(text: &[u8], out: &mut [u8; N]) -> bool {
    fn digit(c: u8) -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            _ => None,
        }
    }
    if text.len() != 2 * N {
        return false;
    }
    let (pairs, _) = text.as_chunks::<2>();
    for (byte, &[high, low]) in out.iter_mut().zip(pairs) {
        match (digit(high), digit(low)) {
            (Some(high), Some(low)) => *byte = (high << 4) | low,
            _ => return false,
        }
    }
    true
}

/// Parses an account id: exactly 32 lowercase hex digits.
pub(crate) fn parse_account(text: &str) -> Option<AccountId> {
    parse_hex::<16>(text.as_bytes()).map(AccountId::from_bytes)
}

/// Parses a post id: the text form of a content id, 66 lowercase hex
/// digits with a known hash algorithm.
pub(crate) fn parse_post_id(text: &str) -> Option<ContentId> {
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

/// A post id as stored in a `bytea` column.
pub(crate) fn post_id_from_db(bytes: &[u8]) -> Result<ContentId, Failure> {
    ContentId::from_bytes(bytes)
        .map_err(|_| Failure::Internal("a post id that does not parse in the database"))
}

/// A time as stored in a `bigint` column.
pub(crate) fn time_from_db(secs: i64) -> Result<u64, Failure> {
    u64::try_from(secs).map_err(|_| Failure::Internal("a negative time in the database"))
}

/// A time for a `bigint` column.
pub(crate) fn time_to_db(secs: u64) -> Result<i64, Failure> {
    i64::try_from(secs).map_err(|_| Failure::Internal("a time beyond the range of the database"))
}

/// A sequence number as stored in a `bigint` column.
pub(crate) fn seq_from_db(seq: i64) -> Result<u64, Failure> {
    u64::try_from(seq).map_err(|_| Failure::Internal("a negative sequence number in the database"))
}

/// A sequence number for a `bigint` column.
pub(crate) fn seq_to_db(seq: u64) -> Result<i64, Failure> {
    i64::try_from(seq).map_err(|_| Failure::Internal("a sequence number beyond the database"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_and_are_strict() {
        let id = AccountId::from_bytes([0xab; 16]);
        assert_eq!(parse_account(&hex(id.as_bytes())), Some(id));
        for bad in ["AB".repeat(16), "ab".repeat(15), "zz".repeat(16)] {
            assert_eq!(parse_account(&bad), None, "{bad}");
        }
        let post = ContentId::of(b"post");
        assert_eq!(parse_post_id(&post.to_text()), Some(post));
        assert_eq!(parse_post_id(&post.to_text().to_uppercase()), None);
        assert_eq!(parse_post_id(&format!("02{}", &post.to_text()[2..])), None);
        assert_eq!(parse_base64(&base64(&[0xfb, 0xff])), Some(vec![0xfb, 0xff]));
        assert_eq!(parse_base64("-_8="), None);
    }
}
