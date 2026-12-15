//! Text forms the hub uses, and the parsing of fixed-length arguments.

use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ws_crypto::VerifyingKey;
use ws_protocol::{AccountId, KeyId, identity::Audience};

use crate::error::{ErrorCode, Result};

/// Lowercase hex, the form of account ids, key ids and post ids in the
/// hub's paths and bodies.
pub(crate) fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(2 * bytes.len());
    for byte in bytes {
        out.push(char::from(DIGITS[usize::from(byte >> 4)]));
        out.push(char::from(DIGITS[usize::from(byte & 0x0f)]));
    }
    out
}

/// Base64url without padding, the form of envelopes and keys in the hub's
/// bodies.
pub(crate) fn base64url(bytes: &[u8]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// A fixed-length argument, or [`ErrorCode::InvalidInput`].
pub(crate) fn array<const N: usize>(bytes: &[u8]) -> Result<[u8; N]> {
    bytes.try_into().map_err(|_| ErrorCode::InvalidInput.into())
}

/// An account id: 16 bytes.
pub(crate) fn account(bytes: &[u8]) -> Result<AccountId> {
    Ok(AccountId::from_bytes(array(bytes)?))
}

/// A key id: 32 bytes.
pub(crate) fn key_id(bytes: &[u8]) -> Result<KeyId> {
    Ok(KeyId::from_bytes(array(bytes)?))
}

/// An encoded verifying key of the parameter set `algorithm`.
pub(crate) fn verifying_key(
    bytes: &[u8],
    algorithm: ws_crypto::SignatureAlgorithm,
) -> Result<VerifyingKey> {
    let key = VerifyingKey::from_bytes(bytes).map_err(|_| ErrorCode::InvalidInput)?;
    if key.algorithm() != algorithm {
        return Err(ErrorCode::UnsupportedAlgorithm.into());
    }
    Ok(key)
}

/// The hub root key that ships with the app: an encoded ML-DSA-87
/// verifying key. Its key id is the audience of every signed request to
/// the hub (identity section 10.2).
pub(crate) fn hub_root_key(bytes: &[u8]) -> Result<VerifyingKey> {
    verifying_key(bytes, ws_protocol::directory::HUB_ROOT_KEY_ALGORITHM)
}

/// The audience of the hub whose root key is `bytes`.
pub(crate) fn hub_audience(bytes: &[u8]) -> Result<Audience> {
    Ok(Audience::of(&hub_root_key(bytes)?))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_forms() {
        assert_eq!(hex(&[0x00, 0x0f, 0xa5, 0xff]), "000fa5ff");
        assert_eq!(base64url(&[0xfb, 0xff]), "-_8");
        assert_eq!(base64url(b""), "");
    }

    #[test]
    fn fixed_lengths() {
        assert!(account(&[0; 16]).is_ok());
        assert_eq!(
            account(&[0; 15]).map_err(|e| e.code()),
            Err(ErrorCode::InvalidInput)
        );
        assert_eq!(
            key_id(&[0; 33]).map_err(|e| e.code()),
            Err(ErrorCode::InvalidInput)
        );
    }
}
