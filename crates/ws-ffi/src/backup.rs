//! The keys around the backup of messages: section 11 of
//! `docs/protocol/messaging.md`. What a backup says is made and read by
//! `Messenger`, which holds neither the root key nor the device key. So an
//! index crosses between the two as the payload of its envelope.

use core::fmt;

use ws_crypto::{ContentHash, DecapsulationKey, EncapsulationKey};
use ws_protocol::backup::{BackupIndex, SealedBackupIndex, VerifiedBackupIndex};
use ws_protocol::identity::{BackupKey, EarlierBackups, SignedBackupKey, backup_key_pair};
use ws_protocol::{AccountId, UnixTime};

use crate::encoding::{self, base64url};
use crate::error::{ErrorCode, Result};
use crate::{RootKey, Session, SignedStatement, ViewerState, identity_device_key};

/// The key that the devices of an account seal their backups to, from the
/// statement that holds.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "uniffi", derive(uniffi::Record))]
pub struct HeldBackupKey {
    /// The encoded ML-KEM-1024 key, for
    /// [`Session::seal_backup`](crate::Session::seal_backup).
    pub key: Vec<u8>,
    /// The place of the statement among those of the same root key.
    pub number: u32,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl RootKey {
    /// The public half of the backup key pair that the recovery phrase of
    /// this root key gives, encoded.
    ///
    /// # Errors
    ///
    /// None for a root key that this crate made.
    pub fn backup_key(&self) -> Result<Vec<u8>> {
        let pair = backup_key_pair(self.signing_key())?;
        Ok(pair.encapsulation_key().as_bytes().to_vec())
    }

    /// Signs which key the devices of `account` seal their backups to: the
    /// one of [`backup_key`](Self::backup_key). Returns the envelope and the
    /// JSON body of `PUT /identity/backup-key`.
    ///
    /// `number` is 1 for the first statement of this root key, and one more
    /// than that of the last one after it. `signed_at` is the device's clock.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for an account that is not
    /// 16 bytes, [`Malformed`](ErrorCode::Malformed) for the number 0, and
    /// the signing errors.
    pub fn sign_backup_key(
        &self,
        account: &[u8],
        number: u32,
        signed_at: u64,
    ) -> Result<SignedStatement> {
        let account = encoding::account(account)?;
        let pair = backup_key_pair(self.signing_key())?;
        let signed_at = UnixTime::from_secs(signed_at);
        let signed = BackupKey::new(account, pair.encapsulation_key(), number, signed_at)?
            .sign(self.signing_key())?;
        let envelope = signed.as_bytes().to_vec();
        let body = format!("{{\"statement\":\"{}\"}}", base64url(&envelope));
        Ok(SignedStatement { envelope, body })
    }

    /// Opens the index of a backup that a device of `account` wrote, as the
    /// hub served it, and returns its payload for `Messenger::read_index`.
    ///
    /// `device_key` is the encoded key of that device, which the directory
    /// says acts or acted for the account
    /// ([`ViewerState::key_standings`](crate::ViewerState::key_standings)).
    ///
    /// # Errors
    ///
    /// [`BadSignature`](ErrorCode::BadSignature) for an index sealed to the
    /// key of another phrase, [`InvalidInput`](ErrorCode::InvalidInput), and
    /// the errors of messaging section 11.3.
    pub fn open_backup(
        &self,
        sealed: &[u8],
        device_key: &[u8],
        account: &[u8],
        now: u64,
    ) -> Result<Vec<u8>> {
        self.backup_keys(account, None)?
            .open(sealed, device_key, now)
    }

    /// Seals an index that [`open_backup`](Self::open_backup) opens, with the
    /// same arguments, to `backup_key`: that of the phrase that takes the
    /// place of this one. The signature of the device stays as it is.
    ///
    /// # Errors
    ///
    /// Those of [`open_backup`](Self::open_backup), and
    /// [`InvalidInput`](ErrorCode::InvalidInput) for a key that does not decode.
    pub fn reseal_backup(
        &self,
        sealed: &[u8],
        device_key: &[u8],
        account: &[u8],
        now: u64,
        backup_key: &[u8],
    ) -> Result<Vec<u8>> {
        self.backup_keys(account, None)?
            .reseal(sealed, device_key, now, backup_key)
    }
}

/// The backup keys of an account that somebody with its root key has in hand:
/// that of the root key itself and those of the root keys before it (identity
/// section 21.8).
///
/// They open every backup of the account and have no stored form. Make them for
/// the act that needs them, and drop them.
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
pub struct BackupKeys {
    account: AccountId,
    /// Newest first.
    pairs: Vec<DecapsulationKey>,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl RootKey {
    /// The backup keys of `account`, whose root key this is. `earlier` is what
    /// the hub keeps sealed for this root key, if anything.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for an account that is not
    /// 16 bytes. For `earlier` the parse errors of identity section 21.8,
    /// [`WrongAccount`](ErrorCode::WrongAccount),
    /// [`WrongSigner`](ErrorCode::WrongSigner) if it is sealed for another
    /// root key, and [`BadSignature`](ErrorCode::BadSignature) if it does not
    /// open. Without `earlier` the call then still gives this root key's own.
    pub fn backup_keys(&self, account: &[u8], earlier: Option<Vec<u8>>) -> Result<BackupKeys> {
        let account = encoding::account(account)?;
        let mut pairs = vec![backup_key_pair(self.signing_key())?];
        if let Some(earlier) = earlier {
            let earlier = EarlierBackups::from_bytes(&earlier)?;
            pairs.extend(earlier.open(&account, self.signing_key())?);
        }
        Ok(BackupKeys { account, pairs })
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl BackupKeys {
    /// All of them, sealed for `new_root_key`, which is about to take the place
    /// of the root key they came from: `earlier_backups` of the change.
    ///
    /// # Errors
    ///
    /// [`SigningFailed`](ErrorCode::SigningFailed) if the random source fails.
    pub fn seal_for(&self, new_root_key: &RootKey) -> Result<Vec<u8>> {
        let sealed = EarlierBackups::seal(self.account, new_root_key.signing_key(), &self.pairs)?;
        Ok(sealed.as_bytes().to_vec())
    }

    /// Opens an index as [`RootKey::open_backup`] does, whichever of the keys
    /// it is sealed to.
    ///
    /// # Errors
    ///
    /// [`BadSignature`](ErrorCode::BadSignature) for an index that is sealed to
    /// none of them, and the other errors of that call.
    pub fn open(&self, sealed: &[u8], device_key: &[u8], now: u64) -> Result<Vec<u8>> {
        let signed = self.open_signed(sealed, device_key, now)?;
        Ok(signed.contents().to_payload_bytes()?)
    }

    /// Seals an index that [`open`](Self::open) opens to `backup_key`, as
    /// [`RootKey::reseal_backup`] does.
    ///
    /// # Errors
    ///
    /// Those of [`open`](Self::open), and
    /// [`InvalidInput`](ErrorCode::InvalidInput) for a key that does not decode.
    pub fn reseal(
        &self,
        sealed: &[u8],
        device_key: &[u8],
        now: u64,
        backup_key: &[u8],
    ) -> Result<Vec<u8>> {
        let key = EncapsulationKey::from_bytes(backup_key).map_err(|_| ErrorCode::InvalidInput)?;
        let signed = self.open_signed(sealed, device_key, now)?;
        Ok(signed.signed().seal_to(&key)?.as_bytes().to_vec())
    }
}

impl BackupKeys {
    fn open_signed(
        &self,
        sealed: &[u8],
        device_key: &[u8],
        now: u64,
    ) -> Result<VerifiedBackupIndex> {
        let device_key = identity_device_key(device_key)?;
        let sealed = SealedBackupIndex::from_bytes(sealed)?;
        let recipient = sealed.recipient();
        let mut pairs = self.pairs.iter();
        let pair = pairs
            .find(|pair| ContentHash::of(pair.encapsulation_key().as_bytes()) == recipient)
            .ok_or(ErrorCode::BadSignature)?;
        let signed = sealed.open(pair)?;
        Ok(signed.verify(&device_key, &self.account, UnixTime::from_secs(now))?)
    }
}

impl fmt::Debug for BackupKeys {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BackupKeys").finish_non_exhaustive()
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Session {
    /// Signs the index of a backup, a payload of `Messenger::write_index`,
    /// and seals it to `backup_key`, from
    /// [`ViewerState::backup_key`](crate::ViewerState::backup_key).
    ///
    /// # Errors
    ///
    /// [`SignedOut`](ErrorCode::SignedOut), the payload errors for bytes that
    /// are no index, [`WrongAccount`](ErrorCode::WrongAccount) for an index
    /// of another account, [`InvalidInput`](ErrorCode::InvalidInput) for a
    /// key that does not decode,
    /// [`UnsupportedAlgorithm`](ErrorCode::UnsupportedAlgorithm) for one that
    /// is not ML-KEM-1024, and the signing errors.
    pub fn seal_backup(&self, payload: &[u8], backup_key: &[u8]) -> Result<Vec<u8>> {
        let index = BackupIndex::from_payload_bytes(payload)?;
        if index.account() != encoding::account(&self.account())? {
            return Err(ErrorCode::WrongAccount.into());
        }
        let key = EncapsulationKey::from_bytes(backup_key).map_err(|_| ErrorCode::InvalidInput)?;
        let signed = self.with_key(|device_key| Ok(index.sign(device_key)?))?;
        Ok(signed.seal_to(&key)?.as_bytes().to_vec())
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl ViewerState {
    /// Verifies a backup key statement of `account` with its pinned root key.
    /// The own account's root key comes from
    /// [`pin_own_root_key`](Self::pin_own_root_key), or from the directory
    /// under that pin.
    ///
    /// `held` is the statement that the device held until now, if any. One
    /// that the pinned root key did not sign no longer counts.
    ///
    /// # Errors
    ///
    /// [`InvalidInput`](ErrorCode::InvalidInput) for an account that is not
    /// 16 bytes or has no pin. [`WrongSigner`](ErrorCode::WrongSigner) for a
    /// statement of a replaced root key, [`BrokenChain`](ErrorCode::BrokenChain)
    /// for one older than the held one, and the other errors of messaging
    /// section 11.2.
    pub fn backup_key(
        &self,
        account: &[u8],
        statement: &[u8],
        held: Option<Vec<u8>>,
        system_time: u64,
    ) -> Result<HeldBackupKey> {
        let account = encoding::account(account)?;
        let (root_key, now) = self.pinned(&account, system_time);
        let root_key = root_key.ok_or(ErrorCode::InvalidInput)?;
        let held = held.and_then(|held| {
            let held = SignedBackupKey::from_bytes(&held).ok()?;
            held.verify(&root_key, &account, None, now).ok()
        });
        let verified = SignedBackupKey::from_bytes(statement)?.verify(
            &root_key,
            &account,
            held.as_ref().map(|held| held.contents()),
            now,
        )?;
        let statement = verified.contents();
        Ok(HeldBackupKey {
            key: statement.key().as_bytes().to_vec(),
            number: statement.number(),
        })
    }
}
