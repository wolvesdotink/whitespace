//! How ids, keys and envelopes appear in JSON and in paths.
//!
//! - Account ids and key ids: lowercase hex, as in the protocol documents.
//!   Account ids have 32 digits, key ids 64.
//! - Keys and envelopes: base64url without padding, as the signature
//!   header uses. Decoding is strict: no padding, no other alphabet, and no
//!   stray bits in the last character.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ws_protocol::{AccountId, KeyId};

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

/// Parses exactly `N` bytes of lowercase hex.
fn parse_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    fn digit(c: u8) -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c - b'0'),
            b'a'..=b'f' => Some(c - b'a' + 10),
            _ => None,
        }
    }
    let text = text.as_bytes();
    if text.len() != N * 2 {
        return None;
    }
    let mut out = [0u8; N];
    let (pairs, _) = text.as_chunks::<2>();
    for (byte, &[high, low]) in out.iter_mut().zip(pairs) {
        *byte = (digit(high)? << 4) | digit(low)?;
    }
    Some(out)
}

/// Parses an account id: 32 lowercase hex digits.
pub(crate) fn parse_account(text: &str) -> Option<AccountId> {
    parse_hex::<16>(text).map(AccountId::from_bytes)
}

/// Parses a key id or an audience: 64 lowercase hex digits.
pub fn parse_key_id(text: &str) -> Option<KeyId> {
    parse_hex::<32>(text).map(KeyId::from_bytes)
}

/// Base64url without padding.
pub(crate) fn base64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// Strict base64url without padding.
pub(crate) fn parse_base64(text: &str) -> Option<Vec<u8>> {
    URL_SAFE_NO_PAD.decode(text).ok()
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
        ] {
            assert_eq!(parse_account(&bad), None, "{bad}");
        }
        assert!(parse_key_id(&"0f".repeat(32)).is_some());
        assert!(parse_key_id(&"0f".repeat(16)).is_none());
    }

    #[test]
    fn base64_is_strict() {
        assert_eq!(base64(&[0xfb, 0xff]), "-_8");
        assert_eq!(parse_base64("-_8"), Some(vec![0xfb, 0xff]));
        // Padding, the standard alphabet and stray bits are refused.
        for bad in ["-_8=", "+/8", "-_9", "-_8 "] {
            assert_eq!(parse_base64(bad), None, "{bad}");
        }
    }
}
