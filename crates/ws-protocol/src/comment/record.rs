//! The comment record: the hub's signed statement of which comment it
//! received for which post and account, and when.

use ws_crypto::SigningKey;

use crate::{
    AccountId, ContentId, Error, UnixTime,
    codec::{Reader, Writer},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    ids::check_not_future,
    object::{Extension, normalize_extensions, read_extensions, write_extensions},
    post::DirectoryAnswers,
};

/// The comment record payload version this crate reads and writes.
pub const COMMENT_RECORD_VERSION: u8 = 1;

/// A comment record: the hub states that it received the comment with
/// this comment id, under the post with this post id, for this account, at
/// this time by its clock. Signed by the hub media key. Section 7 of the
/// specification.
///
/// The hub signs it when it accepts the comment for review and serves it
/// only once the comment passed review, so a viewer shows a comment only
/// with a verified record. The receipt time decides whether a comment
/// signed by a revoked key counts. The record does not say that the
/// comment still exists, and holds nothing of the review.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CommentRecord {
    comment: ContentId,
    post: ContentId,
    account: AccountId,
    received_at: UnixTime,
    extensions: Vec<Extension>,
}

/// A comment record envelope that has not been verified.
pub type SignedCommentRecord = Signed<CommentRecord>;

/// A comment record whose signature and time have been verified.
pub type VerifiedCommentRecord = Verified<CommentRecord>;

impl CommentRecord {
    /// Builds a record with no extensions.
    pub fn new(
        comment: ContentId,
        post: ContentId,
        account: AccountId,
        received_at: UnixTime,
    ) -> Self {
        Self {
            comment,
            post,
            account,
            received_at,
            extensions: Vec::new(),
        }
    }

    /// Replaces the extensions of the record.
    ///
    /// # Errors
    ///
    /// As for [`ObjectEntry::with_extensions`](crate::ObjectEntry::with_extensions).
    pub fn with_extensions(mut self, extensions: Vec<Extension>) -> Result<Self, Error> {
        self.extensions = normalize_extensions(extensions)?;
        Ok(self)
    }

    /// The comment id.
    pub fn comment(&self) -> ContentId {
        self.comment
    }

    /// The post id of the post the hub received the comment under.
    pub fn post(&self) -> ContentId {
        self.post
    }

    /// The account the hub received the comment from.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// When the hub first received the comment envelope, by its clock.
    pub fn received_at(&self) -> UnixTime {
        self.received_at
    }

    /// The extensions, sorted by type.
    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }

    /// The unsigned payload bytes, as they appear inside the envelope.
    ///
    /// # Errors
    ///
    /// [`Error::OverLimit`] if the payload is longer than
    /// [`MAX_PAYLOAD_LEN`](crate::limits::MAX_PAYLOAD_LEN).
    pub fn to_payload_bytes(&self) -> Result<Vec<u8>, Error> {
        envelope::payload_bytes(self)
    }

    /// Signs the record with the hub media key.
    ///
    /// # Errors
    ///
    /// As for [`Manifest::sign`](crate::Manifest::sign).
    pub fn sign(&self, key: &SigningKey) -> Result<SignedCommentRecord, Error> {
        envelope::sign(self, key)
    }
}

impl Sealed for CommentRecord {}

impl Codec for CommentRecord {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(COMMENT_RECORD_VERSION);
        self.comment.write(w);
        self.post.write(w);
        w.bytes(self.account.as_bytes());
        w.u64(self.received_at.as_secs());
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != COMMENT_RECORD_VERSION {
            return Err(Error::UnknownVersion);
        }
        let comment = ContentId::read(&mut r)?;
        let post = ContentId::read(&mut r)?;
        let account = AccountId::from_bytes(r.array()?);
        let received_at = UnixTime::from_secs(r.u64()?);
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            comment,
            post,
            account,
            received_at,
            extensions,
        })
    }
}

impl Structure for CommentRecord {
    const STRUCTURE_TYPE: StructureType = StructureType::CommentRecord;
}

impl Signed<CommentRecord> {
    /// Verifies the envelope with the hub media key its signer key id
    /// names in `directory`, parses the record and checks its receipt time.
    /// Step 1 of section 9 of the specification.
    ///
    /// # What the caller must have checked
    ///
    /// As for [`SignedPublication::verify`](crate::post::SignedPublication::verify).
    ///
    /// # Errors
    ///
    /// In this order: the envelope errors ([`Error::WrongStructureType`],
    /// [`Error::UnsupportedAlgorithm`], [`Error::WrongSigner`] if
    /// `directory` lists no hub media key for the signer key id or lists
    /// that key as revoked, [`Error::BadSignature`]), the payload errors
    /// ([`Error::UnknownVersion`], [`Error::UnsupportedAlgorithm`],
    /// [`Error::Malformed`], [`Error::OverLimit`],
    /// [`Error::UnknownCriticalExtension`]), then [`Error::NotYetValid`]
    /// if the receipt time is more than the allowed clock skew after
    /// `now`.
    pub fn verify(
        &self,
        directory: &DirectoryAnswers<'_>,
        now: UnixTime,
    ) -> Result<VerifiedCommentRecord, Error> {
        let key = directory.hub_media_key(&self.signer_key_id());
        let record = envelope::open_with(self, key)?;
        check_not_future(record.received_at, now)?;
        Ok(Verified::new(self.clone(), record))
    }
}

impl Verified<CommentRecord> {
    /// Checks the record against the post whose comments the viewer asked
    /// for, if it asked for one. Step 2 of section 9.
    ///
    /// # Errors
    ///
    /// [`Error::PublicationMismatch`] if the record names another post than
    /// `post`.
    pub fn check_requested(&self, post: Option<&ContentId>) -> Result<(), Error> {
        if post.is_some_and(|id| *id != self.contents().post) {
            return Err(Error::PublicationMismatch);
        }
        Ok(())
    }

    /// Whether this record and `other` conflict: both name the same comment
    /// id and differ in the post, the account or the receipt time. Section
    /// 7.2 of the specification. A viewer that holds both withholds the
    /// comment.
    pub fn conflicts_with(&self, other: &VerifiedCommentRecord) -> bool {
        let (a, b) = (self.contents(), other.contents());
        a.comment == b.comment
            && (a.post != b.post || a.account != b.account || a.received_at != b.received_at)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn record() -> CommentRecord {
        CommentRecord::new(
            ContentId::of(b"comment"),
            ContentId::of(b"post"),
            AccountId::from_bytes([2; 16]),
            UnixTime::from_secs(1_000),
        )
    }

    fn encode(record: &CommentRecord) -> Vec<u8> {
        let mut w = Writer::new();
        record.write_payload(&mut w).unwrap();
        w.into_vec()
    }

    #[test]
    fn layout() {
        let bytes = encode(&record());
        assert_eq!(bytes.len(), 1 + 33 + 33 + 16 + 8 + 1);
        assert_eq!(bytes[0], COMMENT_RECORD_VERSION);
        assert_eq!(&bytes[1..34], ContentId::of(b"comment").to_bytes());
        assert_eq!(&bytes[34..67], ContentId::of(b"post").to_bytes());
        assert_eq!(&bytes[67..83], [2; 16]);
        assert_eq!(&bytes[83..91], 1_000u64.to_be_bytes());
        assert_eq!(bytes[91], 0);
        assert_eq!(CommentRecord::read_payload(&bytes), Ok(record()));
    }

    #[test]
    fn parse_errors_in_order() {
        let base = encode(&record());
        let with = |f: &dyn Fn(&mut Vec<u8>)| {
            let mut bytes = base.clone();
            f(&mut bytes);
            CommentRecord::read_payload(&bytes)
        };
        assert_eq!(with(&|b| b[0] = 2), Err(Error::UnknownVersion));
        assert_eq!(with(&|b| b[1] = 2), Err(Error::UnsupportedAlgorithm));
        assert_eq!(with(&|b| b[34] = 2), Err(Error::UnsupportedAlgorithm));
        assert_eq!(with(&|b| b.push(0)), Err(Error::Malformed));
        assert_eq!(
            with(&|b| {
                b.pop();
                b.extend([1, 0, 2, 0, 0]);
            }),
            Err(Error::UnknownCriticalExtension)
        );
        for len in 0..base.len() {
            assert_eq!(
                CommentRecord::read_payload(&base[..len]),
                Err(Error::Malformed),
                "{len}"
            );
        }
    }
}
