//! The key that a person's devices seal their backups to: section 11.2 of
//! `docs/protocol/messaging.md`.
//!
//! Both halves come from the recovery phrase, through [`backup_key_pair`].
//! A device keeps the public half alone, so what it holds opens no backup.
//! The [`BackupKey`] statement, signed by the root key, tells the person's
//! other devices which key that is.

use ws_crypto::{
    DecapsulationKey, EncapsulationKey, KEM_SEED_LEN, KemAlgorithm, SigningKey, VerifyingKey,
    derive_key,
};
use zeroize::Zeroizing;

use crate::{
    AccountId, Error, UnixTime,
    codec::{Reader, Writer},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    identity::ROOT_KEY_ALGORITHM,
    ids::check_not_future,
    object::{Extension, read_extensions, write_extensions},
};

/// The backup key payload version this crate reads and writes.
pub const BACKUP_KEY_VERSION: u8 = 1;

/// The only parameter set of a backup key: ML-KEM-1024.
pub const BACKUP_KEY_ALGORITHM: KemAlgorithm = KemAlgorithm::MlKem1024;

/// The context of the key derivation that turns the seed of the root key
/// into the seed of the backup key pair.
pub const BACKUP_KEY_CONTEXT: &str = "whitespace/messaging/v1/backup-key";

/// Length of an encoded ML-KEM-1024 encapsulation key, tag byte included.
const ENCAPSULATION_KEY_LEN: usize = BACKUP_KEY_ALGORITHM.encapsulation_key_len();

/// `ws-crypto` tag byte of an ML-KEM-1024 encapsulation key.
const ML_KEM_1024_ENCAPSULATION_KEY_TAG: u8 = 0x21;

/// The backup key pair of the recovery phrase that gives `root_key`.
///
/// The same phrase always gives the same pair. Only a device that has the
/// phrase can call this: it keeps the encapsulation key, and wipes the pair
/// together with the root key once it opened what it wants to restore.
///
/// # Errors
///
/// [`Error::UnsupportedAlgorithm`] if `root_key` is not ML-DSA-87.
pub fn backup_key_pair(root_key: &SigningKey) -> Result<DecapsulationKey, Error> {
    if root_key.algorithm() != ROOT_KEY_ALGORITHM {
        return Err(Error::UnsupportedAlgorithm);
    }
    let halves =
        [1u8, 2].map(|half| derive_key(BACKUP_KEY_CONTEXT, &[root_key.export_seed(), &[half]]));
    let mut seed = Zeroizing::new([0u8; KEM_SEED_LEN]);
    let derived = halves.iter().flat_map(|half| half.export_bytes());
    for (byte, derived) in seed.iter_mut().zip(derived) {
        *byte = *derived;
    }
    Ok(DecapsulationKey::from_random_seed(
        BACKUP_KEY_ALGORITHM,
        &seed,
    ))
}

/// The statement, signed by the root key, that the account's devices seal
/// their backups to an ML-KEM-1024 key.
///
/// It does not expire. It stops counting when the root key that signed it is
/// replaced, or when the same root key signs one with a higher number.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackupKey {
    account: AccountId,
    key: EncapsulationKey,
    number: u32,
    signed_at: UnixTime,
    extensions: Vec<Extension>,
}

/// A backup key envelope that has not been verified.
pub type SignedBackupKey = Signed<BackupKey>;

/// A backup key whose signature, account and order have been verified.
pub type VerifiedBackupKey = Verified<BackupKey>;

impl BackupKey {
    /// Builds the statement with no extensions. `number` is 1 for the first
    /// statement of a root key, and one more than the last one's after it.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `key` is not ML-KEM-1024, and
    /// [`Error::Malformed`] if `number` is 0.
    pub fn new(
        account: AccountId,
        key: &EncapsulationKey,
        number: u32,
        signed_at: UnixTime,
    ) -> Result<Self, Error> {
        if key.algorithm() != BACKUP_KEY_ALGORITHM {
            return Err(Error::UnsupportedAlgorithm);
        }
        if number == 0 {
            return Err(Error::Malformed);
        }
        Ok(Self {
            account,
            key: key.clone(),
            number,
            signed_at,
            extensions: Vec::new(),
        })
    }

    /// The account whose devices seal to the key.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// The key to seal to.
    pub fn key(&self) -> &EncapsulationKey {
        &self.key
    }

    /// The place of the statement among those of the same root key, from 1.
    pub fn number(&self) -> u32 {
        self.number
    }

    /// When the root key signed the statement, by the signer's clock.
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

    /// Signs the statement with the account's root key.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `root_key` is not ML-DSA-87, and
    /// [`Error::Signing`] if signing fails.
    pub fn sign(&self, root_key: &SigningKey) -> Result<SignedBackupKey, Error> {
        envelope::sign(self, root_key)
    }
}

impl Sealed for BackupKey {}

impl Codec for BackupKey {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(BACKUP_KEY_VERSION);
        w.bytes(self.account.as_bytes());
        w.bytes(self.key.as_bytes());
        w.u32(self.number);
        w.u64(self.signed_at.as_secs());
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != BACKUP_KEY_VERSION {
            return Err(Error::UnknownVersion);
        }
        let account = AccountId::from_bytes(r.array()?);
        let key = r.bytes(ENCAPSULATION_KEY_LEN)?;
        if key.first() != Some(&ML_KEM_1024_ENCAPSULATION_KEY_TAG) {
            return Err(Error::UnsupportedAlgorithm);
        }
        let key = EncapsulationKey::from_bytes(key).map_err(|_| Error::Malformed)?;
        let number = r.u32()?;
        if number == 0 {
            return Err(Error::Malformed);
        }
        let signed_at = UnixTime::from_secs(r.u64()?);
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            account,
            key,
            number,
            signed_at,
            extensions,
        })
    }
}

impl Structure for BackupKey {
    const STRUCTURE_TYPE: StructureType = StructureType::BackupKey;
}

impl Signed<BackupKey> {
    /// Verifies the statement against `root_key`, the current root key of
    /// `account`. `held` is the statement of the same root key that the
    /// verifier holds already, if any: an older one never takes its place.
    ///
    /// # Errors
    ///
    /// The envelope errors, the payload errors, then
    /// [`Error::WrongAccount`], [`Error::NotYetValid`], and
    /// [`Error::BrokenChain`] for a number below the held one's, or for the
    /// same number with another key.
    pub fn verify(
        &self,
        root_key: &VerifyingKey,
        account: &AccountId,
        held: Option<&BackupKey>,
        now: UnixTime,
    ) -> Result<VerifiedBackupKey, Error> {
        let statement = envelope::open(self, root_key)?;
        if statement.account != *account {
            return Err(Error::WrongAccount);
        }
        check_not_future(statement.signed_at, now)?;
        if held.is_some_and(|held| {
            statement.number < held.number
                || (statement.number == held.number && statement.key != held.key)
        }) {
            return Err(Error::BrokenChain);
        }
        Ok(Verified::new(self.clone(), statement))
    }
}
