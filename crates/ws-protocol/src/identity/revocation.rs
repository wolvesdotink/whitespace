//! Revoking device keys: by the account root key, or by the device key
//! itself when the device signs out.

use ws_crypto::{SigningKey, VerifyingKey};

use crate::{
    AccountId, Error, KeyId, UnixTime,
    codec::{Reader, Writer},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    ids::check_not_future,
    object::{Extension, normalize_extensions, read_extensions, write_extensions},
};

/// The device revocation payload version this crate reads and writes.
pub const DEVICE_REVOCATION_VERSION: u8 = 1;

/// The sign-out payload version this crate reads and writes.
pub const SIGN_OUT_VERSION: u8 = 1;

/// The statement, signed by an account's root key, that one device key of
/// the account no longer acts for it.
///
/// The root key may revoke any device key of its account. A revocation is
/// permanent: the hub never certifies a revoked key again. It takes effect
/// at the time the hub records receiving it, not at `signed_at`, so a
/// backdated revocation cannot invalidate what the hub received earlier.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct DeviceRevocation {
    account: AccountId,
    device_key: KeyId,
    signed_at: UnixTime,
    extensions: Vec<Extension>,
}

/// A device revocation envelope that has not been verified.
pub type SignedDeviceRevocation = Signed<DeviceRevocation>;

/// A device revocation whose signature and account have been verified.
pub type VerifiedDeviceRevocation = Verified<DeviceRevocation>;

impl DeviceRevocation {
    /// Builds a revocation of `device_key` with no extensions.
    pub fn new(account: AccountId, device_key: KeyId, signed_at: UnixTime) -> Self {
        Self {
            account,
            device_key,
            signed_at,
            extensions: Vec::new(),
        }
    }

    /// Replaces the extensions of the revocation.
    ///
    /// # Errors
    ///
    /// As for [`ObjectEntry::with_extensions`](crate::ObjectEntry::with_extensions).
    pub fn with_extensions(mut self, extensions: Vec<Extension>) -> Result<Self, Error> {
        self.extensions = normalize_extensions(extensions)?;
        Ok(self)
    }

    /// The account the device key belonged to.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// The key id of the revoked device key.
    pub fn device_key(&self) -> KeyId {
        self.device_key
    }

    /// When the root key signed the revocation, by the signer's clock.
    pub fn signed_at(&self) -> UnixTime {
        self.signed_at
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

    /// Signs the revocation with the account root key.
    ///
    /// # Errors
    ///
    /// As for [`DeviceCertificate::sign`](super::DeviceCertificate::sign).
    pub fn sign(&self, root_key: &SigningKey) -> Result<SignedDeviceRevocation, Error> {
        envelope::sign(self, root_key)
    }
}

impl Sealed for DeviceRevocation {}

impl Codec for DeviceRevocation {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(DEVICE_REVOCATION_VERSION);
        w.bytes(self.account.as_bytes());
        w.bytes(self.device_key.as_bytes());
        w.u64(self.signed_at.as_secs());
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != DEVICE_REVOCATION_VERSION {
            return Err(Error::UnknownVersion);
        }
        let account = AccountId::from_bytes(r.array()?);
        let device_key = KeyId::from_bytes(r.array()?);
        let signed_at = UnixTime::from_secs(r.u64()?);
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            account,
            device_key,
            signed_at,
            extensions,
        })
    }
}

impl Structure for DeviceRevocation {
    const STRUCTURE_TYPE: StructureType = StructureType::DeviceRevocation;
}

impl Signed<DeviceRevocation> {
    /// Verifies the envelope against the account root key `root_key`,
    /// parses the revocation and checks that it is for `account` and not
    /// dated in the future.
    ///
    /// The method does not check whose key the revoked key id names, so a
    /// successful call is not enough to act on the revocation. Before the
    /// caller records it, the caller must check that
    /// [`device_key`](DeviceRevocation::device_key) names a device key it
    /// has recorded for `account`, and otherwise refuse the revocation with
    /// [`Error::WrongAccount`] and record nothing. Without that check the
    /// root key of one account could revoke a device of another account, or
    /// block a key id another account is about to certify. See section 9.1
    /// of `docs/protocol/identity.md`.
    ///
    /// # Errors
    ///
    /// As for [`SignedDeviceCertificate::verify`](super::SignedDeviceCertificate),
    /// without the device key check.
    pub fn verify(
        &self,
        root_key: &VerifyingKey,
        account: &AccountId,
        now: UnixTime,
    ) -> Result<VerifiedDeviceRevocation, Error> {
        let revocation = envelope::open(self, root_key)?;
        if revocation.account != *account {
            return Err(Error::WrongAccount);
        }
        check_not_future(revocation.signed_at, now)?;
        Ok(Verified::new(self.clone(), revocation))
    }
}

/// The statement, signed by a device key, that this device key no longer
/// acts for the account: the device signs out.
///
/// A sign-out revokes only the key that signed it. No device key can
/// revoke another device key. Like a [`DeviceRevocation`], it is permanent
/// and takes effect at the time the hub records receiving it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct SignOut {
    account: AccountId,
    signed_at: UnixTime,
    extensions: Vec<Extension>,
}

/// A sign-out envelope that has not been verified.
pub type SignedSignOut = Signed<SignOut>;

/// A sign-out whose signature and account have been verified. The revoked
/// key is the signer, [`Verified::signer`].
pub type VerifiedSignOut = Verified<SignOut>;

impl SignOut {
    /// Builds a sign-out with no extensions.
    pub fn new(account: AccountId, signed_at: UnixTime) -> Self {
        Self {
            account,
            signed_at,
            extensions: Vec::new(),
        }
    }

    /// Replaces the extensions of the sign-out.
    ///
    /// # Errors
    ///
    /// As for [`ObjectEntry::with_extensions`](crate::ObjectEntry::with_extensions).
    pub fn with_extensions(mut self, extensions: Vec<Extension>) -> Result<Self, Error> {
        self.extensions = normalize_extensions(extensions)?;
        Ok(self)
    }

    /// The account the signing device key belonged to.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// When the device signed the sign-out, by its own clock.
    pub fn signed_at(&self) -> UnixTime {
        self.signed_at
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

    /// Signs the sign-out with the device key it revokes.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `device_key` is not ML-DSA-65,
    /// [`Error::OverLimit`] if the payload is too long, and
    /// [`Error::Signing`] if signing fails.
    pub fn sign(&self, device_key: &SigningKey) -> Result<SignedSignOut, Error> {
        envelope::sign(self, device_key)
    }
}

impl Sealed for SignOut {}

impl Codec for SignOut {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(SIGN_OUT_VERSION);
        w.bytes(self.account.as_bytes());
        w.u64(self.signed_at.as_secs());
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != SIGN_OUT_VERSION {
            return Err(Error::UnknownVersion);
        }
        let account = AccountId::from_bytes(r.array()?);
        let signed_at = UnixTime::from_secs(r.u64()?);
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            account,
            signed_at,
            extensions,
        })
    }
}

impl Structure for SignOut {
    const STRUCTURE_TYPE: StructureType = StructureType::SignOut;
}

impl Signed<SignOut> {
    /// Verifies the envelope against `device_key`, the key that signs out,
    /// parses the sign-out and checks that it is for `account` and not
    /// dated in the future.
    ///
    /// The caller must get `device_key` from its record of the device keys
    /// of `account`, by the signer key id.
    ///
    /// # Errors
    ///
    /// In this order: [`Error::WrongStructureType`],
    /// [`Error::UnsupportedAlgorithm`] if `device_key` or the signature is
    /// not ML-DSA-65, [`Error::WrongSigner`], [`Error::BadSignature`], then
    /// the payload errors, then [`Error::WrongAccount`] and
    /// [`Error::NotYetValid`].
    pub fn verify(
        &self,
        device_key: &VerifyingKey,
        account: &AccountId,
        now: UnixTime,
    ) -> Result<VerifiedSignOut, Error> {
        let sign_out = envelope::open(self, device_key)?;
        if sign_out.account != *account {
            return Err(Error::WrongAccount);
        }
        check_not_future(sign_out.signed_at, now)?;
        Ok(Verified::new(self.clone(), sign_out))
    }
}
