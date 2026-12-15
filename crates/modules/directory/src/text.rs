//! How ids and envelopes appear in paths, in JSON and in the database.
//!
//! - Account ids: 32 lowercase hex digits. Key ids and provider ids: 64.
//! - Envelopes: base64url without padding, as the other modules write
//!   them.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ws_protocol::{AccountId, KeyId, ProviderId, UnixTime};

use crate::error::Failure;
use crate::settings::parse_hex;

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

/// An account id: exactly 32 lowercase hex digits.
pub(crate) fn parse_account(text: &str) -> Option<AccountId> {
    parse_hex::<16>(text.as_bytes()).map(AccountId::from_bytes)
}

/// A key id: exactly 64 lowercase hex digits.
pub(crate) fn parse_key_id(text: &str) -> Option<KeyId> {
    parse_hex::<32>(text.as_bytes()).map(KeyId::from_bytes)
}

/// A provider id: exactly 64 lowercase hex digits.
pub(crate) fn parse_provider(text: &str) -> Option<ProviderId> {
    parse_hex::<32>(text.as_bytes()).map(ProviderId::from_bytes)
}

/// Base64url without padding.
pub(crate) fn base64(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// A time as stored in a `bigint` column.
pub(crate) fn time_to_db(time: UnixTime) -> Result<i64, Failure> {
    i64::try_from(time.as_secs())
        .map_err(|_| Failure::Internal("a time beyond the range of the database"))
}

/// A time read from a `bigint` column.
pub(crate) fn time_from_db(secs: i64) -> Result<UnixTime, Failure> {
    u64::try_from(secs)
        .map(UnixTime::from_secs)
        .map_err(|_| Failure::Internal("a negative time in the database"))
}

/// A key id stored in a `bytea` column.
pub(crate) fn key_id_from_db(bytes: &[u8]) -> Result<KeyId, Failure> {
    <[u8; 32]>::try_from(bytes)
        .map(KeyId::from_bytes)
        .map_err(|_| Failure::Internal("a key id of the wrong length in the database"))
}

/// An account id stored in a `bytea` column.
pub(crate) fn account_from_db(bytes: &[u8]) -> Result<AccountId, Failure> {
    <[u8; 16]>::try_from(bytes)
        .map(AccountId::from_bytes)
        .map_err(|_| Failure::Internal("an account id of the wrong length in the database"))
}
