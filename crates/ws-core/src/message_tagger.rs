//! How the messaging module gets the hub's tag on a message, and the
//! moderation module its check of a reported one, without holding the key.

use ws_crypto::SymmetricKey;
use ws_protocol::TaggedFields;

/// Makes the hub's tag on an encrypted message, which lets a receiver prove
/// who sent it (section 12.2 of `docs/protocol/messaging.md`), with the hub's
/// franking key.
///
/// The hub binary implements it, holds the key and puts the tagger into the
/// app state with
/// [`AppState::with_message_tagger`](crate::AppState::with_message_tagger).
/// Whoever can ask for a tag can make one for any sender, so only the
/// messaging module does, for a message it takes.
pub trait MessageTagger: Send + Sync + 'static {
    /// The tag on `fields` and the `commitment` in the message.
    fn tag(&self, fields: &TaggedFields, commitment: &[u8; 32]) -> [u8; 32];
}

/// Checks a reported message against the hub's tag on it (section 12.4 of
/// `docs/protocol/messaging.md`), with every franking key the hub accepts.
///
/// The hub binary implements it beside [`MessageTagger`]. Apart from it, so
/// that the messaging module cannot check and no other module can tag.
pub trait MessageChecker: Send + Sync + 'static {
    /// Whether one of the keys made `tag` for a message with `fields` whose
    /// sender committed to `plaintext` with `opening_key`.
    fn check(
        &self,
        fields: &TaggedFields,
        tag: &[u8; 32],
        plaintext: &[u8],
        opening_key: &SymmetricKey,
    ) -> bool;
}
