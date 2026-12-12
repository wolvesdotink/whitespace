//! The hub media key: the ML-DSA-65 key that signs publication records
//! (section 12.5 of `docs/protocol/posts.md`).

use std::fmt;

use ws_crypto::{SIGNING_SEED_LEN, SignatureAlgorithm, SigningKey, VerifyingKey};
use ws_protocol::KeyId;
use zeroize::Zeroizing;

use crate::text;

/// The current hub media key. The binary builds it from its configuration
/// and puts it into the app state with
/// [`AppState::with_extension`](ws_core::AppState::with_extension). The
/// module signs every new publication record with it. A route that would
/// sign and finds no key in the state answers 500 and logs the wiring
/// mistake.
///
/// The key comes from a 32-byte seed, the seed of FIPS 204 key generation.
/// The seed is the secret: whoever holds it can sign records. Neither
/// `Debug` nor any error of this crate shows it, and its memory is cleared
/// when the key is dropped. A clone generates the key again from the seed.
pub struct HubMediaKey {
    seed: Zeroizing<[u8; SIGNING_SEED_LEN]>,
    key: SigningKey,
}

impl HubMediaKey {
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

    /// A key from a fresh random seed. For tests and local development.
    ///
    /// # Errors
    ///
    /// If the system's random source fails.
    pub fn generate() -> Result<Self, ws_crypto::Error> {
        let seed = Zeroizing::new(ws_crypto::random_bytes::<SIGNING_SEED_LEN>()?);
        Ok(Self::from_seed(&seed))
    }

    /// The verifying key, which viewers pin.
    pub fn verifying_key(&self) -> &VerifyingKey {
        self.key.verifying_key()
    }

    /// The key id of the verifying key.
    pub fn key_id(&self) -> KeyId {
        KeyId::of(self.key.verifying_key())
    }

    pub(crate) fn signing_key(&self) -> &SigningKey {
        &self.key
    }
}

impl Clone for HubMediaKey {
    fn clone(&self) -> Self {
        Self::from_seed(&self.seed)
    }
}

impl fmt::Debug for HubMediaKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HubMediaKey")
            .field("key_id", &text::hex(self.key_id().as_bytes()))
            .finish_non_exhaustive()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_seed_gives_one_key_and_debug_hides_it() {
        let seed = "0f".repeat(32);
        let a = HubMediaKey::from_seed_hex(&seed).unwrap_or_else(|| panic!("seed"));
        let b = HubMediaKey::from_seed(&[0x0f; 32]);
        assert_eq!(a.key_id(), b.key_id());
        assert_eq!(a.clone().key_id(), a.key_id());
        let fresh = HubMediaKey::generate().unwrap_or_else(|err| panic!("{err}"));
        assert_ne!(fresh.key_id(), a.key_id());
        assert_eq!(a.verifying_key().algorithm(), SignatureAlgorithm::MlDsa65);
        let debug = format!("{a:?}");
        assert!(!debug.contains(&seed), "{debug}");
        for bad in [
            "0F".repeat(32),
            "0f".repeat(31),
            "0f".repeat(33),
            String::new(),
        ] {
            assert!(HubMediaKey::from_seed_hex(&bad).is_none(), "{bad}");
        }
    }
}
