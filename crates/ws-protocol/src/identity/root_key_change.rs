//! Changing an account's root key: the old and the new root key state
//! together that the new one takes over, and which devices go on. An
//! organisation that lost the old one states it with the new one alone.

use ws_crypto::{ContentHash, Signature, SigningContext, SigningKey, VerifyingKey};

use crate::{
    AccountId, Error, KeyId, UnixTime,
    codec::{Reader, Writer, narrow},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    identity::{Audience, ROOT_KEY_ALGORITHM},
    ids::check_not_future,
    limits::MAX_ROOT_KEY_CHANGE_DEVICES,
    object::{Extension, normalize_extensions, read_extensions, write_extensions},
};

/// The root key change payload version this crate reads and writes.
pub const ROOT_KEY_CHANGE_VERSION: u8 = 1;

/// The signing context of the acceptance, the new root key's signature
/// inside a root key change. It belongs to no structure type.
pub const ROOT_KEY_ACCEPTANCE_CONTEXT: SigningContext =
    SigningContext::new(b"whitespace/identity/v1/root-key-acceptance");

/// `ws-crypto` tag byte of an ML-DSA-87 verifying key.
const ML_DSA_87_VERIFYING_KEY_TAG: u8 = 0x41;
/// `ws-crypto` tag byte of an ML-DSA-87 signature.
const ML_DSA_87_SIGNATURE_TAG: u8 = 0x42;

/// What a root key change says about a device key it lists.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DeviceState {
    /// The device key goes on under the new root key, with the certificate
    /// it has. Code 1.
    GoesOn,
    /// The device key ends with the change. What it signed before stays
    /// valid. Code 2.
    Ended,
}

/// What a root key change states, apart from the two root keys and their
/// signatures.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootKeyChangeFields {
    /// The account whose root key changes.
    pub account: AccountId,
    /// The hub that shall record the change: the key id of its hub root
    /// key.
    pub audience: Audience,
    /// The BLAKE3 hash of the whole envelope of the account's change
    /// before this one, or `None` for its first.
    pub previous_change: Option<ContentHash>,
    /// When the old root key signs, by the signer's clock.
    pub signed_at: UnixTime,
    /// The listed device keys by key id, at least one of which goes on. A
    /// device key that is not listed ends too, and nothing it signed
    /// verifies any more.
    pub devices: Vec<(KeyId, DeviceState)>,
    /// The extensions.
    pub extensions: Vec<Extension>,
}

/// The statement, signed by an account's old and new root key, that the
/// new one takes over the account, and which device keys go on.
///
/// The old root key signs the envelope. The new one signs the acceptance
/// inside it, over everything else in the payload, so that it vouches for
/// the listed devices and for the changes before. See section 9.6 of
/// `docs/protocol/identity.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootKeyChange {
    /// Devices sorted by key id, extensions by type.
    fields: RootKeyChangeFields,
    old_root_key: VerifyingKey,
    new_root_key: VerifyingKey,
    acceptance: Signature,
}

/// A root key change envelope that has not been verified.
pub type SignedRootKeyChange = Signed<RootKeyChange>;

/// A root key change whose two signatures, account, audience and time have
/// been verified.
pub type VerifiedRootKeyChange = Verified<RootKeyChange>;

impl RootKeyChange {
    /// Signs the change from `old_root_key` to `new_root_key` with both.
    ///
    /// # Errors
    ///
    /// - [`Error::UnsupportedAlgorithm`] if a key is not ML-DSA-87.
    /// - [`Error::Malformed`] if the two keys are the same, a device key or
    ///   an extension type is listed twice, no device goes on, or the
    ///   previous change is 32 zero bytes, which stand for none.
    /// - [`Error::OverLimit`] for more than
    ///   [`MAX_ROOT_KEY_CHANGE_DEVICES`] devices or too many extensions.
    /// - [`Error::Signing`] if signing fails.
    pub fn sign(
        fields: RootKeyChangeFields,
        old_root_key: &SigningKey,
        new_root_key: &SigningKey,
    ) -> Result<SignedRootKeyChange, Error> {
        let keys = [old_root_key, new_root_key];
        if keys.iter().any(|k| k.algorithm() != ROOT_KEY_ALGORITHM) {
            return Err(Error::UnsupportedAlgorithm);
        }
        let (old, new) = (old_root_key.verifying_key(), new_root_key.verifying_key());
        let fields = normalized(fields, old, new, one_goes_on)?;
        let accepted = accepted_bytes(&fields, old, new)?;
        let acceptance = new_root_key
            .sign(&ROOT_KEY_ACCEPTANCE_CONTEXT, &accepted)
            .map_err(|_| Error::Signing)?;
        let change = Self {
            fields,
            old_root_key: old.clone(),
            new_root_key: new.clone(),
            acceptance,
        };
        envelope::sign(&change, old_root_key)
    }

    /// The account, the hub, the change before, the time, the devices
    /// sorted by key id, and the extensions sorted by type.
    pub fn fields(&self) -> &RootKeyChangeFields {
        &self.fields
    }

    /// The root key that this change replaces.
    pub fn old_root_key(&self) -> &VerifyingKey {
        &self.old_root_key
    }

    /// The root key that takes over.
    pub fn new_root_key(&self) -> &VerifyingKey {
        &self.new_root_key
    }

    /// The payload bytes, as they appear inside the envelope.
    ///
    /// # Errors
    ///
    /// [`Error::OverLimit`] if the payload is longer than
    /// [`MAX_PAYLOAD_LEN`](crate::limits::MAX_PAYLOAD_LEN).
    pub fn to_payload_bytes(&self) -> Result<Vec<u8>, Error> {
        envelope::payload_bytes(self)
    }
}

/// `fields` in the order the payload has, for a signature about `old` and
/// `new`. `states` tells whether the devices may have the states that they
/// have. The errors are those of [`RootKeyChange::sign`].
pub(super) fn normalized(
    mut fields: RootKeyChangeFields,
    old: &VerifyingKey,
    new: &VerifyingKey,
    states: States,
) -> Result<RootKeyChangeFields, Error> {
    let zeros = |hash: &ContentHash| *hash.as_bytes() == [0; 32];
    if old == new || fields.previous_change.as_ref().is_some_and(zeros) {
        return Err(Error::Malformed);
    }
    if fields.devices.len() > MAX_ROOT_KEY_CHANGE_DEVICES {
        return Err(Error::OverLimit);
    }
    fields.devices.sort_by_key(|(key_id, _)| *key_id);
    check_devices(&fields.devices, states)?;
    fields.extensions = normalize_extensions(fields.extensions)?;
    Ok(fields)
}

/// Whether the devices that a statement lists may have the states they have.
pub(super) type States = fn(&[(KeyId, DeviceState)]) -> bool;

/// Of a change and a replacement: somebody has to be able to use the account.
fn one_goes_on(devices: &[(KeyId, DeviceState)]) -> bool {
    devices.iter().any(|d| d.1 == DeviceState::GoesOn)
}

/// Checks that the key ids of `devices` strictly ascend, and their states.
fn check_devices(devices: &[(KeyId, DeviceState)], states: States) -> Result<(), Error> {
    let ascending = devices.array_windows().all(|[a, b]| a.0 < b.0);
    if ascending && states(devices) {
        Ok(())
    } else {
        Err(Error::Malformed)
    }
}

/// Writes the payload up to the acceptance.
pub(super) fn write_before_acceptance(
    fields: &RootKeyChangeFields,
    old: &VerifyingKey,
    new: &VerifyingKey,
    w: &mut Writer,
) -> Result<(), Error> {
    w.u8(ROOT_KEY_CHANGE_VERSION);
    w.bytes(fields.audience.as_bytes());
    w.bytes(fields.account.as_bytes());
    w.bytes(old.as_bytes());
    w.bytes(new.as_bytes());
    match &fields.previous_change {
        Some(hash) => w.bytes(hash.as_bytes()),
        None => w.bytes(&[0; 32]),
    }
    w.u64(fields.signed_at.as_secs());
    w.u16(narrow(fields.devices.len())?);
    for (key_id, state) in &fields.devices {
        w.bytes(key_id.as_bytes());
        w.u8(match state {
            DeviceState::GoesOn => 1,
            DeviceState::Ended => 2,
        });
    }
    Ok(())
}

/// What the acceptance signs: the payload without the acceptance. The
/// payload has one encoding, so for a parsed change these are the bytes
/// that were received.
fn accepted_bytes(
    fields: &RootKeyChangeFields,
    old: &VerifyingKey,
    new: &VerifyingKey,
) -> Result<Vec<u8>, Error> {
    let mut w = Writer::new();
    write_before_acceptance(fields, old, new, &mut w)?;
    write_extensions(&fields.extensions, &mut w)?;
    Ok(w.into_vec())
}

/// Reads `len` bytes, the first of which is the `ws-crypto` tag `tag`.
pub(super) fn read_tagged<'a>(r: &mut Reader<'a>, len: usize, tag: u8) -> Result<&'a [u8], Error> {
    let bytes = r.bytes(len)?;
    if bytes.first() == Some(&tag) {
        Ok(bytes)
    } else {
        Err(Error::UnsupportedAlgorithm)
    }
}

pub(super) fn read_root_key(r: &mut Reader<'_>) -> Result<VerifyingKey, Error> {
    let len = ROOT_KEY_ALGORITHM.verifying_key_len();
    let bytes = read_tagged(r, len, ML_DSA_87_VERIFYING_KEY_TAG)?;
    VerifyingKey::from_bytes(bytes).map_err(|_| Error::Malformed)
}

/// Reads what [`write_before_acceptance`] writes, without extensions yet.
pub(super) fn read_before_acceptance(
    r: &mut Reader<'_>,
    states: States,
) -> Result<(RootKeyChangeFields, VerifyingKey, VerifyingKey), Error> {
    if r.u8()? != ROOT_KEY_CHANGE_VERSION {
        return Err(Error::UnknownVersion);
    }
    let audience = Audience::from_bytes(r.array()?);
    let account = AccountId::from_bytes(r.array()?);
    let old_root_key = read_root_key(r)?;
    let new_root_key = read_root_key(r)?;
    if old_root_key == new_root_key {
        return Err(Error::Malformed);
    }
    let previous: [u8; 32] = r.array()?;
    let previous_change = if previous == [0; 32] {
        None
    } else {
        Some(ContentHash::from_bytes(&previous).map_err(|_| Error::Malformed)?)
    };
    let signed_at = UnixTime::from_secs(r.u64()?);
    let count = usize::from(r.u16()?);
    if count > MAX_ROOT_KEY_CHANGE_DEVICES {
        return Err(Error::OverLimit);
    }
    let mut devices = Vec::with_capacity(count);
    for _ in 0..count {
        let key_id = KeyId::from_bytes(r.array()?);
        let state = match r.u8()? {
            1 => DeviceState::GoesOn,
            2 => DeviceState::Ended,
            _ => return Err(Error::Malformed),
        };
        devices.push((key_id, state));
    }
    check_devices(&devices, states)?;
    let fields = RootKeyChangeFields {
        account,
        audience,
        previous_change,
        signed_at,
        devices,
        extensions: Vec::new(),
    };
    Ok((fields, old_root_key, new_root_key))
}

impl Sealed for RootKeyChange {}

impl Codec for RootKeyChange {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        write_before_acceptance(&self.fields, &self.old_root_key, &self.new_root_key, w)?;
        w.bytes(self.acceptance.as_bytes());
        write_extensions(&self.fields.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        let (mut fields, old_root_key, new_root_key) = read_before_acceptance(&mut r, one_goes_on)?;
        let signature_len = ROOT_KEY_ALGORITHM.signature_len();
        let acceptance = read_tagged(&mut r, signature_len, ML_DSA_87_SIGNATURE_TAG)?;
        let acceptance = Signature::from_bytes(acceptance).map_err(|_| Error::Malformed)?;
        fields.extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            fields,
            old_root_key,
            new_root_key,
            acceptance,
        })
    }
}

impl Structure for RootKeyChange {
    const STRUCTURE_TYPE: StructureType = StructureType::RootKeyChange;
}

impl Signed<RootKeyChange> {
    /// Verifies the envelope against `old_root_key`, the root key the
    /// caller expects to be replaced, parses the change and checks, in this
    /// order, that it replaces that key, that it is for `account`, that it
    /// names `audience`, that it is not dated in the future, and that the
    /// new root key accepted it.
    ///
    /// This does not check that the change follows the account's earlier
    /// ones, nor that its devices are the account's: that needs the hub's
    /// records or the pinned chain.
    ///
    /// # Errors
    ///
    /// The envelope and payload errors as for
    /// [`SignedDeviceCertificate::verify`](super::SignedDeviceCertificate),
    /// then [`Error::WrongSigner`], [`Error::WrongAccount`],
    /// [`Error::WrongAudience`], [`Error::NotYetValid`], and
    /// [`Error::BadSignature`] for the acceptance.
    pub fn verify(
        &self,
        old_root_key: &VerifyingKey,
        account: &AccountId,
        audience: &Audience,
        now: UnixTime,
    ) -> Result<VerifiedRootKeyChange, Error> {
        let change = envelope::open(self, old_root_key)?;
        if change.old_root_key != *old_root_key {
            return Err(Error::WrongSigner);
        }
        if change.fields.account != *account {
            return Err(Error::WrongAccount);
        }
        if change.fields.audience != *audience {
            return Err(Error::WrongAudience);
        }
        check_not_future(change.fields.signed_at, now)?;
        let accepted = accepted_bytes(&change.fields, &change.old_root_key, &change.new_root_key)?;
        change
            .new_root_key
            .verify(&ROOT_KEY_ACCEPTANCE_CONTEXT, &accepted, &change.acceptance)
            .map_err(|_| Error::BadSignature)?;
        Ok(Verified::new(self.clone(), change))
    }
}

/// The statement of an organisation that lost its root key: a new one, which
/// signs this alone, takes over the account, and which voice keys go on.
///
/// It shows that whoever made it holds the new root key, and nothing about the
/// old one. So a verifier never takes it by itself: see section 20.6 of
/// `docs/protocol/identity.md`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootKeyReplacement {
    /// Devices sorted by key id, extensions by type.
    fields: RootKeyChangeFields,
    old_root_key: VerifyingKey,
    new_root_key: VerifyingKey,
}

/// A root key replacement envelope that has not been verified.
pub type SignedRootKeyReplacement = Signed<RootKeyReplacement>;

/// A root key replacement whose signature, account, audience and time have
/// been verified.
pub type VerifiedRootKeyReplacement = Verified<RootKeyReplacement>;

impl RootKeyReplacement {
    /// Signs with `new_root_key` that it takes the place of `old_root_key`.
    ///
    /// # Errors
    ///
    /// Those of [`RootKeyChange::sign`].
    pub fn sign(
        fields: RootKeyChangeFields,
        old_root_key: &VerifyingKey,
        new_root_key: &SigningKey,
    ) -> Result<SignedRootKeyReplacement, Error> {
        if old_root_key.algorithm() != ROOT_KEY_ALGORITHM {
            return Err(Error::UnsupportedAlgorithm);
        }
        let new = new_root_key.verifying_key();
        let replacement = Self {
            fields: normalized(fields, old_root_key, new, one_goes_on)?,
            old_root_key: old_root_key.clone(),
            new_root_key: new.clone(),
        };
        envelope::sign(&replacement, new_root_key)
    }

    /// As [`RootKeyChange::fields`].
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
}

impl Sealed for RootKeyReplacement {}

impl Codec for RootKeyReplacement {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        write_before_acceptance(&self.fields, &self.old_root_key, &self.new_root_key, w)?;
        write_extensions(&self.fields.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        let (mut fields, old_root_key, new_root_key) = read_before_acceptance(&mut r, one_goes_on)?;
        fields.extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            fields,
            old_root_key,
            new_root_key,
        })
    }
}

impl Structure for RootKeyReplacement {
    const STRUCTURE_TYPE: StructureType = StructureType::RootKeyReplacement;
}

impl Signed<RootKeyReplacement> {
    /// Verifies the envelope with the new root key it names itself, and
    /// checks, in this order, that it is for `account`, that it names
    /// `audience` and that it is not dated in the future. Whether the
    /// organisation made it, only the person or the website can say.
    ///
    /// # Errors
    ///
    /// The envelope and payload errors as for
    /// [`SignedDeviceCertificate::verify`](super::SignedDeviceCertificate),
    /// then [`Error::WrongAccount`], [`Error::WrongAudience`] and
    /// [`Error::NotYetValid`].
    pub fn verify(
        &self,
        account: &AccountId,
        audience: &Audience,
        now: UnixTime,
    ) -> Result<VerifiedRootKeyReplacement, Error> {
        let named = envelope::read_unverified(self)?.new_root_key;
        let replacement = envelope::open(self, &named)?;
        if replacement.fields.account != *account {
            return Err(Error::WrongAccount);
        }
        if replacement.fields.audience != *audience {
            return Err(Error::WrongAudience);
        }
        check_not_future(replacement.fields.signed_at, now)?;
        Ok(Verified::new(self.clone(), replacement))
    }
}
