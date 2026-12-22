//! The comment its writer signs.

use ws_crypto::SigningKey;

use crate::{
    AccountId, ContentId, Error, UnixTime,
    codec::{Reader, Writer, narrow},
    comment::{SignedCommentRecord, VerifiedCommentRecord},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    ids::check_not_future,
    limits::{MAX_COMMENT_TEXT_BYTES, MAX_COMMENT_TEXT_CLUSTERS},
    object::{Extension, normalize_extensions, read_extensions, write_extensions},
    post::{
        DirectoryAnswers, LanguageTag, PublishCode,
        payload::{read_language, write_language},
        text::{check_format, check_publishable, read_text},
    },
};

/// The comment payload version this crate reads and writes.
pub const COMMENT_VERSION: u8 = 1;

/// The extension type reserved for the comment a comment answers, if a
/// later revision lets comments answer comments (section 6.4 of the
/// specification). It is even, so critical: a reader of version 1 refuses
/// such a comment with [`Error::UnknownCriticalExtension`] rather than
/// show an answer as if it stood alone. No constructor of this crate
/// writes it.
pub const REPLY_TO_EXTENSION: u16 = 2;

/// A comment: plain text that answers one post, signed by a device key of
/// its writer. Section 6 of the specification.
///
/// What a valid comment says: the holder of that device key wrote exactly
/// this text, for this account, under the post with exactly this post id,
/// in this language, and claims to have done so at the creation time by
/// its own clock. It says nothing about whether the hub received,
/// reviewed or published it.
///
/// A comment carries no counts, no styling and no reference to another
/// comment.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Comment {
    account: AccountId,
    post: ContentId,
    created_at: UnixTime,
    language: Option<LanguageTag>,
    text: Box<str>,
    extensions: Vec<Extension>,
}

/// A comment envelope that has not been verified.
pub type SignedComment = Signed<Comment>;

/// A comment whose signature, signer, account and time have been
/// verified.
pub type VerifiedComment = Verified<Comment>;

/// A comment a viewer may show as published: its verified record and the
/// verified comment. [`PublishedComment::verify_bytes`] returns it.
#[derive(Debug, Clone)]
pub struct PublishedComment {
    record: VerifiedCommentRecord,
    comment: VerifiedComment,
}

impl PublishedComment {
    /// The hub's record of the comment.
    pub fn record(&self) -> &VerifiedCommentRecord {
        &self.record
    }

    /// The comment.
    pub fn comment(&self) -> &VerifiedComment {
        &self.comment
    }

    /// Verifies a comment for a viewer from the bytes it received: the
    /// hub's record and the comment envelope. All of section 9 of the
    /// specification, in its order.
    ///
    /// 1. Parses and verifies the record with the hub media key its signer
    ///    key id names in `directory` ([`SignedCommentRecord::verify`]).
    /// 2. Checks that the record names `requested_post`, the post whose
    ///    comments the viewer asked for
    ///    ([`VerifiedCommentRecord::check_requested`]).
    /// 3. Compares the content id of the raw comment bytes with the
    ///    record's comment id, and only then parses the comment envelope.
    /// 4. to 9. Runs [`SignedComment::verify_published`].
    ///
    /// # What the caller must have checked
    ///
    /// `directory` comes from the trusted path
    /// [`DirectoryAnswers::from_hub_records`], and every answer in it holds
    /// at `now`. A viewer calls
    /// [`DirectoryState::verify_published_comment`](crate::directory::DirectoryState::verify_published_comment)
    /// instead, which resolves the answers from signed directory answers at
    /// the same `now`. For a viewer, `now` is one reading of its directory
    /// time floor.
    ///
    /// # Errors
    ///
    /// The first check that fails, in the order above, with the envelope
    /// parse errors of [`Signed::from_bytes`] for the record at step 1 and
    /// the comment at step 3.
    pub fn verify_bytes(
        record: &[u8],
        comment: &[u8],
        directory: &DirectoryAnswers<'_>,
        requested_post: Option<&ContentId>,
        now: UnixTime,
    ) -> Result<Self, Error> {
        let record = SignedCommentRecord::from_bytes(record)?.verify(directory, now)?;
        record.check_requested(requested_post)?;
        if ContentId::of(comment) != record.contents().comment() {
            return Err(Error::PublicationMismatch);
        }
        SignedComment::from_bytes(comment)?.verify_published(&record, directory, now)
    }
}

impl Comment {
    /// Builds a comment with no language and no extensions.
    ///
    /// `post` is the post id of the post it answers.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] if `text` is empty or breaks the format rule,
    /// [`Error::OverLimit`] if it is longer than
    /// [`MAX_TEXT_LEN`](crate::limits::MAX_TEXT_LEN) bytes.
    pub fn new(
        account: AccountId,
        post: ContentId,
        created_at: UnixTime,
        text: &str,
    ) -> Result<Self, Error> {
        if text.is_empty() {
            return Err(Error::Malformed);
        }
        check_format(text)?;
        Ok(Self {
            account,
            post,
            created_at,
            language: None,
            text: text.into(),
            extensions: Vec::new(),
        })
    }

    /// Sets the language of the text.
    #[must_use]
    pub fn with_language(mut self, language: Option<LanguageTag>) -> Self {
        self.language = language;
        self
    }

    /// Replaces the extensions of the comment.
    ///
    /// # Errors
    ///
    /// As for [`ObjectEntry::with_extensions`](crate::ObjectEntry::with_extensions).
    pub fn with_extensions(mut self, extensions: Vec<Extension>) -> Result<Self, Error> {
        self.extensions = normalize_extensions(extensions)?;
        Ok(self)
    }

    /// The writer's account.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// The post id of the post the comment answers.
    pub fn post(&self) -> ContentId {
        self.post
    }

    /// When the writer's device signed the comment, by its own clock.
    pub fn created_at(&self) -> UnixTime {
        self.created_at
    }

    /// The language of the text, if the writer's app set one.
    pub fn language(&self) -> Option<&LanguageTag> {
        self.language.as_ref()
    }

    /// The text.
    pub fn text(&self) -> &str {
        &self.text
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

    /// Signs the comment with a device key of the writer.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `key` is not ML-DSA-65,
    /// [`Error::OverLimit`] if the payload is too long, and
    /// [`Error::Signing`] if signing fails.
    pub fn sign(&self, key: &SigningKey) -> Result<SignedComment, Error> {
        envelope::sign(self, key)
    }

    /// Checks the rule the hub applies before it accepts a comment for
    /// review, beyond verification: the publish rule of the text of posts
    /// (section 9.1 of the posts specification), then
    /// [`PublishCode::TooLong`] for more than [`MAX_COMMENT_TEXT_CLUSTERS`]
    /// grapheme clusters or more than [`MAX_COMMENT_TEXT_BYTES`] bytes.
    /// Section 8 of the specification.
    ///
    /// A viewer never calls it: the rule depends on the Unicode version,
    /// and a viewer shows every comment that verifies.
    ///
    /// # Errors
    ///
    /// The first rule that fails.
    pub fn check_publishable(&self) -> Result<(), PublishCode> {
        let clusters = check_publishable(&self.text)?;
        if clusters > MAX_COMMENT_TEXT_CLUSTERS || self.text.len() > MAX_COMMENT_TEXT_BYTES {
            return Err(PublishCode::TooLong);
        }
        Ok(())
    }
}

impl Sealed for Comment {}

impl Codec for Comment {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(COMMENT_VERSION);
        w.bytes(self.account.as_bytes());
        self.post.write(w);
        w.u64(self.created_at.as_secs());
        write_language(self.language.as_ref(), w)?;
        w.u16(narrow(self.text.len())?);
        w.bytes(self.text.as_bytes());
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != COMMENT_VERSION {
            return Err(Error::UnknownVersion);
        }
        let account = AccountId::from_bytes(r.array()?);
        let post = ContentId::read(&mut r)?;
        let created_at = UnixTime::from_secs(r.u64()?);
        let language = read_language(&mut r)?;
        let text_len = usize::from(r.u16()?);
        if text_len == 0 {
            return Err(Error::Malformed);
        }
        let text = read_text(r.bytes(text_len)?)?;
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            account,
            post,
            created_at,
            language,
            text,
            extensions,
        })
    }
}

impl Structure for Comment {
    const STRUCTURE_TYPE: StructureType = StructureType::Comment;
}

impl Signed<Comment> {
    /// Verifies the comment envelope and parses the comment: steps 4 to 9
    /// of section 9 of the specification, without the record.
    ///
    /// The hub calls it when it receives a comment: `account` is the
    /// account of the signed request that sent it, and `received_at` the
    /// time the hub records for it. A viewer calls
    /// [`verify_published`](Self::verify_published), which takes both from
    /// the hub's record and also checks the post.
    ///
    /// # What the caller must have checked
    ///
    /// `directory` comes from the trusted path
    /// [`DirectoryAnswers::from_hub_records`]: on the hub, the standing the
    /// hub recorded, holding at `now`.
    ///
    /// # Errors
    ///
    /// In this order:
    ///
    /// 1. [`Error::WrongSigner`] if `directory` lists no device key for the
    ///    envelope's signer key id, the key is not a device key of
    ///    `account`, or the hub recorded its revocation at or before
    ///    `received_at`.
    /// 2. The envelope errors ([`Error::WrongStructureType`],
    ///    [`Error::UnsupportedAlgorithm`], [`Error::BadSignature`]) and the
    ///    payload errors ([`Error::UnknownVersion`], [`Error::Malformed`],
    ///    [`Error::OverLimit`], [`Error::UnsupportedAlgorithm`],
    ///    [`Error::UnknownCriticalExtension`]).
    /// 3. [`Error::WrongAccount`] if the comment names another account than
    ///    `account`.
    /// 4. [`Error::NotYetValid`] if created at is more than the allowed
    ///    clock skew after `now`.
    pub fn verify(
        &self,
        directory: &DirectoryAnswers<'_>,
        account: &AccountId,
        received_at: UnixTime,
        now: UnixTime,
    ) -> Result<VerifiedComment, Error> {
        self.verify_for(directory, account, None, received_at, now)
    }

    /// Verifies a comment for a viewer that will show it as published:
    /// steps 4 to 9 of section 9 of the specification, after the check of
    /// step 3 that the record names this comment id.
    ///
    /// The checks: [`Error::PublicationMismatch`] if `record` names another
    /// comment id than this envelope's, then those of
    /// [`verify`](Self::verify) with the account and receipt time of the
    /// record, with [`Error::PublicationMismatch`] after
    /// [`Error::WrongAccount`] if the comment answers another post than the
    /// record names. So a comment moved under another post never verifies.
    ///
    /// # What the caller must have checked
    ///
    /// As for [`verify`](Self::verify), and that `record` passed
    /// [`SignedCommentRecord::verify`] and
    /// [`VerifiedCommentRecord::check_requested`] at `now`.
    ///
    /// # Errors
    ///
    /// The first check that fails, in the order above.
    pub fn verify_published(
        &self,
        record: &VerifiedCommentRecord,
        directory: &DirectoryAnswers<'_>,
        now: UnixTime,
    ) -> Result<PublishedComment, Error> {
        let fields = record.contents();
        if fields.comment() != self.content_id() {
            return Err(Error::PublicationMismatch);
        }
        let comment = self.verify_for(
            directory,
            &fields.account(),
            Some(&fields.post()),
            fields.received_at(),
            now,
        )?;
        Ok(PublishedComment {
            record: record.clone(),
            comment,
        })
    }

    fn verify_for(
        &self,
        directory: &DirectoryAnswers<'_>,
        account: &AccountId,
        post: Option<&ContentId>,
        received_at: UnixTime,
        now: UnixTime,
    ) -> Result<VerifiedComment, Error> {
        let signer = directory
            .device_key(&self.signer_key_id())
            .ok_or(Error::WrongSigner)?;
        if signer.account() != *account {
            return Err(Error::WrongSigner);
        }
        signer.check_received(received_at)?;
        let comment = envelope::open_with(self, Ok(signer.key()))?;
        if comment.account != *account {
            return Err(Error::WrongAccount);
        }
        if post.is_some_and(|post| *post != comment.post) {
            return Err(Error::PublicationMismatch);
        }
        check_not_future(comment.created_at, now)?;
        Ok(Verified::new(self.clone(), comment))
    }

    /// The comment, read from an envelope without checking its signature.
    ///
    /// Only for a hub that verified these exact bytes with
    /// [`verify`](Self::verify) when it accepted the comment, and reads
    /// them back from its own storage, such as to hand the text to its
    /// reviewer. Nothing a viewer sees may rest on this answer.
    ///
    /// # Errors
    ///
    /// [`Error::WrongStructureType`], [`Error::UnsupportedAlgorithm`] and
    /// the payload errors of [`verify`](Self::verify).
    pub fn read_stored(&self) -> Result<Comment, Error> {
        envelope::read_unverified(self)
    }
}

impl Verified<Comment> {
    /// The comment id: the content id of the envelope bytes.
    pub fn id(&self) -> ContentId {
        self.content_id()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: UnixTime = UnixTime::from_secs(1_800_000_000);

    fn comment(text: &str) -> Comment {
        Comment::new(
            AccountId::from_bytes([2; 16]),
            ContentId::of(b"post"),
            AT,
            text,
        )
        .unwrap()
    }

    fn encode(comment: &Comment) -> Vec<u8> {
        let mut w = Writer::new();
        comment.write_payload(&mut w).unwrap();
        w.into_vec()
    }

    #[test]
    fn layout() {
        let plain = comment("Nice.").with_language(Some(LanguageTag::parse("en").unwrap()));
        let bytes = encode(&plain);
        assert_eq!(bytes.len(), 1 + 16 + 33 + 8 + 1 + 2 + 2 + 5 + 1);
        assert_eq!(bytes[0], COMMENT_VERSION);
        assert_eq!(&bytes[1..17], [2; 16]);
        assert_eq!(&bytes[17..50], ContentId::of(b"post").to_bytes());
        assert_eq!(&bytes[50..58], AT.as_secs().to_be_bytes());
        assert_eq!(&bytes[58..61], b"\x02en");
        assert_eq!(&bytes[61..63], 5u16.to_be_bytes());
        assert_eq!(&bytes[63..68], b"Nice.");
        assert_eq!(bytes[68], 0);
        assert_eq!(Comment::read_payload(&bytes), Ok(plain));
    }

    #[test]
    fn parse_errors_in_order() {
        let base = encode(&comment("Nice."));
        let with = |f: &dyn Fn(&mut Vec<u8>)| {
            let mut bytes = base.clone();
            f(&mut bytes);
            Comment::read_payload(&bytes)
        };
        assert_eq!(with(&|b| b[0] = 2), Err(Error::UnknownVersion));
        assert_eq!(with(&|b| b[17] = 2), Err(Error::UnsupportedAlgorithm));
        assert_eq!(with(&|b| b[58] = 36), Err(Error::OverLimit));
        // A language that is not a well-formed tag.
        assert_eq!(
            with(&|b| {
                b[58] = 1;
                b.insert(59, b'!');
            }),
            Err(Error::Malformed)
        );
        // An empty text.
        assert_eq!(
            with(&|b| {
                b[59..61].copy_from_slice(&0u16.to_be_bytes());
                b.drain(61..66);
            }),
            Err(Error::Malformed)
        );
        // A text that breaks the format rule: a carriage return.
        assert_eq!(with(&|b| b[61] = b'\r'), Err(Error::Malformed));
        // A text that is not UTF-8.
        assert_eq!(with(&|b| b[61] = 0xff), Err(Error::Malformed));
        assert_eq!(with(&|b| b.push(0)), Err(Error::Malformed));
        assert_eq!(
            with(&|b| {
                b.pop();
                b.extend([1, 0, REPLY_TO_EXTENSION as u8, 0, 0]);
            }),
            Err(Error::UnknownCriticalExtension)
        );
        for len in 0..base.len() {
            assert_eq!(
                Comment::read_payload(&base[..len]),
                Err(Error::Malformed),
                "{len}"
            );
        }
    }

    #[test]
    fn constructor_rules() {
        let account = AccountId::from_bytes([2; 16]);
        let post = ContentId::of(b"post");
        assert_eq!(Comment::new(account, post, AT, ""), Err(Error::Malformed));
        assert_eq!(
            Comment::new(account, post, AT, "a\u{202e}b"),
            Err(Error::Malformed)
        );
        let longest = "a".repeat(crate::limits::MAX_TEXT_LEN);
        assert!(Comment::new(account, post, AT, &longest).is_ok());
        let longer = "a".repeat(crate::limits::MAX_TEXT_LEN + 1);
        assert_eq!(
            Comment::new(account, post, AT, &longer),
            Err(Error::OverLimit)
        );
        assert_eq!(
            comment("x").with_extensions(vec![
                Extension::new(1, b"a").unwrap(),
                Extension::new(1, b"b").unwrap()
            ]),
            Err(Error::Malformed)
        );
    }

    #[test]
    fn the_publish_rule_counts_clusters_up_to_the_limit() {
        let at_limit = "é".repeat(MAX_COMMENT_TEXT_CLUSTERS);
        assert_eq!(comment(&at_limit).check_publishable(), Ok(()));
        let over = "é".repeat(MAX_COMMENT_TEXT_CLUSTERS + 1);
        assert_eq!(
            comment(&over).check_publishable(),
            Err(PublishCode::TooLong)
        );
        // Eight bytes a cluster: the byte limit comes first.
        let at_bytes = "👍🏽".repeat(MAX_COMMENT_TEXT_BYTES / 8);
        assert_eq!(comment(&at_bytes).check_publishable(), Ok(()));
        assert_eq!(
            comment(&format!("{at_bytes}a")).check_publishable(),
            Err(PublishCode::TooLong)
        );
        assert_eq!(
            comment(" leading space").check_publishable(),
            Err(PublishCode::InvalidFormat)
        );
        assert_eq!(
            comment("e\u{301}").check_publishable(),
            Err(PublishCode::NotNormalized)
        );
        assert_eq!(
            comment("zero\u{200b}width").check_publishable(),
            Err(PublishCode::InvalidCharacters)
        );
    }
}
