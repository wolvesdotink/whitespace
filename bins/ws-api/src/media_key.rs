//! The hub media key: the ML-DSA-65 key that signs publication records
//! (section 12.5 of `docs/protocol/posts.md`), comment records (section 7
//! of `docs/protocol/comments.md`), derivation records (section 9.2 of
//! `docs/protocol/storage.md`) and figures records (section 11 of
//! `docs/protocol/collaborations.md`).

use std::fmt;

use ws_core::{DerivationSigner, FiguresSigner, HubRecordSigner};
use ws_crypto::{SIGNING_SEED_LEN, SignatureAlgorithm, SigningKey, VerifyingKey};
use ws_protocol::comment::{CommentRecord, SignedCommentRecord};
use ws_protocol::figures::{FiguresRecord, SignedFiguresRecord};
use ws_protocol::post::{Publication, SignedPublication};
use ws_protocol::{Derivation, KeyId, SignedDerivation, UnixTime};
use zeroize::Zeroizing;

/// The current hub media key. The hub builds it from its configuration
/// and puts it into the app state as the [`HubRecordSigner`], with
/// [`AppState::with_record_signer`](ws_core::AppState::with_record_signer).
/// The posts module signs every new publication record through it, the
/// comments module every comment record, the media module every
/// derivation record through the [`DerivationSigner`], and the collaborations
/// module every figures record through the [`FiguresSigner`]. None can reach the
/// key: this type lives in the binary, which no module depends on, and the
/// state hands modules only the interface.
///
/// The key comes from a 32-byte seed, the seed of FIPS 204 key generation.
/// The seed is the secret: whoever holds it can sign records. Neither
/// `Debug` nor any error of a module shows it, and its memory is cleared
/// when the key is dropped. A clone generates the key again from the seed.
///
/// The binary also sets the key's signing window, from the certificates
/// the hub root key signed for it (section 6 of
/// `docs/protocol/directory.md`): the hub clock times at which a verifier
/// accepts the key. A publication whose publication time falls outside the
/// window is refused with 503 `hub_key_unusable` instead of signed, and
/// so is a comment received outside it. A key
/// without a window, as tests build it, may sign at any time.
pub struct HubMediaKey {
    seed: Zeroizing<[u8; SIGNING_SEED_LEN]>,
    key: SigningKey,
    window: Option<(UnixTime, UnixTime)>,
}

impl HubMediaKey {
    /// The ML-DSA-65 key that `seed` generates.
    pub fn from_seed(seed: &[u8; SIGNING_SEED_LEN]) -> Self {
        Self {
            seed: Zeroizing::new(*seed),
            key: SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, seed),
            window: None,
        }
    }

    /// The key that may sign from `from` up to, but not at, `until`, by the
    /// hub clock.
    #[must_use]
    pub fn with_signing_window(mut self, from: UnixTime, until: UnixTime) -> Self {
        self.window = Some((from, until));
        self
    }

    /// The signing window, if one is set.
    pub fn signing_window(&self) -> Option<(UnixTime, UnixTime)> {
        self.window
    }

    /// Checks that the key may sign at `at`, by the hub clock. The error
    /// names the key and the reason, for the log.
    ///
    /// # Errors
    ///
    /// The reason, if `at` lies outside the signing window.
    pub fn check_signing(&self, at: UnixTime) -> Result<(), String> {
        match self.window {
            Some((from, _)) if at < from => Err(format!(
                "the hub media key {} is certified only from {}",
                hex(self.key_id().as_bytes()),
                from.as_secs()
            )),
            Some((_, until)) if at >= until => Err(format!(
                "the certificates of the hub media key {} let it sign only until {}",
                hex(self.key_id().as_bytes()),
                until.as_secs()
            )),
            _ => Ok(()),
        }
    }

    /// The key of a seed written as 64 lowercase hex digits, or `None` if
    /// `text` is not that.
    pub fn from_seed_hex(text: &str) -> Option<Self> {
        let mut seed = Zeroizing::new([0u8; SIGNING_SEED_LEN]);
        parse_hex_into(text.as_bytes(), &mut seed).then(|| Self::from_seed(&seed))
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

    /// The verifying key.
    pub fn verifying_key(&self) -> &VerifyingKey {
        self.key.verifying_key()
    }

    /// The key id of the verifying key.
    pub fn key_id(&self) -> KeyId {
        KeyId::of(self.key.verifying_key())
    }
}

impl HubRecordSigner for HubMediaKey {
    fn key_id(&self) -> KeyId {
        Self::key_id(self)
    }

    fn verifying_key(&self) -> &VerifyingKey {
        Self::verifying_key(self)
    }

    fn check_signing(&self, at: UnixTime) -> Result<(), String> {
        Self::check_signing(self, at)
    }

    fn sign_publication(
        &self,
        record: &Publication,
    ) -> Result<SignedPublication, ws_protocol::Error> {
        record.sign(&self.key)
    }

    fn sign_comment_record(
        &self,
        record: &CommentRecord,
    ) -> Result<SignedCommentRecord, ws_protocol::Error> {
        record.sign(&self.key)
    }
}

impl DerivationSigner for HubMediaKey {
    fn check_signing(&self, at: UnixTime) -> Result<(), String> {
        Self::check_signing(self, at)
    }

    fn sign_derivation(&self, record: &Derivation) -> Result<SignedDerivation, ws_protocol::Error> {
        record.sign(&self.key)
    }
}

impl FiguresSigner for HubMediaKey {
    fn check_signing(&self, at: UnixTime) -> Result<(), String> {
        Self::check_signing(self, at)
    }

    fn sign_figures(
        &self,
        record: &FiguresRecord,
    ) -> Result<SignedFiguresRecord, ws_protocol::Error> {
        record.sign(&self.key)
    }
}

impl Clone for HubMediaKey {
    fn clone(&self) -> Self {
        Self {
            window: self.window,
            ..Self::from_seed(&self.seed)
        }
    }
}

impl fmt::Debug for HubMediaKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HubMediaKey")
            .field("key_id", &hex(self.key_id().as_bytes()))
            .finish_non_exhaustive()
    }
}

/// Lowercase hex of `bytes`, for log lines.
fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// Parses exactly `2 * N` lowercase hex digits into `out`, in place, and
/// returns whether `text` was that. The seed decodes into memory the
/// caller clears, with no copy on the way, also when the text is
/// malformed.
fn parse_hex_into<const N: usize>(text: &[u8], out: &mut [u8; N]) -> bool {
    fn digit(c: u8) -> Option<u8> {
        match c {
            b'0'..=b'9' => Some(c.wrapping_sub(b'0')),
            b'a'..=b'f' => Some(c.wrapping_sub(b'a').wrapping_add(10)),
            _ => None,
        }
    }
    if text.len() != N.saturating_mul(2) {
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

    #[test]
    fn the_window_is_pinned_at_both_ends() {
        let t = UnixTime::from_secs;
        let open = HubMediaKey::from_seed(&[0x0f; 32]);
        assert!(open.check_signing(t(0)).is_ok());
        assert!(open.check_signing(UnixTime::NEVER).is_ok());

        let key = open.with_signing_window(t(100), t(200));
        assert_eq!(key.clone().signing_window(), Some((t(100), t(200))));
        assert!(key.check_signing(t(99)).is_err());
        assert!(key.check_signing(t(100)).is_ok());
        assert!(key.check_signing(t(101)).is_ok());
        assert!(key.check_signing(t(199)).is_ok());
        let err = key.check_signing(t(200)).unwrap_err();
        assert!(err.contains(&hex(key.key_id().as_bytes())), "{err}");
        assert!(key.check_signing(t(201)).is_err());

        let top = HubMediaKey::from_seed(&[0x0f; 32]).with_signing_window(t(0), UnixTime::NEVER);
        assert!(top.check_signing(t(u64::MAX - 1)).is_ok());
        assert!(top.check_signing(UnixTime::NEVER).is_err());
    }
}
