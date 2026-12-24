//! Key standing answers: the directory states which device key has a key
//! id, for which account, since when, and whether and since when it is
//! revoked.

use ws_crypto::{SigningKey, VerifyingKey};

use crate::{
    AccountId, Error, KeyId, UnixTime,
    codec::{Reader, Writer, narrow},
    directory::{
        HubKeyRole, HubKeyStanding, HubKeyring, RootKeyPins, RootKeyStep, check_fresh,
        root_key::follow_device,
    },
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    identity::{
        SignedDeviceCertificate, SignedDeviceRevocation, SignedRootKeyChange,
        SignedRootKeyReplacement, SignedSignOut, VerifiedDeviceCertificate,
        VerifiedDeviceRevocation, VerifiedSignOut,
    },
    ids::check_not_future,
    limits::MAX_ENVELOPE_LEN,
    object::{Extension, normalize_extensions, read_extensions, write_extensions},
    post::KeyStatus,
};

/// The key standing payload version this crate reads and writes.
pub const KEY_STANDING_VERSION: u8 = 1;

/// The envelope that revoked a device key, exactly as the hub received
/// it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Revocation {
    /// A device revocation signed by the account's root key, structure
    /// type 17.
    Device(SignedDeviceRevocation),
    /// A sign-out signed by the revoked device key itself, structure type
    /// 18.
    SignOut(SignedSignOut),
    /// A root key change that ended the device key, structure type 20.
    RootKeyChange(SignedRootKeyChange),
    /// A root key replacement that ended the device key, structure type 24.
    RootKeyReplacement(SignedRootKeyReplacement),
}

impl Revocation {
    /// Parses the envelope as the revocation its structure type names. It
    /// does not verify it.
    ///
    /// # Errors
    ///
    /// The errors of [`Signed::from_bytes`], and
    /// [`Error::WrongStructureType`] if it is none of the four.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        // The layout does not depend on the structure type, so parse it
        // once and look at the type afterwards.
        let layout = SignedSignOut::from_bytes(bytes)?;
        match layout.structure_type_code() {
            c if c == StructureType::DeviceRevocation.code() => {
                Ok(Self::Device(SignedDeviceRevocation::from_bytes(bytes)?))
            }
            c if c == StructureType::SignOut.code() => Ok(Self::SignOut(layout)),
            c if c == StructureType::RootKeyChange.code() => {
                Ok(Self::RootKeyChange(SignedRootKeyChange::from_bytes(bytes)?))
            }
            c if c == StructureType::RootKeyReplacement.code() => Ok(Self::RootKeyReplacement(
                SignedRootKeyReplacement::from_bytes(bytes)?,
            )),
            _ => Err(Error::WrongStructureType),
        }
    }

    /// The envelope bytes.
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Device(r) => r.as_bytes(),
            Self::SignOut(s) => s.as_bytes(),
            Self::RootKeyChange(c) => c.as_bytes(),
            Self::RootKeyReplacement(r) => r.as_bytes(),
        }
    }
}

/// A revocation envelope that verified against the account's keys.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum VerifiedRevocation {
    /// A device revocation, verified with the root key that could revoke
    /// the device key.
    Device(VerifiedDeviceRevocation),
    /// A sign-out, verified with the revoked device key.
    SignOut(VerifiedSignOut),
    /// The root key change or replacement of the pinned chain that ended the
    /// device key.
    RootKeyChange(RootKeyStep),
}

/// The directory's answer for one device key. Structure type 49, signed
/// by the hub directory key. Section 7 of the specification.
///
/// It carries the device certificate exactly as the hub recorded it, when
/// the hub recorded it, and, for a revoked key, the revocation, sign-out or
/// root key change exactly as the hub received it with the hub's receipt
/// time R.
/// One answer covers one key: a verifier that needs several keys gets
/// several answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct KeyStanding {
    account: AccountId,
    answered_at: UnixTime,
    certified_at: UnixTime,
    certificate: SignedDeviceCertificate,
    revocation: Option<(UnixTime, Revocation)>,
    extensions: Vec<Extension>,
}

/// A key standing envelope that has not been verified.
pub type SignedKeyStanding = Signed<KeyStanding>;

impl KeyStanding {
    /// Builds an answer with no extensions. `revocation` is the hub's
    /// receipt time R of the revocation and its envelope, or `None` for a
    /// key the hub recorded no revocation of.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] if `certified_at` is after `answered_at`, or R
    /// is before `certified_at` or after `answered_at`.
    pub fn new(
        account: AccountId,
        answered_at: UnixTime,
        certified_at: UnixTime,
        certificate: SignedDeviceCertificate,
        revocation: Option<(UnixTime, Revocation)>,
    ) -> Result<Self, Error> {
        check_times(answered_at, certified_at, revocation.as_ref().map(|r| r.0))?;
        Ok(Self {
            account,
            answered_at,
            certified_at,
            certificate,
            revocation,
            extensions: Vec::new(),
        })
    }

    /// Replaces the extensions of the answer.
    ///
    /// # Errors
    ///
    /// As for [`ObjectEntry::with_extensions`](crate::ObjectEntry::with_extensions).
    pub fn with_extensions(mut self, extensions: Vec<Extension>) -> Result<Self, Error> {
        self.extensions = normalize_extensions(extensions)?;
        Ok(self)
    }

    /// The account the key acts for, by the hub's records.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// When the hub signed the answer, by its clock.
    pub fn answered_at(&self) -> UnixTime {
        self.answered_at
    }

    /// When the hub recorded the certificate, by its clock.
    pub fn certified_at(&self) -> UnixTime {
        self.certified_at
    }

    /// The device certificate envelope, exactly as the hub recorded it.
    pub fn certificate(&self) -> &SignedDeviceCertificate {
        &self.certificate
    }

    /// The hub's receipt time R of the revocation and its envelope, or
    /// `None`.
    pub fn revocation(&self) -> Option<&(UnixTime, Revocation)> {
        self.revocation.as_ref()
    }

    /// The extensions, sorted by type.
    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }

    /// Checks the certificate and the revocation inside the answer as a
    /// verifier with the pins `pins` does at `now`, for a hub that is about
    /// to sign it: a verifier refuses the answer if this fails.
    ///
    /// # Errors
    ///
    /// Those of the steps 6 to 8 of [`SignedKeyStanding::verify`].
    pub fn check_evidence(&self, pins: &RootKeyPins, now: UnixTime) -> Result<(), Error> {
        check_embedded(self, pins, now).map(|_| ())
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

    /// Signs the answer with the hub directory key.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `directory_key` is not
    /// ML-DSA-65, [`Error::OverLimit`] if the payload is too long, and
    /// [`Error::Signing`] if signing fails.
    pub fn sign(&self, directory_key: &SigningKey) -> Result<SignedKeyStanding, Error> {
        envelope::sign(self, directory_key)
    }
}

fn check_times(
    answered_at: UnixTime,
    certified_at: UnixTime,
    revoked_at: Option<UnixTime>,
) -> Result<(), Error> {
    if certified_at > answered_at {
        return Err(Error::Malformed);
    }
    match revoked_at {
        Some(r) if r < certified_at || r > answered_at => Err(Error::Malformed),
        _ => Ok(()),
    }
}

/// Reads an embedded envelope: a `u32` length, 1 to [`MAX_ENVELOPE_LEN`],
/// then the envelope, parsed by section 6.2 of the storage protocol.
fn read_embedded<'a>(r: &mut Reader<'a>) -> Result<&'a [u8], Error> {
    let len = usize::try_from(r.u32()?).map_err(|_| Error::OverLimit)?;
    if len == 0 {
        return Err(Error::Malformed);
    }
    if len > MAX_ENVELOPE_LEN {
        return Err(Error::OverLimit);
    }
    r.bytes(len)
}

fn write_embedded(bytes: &[u8], w: &mut Writer) -> Result<(), Error> {
    w.u32(narrow(bytes.len())?);
    w.bytes(bytes);
    Ok(())
}

impl Sealed for KeyStanding {}

impl Codec for KeyStanding {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(KEY_STANDING_VERSION);
        w.bytes(self.account.as_bytes());
        w.u64(self.answered_at.as_secs());
        w.u64(self.certified_at.as_secs());
        write_embedded(self.certificate.as_bytes(), w)?;
        match &self.revocation {
            None => w.u8(0),
            Some((revoked_at, revocation)) => {
                w.u8(1);
                w.u64(revoked_at.as_secs());
                write_embedded(revocation.as_bytes(), w)?;
            }
        }
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != KEY_STANDING_VERSION {
            return Err(Error::UnknownVersion);
        }
        let account = AccountId::from_bytes(r.array()?);
        let answered_at = UnixTime::from_secs(r.u64()?);
        let certified_at = UnixTime::from_secs(r.u64()?);
        check_times(answered_at, certified_at, None)?;
        let certificate = SignedDeviceCertificate::from_bytes(read_embedded(&mut r)?)?;
        let revocation = match r.u8()? {
            0 => None,
            1 => {
                let revoked_at = UnixTime::from_secs(r.u64()?);
                check_times(answered_at, certified_at, Some(revoked_at))?;
                let revocation = Revocation::from_bytes(read_embedded(&mut r)?)?;
                Some((revoked_at, revocation))
            }
            _ => return Err(Error::Malformed),
        };
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            account,
            answered_at,
            certified_at,
            certificate,
            revocation,
            extensions,
        })
    }
}

impl Structure for KeyStanding {
    const STRUCTURE_TYPE: StructureType = StructureType::KeyStanding;
}

/// A key standing answer whose signature, times, certificate and
/// revocation have been verified. Only [`SignedKeyStanding::verify`]
/// creates one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerifiedKeyStanding {
    standing: Verified<KeyStanding>,
    certificate: VerifiedDeviceCertificate,
    revocation: Option<VerifiedRevocation>,
}

impl VerifiedKeyStanding {
    /// The verified answer.
    pub fn contents(&self) -> &KeyStanding {
        self.standing.contents()
    }

    /// The key id of the hub directory key that signed the answer.
    pub fn signer(&self) -> KeyId {
        self.standing.signer()
    }

    /// The envelope bytes, for storing or forwarding.
    pub fn as_bytes(&self) -> &[u8] {
        self.standing.as_bytes()
    }

    /// The envelope, for verifying it again later.
    pub fn signed(&self) -> &SignedKeyStanding {
        self.standing.signed()
    }

    /// The account the device key acts for.
    pub fn account(&self) -> AccountId {
        self.contents().account
    }

    /// The device key.
    pub fn device_key(&self) -> &VerifyingKey {
        self.certificate.contents().device_key()
    }

    /// The key id of the device key.
    pub fn device_key_id(&self) -> KeyId {
        self.certificate.contents().device_key_id()
    }

    /// When the hub signed the answer.
    pub fn answered_at(&self) -> UnixTime {
        self.contents().answered_at
    }

    /// Whether the hub recorded the key's revocation, and its receipt
    /// time R.
    pub fn status(&self) -> KeyStatus {
        match &self.contents().revocation {
            None => KeyStatus::Active,
            Some((revoked_at, _)) => KeyStatus::RevokedAt(*revoked_at),
        }
    }

    /// The verified device certificate.
    pub fn certificate(&self) -> &VerifiedDeviceCertificate {
        &self.certificate
    }

    /// The verified revocation, sign-out or root key change, or `None`.
    pub fn revocation(&self) -> Option<&VerifiedRevocation> {
        self.revocation.as_ref()
    }
}

impl Signed<KeyStanding> {
    /// Verifies the answer: the envelope with the hub directory key that
    /// `keyring` lists under its signer key id, its times at `now`, the
    /// certificate and the revocation with the chain `pins` holds for its
    /// account. Section 11.3 of the specification.
    ///
    /// # Errors
    ///
    /// In this order:
    ///
    /// 1. [`Error::WrongStructureType`], [`Error::UnsupportedAlgorithm`],
    ///    [`Error::WrongSigner`] if `keyring` holds no usable hub directory
    ///    key with the signer key id or it is another key,
    ///    [`Error::BadSignature`].
    /// 2. The payload errors, including the envelope parse errors of the
    ///    embedded certificate and revocation, and
    ///    [`Error::WrongStructureType`] for a revocation that is none of a
    ///    device revocation, a sign-out and a root key change.
    /// 3. [`Error::WrongSigner`] if the directory key is retired, or the
    ///    answered at lies more than the clock skew before the key's
    ///    earliest issued at.
    /// 4. [`Error::NotYetValid`] if the answered at lies more than the
    ///    clock skew after `now`.
    /// 5. [`Error::Expired`] if `now` is at or after the answered at plus
    ///    the freshness bound plus the clock skew.
    /// 6. [`Error::WrongSigner`] if `pins` holds no root key for the
    ///    account.
    /// 7. The errors of [`SignedDeviceCertificate::verify`] with the root
    ///    key of the pinned chain that signed the certificate, and the
    ///    account; [`Error::WrongSigner`] if none did, if a later change
    ///    does not list the device key, or if one ended it and the answer
    ///    has no revocation. Then [`Error::NotYetValid`] if the
    ///    certificate's issued at lies more than the clock skew after the
    ///    answer's certified at.
    /// 8. For a device revocation, the errors of
    ///    [`SignedDeviceRevocation::verify`] with the root key that was
    ///    current last while the device key acted, then
    ///    [`Error::RevocationMismatch`] if it names another device key;
    ///    for a sign-out, the errors of [`SignedSignOut::verify`] with the
    ///    certified device key; for a root key change,
    ///    [`Error::WrongSigner`] unless it is the one of the pinned chain
    ///    that ended the device key. Then [`Error::NotYetValid`] if the
    ///    revocation's signed at lies more than the clock skew after R.
    pub fn verify(
        &self,
        keyring: &HubKeyring,
        pins: &RootKeyPins,
        now: UnixTime,
    ) -> Result<VerifiedKeyStanding, Error> {
        let signer = keyring.usable(HubKeyRole::Directory, &self.signer_key_id(), now);
        self.verify_with(signer, pins, now)
    }

    /// Section 11.3 at `now`, except that the validity of the signer's
    /// certificates may have ended: the answer passes section 11.3 once
    /// the verifier learns a renewal of them, if it is still fresh then.
    /// Every other check is the same as in [`verify`](Self::verify).
    pub(crate) fn verify_through_gap(
        &self,
        keyring: &HubKeyring,
        pins: &RootKeyPins,
        now: UnixTime,
    ) -> Result<VerifiedKeyStanding, Error> {
        let signer = keyring.certified(HubKeyRole::Directory, &self.signer_key_id(), now);
        self.verify_with(signer, pins, now)
    }

    fn verify_with(
        &self,
        signer: Result<&HubKeyStanding, Error>,
        pins: &RootKeyPins,
        now: UnixTime,
    ) -> Result<VerifiedKeyStanding, Error> {
        let standing: KeyStanding = envelope::open_with(self, signer.map(|s| s.key()))?;
        signer?.check_answered(standing.answered_at)?;
        check_not_future(standing.answered_at, now)?;
        check_fresh(standing.answered_at, now)?;
        let (certificate, revocation) = check_embedded(&standing, pins, now)?;
        Ok(VerifiedKeyStanding {
            standing: Verified::new(self.clone(), standing),
            certificate,
            revocation,
        })
    }
}

/// Steps 6 to 8 of section 11.3: the certificate and the revocation
/// inside an answer, against the chain `pins` holds for its account.
/// They prove on their own that the device key acts for the account and,
/// if there is a revocation, that it was revoked, whatever the hub's
/// signature on the answer.
pub(crate) fn check_embedded(
    standing: &KeyStanding,
    pins: &RootKeyPins,
    now: UnixTime,
) -> Result<(VerifiedDeviceCertificate, Option<VerifiedRevocation>), Error> {
    let account = standing.account;
    let chain = pins.chain(&account).ok_or(Error::WrongSigner)?;
    let signer = standing.certificate.signer_key_id();
    // If the signer is not in the chain, the current root key refuses the
    // certificate, with the error that comes first.
    let (certifier, changes) = chain.since_key(&signer).unwrap_or((chain.root_key(), &[]));
    let certificate = standing.certificate.verify(certifier, &account, now)?;
    let device = certificate.contents().device_key_id();
    let (revoker, ended_by) = follow_device(&device, certifier, changes)?;
    if ended_by.is_some() && standing.revocation.is_none() {
        return Err(Error::WrongSigner);
    }
    check_not_future(certificate.contents().issued_at(), standing.certified_at)?;
    let revocation = match &standing.revocation {
        None => None,
        Some((revoked_at, Revocation::Device(r))) => {
            let verified = r.verify(revoker, &account, now)?;
            if verified.contents().device_key() != device {
                return Err(Error::RevocationMismatch);
            }
            check_not_future(verified.contents().signed_at(), *revoked_at)?;
            Some(VerifiedRevocation::Device(verified))
        }
        Some((revoked_at, Revocation::SignOut(s))) => {
            let verified = s.verify(certificate.contents().device_key(), &account, now)?;
            check_not_future(verified.contents().signed_at(), *revoked_at)?;
            Some(VerifiedRevocation::SignOut(verified))
        }
        Some((
            revoked_at,
            ended @ (Revocation::RootKeyChange(_) | Revocation::RootKeyReplacement(_)),
        )) => {
            let change = ended_by.filter(|change| change.as_bytes() == ended.as_bytes());
            let change = change.ok_or(Error::WrongSigner)?;
            check_not_future(change.fields().signed_at, *revoked_at)?;
            Some(VerifiedRevocation::RootKeyChange(change.clone()))
        }
    };
    Ok((certificate, revocation))
}
