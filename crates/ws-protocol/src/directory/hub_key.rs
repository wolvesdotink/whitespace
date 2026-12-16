//! Hub key certificates and the keyring a verifier builds from them.

use std::collections::BTreeMap;

use ws_crypto::{SignatureAlgorithm, SigningKey, VerifyingKey};

use crate::{
    Error, KeyId, UnixTime,
    codec::{Reader, Writer},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    ids::check_not_future,
    limits::{
        MAX_CLOCK_SKEW_SECS, MAX_DELIST_PAGE_AGE_SECS, MAX_GRANT_LIFETIME_SECS,
        MAX_HUB_KEY_CERTIFICATE_LIFETIME_SECS, MAX_LEASE_DELIVERY_SECS,
    },
    object::{Extension, normalize_extensions, read_extensions, write_extensions},
};

/// The hub key certificate payload version this crate reads and writes.
pub const HUB_KEY_CERTIFICATE_VERSION: u8 = 1;

/// The parameter set of the hub root key: ML-DSA-87.
pub const HUB_ROOT_KEY_ALGORITHM: SignatureAlgorithm = SignatureAlgorithm::MlDsa87;

/// The parameter set of every hub working key: ML-DSA-65.
pub const HUB_WORKING_KEY_ALGORITHM: SignatureAlgorithm = SignatureAlgorithm::MlDsa65;

/// Length of an encoded ML-DSA-65 verifying key, tag byte included.
const WORKING_KEY_LEN: usize = HUB_WORKING_KEY_ALGORITHM.verifying_key_len();

/// `ws-crypto` tag byte of an ML-DSA-65 verifying key.
pub(crate) const ML_DSA_65_VERIFYING_KEY_TAG: u8 = 0x31;

/// What a hub working key is for. Section 6.1 of the specification.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum HubKeyRole {
    /// The hub grant key: upload grants, leases and delist pages. Code 1.
    Grant,
    /// The hub media key: derivations and publication records. Code 2.
    Media,
    /// The hub directory key: key standing answers, root key statements
    /// and provider entries. Code 3.
    Directory,
    /// A role this version does not know. A verifier keeps such a
    /// certificate and never uses its key for a known role.
    Other(u8),
}

impl HubKeyRole {
    /// The role code in the certificate.
    pub const fn code(self) -> u8 {
        match self {
            Self::Grant => 1,
            Self::Media => 2,
            Self::Directory => 3,
            Self::Other(code) => code,
        }
    }

    /// The role with code `code`.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] for code 0.
    pub const fn from_code(code: u8) -> Result<Self, Error> {
        match code {
            0 => Err(Error::Malformed),
            1 => Ok(Self::Grant),
            2 => Ok(Self::Media),
            3 => Ok(Self::Directory),
            other => Ok(Self::Other(other)),
        }
    }
}

/// Whether a hub key is in use, retired or revoked, and since when.
///
/// Retired means that the hub no longer signs with the key, and that what
/// it signed before stays valid within the rules of its role. Revoked
/// means that nothing the key signed counts any more.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HubKeyState {
    /// The hub signs with the key. Code 1.
    Active,
    /// The hub stopped signing with the key at this time, by its clock.
    /// Code 2.
    Retired(UnixTime),
    /// The key is revoked, from this time on. Code 3.
    Revoked(UnixTime),
}

impl HubKeyState {
    const fn rank(self) -> u8 {
        match self {
            Self::Active => 0,
            Self::Retired(_) => 1,
            Self::Revoked(_) => 2,
        }
    }

    const fn since(self) -> Option<UnixTime> {
        match self {
            Self::Active => None,
            Self::Retired(t) | Self::Revoked(t) => Some(t),
        }
    }

    /// The later state of two certificates for the same key: revoked
    /// before retired before active, and for two of the same kind the
    /// earlier time. A state seen once never goes back.
    fn merge(self, other: Self) -> Self {
        match (self.rank().cmp(&other.rank()), self.since(), other.since()) {
            (core::cmp::Ordering::Less, _, _) => other,
            (core::cmp::Ordering::Greater, _, _) => self,
            (core::cmp::Ordering::Equal, Some(a), Some(b)) if b < a => other,
            _ => self,
        }
    }
}

/// The hub root key states what a hub working key is for, until when the
/// statement holds, and whether the key is active, retired or revoked.
/// Structure type 48, signed by the hub root key. Section 6.2 of the
/// specification.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HubKeyCertificate {
    role: HubKeyRole,
    key: VerifyingKey,
    issued_at: UnixTime,
    valid_until: UnixTime,
    state: HubKeyState,
    extensions: Vec<Extension>,
}

/// A hub key certificate envelope that has not been verified.
pub type SignedHubKeyCertificate = Signed<HubKeyCertificate>;

/// A hub key certificate whose signature has been verified.
pub type VerifiedHubKeyCertificate = Verified<HubKeyCertificate>;

impl HubKeyCertificate {
    /// Builds a certificate with no extensions.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `key` is not ML-DSA-65,
    /// [`Error::Malformed`] if `valid_until` is not after `issued_at` or
    /// `state` is retired or revoked at time 0, and [`Error::OverLimit`]
    /// if the validity is longer than
    /// [`MAX_HUB_KEY_CERTIFICATE_LIFETIME_SECS`].
    pub fn new(
        role: HubKeyRole,
        key: &VerifyingKey,
        issued_at: UnixTime,
        valid_until: UnixTime,
        state: HubKeyState,
    ) -> Result<Self, Error> {
        if key.algorithm() != HUB_WORKING_KEY_ALGORITHM {
            return Err(Error::UnsupportedAlgorithm);
        }
        check_validity(issued_at, valid_until)?;
        check_state(state)?;
        HubKeyRole::from_code(role.code())?;
        Ok(Self {
            role,
            key: key.clone(),
            issued_at,
            valid_until,
            state,
            extensions: Vec::new(),
        })
    }

    /// Replaces the extensions of the certificate.
    ///
    /// # Errors
    ///
    /// As for [`ObjectEntry::with_extensions`](crate::ObjectEntry::with_extensions).
    pub fn with_extensions(mut self, extensions: Vec<Extension>) -> Result<Self, Error> {
        self.extensions = normalize_extensions(extensions)?;
        Ok(self)
    }

    /// What the key is for.
    pub fn role(&self) -> HubKeyRole {
        self.role
    }

    /// The certified key.
    pub fn key(&self) -> &VerifyingKey {
        &self.key
    }

    /// The key id of the certified key.
    pub fn key_id(&self) -> KeyId {
        KeyId::of(&self.key)
    }

    /// When the hub root key signed the certificate.
    pub fn issued_at(&self) -> UnixTime {
        self.issued_at
    }

    /// The last time the certificate holds, before the clock skew.
    pub fn valid_until(&self) -> UnixTime {
        self.valid_until
    }

    /// Whether the key is active, retired or revoked.
    pub fn state(&self) -> HubKeyState {
        self.state
    }

    /// The extensions, sorted by type.
    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }

    /// The unsigned payload bytes, as they appear inside the envelope.
    ///
    /// # Errors
    ///
    /// [`Error::OverLimit`] if the payload is longer than
    /// [`MAX_PAYLOAD_LEN`](crate::limits::MAX_PAYLOAD_LEN).
    pub fn to_payload_bytes(&self) -> Result<Vec<u8>, Error> {
        envelope::payload_bytes(self)
    }

    /// Signs the certificate with the hub root key.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `root_key` is not ML-DSA-87,
    /// [`Error::OverLimit`] if the payload is too long, and
    /// [`Error::Signing`] if signing fails.
    pub fn sign(&self, root_key: &SigningKey) -> Result<SignedHubKeyCertificate, Error> {
        envelope::sign(self, root_key)
    }
}

fn check_validity(issued_at: UnixTime, valid_until: UnixTime) -> Result<(), Error> {
    match valid_until.as_secs().checked_sub(issued_at.as_secs()) {
        None | Some(0) => return Err(Error::Malformed),
        Some(lifetime) if lifetime > MAX_HUB_KEY_CERTIFICATE_LIFETIME_SECS => {
            return Err(Error::OverLimit);
        }
        Some(_) => {}
    }
    Ok(())
}

fn check_state(state: HubKeyState) -> Result<(), Error> {
    match state.since() {
        Some(t) if t.as_secs() == 0 => Err(Error::Malformed),
        _ => Ok(()),
    }
}

impl Sealed for HubKeyCertificate {}

impl Codec for HubKeyCertificate {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(HUB_KEY_CERTIFICATE_VERSION);
        w.u8(self.role.code());
        w.bytes(self.key.as_bytes());
        w.u64(self.issued_at.as_secs());
        w.u64(self.valid_until.as_secs());
        let (code, since) = match self.state {
            HubKeyState::Active => (1, 0),
            HubKeyState::Retired(t) => (2, t.as_secs()),
            HubKeyState::Revoked(t) => (3, t.as_secs()),
        };
        w.u8(code);
        w.u64(since);
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != HUB_KEY_CERTIFICATE_VERSION {
            return Err(Error::UnknownVersion);
        }
        let role = HubKeyRole::from_code(r.u8()?)?;
        let key = read_working_key(&mut r)?;
        let issued_at = UnixTime::from_secs(r.u64()?);
        let valid_until = UnixTime::from_secs(r.u64()?);
        check_validity(issued_at, valid_until)?;
        let code = r.u8()?;
        let since = r.u64()?;
        let state = match (code, since) {
            (1, 0) => HubKeyState::Active,
            (2, t) if t != 0 => HubKeyState::Retired(UnixTime::from_secs(t)),
            (3, t) if t != 0 => HubKeyState::Revoked(UnixTime::from_secs(t)),
            _ => return Err(Error::Malformed),
        };
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            role,
            key,
            issued_at,
            valid_until,
            state,
            extensions,
        })
    }
}

/// Reads an encoded ML-DSA-65 verifying key: [`Error::Malformed`] if the
/// bytes run out, [`Error::UnsupportedAlgorithm`] for another tag.
pub(crate) fn read_working_key(r: &mut Reader<'_>) -> Result<VerifyingKey, Error> {
    let bytes = r.bytes(WORKING_KEY_LEN)?;
    if bytes.first() != Some(&ML_DSA_65_VERIFYING_KEY_TAG) {
        return Err(Error::UnsupportedAlgorithm);
    }
    // Every byte string of this length after the tag is an ML-DSA-65 key.
    VerifyingKey::from_bytes(bytes).map_err(|_| Error::Malformed)
}

impl Structure for HubKeyCertificate {
    const STRUCTURE_TYPE: StructureType = StructureType::HubKeyCertificate;
}

impl Signed<HubKeyCertificate> {
    /// Verifies the envelope against the hub root key `root_key`, parses
    /// the certificate and checks that it is not dated in the future.
    /// Section 11.1 of the specification.
    ///
    /// The certificate's valid until is not checked here: an expired
    /// certificate still tells a verifier that a key was retired or
    /// revoked. [`HubKeyring::usable`] checks it before a key is used.
    ///
    /// # Errors
    ///
    /// In this order: [`Error::WrongStructureType`],
    /// [`Error::UnsupportedAlgorithm`] if `root_key` or the signature is not
    /// ML-DSA-87, [`Error::WrongSigner`], [`Error::BadSignature`], then the
    /// payload errors ([`Error::UnknownVersion`], [`Error::Malformed`],
    /// [`Error::UnsupportedAlgorithm`] for a key that is not ML-DSA-65,
    /// [`Error::OverLimit`], [`Error::UnknownCriticalExtension`]), then
    /// [`Error::NotYetValid`].
    pub fn verify(
        &self,
        root_key: &VerifyingKey,
        now: UnixTime,
    ) -> Result<VerifiedHubKeyCertificate, Error> {
        let certificate = envelope::open(self, root_key)?;
        check_not_future(certificate.issued_at, now)?;
        Ok(Verified::new(self.clone(), certificate))
    }
}

/// When a provider stops accepting what a retired or revoked hub grant
/// key signed, by its provider clock. Section 6.4 of the specification
/// and section 12 of the storage protocol.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct GrantKeyCutoffs {
    /// Grants verified at or after this time are refused.
    pub grants: UnixTime,
    /// Leases verified at or after this time are refused.
    pub leases: UnixTime,
    /// Delist pages verified at or after this time are refused.
    pub delist_pages: UnixTime,
}

/// What a verifier knows about one hub key, merged from every certificate
/// for it that verified.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HubKeyStanding {
    role: HubKeyRole,
    key: VerifyingKey,
    state: HubKeyState,
    issued_from: UnixTime,
    valid_until: UnixTime,
}

impl HubKeyStanding {
    /// What the key is for.
    pub fn role(&self) -> HubKeyRole {
        self.role
    }

    /// The key.
    pub fn key(&self) -> &VerifyingKey {
        &self.key
    }

    /// The latest state the verifier has seen: revoked before retired
    /// before active, the earliest time among certificates of that state.
    pub fn state(&self) -> HubKeyState {
        self.state
    }

    /// The earliest issued at among the certificates for the key: the
    /// lower bound of the time in which the key is certified.
    pub fn issued_from(&self) -> UnixTime {
        self.issued_from
    }

    /// The latest valid until among the certificates for the key.
    pub fn valid_until(&self) -> UnixTime {
        self.valid_until
    }

    /// For a retired hub grant key, the three cut-offs of a provider: for
    /// a key retired at `T`, grants and leases at `T` plus 3900 seconds
    /// and delist pages at `T` plus 900 seconds, also when `T` lies after
    /// the provider's clock. `None` for an active key, a key of another
    /// role, and a revoked key: [`HubKeyring::usable`] refuses a revoked
    /// key at once, whatever its since says (section 6.4 of the
    /// specification).
    pub fn grant_cutoffs(&self) -> Option<GrantKeyCutoffs> {
        match (self.role, self.state) {
            (HubKeyRole::Grant, HubKeyState::Retired(t)) => Some(GrantKeyCutoffs {
                grants: t.saturating_add(MAX_GRANT_LIFETIME_SECS + MAX_CLOCK_SKEW_SECS),
                leases: t.saturating_add(MAX_LEASE_DELIVERY_SECS + MAX_CLOCK_SKEW_SECS),
                delist_pages: t.saturating_add(MAX_DELIST_PAGE_AGE_SECS + MAX_CLOCK_SKEW_SECS),
            }),
            _ => None,
        }
    }

    /// Checks that a directory answer this key signed with answered at
    /// `answered_at` counts: the key is not retired, and `answered_at` is
    /// not more than the clock skew before the earliest issued at of the
    /// key's certificates.
    ///
    /// A retired directory key signs nothing that counts, whatever the
    /// answered at: whoever obtained the key after its retirement could
    /// date an answer before it (section 6.4 of the specification).
    ///
    /// # Errors
    ///
    /// [`Error::WrongSigner`] if the key is retired or revoked, or the
    /// answer is dated before the key was certified.
    pub fn check_answered(&self, answered_at: UnixTime) -> Result<(), Error> {
        if self.state != HubKeyState::Active
            || check_not_future(self.issued_from, answered_at).is_err()
        {
            return Err(Error::WrongSigner);
        }
        Ok(())
    }
}

/// The hub keys a verifier knows: the hub root key it was built with, and
/// what the certificates it verified say about each hub working key.
/// Section 6.5 of the specification.
///
/// The keyring only learns: a key's state never goes back from revoked
/// to retired or from retired to active, and a certificate that names a
/// key for another role than an earlier one is refused. A verifier stores
/// every certificate it added and adds them again after a restart. For
/// certificates that agree on a key's role, the merged state and validity
/// do not depend on the order; of certificates that disagree, the first
/// one added fixes the role.
#[derive(Debug, Clone)]
pub struct HubKeyring {
    root: VerifyingKey,
    keys: BTreeMap<KeyId, HubKeyStanding>,
}

impl HubKeyring {
    /// A keyring with the hub root key `root` and no working keys.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `root` is not ML-DSA-87.
    pub fn new(root: &VerifyingKey) -> Result<Self, Error> {
        if root.algorithm() != HUB_ROOT_KEY_ALGORITHM {
            return Err(Error::UnsupportedAlgorithm);
        }
        Ok(Self {
            root: root.clone(),
            keys: BTreeMap::new(),
        })
    }

    /// The hub root key.
    pub fn root_key(&self) -> &VerifyingKey {
        &self.root
    }

    /// Verifies the certificate envelope `bytes` with the hub root key at
    /// `now` and merges what it says into the keyring. Section 11.1 of the
    /// specification.
    ///
    /// # Errors
    ///
    /// The envelope parse errors, then the errors of
    /// [`SignedHubKeyCertificate::verify`], then [`Error::RoleConflict`] if
    /// the keyring holds the key for another role. On an error the keyring
    /// is unchanged.
    pub fn add(&mut self, bytes: &[u8], now: UnixTime) -> Result<(), Error> {
        let verified = SignedHubKeyCertificate::from_bytes(bytes)?.verify(&self.root, now)?;
        let c = verified.contents();
        let id = c.key_id();
        match self.keys.get_mut(&id) {
            Some(held) if held.role != c.role => return Err(Error::RoleConflict),
            Some(held) => {
                held.state = held.state.merge(c.state);
                held.issued_from = held.issued_from.min(c.issued_at);
                held.valid_until = held.valid_until.max(c.valid_until);
            }
            None => {
                self.keys.insert(
                    id,
                    HubKeyStanding {
                        role: c.role,
                        key: c.key.clone(),
                        state: c.state,
                        issued_from: c.issued_at,
                        valid_until: c.valid_until,
                    },
                );
            }
        }
        Ok(())
    }

    /// What the keyring knows about the key with key id `id`, whatever its
    /// state and validity.
    pub fn standing(&self, id: &KeyId) -> Option<&HubKeyStanding> {
        self.keys.get(id)
    }

    /// Every key the keyring knows, by key id.
    pub fn keys(&self) -> impl Iterator<Item = (&KeyId, &HubKeyStanding)> {
        self.keys.iter()
    }

    /// The key with key id `id`, for a structure that a key of `role`
    /// signs, at `now`. Section 11.2 of the specification.
    ///
    /// A retired key is returned: what it may still sign depends on its
    /// role, and the caller checks that, for example with
    /// [`HubKeyStanding::check_answered`], which refuses every answer of a
    /// retired directory key, or [`HubKeyStanding::grant_cutoffs`].
    ///
    /// A revoked key is never returned: learning a revocation disables the
    /// key at once, and its since records the event without allowing
    /// further use.
    ///
    /// # Errors
    ///
    /// [`Error::WrongSigner`] if the keyring holds no key of `role` with
    /// that id, if the key is revoked, if `now` is more than the clock
    /// skew before the earliest issued at of its certificates, or if
    /// `now` is at or after the latest valid until of its certificates
    /// plus the clock skew.
    pub fn usable(
        &self,
        role: HubKeyRole,
        id: &KeyId,
        now: UnixTime,
    ) -> Result<&HubKeyStanding, Error> {
        match self.certified(role, id, now) {
            Ok(held) if now < held.valid_until.saturating_add(MAX_CLOCK_SKEW_SECS) => Ok(held),
            _ => Err(Error::WrongSigner),
        }
    }

    /// As [`usable`](Self::usable), but without the end of the key's
    /// validity: the key may be one whose certificates the verifier
    /// learned have all ended, and that a renewal it has not learned yet
    /// would make usable again. A key the keyring holds as revoked, for
    /// another role, or only from a later time is still refused.
    pub(crate) fn certified(
        &self,
        role: HubKeyRole,
        id: &KeyId,
        now: UnixTime,
    ) -> Result<&HubKeyStanding, Error> {
        match self.keys.get(id) {
            Some(held)
                if held.role == role
                    && !matches!(held.state, HubKeyState::Revoked(_))
                    && check_not_future(held.issued_from, now).is_ok() =>
            {
                Ok(held)
            }
            _ => Err(Error::WrongSigner),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn t(secs: u64) -> UnixTime {
        UnixTime::from_secs(secs)
    }

    #[test]
    fn a_validity_must_be_positive_and_at_most_the_longest_lifetime() {
        let max = MAX_HUB_KEY_CERTIFICATE_LIFETIME_SECS;
        assert_eq!(check_validity(t(100), t(100)), Err(Error::Malformed));
        assert_eq!(check_validity(t(100), t(99)), Err(Error::Malformed));
        assert_eq!(check_validity(t(100), t(101)), Ok(()));
        assert_eq!(check_validity(t(100), t(100 + max)), Ok(()));
        assert_eq!(check_validity(t(100), t(101 + max)), Err(Error::OverLimit));
    }

    #[test]
    fn merge_never_goes_back() {
        use HubKeyState::*;
        assert_eq!(Active.merge(Retired(t(5))), Retired(t(5)));
        assert_eq!(Retired(t(5)).merge(Active), Retired(t(5)));
        assert_eq!(Retired(t(5)).merge(Revoked(t(9))), Revoked(t(9)));
        assert_eq!(Revoked(t(9)).merge(Retired(t(5))), Revoked(t(9)));
        assert_eq!(Retired(t(5)).merge(Retired(t(3))), Retired(t(3)));
        assert_eq!(Retired(t(3)).merge(Retired(t(5))), Retired(t(3)));
        assert_eq!(Revoked(t(7)).merge(Revoked(t(4))), Revoked(t(4)));
    }

    #[test]
    fn role_codes_round_trip() {
        for code in 1..=255u8 {
            assert_eq!(HubKeyRole::from_code(code).unwrap().code(), code);
        }
        assert_eq!(HubKeyRole::from_code(0), Err(Error::Malformed));
    }
}
