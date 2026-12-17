//! How account ids, post ids and cursors appear in JSON, in paths and in
//! the database.
//!
//! Account ids are lowercase hex with 32 digits, as the identity module
//! prints them and as the protocol documents write them. Post ids are the
//! text form of a content id, 66 lowercase hex digits, as the posts module
//! prints them.

use ws_protocol::{AccountId, ContentId};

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

/// Parses exactly `2 * N` lowercase hex digits into `N` bytes.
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

/// Parses an account id: exactly 32 lowercase hex digits. The length is
/// checked before any digit is read.
pub(crate) fn parse_account(text: &str) -> Option<AccountId> {
    parse_hex::<16>(text.as_bytes()).map(AccountId::from_bytes)
}

/// An account id as stored in a `bytea` column.
pub(crate) fn account_from_db(bytes: &[u8]) -> Result<AccountId, Failure> {
    <[u8; 16]>::try_from(bytes)
        .map(AccountId::from_bytes)
        .map_err(|_| Failure::Internal("an account id of the wrong length in the database"))
}

/// Parses a post id: the text form of a content id, 66 lowercase hex
/// digits with a known hash algorithm.
pub(crate) fn parse_post_id(text: &[u8]) -> Option<ContentId> {
    std::str::from_utf8(text)
        .ok()
        .and_then(|text| ContentId::from_text(text).ok())
}

/// A post id as stored in a `bytea` column.
pub(crate) fn post_id_from_db(bytes: &[u8]) -> Result<ContentId, Failure> {
    ContentId::from_bytes(bytes)
        .map_err(|_| Failure::Internal("a post id that does not parse in the database"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_round_trips_and_is_strict() {
        let id = AccountId::from_bytes([0xab; 16]);
        let text = hex(id.as_bytes());
        assert_eq!(text, "ab".repeat(16));
        assert_eq!(parse_account(&text), Some(id));
        for bad in [
            "AB".repeat(16),
            "ab".repeat(15),
            "ab".repeat(17),
            "zz".repeat(16),
            "é".repeat(16),
        ] {
            assert_eq!(parse_account(&bad), None, "{bad}");
        }
    }
}
