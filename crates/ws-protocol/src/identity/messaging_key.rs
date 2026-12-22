//! MLS key certificates: a device key certifies an ML-DSA-87 MLS signing
//! key for the account.

use ws_crypto::{SignatureAlgorithm, SigningKey, VerifyingKey};

use crate::{
    AccountId, Error, KeyId, UnixTime,
    codec::{Reader, Writer},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    ids::check_not_future,
    object::{Extension, normalize_extensions, read_extensions, write_extensions},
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

/// The parameter set of the signer (a device key): ML-DSA-65.
const SIGNER_ALGORITHM: SignatureAlgorithm = SignatureAlgorithm::MlDsa65;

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
    /// `mls_key_bytes` is the encoded ML-DSA-87 verifying key: tag byte
    /// `0x41` followed by the 2592-byte FIPS 204 public key (2593 bytes
    /// total). This crate does not sign with the MLS key.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if the bytes do not start with
    /// `0x41` or are not a well-formed ML-DSA-87 verifying key.
    pub fn new(
        account: AccountId,
        mls_key_bytes: &[u8],
        issued_at: UnixTime,
    ) -> Result<Self, Error> {
        let mls_key = check_mls_key(mls_key_bytes)?;
        Ok(Self {
            account,
            mls_key,
            issued_at,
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

    /// The account the MLS key acts for.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// The certified MLS verifying key.
    pub fn mls_key(&self) -> &VerifyingKey {
        &self.mls_key
    }

    /// The key id of the certified MLS key.
    pub fn mls_key_id(&self) -> KeyId {
        KeyId::of(&self.mls_key)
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

/// Checks that `bytes` is a well-formed ML-DSA-87 verifying key.
fn check_mls_key(bytes: &[u8]) -> Result<VerifyingKey, Error> {
    if bytes.first() != Some(&ML_DSA_87_VERIFYING_KEY_TAG) {
        return Err(Error::UnsupportedAlgorithm);
    }
    let key = VerifyingKey::from_bytes(bytes).map_err(|_| Error::UnsupportedAlgorithm)?;
    if key.algorithm() != MLS_KEY_ALGORITHM {
        return Err(Error::UnsupportedAlgorithm);
    }
    Ok(key)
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
    /// Verifies the envelope against the device key `device_key`,
    /// parses the certificate and checks that it certifies an MLS key
    /// for `account` and is not dated in the future.
    ///
    /// Steps 1 to 4 of messaging section 5.2. The caller must still
    /// check that the device key is not revoked (step 5): pass the
    /// device key's [`KeyStatus`] from the directory and check it with
    /// [`VerifiedMlsKeyCertificate::check_device_key_status`].
    ///
    /// # Errors
    ///
    /// In this order: [`Error::WrongStructureType`],
    /// [`Error::UnsupportedAlgorithm`] if `device_key` or the signature
    /// is not ML-DSA-65, [`Error::WrongSigner`], [`Error::BadSignature`],
    /// then the payload errors ([`Error::UnknownVersion`],
    /// [`Error::Malformed`], [`Error::UnsupportedAlgorithm`] for an MLS
    /// key that is not ML-DSA-87, [`Error::OverLimit`],
    /// [`Error::UnknownCriticalExtension`]), then [`Error::WrongAccount`]
    /// and [`Error::NotYetValid`].
    pub fn verify(
        &self,
        device_key: &VerifyingKey,
        account: &AccountId,
        now: UnixTime,
    ) -> Result<VerifiedMlsKeyCertificate, Error> {
        if device_key.algorithm() != SIGNER_ALGORITHM {
            return Err(Error::UnsupportedAlgorithm);
        }
        let certificate = envelope::open(self, device_key)?;
        if certificate.account != *account {
            return Err(Error::WrongAccount);
        }
        check_not_future(certificate.issued_at, now)?;
        Ok(Verified::new(self.clone(), certificate))
    }
}

impl VerifiedMlsKeyCertificate {
    /// Step 5 of messaging section 5.2: the device key that signed this
    /// certificate must not be revoked.
    ///
    /// # Errors
    ///
    /// [`Error::WrongSigner`] if `status` is
    /// [`KeyStatus::RevokedAt`].
    pub fn check_device_key_status(&self, status: KeyStatus) -> Result<(), Error> {
        match status {
            KeyStatus::Active => Ok(()),
            KeyStatus::RevokedAt(_) => Err(Error::WrongSigner),
        }
    }
}
