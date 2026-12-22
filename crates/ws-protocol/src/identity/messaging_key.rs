//! MLS key certificates: a device key certifies an ML-DSA-87 MLS signing
//! key for the account.

use ws_crypto::{SignatureAlgorithm, SigningKey, VerifyingKey};

use crate::{
    AccountId, Error, UnixTime,
    codec::{Reader, Writer},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    ids::check_not_future,
    object::{Extension, read_extensions, write_extensions},
    post::KeyStatus,
};

/// The MLS key certificate payload version this crate reads and writes.
pub const MLS_KEY_CERTIFICATE_VERSION: u8 = 1;

/// The parameter set of the certified MLS key: ML-DSA-87.
pub const MLS_KEY_ALGORITHM: SignatureAlgorithm = SignatureAlgorithm::MlDsa87;

/// Length of an encoded ML-DSA-87 verifying key, tag byte included.
const MLS_KEY_LEN: usize = MLS_KEY_ALGORITHM.verifying_key_len();

/// `ws-crypto` tag byte of an ML-DSA-87 verifying key.
const ML_DSA_87_VERIFYING_KEY_TAG: u8 = 0x41;

/// The statement, signed by a device key, that an ML-DSA-87 MLS signing
/// key acts for the account. Section 5.2 of the messaging protocol.
///
/// A verifier that knows the account's root key checks the chain root
/// key, device certificate, device key, MLS key certificate, MLS key.
/// The certificate does not expire. It stops counting when the device
/// key that signed it is revoked.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct MlsKeyCertificate {
    account: AccountId,
    mls_key: VerifyingKey,
    issued_at: UnixTime,
    extensions: Vec<Extension>,
}

/// An MLS key certificate envelope that has not been verified.
pub type SignedMlsKeyCertificate = Signed<MlsKeyCertificate>;

/// An MLS key certificate whose signature and account have been
/// verified.
pub type VerifiedMlsKeyCertificate = Verified<MlsKeyCertificate>;

impl MlsKeyCertificate {
    /// Builds a certificate with no extensions.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `mls_key` is not ML-DSA-87.
    pub fn new(
        account: AccountId,
        mls_key: &VerifyingKey,
        issued_at: UnixTime,
    ) -> Result<Self, Error> {
        if mls_key.algorithm() != MLS_KEY_ALGORITHM {
            return Err(Error::UnsupportedAlgorithm);
        }
        Ok(Self {
            account,
            mls_key: mls_key.clone(),
            issued_at,
            extensions: Vec::new(),
        })
    }

    /// The account the MLS key acts for.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// The certified MLS verifying key.
    pub fn mls_key(&self) -> &VerifyingKey {
        &self.mls_key
    }

    /// When the device key signed the certificate, by the signer's clock.
    pub fn issued_at(&self) -> UnixTime {
        self.issued_at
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

    /// Signs the certificate with a device key.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `device_key` is not ML-DSA-65,
    /// [`Error::OverLimit`] if the payload is too long, and
    /// [`Error::Signing`] if signing fails.
    pub fn sign(&self, device_key: &SigningKey) -> Result<SignedMlsKeyCertificate, Error> {
        envelope::sign(self, device_key)
    }
}

impl Sealed for MlsKeyCertificate {}

impl Codec for MlsKeyCertificate {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(MLS_KEY_CERTIFICATE_VERSION);
        w.bytes(self.account.as_bytes());
        w.bytes(self.mls_key.as_bytes());
        w.u64(self.issued_at.as_secs());
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != MLS_KEY_CERTIFICATE_VERSION {
            return Err(Error::UnknownVersion);
        }
        let account = AccountId::from_bytes(r.array()?);
        let key_bytes = r.bytes(MLS_KEY_LEN)?;
        if key_bytes.first() != Some(&ML_DSA_87_VERIFYING_KEY_TAG) {
            return Err(Error::UnsupportedAlgorithm);
        }
        let mls_key = VerifyingKey::from_bytes(key_bytes).map_err(|_| Error::Malformed)?;
        let issued_at = UnixTime::from_secs(r.u64()?);
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            account,
            mls_key,
            issued_at,
            extensions,
        })
    }
}

impl Structure for MlsKeyCertificate {
    const STRUCTURE_TYPE: StructureType = StructureType::MlsKeyCertificate;
}

impl Signed<MlsKeyCertificate> {
    /// The payload, read without checking the signature or the signer.
    ///
    /// For a member that has to take a leaf whose device key the directory no
    /// longer lists, and that then removes it (messaging section 5.3).
    /// Nothing else may rest on this answer.
    ///
    /// # Errors
    ///
    /// [`Error::WrongStructureType`] and the payload errors of
    /// [`verify`](Self::verify).
    pub fn unverified_contents(&self) -> Result<MlsKeyCertificate, Error> {
        envelope::read_unverified(self)
    }

    /// Verifies all five steps of messaging section 5.2: the envelope
    /// against `device_key`, the payload, the account, the time, and
    /// the device key's standing in the directory.
    ///
    /// # Errors
    ///
    /// In this order: [`Error::WrongStructureType`],
    /// [`Error::UnsupportedAlgorithm`] if `device_key` or the signature
    /// is not ML-DSA-65, [`Error::WrongSigner`], [`Error::BadSignature`],
    /// then the payload errors ([`Error::UnknownVersion`],
    /// [`Error::Malformed`], [`Error::UnsupportedAlgorithm`] for an MLS
    /// key that is not ML-DSA-87, [`Error::OverLimit`],
    /// [`Error::UnknownCriticalExtension`]), then [`Error::WrongAccount`],
    /// [`Error::NotYetValid`], and [`Error::WrongSigner`] if the device
    /// key is revoked.
    pub fn verify(
        &self,
        device_key: &VerifyingKey,
        account: &AccountId,
        status: KeyStatus,
        now: UnixTime,
    ) -> Result<VerifiedMlsKeyCertificate, Error> {
        let certificate = envelope::open(self, device_key)?;
        if certificate.account != *account {
            return Err(Error::WrongAccount);
        }
        check_not_future(certificate.issued_at, now)?;
        match status {
            KeyStatus::Active => {}
            KeyStatus::RevokedAt(_) => return Err(Error::WrongSigner),
        }
        Ok(Verified::new(self.clone(), certificate))
    }
}
