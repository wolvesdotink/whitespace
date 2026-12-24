//! The keys around the backup of messages: section 11 of
//! `docs/protocol/messaging.md`. What a backup says is made and read by
//! `Messenger`, which holds neither the root key nor the device key. So an
//! index crosses between the two as the payload of its envelope.

use ws_crypto::EncapsulationKey;
use ws_protocol::UnixTime;
use ws_protocol::backup::{BackupIndex, SealedBackupIndex, VerifiedBackupIndex};
use ws_protocol::identity::{BackupKey, SignedBackupKey, backup_key_pair};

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
        let signed = self.open_signed(sealed, device_key, account, now)?;
        Ok(signed.contents().to_payload_bytes()?)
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
        let key = EncapsulationKey::from_bytes(backup_key).map_err(|_| ErrorCode::InvalidInput)?;
        let signed = self.open_signed(sealed, device_key, account, now)?;
        Ok(signed.signed().seal_to(&key)?.as_bytes().to_vec())
    }
}

impl RootKey {
    fn open_signed(
        &self,
        sealed: &[u8],
        device_key: &[u8],
        account: &[u8],
        now: u64,
    ) -> Result<VerifiedBackupIndex> {
        let account = encoding::account(account)?;
        let device_key = identity_device_key(device_key)?;
        let signed =
            SealedBackupIndex::from_bytes(sealed)?.open(&backup_key_pair(self.signing_key())?)?;
        Ok(signed.verify(&device_key, &account, UnixTime::from_secs(now))?)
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
