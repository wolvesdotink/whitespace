//! Device certificates: an account root key states that a device key acts
//! for the account.

use ws_crypto::{SignatureAlgorithm, SigningKey, VerifyingKey};

use crate::{
    AccountId, Error, KeyId, UnixTime,
    codec::{Reader, Writer},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    ids::check_not_future,
    object::{Extension, normalize_extensions, read_extensions, write_extensions},
};

/// The device certificate payload version this crate reads and writes.
pub const DEVICE_CERTIFICATE_VERSION: u8 = 1;

/// The parameter set of every device key: ML-DSA-65.
pub const DEVICE_KEY_ALGORITHM: SignatureAlgorithm = SignatureAlgorithm::MlDsa65;

/// The parameter set of every account root key: ML-DSA-87.
pub const ROOT_KEY_ALGORITHM: SignatureAlgorithm = SignatureAlgorithm::MlDsa87;

/// Length of an encoded ML-DSA-65 verifying key, tag byte included.
const DEVICE_KEY_LEN: usize = DEVICE_KEY_ALGORITHM.verifying_key_len();

/// `ws-crypto` tag byte of an ML-DSA-65 verifying key.
const ML_DSA_65_VERIFYING_KEY_TAG: u8 = 0x31;

/// The statement, signed by an account's root key, that a device key acts
/// for that account.
///
/// A verifier that knows the account's root key checks the chain root key,
/// certificate, device key with [`SignedDeviceCertificate::verify`] alone.
/// The certificate does not expire. It stops counting when the device key is
/// revoked, by a [`DeviceRevocation`](super::DeviceRevocation) or a
/// [`SignOut`](super::SignOut).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DeviceCertificate {
    account: AccountId,
    device_key: VerifyingKey,
    issued_at: UnixTime,
    extensions: Vec<Extension>,
}

/// A device certificate envelope that has not been verified.
pub type SignedDeviceCertificate = Signed<DeviceCertificate>;

/// A device certificate whose signature and account have been verified.
pub type VerifiedDeviceCertificate = Verified<DeviceCertificate>;

impl DeviceCertificate {
    /// Builds a certificate with no extensions.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `device_key` is not ML-DSA-65.
    pub fn new(
        account: AccountId,
        device_key: &VerifyingKey,
        issued_at: UnixTime,
    ) -> Result<Self, Error> {
        if device_key.algorithm() != DEVICE_KEY_ALGORITHM {
            return Err(Error::UnsupportedAlgorithm);
        }
        Ok(Self {
            account,
            device_key: device_key.clone(),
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

    /// The account the device key acts for.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// The certified device key.
    pub fn device_key(&self) -> &VerifyingKey {
        &self.device_key
    }

    /// The key id of the certified device key.
    pub fn device_key_id(&self) -> KeyId {
        KeyId::of(&self.device_key)
    }

    /// When the root key signed the certificate, by the signer's clock.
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

    /// Signs the certificate with the account root key.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `root_key` is not ML-DSA-87,
    /// [`Error::OverLimit`] if the payload is too long, and
    /// [`Error::Signing`] if signing fails.
    pub fn sign(&self, root_key: &SigningKey) -> Result<SignedDeviceCertificate, Error> {
        envelope::sign(self, root_key)
    }
}

impl Sealed for DeviceCertificate {}

impl Codec for DeviceCertificate {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(DEVICE_CERTIFICATE_VERSION);
        w.bytes(self.account.as_bytes());
        w.bytes(self.device_key.as_bytes());
        w.u64(self.issued_at.as_secs());
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != DEVICE_CERTIFICATE_VERSION {
            return Err(Error::UnknownVersion);
        }
        let account = AccountId::from_bytes(r.array()?);
        let key_bytes = r.bytes(DEVICE_KEY_LEN)?;
        if key_bytes.first() != Some(&ML_DSA_65_VERIFYING_KEY_TAG) {
            return Err(Error::UnsupportedAlgorithm);
        }
        // Every byte string of this length after the tag is an ML-DSA-65
        // key, so this cannot fail.
        let device_key = VerifyingKey::from_bytes(key_bytes).map_err(|_| Error::Malformed)?;
        let issued_at = UnixTime::from_secs(r.u64()?);
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            account,
            device_key,
            issued_at,
            extensions,
        })
    }
}

impl Structure for DeviceCertificate {
    const STRUCTURE_TYPE: StructureType = StructureType::DeviceCertificate;
}

impl Signed<DeviceCertificate> {
    /// Verifies the envelope against the account root key `root_key`,
    /// parses the certificate and checks that it certifies a key for
    /// `account` and is not dated in the future.
    ///
    /// The caller must get `root_key` from a source it trusts for
    /// `account`: its own pinned copy, or the key directory under the rules
    /// of the specification. This method does not check revocation: the
    /// caller must also check that the device key has not been revoked.
    ///
    /// # Errors
    ///
    /// In this order: [`Error::WrongStructureType`],
    /// [`Error::UnsupportedAlgorithm`] if `root_key` or the signature is not
    /// ML-DSA-87, [`Error::WrongSigner`], [`Error::BadSignature`], then the
    /// payload errors ([`Error::UnknownVersion`], [`Error::Malformed`],
    /// [`Error::UnsupportedAlgorithm`] for a device key that is not
    /// ML-DSA-65, [`Error::OverLimit`], [`Error::UnknownCriticalExtension`]),
    /// then [`Error::WrongAccount`] and [`Error::NotYetValid`].
    pub fn verify(
        &self,
        root_key: &VerifyingKey,
        account: &AccountId,
        now: UnixTime,
    ) -> Result<VerifiedDeviceCertificate, Error> {
        let certificate = envelope::open(self, root_key)?;
        if certificate.account != *account {
            return Err(Error::WrongAccount);
        }
        check_not_future(certificate.issued_at, now)?;
        Ok(Verified::new(self.clone(), certificate))
    }
}
