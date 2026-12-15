//! How ids, keys and envelopes appear in JSON, in paths and in the
//! database.
//!
//! - Account ids: 32 lowercase hex digits. Key ids, provider ids and seeds:
//!   64. Grant ids: 32.
//! - Content ids and manifest ids: the text form of a content id, 66
//!   lowercase hex digits.
//! - Envelopes: base64url without padding.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ws_protocol::{AccountId, ContentId, KeyId, ProviderId};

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
    fn digit(c: u8) -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            _ => None,
        }
    }
    if text.len() != 2 * N {
        return None;
    }
    let mut out = [0u8; N];
    let (pairs, _) = text.as_chunks::<2>();
    for (byte, &[high, low]) in out.iter_mut().zip(pairs) {
        *byte = (digit(high)? << 4) | digit(low)?;
    }
    Some(out)
}

/// Parses a content id: its text form, 66 lowercase hex digits with a
/// known hash algorithm.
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

/// A provider id as stored in a `bytea` column.
pub(crate) fn provider_from_db(bytes: &[u8]) -> Result<ProviderId, Failure> {
    <[u8; 32]>::try_from(bytes)
        .map(ProviderId::from_bytes)
        .map_err(|_| Failure::Internal("a provider id of the wrong length in the database"))
}

/// A content id as stored in a `bytea` column.
pub(crate) fn content_id_from_db(bytes: &[u8]) -> Result<ContentId, Failure> {
    ContentId::from_bytes(bytes)
        .map_err(|_| Failure::Internal("a content id that does not parse in the database"))
}

/// A time or a size as stored in a `bigint` column.
pub(crate) fn u64_from_db(value: i64) -> Result<u64, Failure> {
    u64::try_from(value).map_err(|_| Failure::Internal("a negative number in the database"))
}

/// A time or a size for a `bigint` column.
pub(crate) fn u64_to_db(value: u64) -> Result<i64, Failure> {
    i64::try_from(value).map_err(|_| Failure::Internal("a number beyond the range of the database"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ids_round_trip_and_are_strict() {
        let id = ContentId::of(b"object");
        assert_eq!(parse_content_id(&id.to_text()), Some(id));
        assert_eq!(parse_content_id(&id.to_text().to_uppercase()), None);
        assert_eq!(parse_content_id(&format!("02{}", &id.to_text()[2..])), None);
        assert_eq!(parse_hex::<2>(b"abcd"), Some([0xab, 0xcd]));
        assert_eq!(parse_hex::<2>(b"ABCD"), None);
        assert_eq!(parse_hex::<2>(b"abc"), None);
        assert_eq!(parse_base64(&base64(&[0xfb, 0xff])), Some(vec![0xfb, 0xff]));
        assert_eq!(parse_base64("-_8="), None);
        assert_eq!(u64_to_db(u64::MAX).ok(), None);
        assert_eq!(u64_from_db(-1).ok(), None);
    }
}
