//! The attachment of a message, its seal and its reference: sections 9.5 and
//! 10.1 of `docs/protocol/messaging.md`.

use core::fmt;

use ws_crypto::{SEAL_OVERHEAD, SymmetricKey};

use super::{ATTACHMENT, MessageContent, MessageId, check_composed, write_message};
use crate::{
    ContentId, Error, MediaType, ProviderId,
    codec::{Reader, Writer, narrow},
    limits::{MAX_ATTACHMENT_SIZE, MAX_MESSAGE_TEXT_BYTES, MAX_MESSAGE_TEXT_CLUSTERS},
    object::{check_locations, read_locations, write_locations},
    post::{PublishCode, text::read_text},
};

/// The associated data of every seal.
const SEALED_FOR: &[u8] = b"whitespace/messaging/v1/attachment";

/// What the nonce and the tag of a seal add to a file.
pub const ATTACHMENT_SEAL_BYTES: u64 = SEAL_OVERHEAD as u64;

/// Seals a file for one conversation under a new key. The content id of the
/// sealed bytes names the attachment.
///
/// # Errors
///
/// An error of the random source, or a file too long for the cipher.
pub fn seal_attachment(file: &[u8]) -> Result<(SymmetricKey, Vec<u8>), ws_crypto::Error> {
    let key = SymmetricKey::generate()?;
    let sealed = key.seal(file, SEALED_FOR)?;
    Ok((key, sealed))
}

/// What a message says of an attachment: where the sealed file is and how to
/// open it. Whoever has it can read the file, so `Debug` shows nothing.
pub struct Attachment {
    object: ContentId,
    key: SymmetricKey,
    size: u64,
    media_type: MediaType,
    locations: Vec<ProviderId>,
}

impl Attachment {
    /// The attachment whose sealed bytes have the content id `object`. `size`
    /// and `media_type` are those of the file itself. It has no location until
    /// a provider holds the bytes, and no message can name it before.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] for a size of 0 or a location named twice, and
    /// [`Error::OverLimit`] for a file or a list above its limit.
    pub fn new(
        object: ContentId,
        key: SymmetricKey,
        size: u64,
        media_type: MediaType,
        locations: Vec<ProviderId>,
    ) -> Result<Self, Error> {
        if size == 0 {
            return Err(Error::Malformed);
        }
        if size > MAX_ATTACHMENT_SIZE.saturating_sub(ATTACHMENT_SEAL_BYTES) {
            return Err(Error::OverLimit);
        }
        check_locations(&locations)?;
        Ok(Self {
            object,
            key,
            size,
            media_type,
            locations,
        })
    }

    /// The content id of the sealed bytes.
    pub fn object(&self) -> ContentId {
        self.object
    }

    /// The key of the seal.
    pub fn key(&self) -> &SymmetricKey {
        &self.key
    }

    /// The size of the file, [`ATTACHMENT_SEAL_BYTES`] less than what a
    /// provider holds.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// The media type of the file, as its sender says.
    pub fn media_type(&self) -> MediaType {
        self.media_type
    }

    /// The providers that hold the sealed bytes, in order of preference.
    pub fn locations(&self) -> &[ProviderId] {
        &self.locations
    }

    /// The file in `sealed`, as a provider served it.
    ///
    /// # Errors
    ///
    /// [`Error::HashMismatch`] for other bytes than the message names. Then a
    /// wrong reference by the sender: [`Error::Malformed`] for a seal that the
    /// key does not open, and [`Error::SizeMismatch`] for a file of another
    /// size.
    pub fn open(&self, sealed: &[u8]) -> Result<Vec<u8>, Error> {
        if ContentId::of(sealed) != self.object {
            return Err(Error::HashMismatch);
        }
        let file = self.key.open(sealed, SEALED_FOR);
        let file = file.map_err(|_| Error::Malformed)?;
        if u64::try_from(file.len()) != Ok(self.size) {
            return Err(Error::SizeMismatch);
        }
        Ok(file)
    }

    pub(super) fn read_body(body: &[u8]) -> Result<MessageContent, Error> {
        let mut r = Reader::new(body);
        let object = ContentId::read(&mut r)?;
        let key = SymmetricKey::from_random_bytes(&r.array()?);
        let size = r.u64()?;
        let media_type = MediaType::from_code(r.u16()?)?;
        let locations = read_locations(&mut r)?;
        if locations.is_empty() {
            return Err(Error::Malformed);
        }
        let attachment = Self::new(object, key, size, media_type, locations)?;
        let len = usize::from(r.u16()?);
        let caption = read_text(r.bytes(len)?)?;
        r.finish()?;
        Ok(MessageContent::Attachment {
            attachment,
            caption,
        })
    }
}

impl PartialEq for Attachment {
    fn eq(&self, other: &Self) -> bool {
        // Whoever compares two of them holds both keys.
        self.key.export_bytes() == other.key.export_bytes()
            && (self.object, self.size, self.media_type)
                == (other.object, other.size, other.media_type)
            && self.locations == other.locations
    }
}

impl Eq for Attachment {}

impl fmt::Debug for Attachment {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Attachment(..)")
    }
}

/// The plaintext of a message with an attachment, for
/// [`frank`](super::frank), or the first rule of a composer that the caption
/// breaks. A caption may be empty.
///
/// # Errors
///
/// A [`PublishCode`], see [`encode_text`](super::encode_text), and
/// [`PublishCode::InvalidFormat`] for an attachment without a location.
pub fn encode_attachment(
    id: MessageId,
    attachment: &Attachment,
    caption: &str,
) -> Result<Vec<u8>, PublishCode> {
    if attachment.locations.is_empty() {
        return Err(PublishCode::InvalidFormat);
    }
    if !caption.is_empty() {
        check_composed(caption, MAX_MESSAGE_TEXT_BYTES, MAX_MESSAGE_TEXT_CLUSTERS)?;
    }
    write(id, attachment, caption).map_err(|_| PublishCode::TooLong)
}

pub(super) fn write(
    id: MessageId,
    attachment: &Attachment,
    caption: &str,
) -> Result<Vec<u8>, Error> {
    let mut body = Writer::new();
    attachment.object.write(&mut body);
    body.bytes(attachment.key.export_bytes());
    body.u64(attachment.size);
    body.u16(attachment.media_type.code());
    write_locations(&attachment.locations, &mut body)?;
    body.u16(narrow(caption.len())?);
    body.bytes(caption.as_bytes());
    write_message(id, ATTACHMENT, &body.into_vec())
}
