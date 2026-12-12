//! The hub grant key: the ML-DSA-65 key that signs upload grants and
//! leases (sections 3 and 6.5 of `docs/protocol/storage.md`).

use std::fmt;

use ws_crypto::{SIGNING_SEED_LEN, SignatureAlgorithm, SigningKey, VerifyingKey};
use ws_protocol::KeyId;
use zeroize::Zeroizing;

use crate::text;

/// The current hub grant key. The binary builds it from its configuration
/// and hands it to [`HostedMedia`](crate::HostedMedia). The module signs
/// every grant and lease with it, and the hosted provider verifies them
/// with its verifying key.
///
/// The key comes from a 32-byte seed, the seed of FIPS 204 key generation.
/// The seed is the secret: whoever holds it can make the hosted provider,
/// and every provider that follows the hub, store and keep bytes. Neither
/// `Debug` nor any error of this crate shows it, and its memory is cleared
/// when the key is dropped. A clone generates the key again from the seed.
pub struct GrantKey {
    seed: Zeroizing<[u8; SIGNING_SEED_LEN]>,
    key: SigningKey,
}

impl GrantKey {
    /// The ML-DSA-65 key that `seed` generates.
    pub fn from_seed(seed: &[u8; SIGNING_SEED_LEN]) -> Self {
        Self {
            seed: Zeroizing::new(*seed),
            key: SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, seed),
        }
    }

    /// The key of a seed written as 64 lowercase hex digits, or `None` if
    /// `text` is not that.
    pub fn from_seed_hex(text: &str) -> Option<Self> {
        let seed = Zeroizing::new(text::parse_hex::<SIGNING_SEED_LEN>(text.as_bytes())?);
        Some(Self::from_seed(&seed))
    }

    /// The verifying key, which the hosted provider checks grants and
    /// leases with.
    pub fn verifying_key(&self) -> &VerifyingKey {
        self.key.verifying_key()
    }

    /// The key id of the verifying key.
    pub fn key_id(&self) -> KeyId {
        KeyId::of(self.key.verifying_key())
    }

    /// The verifying key as an operator copies it into
    /// `WS_HUB_RETIRED_GRANT_KEY` after a rotation: the encoded ML-DSA-65
    /// verification key, tag byte first, in base64url without padding. It
    /// is public.
    pub fn verifying_key_text(&self) -> String {
        text::base64(self.key.verifying_key().as_bytes())
    }

    pub(crate) fn signing_key(&self) -> &SigningKey {
        &self.key
    }
}

/// Parses a hub grant verification key in the form of
/// [`GrantKey::verifying_key_text`]: base64url without padding of an
/// encoded ML-DSA-65 verification key. `None` for anything else, including
/// a key of another parameter set.
pub fn parse_grant_verifying_key(value: &str) -> Option<VerifyingKey> {
    let bytes = text::parse_base64(value)?;
    VerifyingKey::from_bytes(&bytes)
        .ok()
        .filter(|key| key.algorithm() == SignatureAlgorithm::MlDsa65)
}

impl Clone for GrantKey {
    fn clone(&self) -> Self {
        Self::from_seed(&self.seed)
    }
}

impl fmt::Debug for GrantKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GrantKey")
            .field("key_id", &text::hex(self.key_id().as_bytes()))
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seed_gives_one_key_and_debug_hides_it() {
        let seed = "0e".repeat(32);
        let a = GrantKey::from_seed_hex(&seed).unwrap_or_else(|| panic!("seed"));
        let b = GrantKey::from_seed(&[0x0e; 32]);
        assert_eq!(a.key_id(), b.key_id());
        assert_eq!(a.clone().key_id(), a.key_id());
        assert_eq!(a.verifying_key().algorithm(), SignatureAlgorithm::MlDsa65);
        let debug = format!("{a:?}");
        assert!(!debug.contains(&seed), "{debug}");
        for bad in [
            "0E".repeat(32),
            "0e".repeat(31),
            "0e".repeat(33),
            String::new(),
        ] {
            assert!(GrantKey::from_seed_hex(&bad).is_none(), "{bad}");
        }
    }

    #[test]
    fn the_verifying_key_text_parses_back() {
        let key = GrantKey::from_seed(&[0x0e; 32]);
        let parsed = parse_grant_verifying_key(&key.verifying_key_text())
            .unwrap_or_else(|| panic!("the text does not parse"));
        assert_eq!(parsed.as_bytes(), key.verifying_key().as_bytes());
        let mut text = key.verifying_key_text();
        text.pop();
        assert!(parse_grant_verifying_key(&text).is_none());
        assert!(parse_grant_verifying_key("").is_none());
        let other = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa87, &[1; 32]);
        assert!(
            parse_grant_verifying_key(&text::base64(other.verifying_key().as_bytes())).is_none()
        );
    }
}
