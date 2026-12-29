//! Root key statements and the root keys a verifier pins.

use std::collections::{BTreeMap, BTreeSet};

use ws_crypto::{ContentHash, SigningKey, VerifyingKey};

use crate::{
    AccountId, Error, KeyId, UnixTime,
    codec::{Reader, Writer},
    directory::{HubKeyRole, HubKeyring, check_fresh},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    identity::{
        Audience, DeviceState, ROOT_KEY_ALGORITHM, RootKeyChangeFields, SignedRootKeyChange,
        SignedRootKeyRecovery, SignedRootKeyReplacement, VerifiedRootKeyChange,
        VerifiedRootKeyRecovery, VerifiedRootKeyReplacement,
    },
    ids::check_not_future,
    limits::MAX_ROOT_KEY_CHANGES,
    object::{Extension, normalize_extensions, read_extensions, write_extensions},
};

/// The root key statement payload version this crate reads and writes.
pub const ROOT_KEY_STATEMENT_VERSION: u8 = 1;

/// Length of an encoded ML-DSA-87 verifying key, tag byte included.
const ROOT_KEY_LEN: usize = ROOT_KEY_ALGORITHM.verifying_key_len();

/// `ws-crypto` tag byte of an ML-DSA-87 verifying key.
const ML_DSA_87_VERIFYING_KEY_TAG: u8 = 0x41;

/// The directory states which root key an account has, and since when the
/// hub has recorded it. Structure type 50, signed by the hub directory
/// key. Section 8 of the specification.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct RootKeyStatement {
    account: AccountId,
    root_key: VerifyingKey,
    recorded_at: UnixTime,
    answered_at: UnixTime,
    extensions: Vec<Extension>,
}

/// A root key statement envelope that has not been verified.
pub type SignedRootKeyStatement = Signed<RootKeyStatement>;

/// A root key statement whose signature and times have been verified.
pub type VerifiedRootKeyStatement = Verified<RootKeyStatement>;

impl RootKeyStatement {
    /// Builds a statement with no extensions.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `root_key` is not ML-DSA-87, and
    /// [`Error::Malformed`] if `recorded_at` is after `answered_at`.
    pub fn new(
        account: AccountId,
        root_key: &VerifyingKey,
        recorded_at: UnixTime,
        answered_at: UnixTime,
    ) -> Result<Self, Error> {
        if root_key.algorithm() != ROOT_KEY_ALGORITHM {
            return Err(Error::UnsupportedAlgorithm);
        }
        if recorded_at > answered_at {
            return Err(Error::Malformed);
        }
        Ok(Self {
            account,
            root_key: root_key.clone(),
            recorded_at,
            answered_at,
            extensions: Vec::new(),
        })
    }

    /// Replaces the extensions of the statement.
    ///
    /// # Errors
    ///
    /// As for [`ObjectEntry::with_extensions`](crate::ObjectEntry::with_extensions).
    pub fn with_extensions(mut self, extensions: Vec<Extension>) -> Result<Self, Error> {
        self.extensions = normalize_extensions(extensions)?;
        Ok(self)
    }

    /// The account.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// The account's root key.
    pub fn root_key(&self) -> &VerifyingKey {
        &self.root_key
    }

    /// The key id of the account's root key.
    pub fn root_key_id(&self) -> KeyId {
        KeyId::of(&self.root_key)
    }

    /// When the hub recorded the root key, by its clock.
    pub fn recorded_at(&self) -> UnixTime {
        self.recorded_at
    }

    /// When the hub signed the statement, by its clock.
    pub fn answered_at(&self) -> UnixTime {
        self.answered_at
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

    /// Signs the statement with the hub directory key.
    ///
    /// # Errors
    ///
    /// As for [`KeyStanding::sign`](super::KeyStanding::sign).
    pub fn sign(&self, directory_key: &SigningKey) -> Result<SignedRootKeyStatement, Error> {
        envelope::sign(self, directory_key)
    }
}

impl Sealed for RootKeyStatement {}

impl Codec for RootKeyStatement {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(ROOT_KEY_STATEMENT_VERSION);
        w.bytes(self.account.as_bytes());
        w.bytes(self.root_key.as_bytes());
        w.u64(self.recorded_at.as_secs());
        w.u64(self.answered_at.as_secs());
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != ROOT_KEY_STATEMENT_VERSION {
            return Err(Error::UnknownVersion);
        }
        let account = AccountId::from_bytes(r.array()?);
        let key_bytes = r.bytes(ROOT_KEY_LEN)?;
        if key_bytes.first() != Some(&ML_DSA_87_VERIFYING_KEY_TAG) {
            return Err(Error::UnsupportedAlgorithm);
        }
        // Every byte string of this length after the tag is an ML-DSA-87
        // key.
        let root_key = VerifyingKey::from_bytes(key_bytes).map_err(|_| Error::Malformed)?;
        let recorded_at = UnixTime::from_secs(r.u64()?);
        let answered_at = UnixTime::from_secs(r.u64()?);
        if recorded_at > answered_at {
            return Err(Error::Malformed);
        }
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            account,
            root_key,
            recorded_at,
            answered_at,
            extensions,
        })
    }
}

impl Structure for RootKeyStatement {
    const STRUCTURE_TYPE: StructureType = StructureType::RootKeyStatement;
}

impl Signed<RootKeyStatement> {
    /// Verifies the statement with the hub directory key that `keyring`
    /// lists under its signer key id, and its times at `now`. Section 11.4
    /// of the specification.
    ///
    /// # Errors
    ///
    /// In this order: [`Error::WrongStructureType`],
    /// [`Error::UnsupportedAlgorithm`], [`Error::WrongSigner`] if `keyring`
    /// holds no usable hub directory key with the signer key id,
    /// [`Error::BadSignature`], the payload errors, [`Error::WrongSigner`]
    /// if the directory key is retired or the answer is dated before
    /// the key was certified,
    /// [`Error::NotYetValid`], and [`Error::Expired`] past the freshness
    /// bound.
    pub fn verify(
        &self,
        keyring: &HubKeyring,
        now: UnixTime,
    ) -> Result<VerifiedRootKeyStatement, Error> {
        let signer = keyring.usable(HubKeyRole::Directory, &self.signer_key_id(), now);
        let statement: RootKeyStatement = envelope::open_with(self, signer.map(|s| s.key()))?;
        signer?.check_answered(statement.answered_at)?;
        check_not_future(statement.answered_at, now)?;
        check_fresh(statement.answered_at, now)?;
        Ok(Verified::new(self.clone(), statement))
    }
}

/// One verified step of a [`RootKeyChain`], from one root key to the next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RootKeyStep {
    /// Both root keys signed it.
    Change(VerifiedRootKeyChange),
    /// The new root key signed it alone, so the holder of the old one may
    /// know nothing of it. Section 8.7 of the specification.
    Replacement(VerifiedRootKeyReplacement),
    /// The new root key signed it, with the consent of the old one inside. It
    /// says nothing about who has the new one. Section 8.8 of the
    /// specification.
    Recovery(VerifiedRootKeyRecovery),
}

impl RootKeyStep {
    /// Verifies `bytes`, a root key change, replacement or recovery of
    /// `account`, with
    /// the root keys it names itself. The caller checks that the old one is
    /// the root key it knows.
    ///
    /// # Errors
    ///
    /// Those of [`SignedRootKeyChange::verify`], for a replacement of
    /// [`SignedRootKeyReplacement::verify`], or for a recovery of
    /// [`SignedRootKeyRecovery::verify`].
    pub fn verify(
        bytes: &[u8],
        account: &AccountId,
        audience: &Audience,
        now: UnixTime,
    ) -> Result<Self, Error> {
        // The layout does not depend on the structure type.
        let signed = SignedRootKeyChange::from_bytes(bytes)?;
        if signed.structure_type_code() == StructureType::RootKeyReplacement.code() {
            let signed = SignedRootKeyReplacement::from_bytes(bytes)?;
            return Ok(Self::Replacement(signed.verify(account, audience, now)?));
        }
        if signed.structure_type_code() == StructureType::RootKeyRecovery.code() {
            let signed = SignedRootKeyRecovery::from_bytes(bytes)?;
            return Ok(Self::Recovery(signed.verify(account, audience, now)?));
        }
        let unverified = envelope::read_unverified(&signed)?;
        let change = signed.verify(unverified.old_root_key(), account, audience, now)?;
        Ok(Self::Change(change))
    }

    /// The envelope bytes.
    pub fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Change(change) => change.as_bytes(),
            Self::Replacement(replacement) => replacement.as_bytes(),
            Self::Recovery(recovery) => recovery.as_bytes(),
        }
    }

    /// The account, the hub, the step before, the time and the devices.
    pub fn fields(&self) -> &RootKeyChangeFields {
        match self {
            Self::Change(change) => change.contents().fields(),
            Self::Replacement(replacement) => replacement.contents().fields(),
            Self::Recovery(recovery) => recovery.contents().fields(),
        }
    }

    /// The root key before.
    pub fn old_root_key(&self) -> &VerifyingKey {
        match self {
            Self::Change(change) => change.contents().old_root_key(),
            Self::Replacement(replacement) => replacement.contents().old_root_key(),
            Self::Recovery(recovery) => recovery.contents().old_root_key(),
        }
    }

    /// The root key after.
    pub fn new_root_key(&self) -> &VerifyingKey {
        match self {
            Self::Change(change) => change.contents().new_root_key(),
            Self::Replacement(replacement) => replacement.contents().new_root_key(),
            Self::Recovery(recovery) => recovery.contents().new_root_key(),
        }
    }

    /// Whether the new root key of an organisation signed it alone.
    pub fn is_replacement(&self) -> bool {
        matches!(self, Self::Replacement(_))
    }

    /// Whether it is the way back of a person who lost the root key before.
    pub fn is_recovery(&self) -> bool {
        matches!(self, Self::Recovery(_))
    }
}

/// The root keys an account had, in order, and the root key changes
/// between them: the value of a pin. Its last key is the current one.
/// Section 8.6 of the specification.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RootKeyChain {
    root_key: VerifyingKey,
    /// Oldest first. The last one leads to `root_key`.
    changes: Vec<RootKeyStep>,
}

impl RootKeyChain {
    /// The chain of an account of which the verifier knows only the
    /// current root key.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `root_key` is not ML-DSA-87.
    pub fn new(root_key: &VerifyingKey) -> Result<Self, Error> {
        if root_key.algorithm() != ROOT_KEY_ALGORITHM {
            return Err(Error::UnsupportedAlgorithm);
        }
        Ok(Self {
            root_key: root_key.clone(),
            changes: Vec::new(),
        })
    }

    /// Verifies `changes`, root key change, replacement and recovery envelopes
    /// from the oldest on, as the ones of `account` that lead to its current
    /// root key
    /// `root_key`. `audience` is that of the hub that recorded them. Steps 3
    /// to 5 of section 8.6 of the specification.
    ///
    /// # Errors
    ///
    /// In this order: [`Error::OverLimit`] for more than
    /// [`MAX_ROOT_KEY_CHANGES`] changes, the error of [`new`](Self::new),
    /// the errors of [`SignedRootKeyChange::verify`] for each change with
    /// the old root key it names itself, of
    /// [`SignedRootKeyReplacement::verify`] for each replacement and of
    /// [`SignedRootKeyRecovery::verify`] for each recovery, and
    /// [`Error::BrokenChain`] if a change does not follow the one before it,
    /// a root key appears twice, or the last change does not lead to
    /// `root_key`.
    pub fn verify(
        account: &AccountId,
        root_key: &VerifyingKey,
        changes: &[&[u8]],
        audience: &Audience,
        now: UnixTime,
    ) -> Result<Self, Error> {
        if changes.len() > MAX_ROOT_KEY_CHANGES {
            return Err(Error::OverLimit);
        }
        let mut chain = Self::new(root_key)?;
        for bytes in changes {
            let step = RootKeyStep::verify(bytes, account, audience, now)?;
            chain.changes.push(step);
        }
        let changes = &chain.changes;
        let starts = changes
            .first()
            .is_none_or(|c| c.fields().previous_change.is_none());
        let linked = changes.array_windows().all(|[before, change]| {
            let named = change.fields().previous_change;
            change.old_root_key() == before.new_root_key()
                && named == Some(ContentHash::of(before.as_bytes()))
        });
        let ends = changes.last().is_none_or(|c| c.new_root_key() == root_key);
        let mut seen = BTreeSet::new();
        let distinct = chain.keys().all(|key| seen.insert(KeyId::of(key)));
        if starts && linked && ends && distinct {
            Ok(chain)
        } else {
            Err(Error::BrokenChain)
        }
    }

    /// The account's current root key.
    pub fn root_key(&self) -> &VerifyingKey {
        &self.root_key
    }

    /// The root key changes, oldest first, to store with the current root
    /// key.
    pub fn changes(&self) -> &[RootKeyStep] {
        &self.changes
    }

    /// Every root key of the chain, oldest first.
    fn keys(&self) -> impl Iterator<Item = &VerifyingKey> {
        let replaced = self.changes.iter().map(RootKeyStep::old_root_key);
        replaced.chain([&self.root_key])
    }

    /// The changes of this chain after `pinned`, or `None` if it does not
    /// lead on from it. Step 6 of section 8.6.
    fn since(&self, pinned: &Self) -> Option<&[RootKeyStep]> {
        if pinned.changes.is_empty() {
            let at = self.keys().position(|key| *key == pinned.root_key)?;
            self.changes.get(at..)
        } else {
            self.changes.strip_prefix(&pinned.changes[..])
        }
    }

    /// The root key with key id `id`, current or replaced, and the changes
    /// from the one that replaced it on.
    pub(crate) fn since_key(&self, id: &KeyId) -> Option<(&VerifyingKey, &[RootKeyStep])> {
        let (at, key) = self.keys().enumerate().find(|(_, k)| KeyId::of(k) == *id)?;
        Some((key, self.changes.get(at..)?))
    }
}

/// Goes through `changes`, those after the root key `certifier` certified
/// the device key `device`, up to the first that does not list it as going
/// on. Gives the only root key whose device revocation counts for the device
/// key, the one that was current last while it acted, and the change that
/// ended it, if one did. Section 11.3 of the specification.
///
/// # Errors
///
/// [`Error::WrongSigner`] if a change does not list the device key.
pub(crate) fn follow_device<'a>(
    device: &KeyId,
    certifier: &'a VerifyingKey,
    changes: &'a [RootKeyStep],
) -> Result<(&'a VerifyingKey, Option<&'a RootKeyStep>), Error> {
    let mut revoker = certifier;
    for change in changes {
        let listed = &change.fields().devices;
        match listed.iter().find(|(id, _)| id == device) {
            None => return Err(Error::WrongSigner),
            Some((_, DeviceState::Ended)) => return Ok((revoker, Some(change))),
            Some((_, DeviceState::GoesOn)) => revoker = change.new_root_key(),
        }
    }
    Ok((revoker, None))
}

/// Which steps that the holder of the root key before did not sign a verifier
/// takes: no account has both, since one is an organisation's and the other a
/// person's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Agreed {
    ToReplacement,
    ToRecovery,
}

impl Agreed {
    fn error(self) -> Error {
        match self {
            Self::ToReplacement => Error::RootKeyReplaced,
            Self::ToRecovery => Error::RootKeyRecovered,
        }
    }
}

/// The root keys a verifier has pinned, one [`RootKeyChain`] per account.
/// Sections 8.2 and 8.6 of the specification.
///
/// Only root key changes that lead on from a pin replace it. The verifier
/// stores its pins durably, each with its changes.
#[derive(Debug, Clone, Default)]
pub struct RootKeyPins {
    pins: BTreeMap<AccountId, RootKeyChain>,
}

impl RootKeyPins {
    /// No pins.
    pub fn new() -> Self {
        Self::default()
    }

    /// Pins `root_key` for `account` without a statement and without
    /// changes, for a root key the verifier knows from elsewhere, such as
    /// the account's own device that was given it.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `root_key` is not ML-DSA-87, and
    /// as for [`insert_chain`](Self::insert_chain).
    pub fn insert(&mut self, account: AccountId, root_key: &VerifyingKey) -> Result<(), Error> {
        self.insert_chain(account, RootKeyChain::new(root_key)?)
    }

    /// Pins `chain` for `account` without a statement, for a pin the
    /// verifier stored earlier. A pin with the same current root key stays
    /// as it is.
    ///
    /// # Errors
    ///
    /// [`Error::RootKeyChanged`] if another root key is pinned for
    /// `account`.
    pub fn insert_chain(&mut self, account: AccountId, chain: RootKeyChain) -> Result<(), Error> {
        match self.pins.get(&account) {
            Some(pinned) if pinned.root_key == chain.root_key => Ok(()),
            Some(_) => Err(Error::RootKeyChanged),
            None => {
                self.pins.insert(account, chain);
                Ok(())
            }
        }
    }

    /// Pins the root key that `statement` names for `account`, or follows
    /// `changes` to it from the pin. Sections 8.2 and 8.6 of the
    /// specification.
    ///
    /// `account` is the account the verifier asked about, and `changes` are
    /// the root key change envelopes the hub served with the statement,
    /// oldest first. The statement is verified again here against `keyring`
    /// at `now`, so a statement that was verified and kept before its signer
    /// was retired or revoked pins nothing afterwards. Only a statement for
    /// `account` changes a pin: a valid statement for another account, given
    /// in reply to a lookup for `account`, is refused.
    ///
    /// A pin without changes whose root key the statement names takes
    /// `changes` if they verify, and stays without them if they do not.
    ///
    /// # Errors
    ///
    /// In this order: the envelope and payload errors and the errors of
    /// [`SignedRootKeyStatement::verify`] at `now`, then
    /// [`Error::WrongAccount`] if the statement is for another account than
    /// `account`, then [`Error::Expired`] if it names a root key that the
    /// pinned chain shows as replaced, then [`Error::RootKeyChanged`] if
    /// another root key is pinned and there are no changes, then the errors
    /// of [`RootKeyChain::verify`], then [`Error::RootKeyChanged`] if the
    /// changes do not lead on from the pin, then [`Error::RootKeyReplaced`]
    /// if one that the pin does not have is a replacement, and
    /// [`Error::RootKeyRecovered`] if one is a recovery, also without a pin.
    /// On an error no pin changes.
    pub fn pin(
        &mut self,
        account: &AccountId,
        statement: &SignedRootKeyStatement,
        changes: &[&[u8]],
        keyring: &HubKeyring,
        now: UnixTime,
    ) -> Result<VerifiedRootKeyStatement, Error> {
        self.take(account, statement, changes, keyring, now, None)
    }

    /// As [`pin`](Self::pin), and takes a replacement that leads to
    /// `agreed`: the root key the person agreed to for this organisation,
    /// or the statement's for one that no pin of it was ever kept of.
    /// Section 8.7 of the specification says when a verifier may.
    ///
    /// # Errors
    ///
    /// Those of [`pin`](Self::pin), and after [`Error::WrongAccount`]
    /// [`Error::RootKeyReplaced`] for every statement that names another root
    /// key than `agreed`, whether or not a replacement leads to it.
    pub fn pin_replaced(
        &mut self,
        account: &AccountId,
        statement: &SignedRootKeyStatement,
        changes: &[&[u8]],
        keyring: &HubKeyring,
        now: UnixTime,
        agreed: &VerifyingKey,
    ) -> Result<VerifiedRootKeyStatement, Error> {
        let agreed = Some((Agreed::ToReplacement, agreed));
        self.take(account, statement, changes, keyring, now, agreed)
    }

    /// As [`pin`](Self::pin), and takes the way back of a person that leads to
    /// `told`: the root key of which the verifier tells the person who looks
    /// that nobody can prove whose it is. Section 8.8 of the specification
    /// says what a verifier tells, and when it asks first.
    ///
    /// # Errors
    ///
    /// Those of [`pin`](Self::pin), but for a recovery, and after
    /// [`Error::WrongAccount`] [`Error::RootKeyRecovered`] for every statement
    /// that names another root key than `told`, whether or not a recovery leads
    /// to it. So a replacement still gives [`Error::RootKeyReplaced`]: no
    /// person has one.
    pub fn pin_recovered(
        &mut self,
        account: &AccountId,
        statement: &SignedRootKeyStatement,
        changes: &[&[u8]],
        keyring: &HubKeyring,
        now: UnixTime,
        told: &VerifyingKey,
    ) -> Result<VerifiedRootKeyStatement, Error> {
        let told = Some((Agreed::ToRecovery, told));
        self.take(account, statement, changes, keyring, now, told)
    }

    /// The way back of a person that [`pin_recovered`](Self::pin_recovered)
    /// would take: the root key it leads to, and when the newest recovery that
    /// the pin does not have was signed. `None` if [`pin`](Self::pin) needs no
    /// more. Changes no pin.
    ///
    /// Whoever made the recovery chose the time.
    ///
    /// # Errors
    ///
    /// Those of [`pin_recovered`](Self::pin_recovered).
    pub fn recovery(
        &self,
        account: &AccountId,
        statement: &SignedRootKeyStatement,
        changes: &[&[u8]],
        keyring: &HubKeyring,
        now: UnixTime,
    ) -> Result<Option<(VerifyingKey, UnixTime)>, Error> {
        let named = statement.verify(keyring, now)?;
        let named = named.contents().root_key();
        let told = Some((Agreed::ToRecovery, named));
        let (_, chain) = self.follow(account, statement, changes, keyring, now, told)?;
        let pinned = self.pins.get(account);
        let new = chain.as_ref().and_then(|chain| match pinned {
            None => Some(chain.changes()),
            Some(pinned) => chain.since(pinned),
        });
        let last = new
            .unwrap_or_default()
            .iter()
            .rfind(|step| step.is_recovery());
        Ok(last.map(|step| (named.clone(), step.fields().signed_at)))
    }

    fn take(
        &mut self,
        account: &AccountId,
        statement: &SignedRootKeyStatement,
        changes: &[&[u8]],
        keyring: &HubKeyring,
        now: UnixTime,
        agreed: Option<(Agreed, &VerifyingKey)>,
    ) -> Result<VerifiedRootKeyStatement, Error> {
        let (verified, chain) = self.follow(account, statement, changes, keyring, now, agreed)?;
        if let Some(chain) = chain {
            self.pins.insert(*account, chain);
        }
        Ok(verified)
    }

    /// The statement, and the chain that takes the place of the pin, or `None`
    /// if the pin stays.
    fn follow(
        &self,
        account: &AccountId,
        statement: &SignedRootKeyStatement,
        changes: &[&[u8]],
        keyring: &HubKeyring,
        now: UnixTime,
        agreed: Option<(Agreed, &VerifyingKey)>,
    ) -> Result<(VerifiedRootKeyStatement, Option<RootKeyChain>), Error> {
        let verified = statement.verify(keyring, now)?;
        let s = verified.contents();
        if s.account != *account {
            return Err(Error::WrongAccount);
        }
        let agreed = match agreed {
            Some((agreed, key)) if *key != s.root_key => return Err(agreed.error()),
            agreed => agreed.map(|(agreed, _)| agreed),
        };
        let audience = Audience::of(keyring.root_key());
        let served = || RootKeyChain::verify(account, &s.root_key, changes, &audience, now);
        let pinned = self.pins.get(account);
        let chain = match pinned {
            None => served()?,
            Some(pinned) if pinned.root_key == s.root_key => {
                let taken = pinned.changes.is_empty().then(served);
                let Some(Ok(chain)) = taken else {
                    return Ok((verified, None));
                };
                chain
            }
            Some(pinned) if pinned.keys().any(|key| *key == s.root_key) => {
                return Err(Error::Expired);
            }
            Some(_) if changes.is_empty() => return Err(Error::RootKeyChanged),
            Some(_) => served()?,
        };
        let new = match pinned {
            None => chain.changes(),
            Some(pinned) => chain.since(pinned).ok_or(Error::RootKeyChanged)?,
        };
        for step in new {
            let needed = match step {
                RootKeyStep::Change(_) => continue,
                RootKeyStep::Replacement(_) => Agreed::ToReplacement,
                RootKeyStep::Recovery(_) => Agreed::ToRecovery,
            };
            if agreed != Some(needed) {
                return Err(needed.error());
            }
        }
        Ok((verified, Some(chain)))
    }

    /// The pinned root key of `account`: the current one of its chain.
    pub fn root_key(&self, account: &AccountId) -> Option<&VerifyingKey> {
        self.chain(account).map(RootKeyChain::root_key)
    }

    /// The pinned chain of `account`, to store.
    pub fn chain(&self, account: &AccountId) -> Option<&RootKeyChain> {
        self.pins.get(account)
    }

    /// Every pinned chain with its account, to store.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (&AccountId, &RootKeyChain)> {
        self.pins.iter()
    }
}
