//! The plaintext of an encrypted message and its franking commitment:
//! sections 9 and 12.2 of `docs/protocol/messaging.md`.
//!
//! The application data of an MLS message is the plaintext and then the
//! 32-byte opening key. The commitment, keyed BLAKE3 of the plaintext under
//! that key, travels beside the ciphertext, where the hub sees it.

use core::fmt;

use ws_crypto::{SymmetricKey, keyed_hash};
use zeroize::Zeroizing;

use crate::{
    AccountId, Error,
    codec::{Reader, Writer, narrow},
    ids::encode_hex,
    limits::{MAX_MESSAGE_TEXT_BYTES, MAX_MESSAGE_TEXT_CLUSTERS},
    object::{read_extensions, write_extensions},
    post::{
        PublishCode,
        text::{check_format, check_publishable, read_text},
    },
};

/// The plaintext version this crate reads and writes.
pub const MESSAGE_VERSION: u8 = 1;

/// The type code of a text message.
const TEXT: u8 = 1;

/// The length of the opening key at the end of the application data.
const OPENING_KEY_LEN: usize = 32;

/// Names a message among those of its sender in one conversation: 16 bytes
/// the sender draws from a secure random source.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MessageId([u8; 16]);

impl MessageId {
    /// Wraps 16 bytes.
    pub const fn from_bytes(bytes: [u8; 16]) -> Self {
        Self(bytes)
    }

    /// The 16 bytes.
    pub const fn as_bytes(&self) -> &[u8; 16] {
        &self.0
    }
}

impl fmt::Debug for MessageId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "MessageId({})", encode_hex(&self.0))
    }
}

/// Names a message of any sender in a conversation. The id alone does not:
/// two senders can use the same.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MessageRef {
    /// The id its sender gave it.
    pub id: MessageId,
    /// The account that sent it.
    pub sender: AccountId,
}

/// A message as its sender wrote it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    /// The id its sender gave it.
    pub id: MessageId,
    /// What it says.
    pub content: MessageContent,
}

/// What a message says. `Debug` leaves the text out.
#[derive(Clone, PartialEq, Eq)]
pub enum MessageContent {
    /// A text. A receiver shows it as plain text and cuts what is longer than
    /// the limits a sender keeps.
    Text {
        /// The text, never empty.
        text: Box<str>,
        /// The message it answers.
        reply_to: Option<MessageRef>,
    },
    /// A message of a type this version does not show, with its type code.
    /// The app keeps it and says so.
    Unsupported(u8),
}

impl fmt::Debug for MessageContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text { .. } => f.write_str("Text(..)"),
            Self::Unsupported(kind) => write!(f, "Unsupported({kind})"),
        }
    }
}

/// The plaintext of a text message, for [`frank`]: the composer's side, with
/// the publish rule of posts section 9.1 and the limits of messaging section
/// 13.2.
///
/// # Errors
///
/// The first rule the text breaks. An empty text gives
/// [`PublishCode::InvalidFormat`].
pub fn encode_text(
    id: MessageId,
    text: &str,
    reply_to: Option<MessageRef>,
) -> Result<Vec<u8>, PublishCode> {
    if text.is_empty() {
        return Err(PublishCode::InvalidFormat);
    }
    if text.len() > MAX_MESSAGE_TEXT_BYTES {
        return Err(PublishCode::TooLong);
    }
    check_format(text).map_err(|_| PublishCode::InvalidCharacters)?;
    if check_publishable(text)? > MAX_MESSAGE_TEXT_CLUSTERS {
        return Err(PublishCode::TooLong);
    }
    write_text(id, text, reply_to).map_err(|_| PublishCode::TooLong)
}

fn write_text(id: MessageId, text: &str, reply_to: Option<MessageRef>) -> Result<Vec<u8>, Error> {
    let mut body = Writer::new();
    body.u16(narrow(text.len())?);
    body.bytes(text.as_bytes());
    body.u8(u8::from(reply_to.is_some()));
    if let Some(target) = reply_to {
        body.bytes(target.id.as_bytes());
        body.bytes(target.sender.as_bytes());
    }
    let body = body.into_vec();
    let mut w = Writer::new();
    w.u8(MESSAGE_VERSION);
    w.bytes(id.as_bytes());
    w.u8(TEXT);
    w.u32(narrow(body.len())?);
    w.bytes(&body);
    write_extensions(&[], &mut w)?;
    Ok(w.into_vec())
}

/// The commitment to `plaintext` under `opening_key`, and the application
/// data to encrypt with it. Each sending takes a fresh key: under a key used
/// twice the hub sees that two messages say the same.
pub fn frank(plaintext: &[u8], opening_key: &SymmetricKey) -> ([u8; 32], Zeroizing<Vec<u8>>) {
    let commitment = keyed_hash(opening_key, &[plaintext]);
    let data = [plaintext, opening_key.export_bytes()].concat();
    (commitment, Zeroizing::new(data))
}

/// Reads the application data of a received message against the commitment
/// that came with it: steps 2 to 10 of messaging section 9.2. The caller has
/// done step 1, who sent it.
///
/// # Errors
///
/// [`Error::Malformed`], [`Error::CommitmentMismatch`],
/// [`Error::UnknownVersion`], for which the app says that a message arrived
/// that this version cannot show, and [`Error::UnknownCriticalExtension`].
pub fn open(application_data: &[u8], commitment: &[u8]) -> Result<Message, Error> {
    let (plaintext, key) = application_data
        .split_last_chunk::<OPENING_KEY_LEN>()
        .filter(|(plaintext, _)| !plaintext.is_empty())
        .ok_or(Error::Malformed)?;
    // Both sides of the comparison are public to whoever can time it.
    if keyed_hash(&SymmetricKey::from_random_bytes(key), &[plaintext]) != commitment {
        return Err(Error::CommitmentMismatch);
    }
    let mut r = Reader::new(plaintext);
    if r.u8()? != MESSAGE_VERSION {
        return Err(Error::UnknownVersion);
    }
    let id = MessageId(r.array()?);
    let kind = r.u8()?;
    if kind == 0 {
        return Err(Error::Malformed);
    }
    let len = usize::try_from(r.u32()?).map_err(|_| Error::Malformed)?;
    let body = r.bytes(len)?;
    read_extensions(&mut r)?;
    r.finish()?;
    let content = match kind {
        TEXT => read_text_body(body)?,
        _ => MessageContent::Unsupported(kind),
    };
    Ok(Message { id, content })
}

fn read_text_body(body: &[u8]) -> Result<MessageContent, Error> {
    let mut r = Reader::new(body);
    let len = usize::from(r.u16()?);
    if len == 0 {
        return Err(Error::Malformed);
    }
    let text = read_text(r.bytes(len)?)?;
    let reply_to = match r.u8()? {
        0 => None,
        1 => Some(MessageRef {
            id: MessageId(r.array()?),
            sender: AccountId::from_bytes(r.array()?),
        }),
        _ => return Err(Error::Malformed),
    };
    r.finish()?;
    Ok(MessageContent::Text { text, reply_to })
}
