//! The way back by mail for an account whose root key is lost: the consent
//! that the root key signed while its holder still had it, and the statement
//! with which a new root key takes over. Section 23 of
//! `docs/protocol/identity.md`.

use ws_crypto::{ContentHash, SigningKey, VerifyingKey, derive_key};

use crate::{
    AccountId, Error, KeyId, UnixTime,
    codec::{Reader, Writer},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    identity::{
        Audience, DeviceState, ROOT_KEY_ALGORITHM, RootKeyChangeFields,
        root_key_change::{normalized, read_before_acceptance, write_before_acceptance},
    },
    ids::check_not_future,
    limits::MAX_RECOVERY_ADDRESS_LEN,
    object::{Extension, read_extensions, write_extensions},
};

/// The recovery consent payload version this crate reads and writes.
pub const RECOVERY_CONSENT_VERSION: u8 = 1;

/// The context of the hash that ties a consent to an address.
pub const RECOVERY_ADDRESS_CONTEXT: &str = "whitespace/identity/v1/recovery-address";

/// Length of the random salt in the hash of an address.
pub const RECOVERY_SALT_LEN: usize = 32;

/// The hash of `address` in a consent, with a `salt` that is random for each
/// address. `address` is the text exactly as the person sent it: capital
/// letters stay, and no other form takes its place.
///
/// The salt never stands beside the hash where others read it: whoever has
/// both can guess the address.
///
/// # Errors
///
/// [`Error::Malformed`] for an empty address, and [`Error::OverLimit`] for one
/// of more than [`MAX_RECOVERY_ADDRESS_LEN`] bytes.
pub fn recovery_address_hash(
    salt: &[u8; RECOVERY_SALT_LEN],
    address: &str,
) -> Result<ContentHash, Error> {
    if address.is_empty() {
        return Err(Error::Malformed);
    }
    if address.len() > MAX_RECOVERY_ADDRESS_LEN {
        return Err(Error::OverLimit);
    }
    let hash = derive_key(RECOVERY_ADDRESS_CONTEXT, &[salt, address.as_bytes()]);
    ContentHash::from_bytes(hash.export_bytes().as_slice()).map_err(|_| Error::Malformed)
}

/// What an account's mail address is for. A hash comes from
/// [`recovery_address_hash`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryAddress {
    /// The account has no address, or its holder removed it.
    None,
    /// The hub writes to it when something happens to the account, and nobody
    /// gets into the account with it.
    NoticesOnly(ContentHash),
    /// Notices, and somebody who reads its mail may give the account a new
    /// root key.
    WayBack(ContentHash),
}

/// Which mail address an account has, and whether its holder allows that
/// somebody who reads that mail gives the account a new root key. Structure
/// type 28, signed by the account's root key.
///
/// It counts only while that root key is the account's current one, and only
/// the newest does. See section 23.1 of the specification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveryConsent {
    audience: Audience,
    account: AccountId,
    number: u32,
    address: RecoveryAddress,
    signed_at: UnixTime,
    extensions: Vec<Extension>,
}

/// A recovery consent envelope that has not been verified.
pub type SignedRecoveryConsent = Signed<RecoveryConsent>;

/// A recovery consent whose signature, hub, account and time have been
/// verified. It can say no: look at [`RecoveryConsent::address`].
pub type VerifiedRecoveryConsent = Verified<RecoveryConsent>;

impl RecoveryConsent {
    /// Builds the consent, with no extensions. `number` is 1 for the first of a
    /// root key and one more for each later one, whatever they say.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] for number 0.
    pub fn new(
        audience: Audience,
        account: AccountId,
        number: u32,
        address: RecoveryAddress,
        signed_at: UnixTime,
    ) -> Result<Self, Error> {
        if number == 0 {
            return Err(Error::Malformed);
        }
        Ok(Self {
            audience,
            account,
            number,
            address,
            signed_at,
            extensions: Vec::new(),
        })
    }

    /// The hub the consent is for.
    pub fn audience(&self) -> &Audience {
        &self.audience
    }

    /// The account.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// The place among the consents of the same root key, from 1 on.
    pub fn number(&self) -> u32 {
        self.number
    }

    /// Which address the account has, and what it is for.
    pub fn address(&self) -> &RecoveryAddress {
        &self.address
    }

    /// When the root key signed the consent, by the signer's clock.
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

    /// Signs the consent with the account's root key.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `root_key` is not ML-DSA-87, and
    /// [`Error::Signing`] if signing fails.
    pub fn sign(&self, root_key: &SigningKey) -> Result<SignedRecoveryConsent, Error> {
        envelope::sign(self, root_key)
    }
}

impl Sealed for RecoveryConsent {}

impl Codec for RecoveryConsent {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(RECOVERY_CONSENT_VERSION);
        w.bytes(self.audience.as_bytes());
        w.bytes(self.account.as_bytes());
        w.u32(self.number);
        match &self.address {
            RecoveryAddress::None => w.u8(1),
            RecoveryAddress::NoticesOnly(hash) => {
                w.u8(2);
                w.bytes(hash.as_bytes());
            }
            RecoveryAddress::WayBack(hash) => {
                w.u8(3);
                w.bytes(hash.as_bytes());
            }
        }
        w.u64(self.signed_at.as_secs());
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != RECOVERY_CONSENT_VERSION {
            return Err(Error::UnknownVersion);
        }
        let audience = Audience::from_bytes(r.array()?);
        let account = AccountId::from_bytes(r.array()?);
        let number = r.u32()?;
        let address = match r.u8()? {
            1 => RecoveryAddress::None,
            2 => RecoveryAddress::NoticesOnly(read_hash(&mut r)?),
            3 => RecoveryAddress::WayBack(read_hash(&mut r)?),
            _ => return Err(Error::Malformed),
        };
        let signed_at = UnixTime::from_secs(r.u64()?);
        let consent = Self::new(audience, account, number, address, signed_at)?;
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            extensions,
            ..consent
        })
    }
}

fn read_hash(r: &mut Reader<'_>) -> Result<ContentHash, Error> {
    let bytes: [u8; 32] = r.array()?;
    ContentHash::from_bytes(&bytes).map_err(|_| Error::Malformed)
}

impl Structure for RecoveryConsent {
    const STRUCTURE_TYPE: StructureType = StructureType::RecoveryConsent;
}

impl Signed<RecoveryConsent> {
    /// Verifies the consent against `root_key`, a root key of `account`, at
    /// the hub `audience`. `held` is the last consent of the account that the
    /// verifier has seen: an older one of the same root key never takes its
    /// place, and one of an earlier root key does not count. With `None` this
    /// cannot tell an old consent from the newest, so pass it only if the
    /// verifier holds none.
    ///
    /// # Errors
    ///
    /// The envelope errors, the payload errors, then
    /// [`Error::WrongAudience`], [`Error::WrongAccount`],
    /// [`Error::NotYetValid`], and [`Error::BrokenChain`] for a number below
    /// the held one's, or for the same number with other contents.
    pub fn verify(
        &self,
        root_key: &VerifyingKey,
        account: &AccountId,
        audience: &Audience,
        held: Option<&VerifiedRecoveryConsent>,
        now: UnixTime,
    ) -> Result<VerifiedRecoveryConsent, Error> {
        let consent = envelope::open(self, root_key)?;
        if consent.audience != *audience {
            return Err(Error::WrongAudience);
        }
        if consent.account != *account {
            return Err(Error::WrongAccount);
        }
        check_not_future(consent.signed_at, now)?;
        let held = held.filter(|held| held.signer() == self.signer_key_id());
        if held.map(Verified::contents).is_some_and(|held| {
            consent.number < held.number || (consent.number == held.number && consent != *held)
        }) {
            return Err(Error::BrokenChain);
        }
        Ok(Verified::new(self.clone(), consent))
    }
}

/// The statement of a person who lost their root key and allowed the way back:
/// a new root key takes over the account, and no device key goes on. Structure
/// type 29, signed by the new root key, with the consent of the old one inside.
///
/// It shows that the holder of the old root key allowed the way back, and
/// nothing about who took it. So a verifier never takes one in silence: see
/// section 8.8 of `docs/protocol/directory.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootKeyRecovery {
    /// Devices sorted by key id, extensions by type.
    fields: RootKeyChangeFields,
    old_root_key: VerifyingKey,
    new_root_key: VerifyingKey,
    consent: SignedRecoveryConsent,
}

/// A root key recovery envelope that has not been verified.
pub type SignedRootKeyRecovery = Signed<RootKeyRecovery>;

/// A root key recovery whose signature, account, hub, time and consent have
/// been verified.
pub type VerifiedRootKeyRecovery = Verified<RootKeyRecovery>;

/// No device key goes on: whoever takes the way back lost them all. There is
/// always one, revoked or not.
fn all_ended(devices: &[(KeyId, DeviceState)]) -> bool {
    !devices.is_empty() && devices.iter().all(|d| d.1 == DeviceState::Ended)
}

impl RootKeyRecovery {
    /// Signs with `new_root_key` that it takes the place of `old_root_key`,
    /// whose holder signed `consent`.
    ///
    /// # Errors
    ///
    /// Those of [`RootKeyChange::sign`](super::RootKeyChange::sign), but
    /// [`Error::Malformed`] if a device goes on or none is listed. The caller
    /// has verified the
    /// consent: one that does not fit is found by
    /// [`verify`](Signed::<RootKeyRecovery>::verify).
    pub fn sign(
        fields: RootKeyChangeFields,
        old_root_key: &VerifyingKey,
        consent: SignedRecoveryConsent,
        new_root_key: &SigningKey,
    ) -> Result<SignedRootKeyRecovery, Error> {
        if old_root_key.algorithm() != ROOT_KEY_ALGORITHM {
            return Err(Error::UnsupportedAlgorithm);
        }
        let new = new_root_key.verifying_key();
        let recovery = Self {
            fields: normalized(fields, old_root_key, new, all_ended)?,
            old_root_key: old_root_key.clone(),
            new_root_key: new.clone(),
            consent,
        };
        envelope::sign(&recovery, new_root_key)
    }

    /// As [`RootKeyChange::fields`](super::RootKeyChange::fields).
    pub fn fields(&self) -> &RootKeyChangeFields {
        &self.fields
    }

    /// The root key that was lost.
    pub fn old_root_key(&self) -> &VerifyingKey {
        &self.old_root_key
    }

    /// The root key that takes over, the signer.
    pub fn new_root_key(&self) -> &VerifyingKey {
        &self.new_root_key
    }

    /// The consent of the old root key, as received.
    pub fn consent(&self) -> &SignedRecoveryConsent {
        &self.consent
    }
}

impl Sealed for RootKeyRecovery {}

impl Codec for RootKeyRecovery {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        write_before_acceptance(&self.fields, &self.old_root_key, &self.new_root_key, w)?;
        w.embedded(self.consent.as_bytes())?;
        write_extensions(&self.fields.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        let (mut fields, old_root_key, new_root_key) = read_before_acceptance(&mut r, all_ended)?;
        let consent = SignedRecoveryConsent::from_bytes(r.embedded()?)?;
        fields.extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            fields,
            old_root_key,
            new_root_key,
            consent,
        })
    }
}

impl Structure for RootKeyRecovery {
    const STRUCTURE_TYPE: StructureType = StructureType::RootKeyRecovery;
}

impl Signed<RootKeyRecovery> {
    /// Verifies the envelope with the new root key it names itself, and
    /// checks, in this order, that it is for `account`, that it names
    /// `audience`, that it is not dated in the future, and that the old root
    /// key it names allowed the way back.
    ///
    /// Whether that key was the account's, whether the consent was its last,
    /// and whether 14 days passed, only the hub's records say.
    ///
    /// # Errors
    ///
    /// The envelope and payload errors as for
    /// [`SignedDeviceCertificate::verify`](super::SignedDeviceCertificate),
    /// then [`Error::WrongAccount`], [`Error::WrongAudience`],
    /// [`Error::NotYetValid`], those of the consent's
    /// [`verify`](Signed::<RecoveryConsent>::verify) with the old root key,
    /// and [`Error::Malformed`] for a consent without the way back.
    pub fn verify(
        &self,
        account: &AccountId,
        audience: &Audience,
        now: UnixTime,
    ) -> Result<VerifiedRootKeyRecovery, Error> {
        let named = envelope::read_unverified(self)?.new_root_key;
        let recovery = envelope::open(self, &named)?;
        if recovery.fields.account != *account {
            return Err(Error::WrongAccount);
        }
        if recovery.fields.audience != *audience {
            return Err(Error::WrongAudience);
        }
        check_not_future(recovery.fields.signed_at, now)?;
        let old = &recovery.old_root_key;
        let consent = recovery.consent.verify(old, account, audience, None, now)?;
        match consent.contents().address {
            RecoveryAddress::WayBack(_) => {}
            RecoveryAddress::None | RecoveryAddress::NoticesOnly(_) => {
                return Err(Error::Malformed);
            }
        }
        Ok(Verified::new(self.clone(), recovery))
    }
}
