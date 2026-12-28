//! Openers: what a person keeps in place of the root secret, section 21 of
//! `docs/protocol/identity.md`.
//!
//! An opener is a passkey or a key file. Each gives the same 32 secret bytes
//! whenever its holder uses it. They give a key pair, to which the account's
//! root secret is sealed as an [`OpenerShare`], and the key of a **tag**,
//! with which the opener recognises the account's root key again. The hub
//! keeps the shares and the list of [`Openers`], which the root key signs. It
//! can open no share and make no tag.
//!
//! Whoever signs in with an opener knows nothing of the account yet. That
//! check needs the key directory:
//! [`open_account`](crate::directory::open_account).

use ws_crypto::{
    ContentHash, DecapsulationKey, EncapsulationKey, KEM_SEED_LEN, KemAlgorithm, SigningKey,
    SymmetricKey, VerifyingKey, derive_key, keyed_hash, keyed_hash_matches,
};
use zeroize::Zeroizing;

use crate::{
    AccountId, Error, KeyId, UnixTime,
    codec::{Reader, Writer, narrow},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    identity::{Audience, OpenerShare},
    ids::check_not_future,
    limits::{
        MAX_CLOCK_SKEW_SECS, MAX_CREDENTIAL_ID_LEN, MAX_OPENER_NAME_LEN,
        MAX_OPENER_REQUEST_AGE_SECS, MAX_OPENERS,
    },
    object::{Extension, read_extensions, write_extensions},
    post::{KeyStatus, is_refused_code_point},
};

/// The openers payload version this crate reads and writes.
pub const OPENERS_VERSION: u8 = 1;

/// The opener request payload version this crate reads and writes.
pub const OPENER_REQUEST_VERSION: u8 = 1;

/// The only parameter set of an opener's key pair: ML-KEM-1024.
pub const OPENER_KEY_ALGORITHM: KemAlgorithm = KemAlgorithm::MlKem1024;

/// The context of the key derivation that turns the secret of an opener into
/// the seed of its key pair.
pub const OPENER_KEY_CONTEXT: &str = "whitespace/identity/v1/opener-key";

/// The context of the key derivation that turns the secret of an opener into
/// the key of its tag.
pub const OPENER_TAG_CONTEXT: &str = "whitespace/identity/v1/opener-tag";

/// Length of the secret of an opener: what a passkey computes, or what a key
/// file holds.
pub const OPENER_SECRET_LEN: usize = 32;

/// Length of an encoded ML-KEM-1024 encapsulation key, tag byte included.
const ENCAPSULATION_KEY_LEN: usize = OPENER_KEY_ALGORITHM.encapsulation_key_len();

/// `ws-crypto` tag byte of an ML-KEM-1024 encapsulation key.
const ML_KEM_1024_ENCAPSULATION_KEY_TAG: u8 = 0x21;

const SECS_A_DAY: u64 = 86_400;

/// What the holder of a passkey or a key file has in hand: the key pair and
/// the key of the tag, both from the 32 secret bytes.
///
/// It opens the account for as long as it exists, so a device makes one for
/// the act that needs it and drops it. Dropping it wipes both keys.
pub struct Opener {
    pair: DecapsulationKey,
    tag_key: SymmetricKey,
}

impl core::fmt::Debug for Opener {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        f.debug_struct("Opener")
            .field("public_key_hash", &self.public_key_hash())
            .finish_non_exhaustive()
    }
}

/// The bytes a tag covers. Each part has a fixed length.
fn tagged(audience: &Audience, account: &AccountId, root_key: &KeyId) -> Vec<u8> {
    [
        &audience.as_bytes()[..],
        &account.as_bytes()[..],
        &root_key.as_bytes()[..],
    ]
    .concat()
}

impl Opener {
    /// The opener with this secret: the output of the passkey's PRF for the
    /// input `whitespace/identity/v1/opener`, or the bytes of a key file.
    pub fn from_secret(secret: &[u8; OPENER_SECRET_LEN]) -> Self {
        let halves = [1u8, 2].map(|half| derive_key(OPENER_KEY_CONTEXT, &[secret, &[half]]));
        let mut seed = Zeroizing::new([0u8; KEM_SEED_LEN]);
        let derived = halves.iter().flat_map(|half| half.export_bytes());
        for (byte, derived) in seed.iter_mut().zip(derived) {
            *byte = *derived;
        }
        Self {
            pair: DecapsulationKey::from_random_seed(OPENER_KEY_ALGORITHM, &seed),
            tag_key: derive_key(OPENER_TAG_CONTEXT, &[secret]),
        }
    }

    /// The key to which copies of the root secret are sealed.
    pub fn public_key(&self) -> &EncapsulationKey {
        self.pair.encapsulation_key()
    }

    /// The BLAKE3 hash of the encoded public key: what a device that signs in
    /// asks the hub with. It names the opener and tells nothing of the secret.
    pub fn public_key_hash(&self) -> ContentHash {
        ContentHash::of(self.public_key().as_bytes())
    }

    /// The entry of this opener for the list of `account`, with the tag over
    /// `root_key`. The device knows that this is the account's root key: it
    /// made the key, or has pinned it.
    ///
    /// `name` is what the person reads in the list, such as the name of the
    /// passkey's provider. Of `made_at` the entry keeps the day.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `root_key` is not ML-DSA-87,
    /// [`Error::OverLimit`] for a credential id or a name that is too long,
    /// and [`Error::Malformed`] for an empty one, and for a name with a
    /// control character, a line break or a bidirectional control.
    pub fn entry(
        &self,
        audience: &Audience,
        account: AccountId,
        root_key: &VerifyingKey,
        kind: OpenerKind,
        name: &str,
        made_at: UnixTime,
    ) -> Result<OpenerEntry, Error> {
        if root_key.algorithm() != crate::identity::ROOT_KEY_ALGORITHM {
            return Err(Error::UnsupportedAlgorithm);
        }
        if let OpenerKind::Passkey { credential_id } = &kind {
            check_credential_id(credential_id.len())?;
        }
        check_name(name)?;
        let root_key = KeyId::of(root_key);
        Ok(OpenerEntry {
            kind,
            public_key: self.public_key().clone(),
            made_on: u32::try_from(made_at.as_secs() / SECS_A_DAY).map_err(|_| Error::OverLimit)?,
            name: name.into(),
            tag: keyed_hash(&self.tag_key, &tagged(audience, &account, &root_key)),
            tagged_root_key: root_key,
        })
    }

    /// Whether the tag of `entry` is the one that this opener made for
    /// `account` at this hub. Then the root key that the entry names was the
    /// account's when the opener was added.
    pub(crate) fn made_tag_of(
        &self,
        entry: &OpenerEntry,
        audience: &Audience,
        account: &AccountId,
    ) -> bool {
        let data = tagged(audience, account, &entry.tagged_root_key);
        keyed_hash_matches(&self.tag_key, &data, &entry.tag)
    }

    /// The root secret in `share`, whatever root key it is of. Only for a
    /// caller that checks that afterwards.
    pub(crate) fn unseal(&self, share: &OpenerShare) -> Result<SigningKey, Error> {
        share.open(&self.pair)
    }

    /// Opens the copy of the root secret in `share` on a device that knows
    /// the account's current root key `root_key` already. A device that does
    /// not calls [`open_account`](crate::directory::open_account).
    ///
    /// # Errors
    ///
    /// In this order: [`Error::WrongAccount`] for a share of another account;
    /// [`Error::WrongSigner`] if it names another key than `root_key`;
    /// [`Error::BadSignature`] if it is sealed to another opener or was
    /// changed; and [`Error::WrongSigner`] if the secret is not that of
    /// `root_key`.
    pub fn open_share(
        &self,
        share: &OpenerShare,
        account: &AccountId,
        root_key: &VerifyingKey,
    ) -> Result<SigningKey, Error> {
        if share.account() != *account {
            return Err(Error::WrongAccount);
        }
        if share.key_id() != KeyId::of(root_key) {
            return Err(Error::WrongSigner);
        }
        self.unseal(share)
    }
}

/// What kind of opener an entry is of.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenerKind {
    /// A passkey. Code 1.
    Passkey {
        /// The WebAuthn credential id, so that a device can ask for this
        /// passkey, or leave it out when it makes another.
        credential_id: Box<[u8]>,
    },
    /// A key file. Code 2.
    KeyFile,
}

impl OpenerKind {
    const fn code(&self) -> u8 {
        match self {
            Self::Passkey { .. } => 1,
            Self::KeyFile => 2,
        }
    }
}

/// One opener in the list of an account. It never changes: a new root key
/// takes the entries of the openers that stay along as they are.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenerEntry {
    kind: OpenerKind,
    public_key: EncapsulationKey,
    made_on: u32,
    name: Box<str>,
    tag: [u8; 32],
    tagged_root_key: KeyId,
}

fn check_credential_id(len: usize) -> Result<(), Error> {
    match len {
        0 => Err(Error::Malformed),
        1..=MAX_CREDENTIAL_ID_LEN => Ok(()),
        _ => Err(Error::OverLimit),
    }
}

fn check_name(name: &str) -> Result<(), Error> {
    if name.len() > MAX_OPENER_NAME_LEN {
        return Err(Error::OverLimit);
    }
    if name.is_empty() || name.contains(|c| c == '\n' || is_refused_code_point(c)) {
        return Err(Error::Malformed);
    }
    Ok(())
}

impl OpenerEntry {
    /// The kind, with the credential id of a passkey.
    pub fn kind(&self) -> &OpenerKind {
        &self.kind
    }

    /// The key to seal copies of the root secret to.
    pub fn public_key(&self) -> &EncapsulationKey {
        &self.public_key
    }

    /// The BLAKE3 hash of the encoded public key. It names the opener, and
    /// its shares name it as their recipient.
    pub fn public_key_hash(&self) -> ContentHash {
        ContentHash::of(self.public_key.as_bytes())
    }

    /// The day on which the opener was made, in days since 1 January 1970 in
    /// UTC. To show, and not checked: the device wrote it by its own clock.
    pub fn made_on(&self) -> u32 {
        self.made_on
    }

    /// The name to show, 1 to 64 bytes. Whoever made the entry chose it.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// The key id of the root key that the tag covers: the account's when the
    /// opener was added. Only the opener itself can tell whether it is true.
    pub fn tagged_root_key(&self) -> KeyId {
        self.tagged_root_key
    }

    fn write(&self, w: &mut Writer) -> Result<(), Error> {
        let credential_id: &[u8] = match &self.kind {
            OpenerKind::Passkey { credential_id } => credential_id,
            OpenerKind::KeyFile => &[],
        };
        w.u8(self.kind.code());
        w.bytes(self.public_key.as_bytes());
        w.u16(narrow(credential_id.len())?);
        w.bytes(credential_id);
        w.u32(self.made_on);
        w.u8(narrow(self.name.len())?);
        w.bytes(self.name.as_bytes());
        w.bytes(&self.tag);
        w.bytes(self.tagged_root_key.as_bytes());
        Ok(())
    }

    fn read(r: &mut Reader<'_>) -> Result<Self, Error> {
        let kind = r.u8()?;
        let public_key = r.bytes(ENCAPSULATION_KEY_LEN)?;
        if public_key.first() != Some(&ML_KEM_1024_ENCAPSULATION_KEY_TAG) {
            return Err(Error::UnsupportedAlgorithm);
        }
        let public_key = EncapsulationKey::from_bytes(public_key).map_err(|_| Error::Malformed)?;
        let credential_id_len = usize::from(r.u16()?);
        let kind = match kind {
            1 => {
                check_credential_id(credential_id_len)?;
                let credential_id = r.bytes(credential_id_len)?.into();
                OpenerKind::Passkey { credential_id }
            }
            2 if credential_id_len == 0 => OpenerKind::KeyFile,
            _ => return Err(Error::Malformed),
        };
        let made_on = r.u32()?;
        let name_len = usize::from(r.u8()?);
        if name_len > MAX_OPENER_NAME_LEN {
            return Err(Error::OverLimit);
        }
        let name = core::str::from_utf8(r.bytes(name_len)?).map_err(|_| Error::Malformed)?;
        check_name(name)?;
        Ok(Self {
            kind,
            public_key,
            made_on,
            name: name.into(),
            tag: r.array()?,
            tagged_root_key: KeyId::from_bytes(r.array()?),
        })
    }
}

/// The list of an account's openers, signed by its root key.
///
/// It does not expire. It stops counting when the root key that signed it is
/// replaced, or when the same root key signs one with a higher number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Openers {
    audience: Audience,
    account: AccountId,
    number: u32,
    signed_at: UnixTime,
    entries: Vec<OpenerEntry>,
    extensions: Vec<Extension>,
}

/// An openers envelope that has not been verified.
pub type SignedOpeners = Signed<Openers>;

/// A list of openers whose signature, hub, account and order have been
/// verified.
pub type VerifiedOpeners = Verified<Openers>;

impl Openers {
    /// Builds the list with no extensions, and sorts `entries`. `number` is 1
    /// for the first list of a root key, and one more than the last one's
    /// after it.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] if `number` is 0 or two entries have the same
    /// public key, and [`Error::OverLimit`] for more than
    /// [`MAX_OPENERS`] entries.
    pub fn new(
        audience: Audience,
        account: AccountId,
        mut entries: Vec<OpenerEntry>,
        number: u32,
        signed_at: UnixTime,
    ) -> Result<Self, Error> {
        if entries.len() > MAX_OPENERS {
            return Err(Error::OverLimit);
        }
        entries.sort_by_cached_key(|entry| *entry.public_key_hash().as_bytes());
        if number == 0 || !in_order(&entries) {
            return Err(Error::Malformed);
        }
        Ok(Self {
            audience,
            account,
            number,
            signed_at,
            entries,
            extensions: Vec::new(),
        })
    }

    /// The hub the list is for.
    pub fn audience(&self) -> &Audience {
        &self.audience
    }

    /// The account whose openers these are.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// The place of the list among those of the same root key, from 1.
    pub fn number(&self) -> u32 {
        self.number
    }

    /// When the root key signed the list, by the signer's clock.
    pub fn signed_at(&self) -> UnixTime {
        self.signed_at
    }

    /// The openers, in the order of the hash of their public key.
    pub fn entries(&self) -> &[OpenerEntry] {
        &self.entries
    }

    /// The entry of the opener whose public key has this hash.
    pub fn entry(&self, public_key_hash: &ContentHash) -> Option<&OpenerEntry> {
        self.entries
            .iter()
            .find(|entry| entry.public_key_hash() == *public_key_hash)
    }

    /// The extensions, sorted by type.
    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }

    /// The entries of this list that `before` does not have, or `None` if an
    /// entry of `before` is missing here or differs in any byte. A new device
    /// may sign only a list that adds, section 21.6 of the specification.
    pub fn added_since(&self, before: &Self) -> Option<Vec<&OpenerEntry>> {
        let keeps = before
            .entries
            .iter()
            .all(|entry| self.entries.contains(entry));
        keeps.then(|| {
            let added = self.entries.iter();
            added
                .filter(|entry| !before.entries.contains(entry))
                .collect()
        })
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

    /// Signs the list with the account's root key.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `root_key` is not ML-DSA-87, and
    /// [`Error::Signing`] if signing fails.
    pub fn sign(&self, root_key: &SigningKey) -> Result<SignedOpeners, Error> {
        envelope::sign(self, root_key)
    }
}

/// Whether the hashes of the public keys rise strictly, so none is there
/// twice and a set of openers has one encoding.
fn in_order(entries: &[OpenerEntry]) -> bool {
    let hashes: Vec<_> = entries.iter().map(OpenerEntry::public_key_hash).collect();
    hashes.is_sorted_by(|a, b| a.as_bytes() < b.as_bytes())
}

impl Sealed for Openers {}

impl Codec for Openers {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(OPENERS_VERSION);
        w.bytes(self.audience.as_bytes());
        w.bytes(self.account.as_bytes());
        w.u32(self.number);
        w.u64(self.signed_at.as_secs());
        w.u8(narrow(self.entries.len())?);
        for entry in &self.entries {
            entry.write(w)?;
        }
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != OPENERS_VERSION {
            return Err(Error::UnknownVersion);
        }
        let audience = Audience::from_bytes(r.array()?);
        let account = AccountId::from_bytes(r.array()?);
        let number = r.u32()?;
        if number == 0 {
            return Err(Error::Malformed);
        }
        let signed_at = UnixTime::from_secs(r.u64()?);
        let count = usize::from(r.u8()?);
        if count > MAX_OPENERS {
            return Err(Error::OverLimit);
        }
        let entries = (0..count)
            .map(|_| OpenerEntry::read(&mut r))
            .collect::<Result<Vec<_>, _>>()?;
        if !in_order(&entries) {
            return Err(Error::Malformed);
        }
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            audience,
            account,
            number,
            signed_at,
            entries,
            extensions,
        })
    }
}

impl Structure for Openers {
    const STRUCTURE_TYPE: StructureType = StructureType::Openers;
}

impl Signed<Openers> {
    /// Verifies the list against `root_key`, the current root key of
    /// `account`, at the hub `audience`. `held` is the last list of the same
    /// root key that the verifier has seen, if any: an older one never takes
    /// its place.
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
        held: Option<&Openers>,
        now: UnixTime,
    ) -> Result<VerifiedOpeners, Error> {
        let list = envelope::open(self, root_key)?;
        if list.audience != *audience {
            return Err(Error::WrongAudience);
        }
        if list.account != *account {
            return Err(Error::WrongAccount);
        }
        check_not_future(list.signed_at, now)?;
        if held.is_some_and(|held| {
            list.number < held.number || (list.number == held.number && list != *held)
        }) {
            return Err(Error::BrokenChain);
        }
        Ok(Verified::new(self.clone(), list))
    }
}

/// A device asks the account's other devices to add its opener to the list,
/// signed by its device key. It adds nothing by itself: only the list counts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OpenerRequest {
    audience: Audience,
    account: AccountId,
    entry: OpenerEntry,
    signed_at: UnixTime,
    extensions: Vec<Extension>,
}

/// An opener request envelope that has not been verified.
pub type SignedOpenerRequest = Signed<OpenerRequest>;

/// An opener request whose signature, hub, account and root key have been
/// verified.
pub type VerifiedOpenerRequest = Verified<OpenerRequest>;

impl OpenerRequest {
    /// Builds the request with no extensions, for an entry that
    /// [`Opener::entry`] made over the account's current root key.
    pub fn new(
        audience: Audience,
        account: AccountId,
        entry: OpenerEntry,
        signed_at: UnixTime,
    ) -> Self {
        Self {
            audience,
            account,
            entry,
            signed_at,
            extensions: Vec::new(),
        }
    }

    /// The hub the request is for.
    pub fn audience(&self) -> &Audience {
        &self.audience
    }

    /// The account of the device.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// The entry as it is to stand in the list.
    pub fn entry(&self) -> &OpenerEntry {
        &self.entry
    }

    /// When the device key signed the request, by the signer's clock.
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

    /// Signs the request with a device key.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `device_key` is not ML-DSA-65, and
    /// [`Error::Signing`] if signing fails.
    pub fn sign(&self, device_key: &SigningKey) -> Result<SignedOpenerRequest, Error> {
        envelope::sign(self, device_key)
    }
}

impl Sealed for OpenerRequest {}

impl Codec for OpenerRequest {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(OPENER_REQUEST_VERSION);
        w.bytes(self.audience.as_bytes());
        w.bytes(self.account.as_bytes());
        w.u64(self.signed_at.as_secs());
        self.entry.write(w)?;
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != OPENER_REQUEST_VERSION {
            return Err(Error::UnknownVersion);
        }
        let audience = Audience::from_bytes(r.array()?);
        let account = AccountId::from_bytes(r.array()?);
        let signed_at = UnixTime::from_secs(r.u64()?);
        let entry = OpenerEntry::read(&mut r)?;
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            audience,
            account,
            entry,
            signed_at,
            extensions,
        })
    }
}

impl Structure for OpenerRequest {
    const STRUCTURE_TYPE: StructureType = StructureType::OpenerRequest;
}

impl Signed<OpenerRequest> {
    /// Verifies the request against `device_key`, a certified device key of
    /// `account` with the standing `status`. `root_key` is the account's
    /// current root key, which the entry has to name: after a new root key
    /// the device makes a new request.
    ///
    /// Whether the tag is right only the opener itself can tell. A device
    /// that asks with a wrong one shuts out its own opener and no other.
    ///
    /// # Errors
    ///
    /// The envelope errors, the payload errors, then
    /// [`Error::WrongAudience`], [`Error::WrongAccount`],
    /// [`Error::NotYetValid`], [`Error::Expired`] after
    /// [`MAX_OPENER_REQUEST_AGE_SECS`], [`Error::WrongSigner`] if the device
    /// key is revoked, and [`Error::OpenerMismatch`] if the entry names another root
    /// key.
    pub fn verify(
        &self,
        device_key: &VerifyingKey,
        account: &AccountId,
        audience: &Audience,
        status: KeyStatus,
        root_key: &VerifyingKey,
        now: UnixTime,
    ) -> Result<VerifiedOpenerRequest, Error> {
        let request = envelope::open(self, device_key)?;
        if request.audience != *audience {
            return Err(Error::WrongAudience);
        }
        if request.account != *account {
            return Err(Error::WrongAccount);
        }
        check_not_future(request.signed_at, now)?;
        let age = MAX_OPENER_REQUEST_AGE_SECS + MAX_CLOCK_SKEW_SECS;
        if now >= request.signed_at.saturating_add(age) {
            return Err(Error::Expired);
        }
        match status {
            KeyStatus::Active => {}
            KeyStatus::RevokedAt(_) => return Err(Error::WrongSigner),
        }
        if request.entry.tagged_root_key != KeyId::of(root_key) {
            return Err(Error::OpenerMismatch);
        }
        Ok(Verified::new(self.clone(), request))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// No use of an opener shows the second half of the seed: ML-KEM needs it
    /// only to answer a ciphertext that was changed.
    #[test]
    fn both_halves_of_the_seed_come_from_the_secret() {
        let secret = [7; OPENER_SECRET_LEN];
        let half = |number: u8| {
            let key = derive_key("whitespace/identity/v1/opener-key", &[&secret, &[number]]);
            *key.export_bytes()
        };
        let seed = Opener::from_secret(&secret).pair.export_seed().to_vec();
        assert_eq!(seed, [half(1), half(2)].concat());
    }
}
