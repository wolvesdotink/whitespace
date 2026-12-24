//! The one account a story can mention: section 7.6 of
//! `docs/protocol/stories.md`.
//!
//! The signed story holds a commitment and never the account, so that the hub
//! can forget the name while the story stays as it was signed.

use ws_crypto::{SymmetricKey, keyed_hash};

use crate::{AccountId, Error};

/// The length of an opening: the account id and the opening key.
pub const MENTION_OPENING_LEN: usize = 48;

/// What names the account that a story mentions: its id, and the key under
/// which the story commits to it. Whoever holds these bytes learns both.
#[derive(Debug)]
pub struct MentionOpening {
    account: AccountId,
    key: SymmetricKey,
}

impl MentionOpening {
    /// The opening of a mention of `account`. Each story takes a fresh key:
    /// under a key used twice everybody sees that two stories mention the same
    /// account.
    pub fn new(account: AccountId, key: SymmetricKey) -> Self {
        Self { account, key }
    }

    /// Reads an opening.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] unless it has [`MENTION_OPENING_LEN`] bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let (account, key) = bytes.split_first_chunk::<16>().ok_or(Error::Malformed)?;
        let key = <[u8; 32]>::try_from(key).map_err(|_| Error::Malformed)?;
        Ok(Self {
            account: AccountId::from_bytes(*account),
            key: SymmetricKey::from_random_bytes(&key),
        })
    }

    /// The account id and then the opening key.
    pub fn to_bytes(&self) -> [u8; MENTION_OPENING_LEN] {
        let mut bytes = [0; MENTION_OPENING_LEN];
        let parts = self
            .account
            .as_bytes()
            .iter()
            .chain(self.key.export_bytes());
        for (slot, byte) in bytes.iter_mut().zip(parts) {
            *slot = *byte;
        }
        bytes
    }

    /// The account it names. A viewer asks
    /// [`Story::mentioned`](super::Story::mentioned), which checks it first.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// What the signed story holds of it.
    pub fn commitment(&self) -> [u8; 32] {
        keyed_hash(&self.key, self.account.as_bytes())
    }
}
