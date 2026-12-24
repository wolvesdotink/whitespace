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
    AccountId, ContentId, Error,
    codec::{Reader, Writer, narrow},
    ids::encode_hex,
    limits::{
        MAX_GROUP_NAME_BYTES, MAX_GROUP_NAME_CLUSTERS, MAX_MESSAGE_TEXT_BYTES,
        MAX_MESSAGE_TEXT_CLUSTERS,
    },
    object::{read_extensions, write_extensions},
    post::{
        PublishCode,
        text::{check_format, check_publishable, read_text},
    },
};

mod attachment;

pub use attachment::{ATTACHMENT_SEAL_BYTES, Attachment, encode_attachment, seal_attachment};

/// The plaintext version this crate reads and writes.
pub const MESSAGE_VERSION: u8 = 1;

/// The type code of a text message.
const TEXT: u8 = 1;

/// The type code of a reply to a story.
const STORY_REPLY: u8 = 2;

/// The type code of the name of a group.
const GROUP_NAME: u8 = 129;

/// The type code of an attachment.
const ATTACHMENT: u8 = 3;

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

/// What a text answers.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReplyTo {
    /// A message of the same conversation.
    Message(MessageRef),
    /// A story, by the content id of its envelope. Nothing proves that there
    /// is such a story, or whose it is.
    Story(ContentId),
}

/// A message as its sender wrote it.
#[derive(Debug, PartialEq, Eq)]
pub struct Message {
    /// The id its sender gave it.
    pub id: MessageId,
    /// What it says.
    pub content: MessageContent,
}

impl Message {
    /// The plaintext that [`read`] makes this message of again, without the
    /// rules of a composer, which a received message may break.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] for a message of a type this version does not
    /// read, and [`Error::OverLimit`] for a text that no plaintext has room for.
    pub fn to_plaintext(&self) -> Result<Vec<u8>, Error> {
        match &self.content {
            MessageContent::Text { text, reply_to } => write_text(self.id, text, *reply_to),
            MessageContent::Attachment {
                attachment,
                caption,
            } => attachment::write(self.id, attachment, caption),
            MessageContent::GroupName(name) => write_group_name(self.id, name),
            MessageContent::Unsupported(_) => Err(Error::Malformed),
        }
    }
}

/// What a message says. `Debug` leaves the text out.
#[derive(PartialEq, Eq)]
pub enum MessageContent {
    /// A text. A receiver shows it as plain text and cuts what is longer than
    /// the limits a sender keeps.
    Text {
        /// The text, never empty.
        text: Box<str>,
        /// What it answers.
        reply_to: Option<ReplyTo>,
    },
    /// The name of the group from now on, never empty and in one line. Only
    /// that of the group's founder counts, which the app knows from the hub.
    GroupName(Box<str>),
    /// A file that lies sealed at a provider.
    Attachment {
        /// Where it is and how to open it.
        attachment: Attachment,
        /// What its sender wrote about it, may be empty.
        caption: Box<str>,
    },
    /// A message of a type this version does not show, with its type code.
    /// The app keeps it and says so.
    Unsupported(u8),
}

impl fmt::Debug for MessageContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text { .. } => f.write_str("Text(..)"),
            Self::GroupName(_) => f.write_str("GroupName(..)"),
            Self::Attachment { .. } => f.write_str("Attachment(..)"),
            Self::Unsupported(kind) => write!(f, "Unsupported({kind})"),
        }
    }
}

/// The plaintext of a text message or of a reply to a story, for [`frank`], or
/// the first rule of a composer that the text breaks (posts section 9.1, messaging section 13.2).
/// An empty text gives [`PublishCode::InvalidFormat`].
pub fn encode_text(
    id: MessageId,
    text: &str,
    reply_to: Option<ReplyTo>,
) -> Result<Vec<u8>, PublishCode> {
    check_composed(text, MAX_MESSAGE_TEXT_BYTES, MAX_MESSAGE_TEXT_CLUSTERS)?;
    write_text(id, text, reply_to).map_err(|_| PublishCode::TooLong)
}

/// The plaintext of the message that names a group, for [`frank`], or the
/// first rule that the name breaks, as for [`encode_text`]. A line break gives
/// [`PublishCode::InvalidFormat`] too.
pub fn encode_group_name(id: MessageId, name: &str) -> Result<Vec<u8>, PublishCode> {
    check_composed(name, MAX_GROUP_NAME_BYTES, MAX_GROUP_NAME_CLUSTERS)?;
    if name.contains('\n') {
        return Err(PublishCode::InvalidFormat);
    }
    write_group_name(id, name).map_err(|_| PublishCode::TooLong)
}

fn write_group_name(id: MessageId, name: &str) -> Result<Vec<u8>, Error> {
    let mut body = Writer::new();
    body.u16(narrow(name.len())?);
    body.bytes(name.as_bytes());
    write_message(id, GROUP_NAME, &body.into_vec())
}

/// The rules of a composer for `text`, with these limits.
fn check_composed(text: &str, bytes: usize, clusters: usize) -> Result<(), PublishCode> {
    if text.is_empty() {
        return Err(PublishCode::InvalidFormat);
    }
    if text.len() > bytes {
        return Err(PublishCode::TooLong);
    }
    check_format(text).map_err(|_| PublishCode::InvalidCharacters)?;
    if check_publishable(text)? > clusters {
        return Err(PublishCode::TooLong);
    }
    Ok(())
}

fn write_text(id: MessageId, text: &str, reply_to: Option<ReplyTo>) -> Result<Vec<u8>, Error> {
    let mut body = Writer::new();
    if let Some(ReplyTo::Story(story)) = reply_to {
        story.write(&mut body);
    }
    body.u16(narrow(text.len())?);
    body.bytes(text.as_bytes());
    let kind = match reply_to {
        None => {
            body.u8(0);
            TEXT
        }
        Some(ReplyTo::Message(target)) => {
            body.u8(1);
            body.bytes(target.id.as_bytes());
            body.bytes(target.sender.as_bytes());
            TEXT
        }
        Some(ReplyTo::Story(_)) => STORY_REPLY,
    };
    write_message(id, kind, &body.into_vec())
}

fn write_message(id: MessageId, kind: u8, body: &[u8]) -> Result<Vec<u8>, Error> {
    let mut w = Writer::new();
    w.u8(MESSAGE_VERSION);
    w.bytes(id.as_bytes());
    w.u8(kind);
    w.u32(narrow(body.len())?);
    w.bytes(body);
    write_extensions(&[], &mut w)?;
    Ok(w.into_vec())
}

/// The commitment to `plaintext` under `opening_key`, and the application
/// data to encrypt with it. Each sending takes a fresh key: under a key used
/// twice the hub sees that two messages say the same.
pub fn frank(plaintext: &[u8], opening_key: &SymmetricKey) -> ([u8; 32], Zeroizing<Vec<u8>>) {
    let commitment = keyed_hash(opening_key, plaintext);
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
/// [`Error::UnsupportedAlgorithm`] for a story id with another hash,
/// [`Error::UnknownVersion`], for which the app says that a message arrived
/// that this version cannot show, and [`Error::UnknownCriticalExtension`].
pub fn open(application_data: &[u8], commitment: &[u8]) -> Result<Message, Error> {
    let (plaintext, key) = application_data
        .split_last_chunk::<OPENING_KEY_LEN>()
        .filter(|(plaintext, _)| !plaintext.is_empty())
        .ok_or(Error::Malformed)?;
    // Both sides of the comparison are public to whoever can time it.
    if keyed_hash(&SymmetricKey::from_random_bytes(key), plaintext) != commitment {
        return Err(Error::CommitmentMismatch);
    }
    read(plaintext)
}

/// Reads the plaintext of a message, without its opening key: steps 4 to 10
/// of messaging section 9.2. For the hub, which gets the two apart in a
/// report, and checks them first ([`TaggedFields::matches`](crate::TaggedFields::matches)).
///
/// # Errors
///
/// Those of [`open`], but for [`Error::CommitmentMismatch`].
pub fn read(plaintext: &[u8]) -> Result<Message, Error> {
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
        TEXT | STORY_REPLY => read_text_body(kind, body)?,
        GROUP_NAME => read_group_name(body)?,
        ATTACHMENT => Attachment::read_body(body)?,
        _ => MessageContent::Unsupported(kind),
    };
    Ok(Message { id, content })
}

/// What a device keeps of a message it received, beside the sender, the group,
/// the time and the tag that the hub gave, to be able to report it (messaging
/// section 12.2). `Debug` shows none of it: with the opening key the hub could
/// test guesses of the text.
#[derive(Clone, PartialEq, Eq)]
pub struct Evidence {
    /// The epoch the message was encrypted in.
    pub epoch: u64,
    /// The key that opens the commitment.
    pub opening_key: [u8; OPENING_KEY_LEN],
    /// The plaintext, if [`encode_text`] does not make it again from the
    /// message: it is longer than a composer allows, has an extension or an
    /// attachment.
    pub plaintext: Option<Box<[u8]>>,
}

impl fmt::Debug for Evidence {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Evidence(..)")
    }
}

/// The evidence of `message`, which [`open`] read from `application_data` of
/// `epoch`. `None` for a type that this version does not show, since a person
/// cannot report what they cannot read, and for the name of a group, which is
/// in no report.
pub fn evidence(epoch: u64, application_data: &[u8], message: &Message) -> Option<Evidence> {
    let (plaintext, opening_key) = application_data.split_last_chunk()?;
    let same = match &message.content {
        MessageContent::Text { text, reply_to } => {
            let again = encode_text(message.id, text, *reply_to);
            again.is_ok_and(|again| again == plaintext)
        }
        MessageContent::Attachment { .. } => false,
        MessageContent::GroupName(_) | MessageContent::Unsupported(_) => return None,
    };
    Some(Evidence {
        epoch,
        opening_key: *opening_key,
        plaintext: (!same).then(|| plaintext.into()),
    })
}

/// A text of at least one byte, with its length before it.
fn read_filled(r: &mut Reader<'_>) -> Result<Box<str>, Error> {
    let len = usize::from(r.u16()?);
    if len == 0 {
        return Err(Error::Malformed);
    }
    read_text(r.bytes(len)?)
}

/// The name of a group, by the rules of a receiver.
pub(crate) fn read_name(bytes: &[u8]) -> Result<Box<str>, Error> {
    let name = read_text(bytes)?;
    if name.is_empty() || name.contains('\n') {
        return Err(Error::Malformed);
    }
    Ok(name)
}

fn read_group_name(body: &[u8]) -> Result<MessageContent, Error> {
    let mut r = Reader::new(body);
    let len = usize::from(r.u16()?);
    let name = read_name(r.bytes(len)?)?;
    r.finish()?;
    Ok(MessageContent::GroupName(name))
}

fn read_text_body(kind: u8, body: &[u8]) -> Result<MessageContent, Error> {
    let mut r = Reader::new(body);
    let story = match kind {
        STORY_REPLY => Some(ReplyTo::Story(ContentId::read(&mut r)?)),
        _ => None,
    };
    let text = read_filled(&mut r)?;
    let reply_to = if story.is_some() {
        story
    } else {
        match r.u8()? {
            0 => None,
            1 => Some(ReplyTo::Message(MessageRef {
                id: MessageId(r.array()?),
                sender: AccountId::from_bytes(r.array()?),
            })),
            _ => return Err(Error::Malformed),
        }
    };
    r.finish()?;
    Ok(MessageContent::Text { text, reply_to })
}
