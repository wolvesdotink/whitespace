//! The hub's franking keys, which make and check the hub's tag on encrypted
//! messages (sections 12.2 and 12.4 of `docs/protocol/messaging.md`).

use std::iter::once;
use std::sync::Arc;

use ws_core::MessageTagger;
use ws_crypto::SymmetricKey;
use ws_protocol::TaggedFields;

/// The franking key and those before it. The hub makes tags with the first
/// alone and accepts tags of every one.
///
/// Whoever holds one can make a tag for any sender. This type lives in the
/// binary, which no module depends on, and a module gets only the
/// [`MessageTagger`]. `Debug` shows no key, and the memory of a key is
/// cleared when the last clone is dropped.
#[derive(Debug, Clone)]
pub struct FrankingKeys {
    current: Arc<SymmetricKey>,
    retired: Arc<[SymmetricKey]>,
}

impl FrankingKeys {
    /// Tags with `current`, and accepts what the `retired` ones tagged.
    pub fn new(current: SymmetricKey, retired: Vec<SymmetricKey>) -> Self {
        Self {
            current: Arc::new(current),
            retired: retired.into(),
        }
    }

    /// Whether one of the keys made `tag` for a message with `fields` whose
    /// sender committed to `plaintext` with `opening_key`. Tries every key,
    /// also after a match, so the time does not depend on which one it was.
    pub fn check(
        &self,
        fields: &TaggedFields,
        tag: &[u8; 32],
        plaintext: &[u8],
        opening_key: &SymmetricKey,
    ) -> bool {
        once(&*self.current)
            .chain(&*self.retired)
            .fold(false, |found, key| {
                found | fields.matches(key, tag, plaintext, opening_key)
            })
    }
}

impl MessageTagger for FrankingKeys {
    fn tag(&self, fields: &TaggedFields, commitment: &[u8; 32]) -> [u8; 32] {
        fields.tag(&self.current, commitment)
    }
}
