//! How account ids appear in JSON, in paths and in the database.
//!
//! Account ids are lowercase hex with 32 digits, as the identity module
//! prints them and as the protocol documents write them.

use ws_protocol::AccountId;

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

/// Parses an account id: exactly 32 lowercase hex digits.
pub(crate) fn parse_account(text: &str) -> Option<AccountId> {
    let bytes = parse_hex_vec(text.as_bytes())?;
    <[u8; 16]>::try_from(bytes).ok().map(AccountId::from_bytes)
}

/// An account id as stored in a `bytea` column.
pub(crate) fn account_from_db(bytes: &[u8]) -> Result<AccountId, Failure> {
    <[u8; 16]>::try_from(bytes)
        .map(AccountId::from_bytes)
        .map_err(|_| Failure::Internal("an account id of the wrong length in the database"))
}

/// Parses lowercase hex bytes of any length into a `Vec<u8>`.
pub(crate) fn parse_hex_vec(text: &[u8]) -> Option<Vec<u8>> {
    fn digit(c: u8) -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            _ => None,
        }
    }
    let (pairs, rest) = text.as_chunks::<2>();
    if !rest.is_empty() {
        return None;
    }
    pairs
        .iter()
        .map(|&[high, low]| Some((digit(high)? << 4) | digit(low)?))
        .collect()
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
