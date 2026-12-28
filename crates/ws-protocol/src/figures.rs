//! The figures record: the hub's signed statement of how often a part of a
//! collaboration was liked and viewed at one time.

use ws_crypto::SigningKey;

use crate::{
    AccountId, ContentId, Error, UnixTime,
    codec::{Reader, Writer},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    ids::check_not_future,
    object::{Extension, read_extensions, write_extensions},
    post::DirectoryAnswers,
};

/// The figures record payload version this crate reads and writes.
pub const FIGURES_RECORD_VERSION: u8 = 1;

/// A figures record: the hub states how many likes and views the content
/// with this content id, of this account, had at this time by its clock.
/// Signed by the hub media key. Section 11 of
/// `docs/protocol/collaborations.md`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct FiguresRecord {
    content: ContentId,
    account: AccountId,
    likes: u64,
    views: u64,
    taken_at: UnixTime,
    extensions: Vec<Extension>,
}

/// A figures record envelope that has not been verified.
pub type SignedFiguresRecord = Signed<FiguresRecord>;

/// A figures record that has been verified for the content it was asked for.
pub type VerifiedFiguresRecord = Verified<FiguresRecord>;

impl FiguresRecord {
    /// Builds a record with no extensions.
    pub fn new(
        content: ContentId,
        account: AccountId,
        (likes, views): (u64, u64),
        taken_at: UnixTime,
    ) -> Self {
        Self {
            content,
            account,
            likes,
            views,
            taken_at,
            extensions: Vec::new(),
        }
    }

    /// The id of the draft of the part that went live.
    pub fn content(&self) -> ContentId {
        self.content
    }

    /// The account that published it.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// How many accounts liked it.
    pub fn likes(&self) -> u64 {
        self.likes
    }

    /// How often it was viewed.
    pub fn views(&self) -> u64 {
        self.views
    }

    /// When the hub took the two numbers, by its clock.
    pub fn taken_at(&self) -> UnixTime {
        self.taken_at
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
    pub fn sign(&self, key: &SigningKey) -> Result<SignedFiguresRecord, Error> {
        envelope::sign(self, key)
    }
}

impl Sealed for FiguresRecord {}

impl Codec for FiguresRecord {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(FIGURES_RECORD_VERSION);
        self.content.write(w);
        w.bytes(self.account.as_bytes());
        w.u64(self.likes);
        w.u64(self.views);
        w.u64(self.taken_at.as_secs());
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != FIGURES_RECORD_VERSION {
            return Err(Error::UnknownVersion);
        }
        let record = Self {
            content: ContentId::read(&mut r)?,
            account: AccountId::from_bytes(r.array()?),
            likes: r.u64()?,
            views: r.u64()?,
            taken_at: UnixTime::from_secs(r.u64()?),
            extensions: read_extensions(&mut r)?,
        };
        r.finish()?;
        Ok(record)
    }
}

impl Structure for FiguresRecord {
    const STRUCTURE_TYPE: StructureType = StructureType::FiguresRecord;
}

impl Signed<FiguresRecord> {
    /// Verifies the record for the content `content` of `account`: section
    /// 11.1 of the specification.
    ///
    /// # Errors
    ///
    /// In this order: the envelope errors, with [`Error::WrongSigner`] if
    /// `directory` lists no hub media key for the signer key id or lists it as
    /// revoked, the payload errors, [`Error::PublicationMismatch`] for a record
    /// of another content or account, and [`Error::NotYetValid`] if it was
    /// taken more than the allowed clock skew after `now`.
    pub fn verify(
        &self,
        directory: &DirectoryAnswers<'_>,
        (content, account): (&ContentId, &AccountId),
        now: UnixTime,
    ) -> Result<VerifiedFiguresRecord, Error> {
        let key = directory.hub_media_key(&self.signer_key_id());
        let record = envelope::open_with(self, key)?;
        if record.content != *content || record.account != *account {
            return Err(Error::PublicationMismatch);
        }
        check_not_future(record.taken_at, now)?;
        Ok(Verified::new(self.clone(), record))
    }
}
