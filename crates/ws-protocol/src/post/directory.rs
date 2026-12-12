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
/// # A trusted path, for the hub's own records
///
/// This type holds no signature and no time of an answer, so it cannot
/// check that an answer is authenticated or fresh. Its only constructor,
/// [`from_hub_records`](Self::from_hub_records), says so: it is for the
/// hub, which builds the answers from the standing it recorded itself,
/// and for tests. A viewer does not build this value. It verifies a post
/// with [`DirectoryState::verify_published_post`](crate::directory::DirectoryState::verify_published_post),
/// which verifies the signed directory answers and resolves the standing
/// of each signer at the same time as the post (section 10.3 of
/// `docs/protocol/directory.md`).
///
/// A caller of the trusted path adds only answers that hold at the `now`
/// it passes to verification. A key it has no such answer for is left
/// out, and the post is refused at the step that looks the key up.
///
/// There is no other way to build one:
///
/// ```compile_fail,E0599
/// use ws_protocol::post::DirectoryAnswers;
///
/// let _ = DirectoryAnswers::default();
/// ```
#[derive(Debug, Clone)]
pub struct DirectoryAnswers<'a> {
    keys: BTreeMap<KeyId, Answer<'a>>,
}

impl<'a> DirectoryAnswers<'a> {
    /// No answers yet: every lookup fails with [`Error::WrongSigner`]
    /// until answers are added. The trusted path for answers the caller
    /// vouches for, such as the hub's own records of key standing; see
    /// the type's documentation.
    pub fn from_hub_records() -> Self {
        Self {
            keys: BTreeMap::new(),
        }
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
