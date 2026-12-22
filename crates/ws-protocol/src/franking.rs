//! The hub's tag on an encrypted message (sections 12.2 and 12.4 of
//! `docs/protocol/messaging.md`).

use ws_crypto::{SymmetricKey, keyed_hash, keyed_hash_matches};

use crate::{AccountId, KeyId, UnixTime};

/// What the hub's tag says of an application message beside its commitment:
/// who sent it to which group, and when.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TaggedFields {
    /// The account that signed the request.
    pub sender: AccountId,
    /// The device key that signed the request.
    pub sender_device: KeyId,
    /// The MLS group id.
    pub group_id: [u8; 32],
    /// The epoch the message was encrypted in.
    pub epoch: u64,
    /// When the hub took the message, by the hub clock.
    pub received_at: UnixTime,
}

impl TaggedFields {
    /// The hub's tag on these fields and the `commitment` in the message.
    pub fn tag(&self, franking_key: &SymmetricKey, commitment: &[u8; 32]) -> [u8; 32] {
        keyed_hash(franking_key, &self.bytes(commitment))
    }

    /// Whether `tag` shows that these fields are those of a message whose
    /// sender committed to `plaintext` with `opening_key`: the check of a
    /// reported message. Compares in constant time.
    pub fn matches(
        &self,
        franking_key: &SymmetricKey,
        tag: &[u8; 32],
        plaintext: &[u8],
        opening_key: &SymmetricKey,
    ) -> bool {
        let commitment = keyed_hash(opening_key, plaintext);
        keyed_hash_matches(franking_key, &self.bytes(&commitment), tag)
    }

    /// Every field has a fixed length, so no two messages share these bytes.
    fn bytes(&self, commitment: &[u8; 32]) -> Vec<u8> {
        [
            &self.sender.as_bytes()[..],
            self.sender_device.as_bytes(),
            &self.group_id,
            &self.epoch.to_be_bytes(),
            &self.received_at.as_secs().to_be_bytes(),
            commitment,
        ]
        .concat()
    }
}
