//! How the messaging module gets the hub's tag on a message, without holding
//! the key.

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
