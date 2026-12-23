//! The MLS state of a device, sealed at rest.

use std::cell::RefCell;
use std::collections::BTreeMap;

use openmls::prelude::KeyPackageRef;
use openmls_libcrux_crypto::CryptoProvider;
use openmls_traits::OpenMlsProvider;
use openmls_traits::storage::CURRENT_VERSION;
use serde::{Serialize, de::DeserializeOwned};
use ws_crypto::{SignatureAlgorithm, SigningKey, SymmetricKey, derive_key};
use zeroize::Zeroizing;

use crate::{CERTIFICATE_EXTENSION_TYPE_ID, MlsIdentity};

mod storage_provider;

/// The context string that derives a record's name.
const NAME_CONTEXT: &str = "whitespace/messaging/v1/state-record-name";

/// The context string that derives the key that seals the records.
const SEAL_CONTEXT: &str = "whitespace/messaging/v1/state-record";

/// The one record whose name does not depend on the key, so that a wrong key
/// is refused and does not look like an empty store.
const HEAD: RecordName = [0; 32];

/// The layout of the records: this crate's version, then OpenMLS's.
const FORMAT: (u16, u16) = (1, CURRENT_VERSION);

/// The name of a record: 32 bytes that say nothing about what it holds.
pub type RecordName = [u8; 32];

/// Reads the records that the platform keeps: rows of a database on a phone,
/// a copy in memory of an IndexedDB store in a browser.
pub trait Records {
    /// The bytes last written under `name`, or `None` if there are none.
    ///
    /// # Errors
    ///
    /// [`StateError::Read`] if the platform cannot tell. A failure must never
    /// be answered with `None`, which means that the state does not exist.
    fn read(&self, name: &RecordName) -> Result<Option<Vec<u8>>, StateError>;
}

/// What one operation changes in the store. The platform writes all of it or
/// nothing.
#[derive(Clone)]
pub struct Changes(BTreeMap<RecordName, Option<Vec<u8>>>);

impl Changes {
    /// Each record that changes: its new bytes, or `None` for one to delete.
    pub fn iter(&self) -> impl Iterator<Item = (&RecordName, Option<&[u8]>)> {
        self.0.iter().map(|(name, value)| (name, value.as_deref()))
    }
}

/// Why the state of a device could not be read or changed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum StateError {
    /// The platform could not read a record.
    #[error("the platform could not read the store: {0}")]
    Read(String),
    /// A record does not open: the key is wrong, or its bytes were changed
    /// or belong to another record.
    #[error("a record was changed, moved or sealed with another key")]
    Refused,
    /// A record opens, but this version does not store such a value.
    #[error("a record does not hold what this version stores")]
    Format,
    /// The random source failed.
    #[error("the random source failed")]
    Random,
}

/// The OpenMLS provider of a device: libcrux for the algorithms, and sealed
/// records for the groups, the device's MLS identity and the private keys of
/// its key packages.
///
/// # One operation is one write
///
/// Nothing an operation changes reaches the platform by itself. The changes
/// stay here, already sealed, and later reads see them. The caller:
///
/// 1. runs one whole operation, such as processing a commit, checking it and
///    merging it;
/// 2. writes all of [`changes`](Self::changes) in one transaction that is
///    durable when it returns, together with what belongs to the operation in
///    the app's own store, such as the decrypted message;
/// 3. calls [`saved`](Self::saved);
/// 4. only then sends to the hub or acknowledges.
///
/// So these are on disk before the hub hears of them: the private keys of a
/// key package it stores, the pending commit it orders, the advanced sender
/// ratchet of a message it delivers, and the new state with the plaintext of
/// an entry it may delete.
///
/// If the write fails, [`changes`](Self::changes) gives the same records
/// again. If OpenMLS returns an error, the state and the groups in memory may
/// hold half an operation: drop both, open the state and load the groups
/// again. A crash at any point does the same.
///
/// # What the platform must do
///
/// - Write a set of changes entirely or not at all, also through a crash.
/// - Write one set at a time: take the next [`changes`](Self::changes) only
///   after [`saved`](Self::saved) or a failed write. Sets that overlap can
///   bring back a deleted secret or an older ratchet.
/// - Where [`Records`] reads a copy in memory, change the copy after the
///   durable write succeeded and before [`saved`](Self::saved).
/// - Keep one value per name. A write replaces the value and a delete removes
///   it, with no history, no soft delete and no backup of the store.
/// - Open the state once at a time. Two open states, such as two browser tabs
///   or an app and its notification extension, overwrite each other's
///   ratchets.
/// - Keep the key outside the store, where a backup does not copy it.
///
/// # Deletion
///
/// Forward secrecy rests on it. A group has one record of each kind, so a
/// merge overwrites the secrets of the epoch before, and a used key package
/// goes with the operation that used it. The caller must do the rest: delete
/// a group with `MlsGroup::delete` once this device is out of it, or before
/// it joins the same group again, and call
/// [`forget_key_package`](Self::forget_key_package) for a package whose
/// welcome can no longer come. One kind of old secret stays: OpenMLS keeps
/// the resumption secrets of the last 32 epochs of a group this device
/// created. They open no message, and no Whitespace commit uses them.
///
/// Nobody can promise that the bytes of a deleted record are gone from a
/// database journal, a file system snapshot or a flash disk. Whoever finds
/// them there still needs the key.
///
/// # What the store shows and does not show
///
/// Names are keyed hashes and values are sealed, each to its name. A reader
/// without the key learns how many records there are, how long each is, and
/// which ones change together and when. The length of a group's largest record
/// shows roughly how many members it has.
///
/// A writer without the key can delete a record, which then reads as absent,
/// or put back older bytes of the same record. Neither is detected.
///
/// # An old copy of the store
///
/// An old copy opens with the same key, and this type cannot tell. If one
/// comes back:
///
/// - A message sent from it can reuse a generation, and so an AES-256-GCM key.
///   MLS mixes four fresh random bytes into the nonce of each message (RFC
///   9420, section 6.3.1), so two such messages share a nonce with
///   probability 2^-32. Only then does anything leak: how the two plaintexts
///   differ, and the key that authenticates the ciphertexts of that one
///   generation. The message key does not, and a forged message still lacks
///   the sender's signature.
/// - Members that read the first message refuse the second.
/// - A group that went on since the copy was made is lost to the device when
///   the hub has deleted the commits it acknowledged, or when one of them was
///   its own, which it cannot process. It is stuck until it is removed and
///   added again.
/// - The device can sign a second commit for an epoch it already left. An
///   honest hub refuses it; a hostile one can split the group with it.
/// - An MLS identity that was replaced since is back, and matches no leaf.
/// - Secrets deleted since the copy was made are back, and with them the
///   ability to read what was sent to the device in the meantime.
///
/// So the app keeps the store out of backups, and a restored device starts
/// with new keys (messaging section 11.3).
pub struct DeviceState<R> {
    crypto: CryptoProvider,
    records: R,
    key: SymmetricKey,
    seal: SymmetricKey,
    pending: RefCell<BTreeMap<RecordName, Option<Vec<u8>>>>,
    /// The last read or write that failed. OpenMLS can turn one into an error
    /// that looks like a bad message.
    failure: RefCell<Option<StateError>>,
}

/// What a record holds. The number is part of its name and never changes.
#[derive(Clone, Copy)]
#[repr(u8)]
pub(crate) enum Kind {
    Identity = 1,
    KeyPackage = 2,
    KeptKeyPackage = 3,
    SignatureKeyPair = 4,
    EncryptionKeyPair = 5,
    Psk = 6,
    JoinConfig = 7,
    OwnLeafNodes = 8,
    Proposals = 9,
    Tree = 10,
    InterimTranscriptHash = 11,
    GroupContext = 12,
    ConfirmationTag = 13,
    GroupState = 14,
    MessageSecrets = 15,
    ResumptionPsks = 16,
    OwnLeafIndex = 17,
    EpochSecrets = 18,
    EpochKeyPairs = 19,
    // Those of `Messenger`.
    Published = 20,
    QueuePosition = 21,
    Conversation = 22,
    Request = 23,
    Seen = 24,
}

impl<R: Records> DeviceState<R> {
    /// Opens the state in `records` with `key`, which seals
    /// nothing else: one of [`SymmetricKey::generate`], or one that
    /// [`derive_key`] makes of a secret of the device under a context of its own. A store without a
    /// state gets a new, empty one.
    ///
    /// # Errors
    ///
    /// [`StateError::Refused`] if the state was made with another key, and
    /// [`StateError::Format`] if another version of this crate or of OpenMLS
    /// wrote it in a layout this one does not read.
    pub fn open(key: &SymmetricKey, records: R) -> Result<Self, StateError> {
        let state = Self {
            crypto: CryptoProvider::new().map_err(|_| StateError::Random)?,
            records,
            key: SymmetricKey::from_random_bytes(key.export_bytes()),
            seal: derive_key(SEAL_CONTEXT, &[key.export_bytes()]),
            pending: RefCell::default(),
            failure: RefCell::default(),
        };
        match state.read(&HEAD)? {
            None => state.write(HEAD, &FORMAT)?,
            Some(FORMAT) => {}
            Some(_) => return Err(StateError::Format),
        }
        Ok(state)
    }

    /// Everything that changed and is not [`saved`](Self::saved) yet.
    pub fn changes(&self) -> Changes {
        Changes(self.pending.borrow().clone())
    }

    /// Says that the platform wrote `changes`. What changed after they were
    /// taken stays for the next write.
    pub fn saved(&self, changes: &Changes) {
        // Each seal draws a nonce, so equal bytes are the same write. Two
        // deletes are equal too, and with one set written at a time the
        // record is gone after either.
        self.pending
            .borrow_mut()
            .retain(|name, value| changes.0.get(name) != Some(value));
    }

    /// Forgets everything that changed since the last [`saved`](Self::saved).
    pub(crate) fn discard(&self) {
        self.pending.borrow_mut().clear();
    }

    /// The last failure of the store since the last call.
    pub(crate) fn take_failure(&self) -> Option<StateError> {
        self.failure.borrow_mut().take()
    }

    fn failed(&self, error: StateError) -> StateError {
        *self.failure.borrow_mut() = Some(error.clone());
        error
    }

    /// Stores the MLS identity of this device, in place of an earlier one.
    ///
    /// # Errors
    ///
    /// [`StateError::Random`], and [`StateError::Format`] for an identity
    /// without the certificate extension.
    pub fn set_identity(&self, identity: &MlsIdentity) -> Result<(), StateError> {
        let certificate = identity
            .leaf_extensions
            .unknown(CERTIFICATE_EXTENSION_TYPE_ID)
            .ok_or(StateError::Format)?;
        let account = identity.credential.credential.serialized_content();
        let stored = (identity.signer.seed(), account, &certificate.0);
        self.put(Kind::Identity, &(), &stored)
    }

    /// The MLS identity of this device, or `None` before the first
    /// [`set_identity`](Self::set_identity).
    ///
    /// # Errors
    ///
    /// [`StateError`] if the record cannot be read.
    pub fn identity(&self) -> Result<Option<MlsIdentity>, StateError> {
        let Some((seed, account, certificate)) =
            self.get::<([u8; 32], Vec<u8>, Vec<u8>)>(Kind::Identity, &())?
        else {
            return Ok(None);
        };
        let seed = Zeroizing::new(seed);
        let key = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa87, &seed);
        MlsIdentity::from_parts(key, account, certificate)
            .map(Some)
            .map_err(|_| StateError::Format)
    }

    /// Keeps the private keys of a key package when a welcome uses it, until
    /// [`forget_key_package`](Self::forget_key_package). The last-resort
    /// package needs this: nothing in it says that it is one (messaging
    /// section 6.3), so OpenMLS deletes it like any other.
    ///
    /// # Errors
    ///
    /// [`StateError::Random`].
    pub fn keep_key_package(&self, package: &KeyPackageRef) -> Result<(), StateError> {
        self.put(Kind::KeptKeyPackage, package, &true)
    }

    /// Deletes the private keys of a key package, also of a kept one.
    ///
    /// # Errors
    ///
    /// [`StateError::Format`] if the reference cannot be encoded.
    pub fn forget_key_package(&self, package: &KeyPackageRef) -> Result<(), StateError> {
        self.remove(Kind::KeptKeyPackage, package)?;
        self.remove(Kind::KeyPackage, package)
    }

    pub(crate) fn put(
        &self,
        kind: Kind,
        id: &impl Serialize,
        value: &impl Serialize,
    ) -> Result<(), StateError> {
        self.write(self.name(kind, id)?, value)
    }

    pub(crate) fn get<V: DeserializeOwned>(
        &self,
        kind: Kind,
        id: &impl Serialize,
    ) -> Result<Option<V>, StateError> {
        self.read(&self.name(kind, id)?)
    }

    pub(crate) fn remove(&self, kind: Kind, id: &impl Serialize) -> Result<(), StateError> {
        let name = self.name(kind, id)?;
        self.pending.borrow_mut().insert(name, None);
        Ok(())
    }

    /// The key and the kind have fixed lengths, so no two records share a
    /// name.
    fn name(&self, kind: Kind, id: &impl Serialize) -> Result<RecordName, StateError> {
        let id = serde_json::to_vec(id).map_err(|_| StateError::Format)?;
        let parts: [&[u8]; 3] = [self.key.export_bytes(), &[kind as u8], &id];
        Ok(*derive_key(NAME_CONTEXT, &parts).export_bytes())
    }

    fn write(&self, name: RecordName, value: &impl Serialize) -> Result<(), StateError> {
        let value = Zeroizing::new(serde_json::to_vec(value).map_err(|_| StateError::Format)?);
        let sealed = self
            .seal
            .seal(&value, &name)
            .map_err(|_| self.failed(StateError::Random))?;
        self.pending.borrow_mut().insert(name, Some(sealed));
        Ok(())
    }

    fn read<V: DeserializeOwned>(&self, name: &RecordName) -> Result<Option<V>, StateError> {
        let pending = self.pending.borrow().get(name).cloned();
        let sealed = match pending {
            Some(changed) => changed,
            None => self.records.read(name).map_err(|e| self.failed(e))?,
        };
        let Some(sealed) = sealed else {
            return Ok(None);
        };
        let value = self
            .seal
            .open(&sealed, name)
            .map_err(|_| self.failed(StateError::Refused))?;
        serde_json::from_slice(&Zeroizing::new(value))
            .map(Some)
            .map_err(|_| self.failed(StateError::Format))
    }
}

impl<R: Records> OpenMlsProvider for DeviceState<R> {
    type CryptoProvider = CryptoProvider;
    type RandProvider = CryptoProvider;
    type StorageProvider = Self;

    fn storage(&self) -> &Self {
        self
    }

    fn crypto(&self) -> &CryptoProvider {
        &self.crypto
    }

    fn rand(&self) -> &CryptoProvider {
        &self.crypto
    }
}
