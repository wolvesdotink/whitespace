//! The backup keys of an account's earlier root keys, sealed for its current
//! one: section 21.8 of `docs/protocol/identity.md`.
//!
//! After a root key change the account's backups are still sealed to the
//! backup key of the root key before. The device that made the change seals
//! them anew. In case it stops halfway, the hub keeps the earlier backup keys
//! for a later device, and can open none.

use ws_crypto::{
    DecapsulationKey, KEM_SEED_LEN, SEAL_OVERHEAD, SigningKey, SymmetricKey, derive_key,
};
use zeroize::Zeroizing;

use crate::{
    AccountId, Error, KeyId,
    codec::{Reader, Writer},
    identity::{BACKUP_KEY_ALGORITHM, ROOT_KEY_ALGORITHM},
    limits::MAX_ROOT_KEY_CHANGES,
};

/// The version of the sealed form this crate reads and writes.
pub const EARLIER_BACKUPS_VERSION: u8 = 1;

/// The context of the key derivation that turns the seed of the root key into
/// the key that seals the earlier backup keys.
pub const EARLIER_BACKUPS_CONTEXT: &str = "whitespace/identity/v1/earlier-backups";

/// The backup keys of an account's earlier root keys, sealed under a key that
/// only its current root key gives.
///
/// Nobody else can make one that opens, so it has no signature.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EarlierBackups {
    bytes: Vec<u8>,
    account: AccountId,
    key_id: KeyId,
}

fn sealing_key(root_key: &SigningKey) -> Result<SymmetricKey, Error> {
    if root_key.algorithm() != ROOT_KEY_ALGORITHM {
        return Err(Error::UnsupportedAlgorithm);
    }
    Ok(derive_key(
        EARLIER_BACKUPS_CONTEXT,
        &[root_key.export_seed()],
    ))
}

/// The open part, which is also the associated data.
fn open_part(account: &AccountId, key_id: &KeyId) -> Vec<u8> {
    let mut w = Writer::new();
    w.u8(EARLIER_BACKUPS_VERSION);
    w.bytes(account.as_bytes());
    w.bytes(key_id.as_bytes());
    w.into_vec()
}

impl EarlierBackups {
    /// Seals `pairs` for `root_key`, the new root key of `account`: the backup
    /// key of the root key before it, then those that the device opened from
    /// the hub's copy for that one, newest first.
    ///
    /// A pair that stands twice is sealed once, and of more than
    /// [`MAX_ROOT_KEY_CHANGES`] only the first are. Whoever had the root key
    /// before could have filled the copy, and an error here would keep the
    /// owner from replacing it.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `root_key` is not ML-DSA-87 or a
    /// pair is not ML-KEM-1024, [`Error::Malformed`] without a pair, and
    /// [`Error::Signing`] if the random source fails.
    pub fn seal(
        account: AccountId,
        root_key: &SigningKey,
        pairs: &[DecapsulationKey],
    ) -> Result<Self, Error> {
        let key = sealing_key(root_key)?;
        if pairs.is_empty() {
            return Err(Error::Malformed);
        }
        // As long as it gets, so that no seed stays behind in a buffer.
        let mut seeds = Zeroizing::new(Vec::with_capacity(MAX_ROOT_KEY_CHANGES * KEM_SEED_LEN));
        for pair in pairs {
            if pair.algorithm() != BACKUP_KEY_ALGORITHM {
                return Err(Error::UnsupportedAlgorithm);
            }
            let (held, _) = seeds.as_chunks::<KEM_SEED_LEN>();
            if held.len() < MAX_ROOT_KEY_CHANGES && !held.contains(pair.export_seed()) {
                seeds.extend_from_slice(pair.export_seed());
            }
        }
        let key_id = KeyId::of(root_key.verifying_key());
        let mut bytes = open_part(&account, &key_id);
        let sealed = key.seal(&seeds, &bytes).map_err(|_| Error::Signing)?;
        bytes.extend_from_slice(&sealed);
        Ok(Self {
            bytes,
            account,
            key_id,
        })
    }

    /// Reads the sealed form. It says nothing about whether it opens.
    ///
    /// # Errors
    ///
    /// [`Error::UnknownVersion`] for another version, [`Error::OverLimit`] for
    /// more than [`MAX_ROOT_KEY_CHANGES`] keys, and [`Error::Malformed`] for
    /// none, for a part of one and for bytes that are missing.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != EARLIER_BACKUPS_VERSION {
            return Err(Error::UnknownVersion);
        }
        let account = AccountId::from_bytes(r.array()?);
        let key_id = KeyId::from_bytes(r.array()?);
        r.bytes(SEAL_OVERHEAD)?;
        let seeds = r.remaining().len();
        if seeds > MAX_ROOT_KEY_CHANGES * KEM_SEED_LEN {
            return Err(Error::OverLimit);
        }
        if seeds == 0 || !seeds.is_multiple_of(KEM_SEED_LEN) {
            return Err(Error::Malformed);
        }
        Ok(Self {
            bytes: bytes.to_vec(),
            account,
            key_id,
        })
    }

    /// The sealed form, as the hub keeps it.
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// The account whose backups the keys open.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// The key id of the root key that opens it.
    pub fn key_id(&self) -> KeyId {
        self.key_id
    }

    /// How many backup keys it holds, by its length: anybody can tell, and the
    /// sealed part cannot say otherwise.
    pub fn keys(&self) -> usize {
        let open_part = open_part(&self.account, &self.key_id).len();
        let seeds = self.bytes.len().saturating_sub(open_part);
        seeds.saturating_sub(SEAL_OVERHEAD) / KEM_SEED_LEN
    }

    /// The earlier backup keys of `account`, newest first. The caller drops
    /// them, which wipes them, with the root key.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `root_key` is not ML-DSA-87,
    /// [`Error::WrongAccount`] for the keys of another account,
    /// [`Error::WrongSigner`] if they are sealed for another root key, and
    /// [`Error::BadSignature`] if they do not open.
    pub fn open(
        &self,
        account: &AccountId,
        root_key: &SigningKey,
    ) -> Result<Vec<DecapsulationKey>, Error> {
        let key = sealing_key(root_key)?;
        if self.account != *account {
            return Err(Error::WrongAccount);
        }
        if self.key_id != KeyId::of(root_key.verifying_key()) {
            return Err(Error::WrongSigner);
        }
        let open_part = open_part(&self.account, &self.key_id);
        let sealed = self.bytes.get(open_part.len()..).ok_or(Error::Malformed)?;
        let seeds = key
            .open(sealed, &open_part)
            .map(Zeroizing::new)
            .map_err(|_| Error::BadSignature)?;
        let (seeds, _) = seeds.as_chunks::<KEM_SEED_LEN>();
        Ok(seeds
            .iter()
            .map(|seed| DecapsulationKey::from_random_seed(BACKUP_KEY_ALGORITHM, seed))
            .collect())
    }
}
