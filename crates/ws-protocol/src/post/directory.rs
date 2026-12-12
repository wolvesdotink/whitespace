//! The key directory's answers a verifier holds, one per key.

use std::collections::BTreeMap;

use ws_crypto::VerifyingKey;

use crate::{AccountId, Error, KeyId, UnixTime};

/// Whether the hub recorded the revocation of a key, and when (identity
/// protocol, section 9.4).
///
/// There is no default: the caller states what the directory answered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum KeyStatus {
    /// The directory answered that the hub recorded no revocation of the
    /// key.
    Active,
    /// The directory answered that the hub recorded the revocation of the
    /// key at this time.
    RevokedAt(UnixTime),
}

/// What the key directory says about one device key: the key, the
/// account it acts for and its [`KeyStatus`].
/// [`DirectoryAnswers::device_key`] returns it.
#[derive(Debug, Clone, Copy)]
pub struct DeviceKeyStanding<'a> {
    key: &'a VerifyingKey,
    account: AccountId,
    status: KeyStatus,
}

impl<'a> DeviceKeyStanding<'a> {
    /// The verifying key.
    pub const fn key(&self) -> &'a VerifyingKey {
        self.key
    }

    /// The account the key acts for.
    pub const fn account(&self) -> AccountId {
        self.account
    }

    /// Whether, and when, the hub recorded the key's revocation.
    pub const fn status(&self) -> KeyStatus {
        self.status
    }

    /// Checks that an envelope the hub first received at `received_at`
    /// counts: the key was not revoked at that time.
    ///
    /// # Errors
    ///
    /// [`Error::WrongSigner`] if the hub recorded the revocation at or
    /// before `received_at`.
    pub fn check_received(&self, received_at: UnixTime) -> Result<(), Error> {
        match self.status {
            KeyStatus::RevokedAt(revoked_at) if revoked_at <= received_at => {
                Err(Error::WrongSigner)
            }
            _ => Ok(()),
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Role {
    Device(AccountId),
    HubMedia,
}

#[derive(Debug, Clone, Copy)]
struct Answer<'a> {
    key: &'a VerifyingKey,
    role: Role,
    status: KeyStatus,
}

/// The key directory's answers that a verifier holds for the keys of one
/// post: device keys with the account each acts for, hub media keys, and
/// the status of each.
///
/// The answers are kept by key id, and a later answer for the same key
/// replaces the earlier one, so the directory holds one answer per key
/// and the post and its manifest cannot be checked against two different
/// answers for one key. A key the answers do not list fails with
/// [`Error::WrongSigner`] at the step that looks it up, so a missing
/// answer refuses the post and never counts as a key that is not
/// revoked.
///
/// # What the caller must have checked
///
/// Each answer the caller adds is signature-authenticated key standing
/// within the directory's freshness bound for that key, also when the hub
/// supplied the answer directly (section 11 of the specification). This
/// type cannot check that: it holds no signature and no time of the
/// answer. A caller that cannot obtain such an answer for a key refuses
/// the post at the step that looks the key up, which it does by leaving
/// the key out.
///
/// [`directory_answers`](crate::directory::directory_answers) builds this
/// value from a verified hub keyring and verified key standing answers,
/// and checks the freshness bound of `docs/protocol/directory.md` at the
/// time it is given, so a caller that uses it meets this duty.
#[derive(Debug, Clone, Default)]
pub struct DirectoryAnswers<'a> {
    keys: BTreeMap<KeyId, Answer<'a>>,
}

impl<'a> DirectoryAnswers<'a> {
    /// No answers: every lookup fails with [`Error::WrongSigner`].
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds the answer that `key` is a device key of `account`, with the
    /// status `status`. It replaces an earlier answer for the same key.
    #[must_use]
    pub fn with_device_key(
        mut self,
        key: &'a VerifyingKey,
        account: AccountId,
        status: KeyStatus,
    ) -> Self {
        let answer = Answer {
            key,
            role: Role::Device(account),
            status,
        };
        self.keys.insert(KeyId::of(key), answer);
        self
    }

    /// Adds the answer that `key` is a hub media key, current or earlier,
    /// with the status `status`. It replaces an earlier answer for the
    /// same key.
    #[must_use]
    pub fn with_hub_media_key(mut self, key: &'a VerifyingKey, status: KeyStatus) -> Self {
        let answer = Answer {
            key,
            role: Role::HubMedia,
            status,
        };
        self.keys.insert(KeyId::of(key), answer);
        self
    }

    /// The answer for the device key with key id `id`, or `None` if the
    /// answers list no device key with that id.
    pub fn device_key(&self, id: &KeyId) -> Option<DeviceKeyStanding<'a>> {
        match self.keys.get(id) {
            Some(Answer {
                key,
                role: Role::Device(account),
                status,
            }) => Some(DeviceKeyStanding {
                key,
                account: *account,
                status: *status,
            }),
            _ => None,
        }
    }

    /// The hub media key with key id `id`, for a publication record.
    ///
    /// # Errors
    ///
    /// [`Error::WrongSigner`] if the answers list no hub media key with
    /// that id, or list it as revoked at any time: a record carries no
    /// time of its own signature (section 12.5 of the specification).
    pub fn hub_media_key(&self, id: &KeyId) -> Result<&'a VerifyingKey, Error> {
        match self.keys.get(id) {
            Some(Answer {
                key,
                role: Role::HubMedia,
                status: KeyStatus::Active,
            }) => Ok(key),
            _ => Err(Error::WrongSigner),
        }
    }
}
