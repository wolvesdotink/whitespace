//! The publication record: the hub's signed statement that it published
//! a post, and when it received it.

use ws_crypto::SigningKey;

use crate::{
    AccountId, ContentId, Error, UnixTime,
    codec::{Reader, Writer},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    ids::check_not_future,
    object::{Extension, normalize_extensions, read_extensions, write_extensions},
    post::DirectoryAnswers,
};

/// The publication record payload version this crate reads and writes.
pub const PUBLICATION_VERSION: u8 = 1;

/// When the hub first received a post envelope, and, for a post with
/// media, which manifest it received with it and when it first received
/// that manifest envelope.
///
/// A viewer takes these from a [`VerifiedPublication`], with
/// [`Publication::receipts`]. The hub, which verifies a post before it
/// signs a record for it, builds them from its own records.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Receipts {
    post: UnixTime,
    manifest: Option<(ContentId, UnixTime)>,
}

impl Receipts {
    /// The receipt time of the post, and the manifest id and receipt time
    /// of its manifest, or `None` for a post without media.
    pub const fn new(post: UnixTime, manifest: Option<(ContentId, UnixTime)>) -> Self {
        Self { post, manifest }
    }

    /// When the hub first received the post envelope.
    pub const fn post(&self) -> UnixTime {
        self.post
    }

    /// The manifest id of the post's manifest and when the hub first
    /// received the manifest envelope, or `None` for a post without media.
    pub const fn manifest(&self) -> Option<(ContentId, UnixTime)> {
        self.manifest
    }
}

/// A publication record: the hub states that it published the post with
/// this post id, for this account, when it first received the post and,
/// for a post with media, its manifest, and when it published the post.
/// Signed by the hub media key. Section 12.4 of the specification.
///
/// A viewer shows a post as published only with a verified record for
/// it, and decides revocation by the receipt times in the record, never
/// by the post's own created at. The record does not say that the post
/// still exists: the hub can serve the record of a deleted post again,
/// as it can serve the post.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Publication {
    post: ContentId,
    account: AccountId,
    received_at: UnixTime,
    published_at: UnixTime,
    manifest: Option<(ContentId, UnixTime)>,
    extensions: Vec<Extension>,
}

/// A publication record envelope that has not been verified.
pub type SignedPublication = Signed<Publication>;

/// A publication record whose signature and times have been verified.
pub type VerifiedPublication = Verified<Publication>;

impl Publication {
    /// Builds a record with no extensions.
    ///
    /// `post` is the post id, `receipts` the times the hub recorded when
    /// it first received the post and its manifest, and `published_at`
    /// the time it published the post.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] if `published_at` is before the post's receipt
    /// time, or the manifest's receipt time is after `published_at`.
    pub fn new(
        post: ContentId,
        account: AccountId,
        receipts: Receipts,
        published_at: UnixTime,
    ) -> Result<Self, Error> {
        check_times(receipts.post, published_at, receipts.manifest)?;
        Ok(Self {
            post,
            account,
            received_at: receipts.post,
            published_at,
            manifest: receipts.manifest,
            extensions: Vec::new(),
        })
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

    /// The post id of the published post.
    pub fn post(&self) -> ContentId {
        self.post
    }

    /// The account the hub published the post for.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// When the hub first received the post envelope, by its clock. It
    /// decides whether a post signed by a revoked key counts.
    pub fn received_at(&self) -> UnixTime {
        self.received_at
    }

    /// When the hub published the post, by its clock. Feeds order by it.
    pub fn published_at(&self) -> UnixTime {
        self.published_at
    }

    /// The manifest id of the post's manifest, and when the hub first
    /// received the manifest envelope, or `None` for a post without media.
    pub fn manifest(&self) -> Option<(ContentId, UnixTime)> {
        self.manifest
    }

    /// The receipt times, for
    /// [`SignedPost::verify`](crate::post::SignedPost::verify).
    pub fn receipts(&self) -> Receipts {
        Receipts::new(self.received_at, self.manifest)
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
    pub fn sign(&self, key: &SigningKey) -> Result<SignedPublication, Error> {
        envelope::sign(self, key)
    }
}

/// The publication time is at or after the post's receipt time, and the
/// manifest's receipt time is at or before the publication time.
fn check_times(
    received_at: UnixTime,
    published_at: UnixTime,
    manifest: Option<(ContentId, UnixTime)>,
) -> Result<(), Error> {
    let manifest_late = manifest.is_some_and(|(_, at)| at > published_at);
    if published_at < received_at || manifest_late {
        return Err(Error::Malformed);
    }
    Ok(())
}

impl Sealed for Publication {}

impl Codec for Publication {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(PUBLICATION_VERSION);
        self.post.write(w);
        w.bytes(self.account.as_bytes());
        w.u64(self.received_at.as_secs());
        w.u64(self.published_at.as_secs());
        match self.manifest {
            None => w.u8(0),
            Some((id, received_at)) => {
                w.u8(1);
                id.write(w);
                w.u64(received_at.as_secs());
            }
        }
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != PUBLICATION_VERSION {
            return Err(Error::UnknownVersion);
        }
        let post = ContentId::read(&mut r)?;
        let account = AccountId::from_bytes(r.array()?);
        let received_at = UnixTime::from_secs(r.u64()?);
        let published_at = UnixTime::from_secs(r.u64()?);
        if published_at < received_at {
            return Err(Error::Malformed);
        }
        let manifest = match r.u8()? {
            0 => None,
            1 => {
                let id = ContentId::read(&mut r)?;
                Some((id, UnixTime::from_secs(r.u64()?)))
            }
            _ => return Err(Error::Malformed),
        };
        check_times(received_at, published_at, manifest)?;
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            post,
            account,
            received_at,
            published_at,
            manifest,
            extensions,
        })
    }
}

impl Structure for Publication {
    const STRUCTURE_TYPE: StructureType = StructureType::Publication;
}

impl Signed<Publication> {
    /// Verifies the envelope with the hub media key its signer key id
    /// names in `directory`, parses the record and checks its publication
    /// time. Step 1 of section 11 of the specification.
    ///
    /// For a viewer, `now` is one reading of its directory time floor, a
    /// [`TimeFloor`](crate::TimeFloor) it never lowers, the same reading
    /// the rest of the post's verification uses.
    ///
    /// # What the caller must have checked
    ///
    /// `directory` comes from the trusted path
    /// [`DirectoryAnswers::from_hub_records`], and its answer for the hub
    /// media key holds at `now`. A viewer verifies records through
    /// [`DirectoryState::verify_published_post`](crate::directory::DirectoryState::verify_published_post)
    /// instead. Without an answer the key is left out, and the record
    /// fails with [`Error::WrongSigner`].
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
    /// if the publication time is more than the allowed clock skew after
    /// `now`.
    pub fn verify(
        &self,
        directory: &DirectoryAnswers<'_>,
        now: UnixTime,
    ) -> Result<VerifiedPublication, Error> {
        let key = directory.hub_media_key(&self.signer_key_id());
        let record = envelope::open_with(self, key)?;
        check_not_future(record.published_at, now)?;
        Ok(Verified::new(self.clone(), record))
    }
}

impl Verified<Publication> {
    /// Checks the record against what the viewer asked the hub for: a
    /// post id, an account, both or neither. Step 2 of section 11.
    ///
    /// # Errors
    ///
    /// [`Error::PublicationMismatch`] if the record names another post
    /// than `post`, then [`Error::WrongAccount`] if it names another
    /// account than `account`.
    pub fn check_requested(
        &self,
        post: Option<&ContentId>,
        account: Option<&AccountId>,
    ) -> Result<(), Error> {
        let record = self.contents();
        if post.is_some_and(|id| *id != record.post) {
            return Err(Error::PublicationMismatch);
        }
        if account.is_some_and(|a| *a != record.account) {
            return Err(Error::WrongAccount);
        }
        Ok(())
    }

    /// Whether this record and `other` conflict: both name the same post
    /// id, and they differ in the account, a receipt time, the publication
    /// time or the manifest they bind. Section 12.5 of the specification.
    ///
    /// Re-signing a record keeps all of these, so two verified records
    /// that conflict show a dishonest or compromised hub, or a stolen hub
    /// media key. A viewer that holds both withholds the post. Records of
    /// different posts never conflict, and neither do two records that
    /// differ only in their extensions or signatures.
    pub fn conflicts_with(&self, other: &VerifiedPublication) -> bool {
        let (a, b) = (self.contents(), other.contents());
        a.post == b.post
            && (a.account != b.account
                || a.received_at != b.received_at
                || a.published_at != b.published_at
                || a.manifest != b.manifest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AT: UnixTime = UnixTime::from_secs(1_000);

    fn record(manifest: Option<(ContentId, UnixTime)>) -> Publication {
        Publication::new(
            ContentId::of(b"post"),
            AccountId::from_bytes([1; 16]),
            Receipts::new(AT, manifest),
            AT.saturating_add(10),
        )
        .unwrap()
    }

    fn encode(record: &Publication) -> Vec<u8> {
        let mut w = Writer::new();
        record.write_payload(&mut w).unwrap();
        w.into_vec()
    }

    #[test]
    fn layout_without_and_with_a_manifest() {
        let plain = record(None);
        let bytes = encode(&plain);
        assert_eq!(bytes.len(), 1 + 33 + 16 + 8 + 8 + 1 + 1);
        assert_eq!(bytes[0], PUBLICATION_VERSION);
        assert_eq!(&bytes[1..34], ContentId::of(b"post").to_bytes());
        assert_eq!(&bytes[34..50], [1; 16]);
        assert_eq!(&bytes[50..58], 1_000u64.to_be_bytes());
        assert_eq!(&bytes[58..66], 1_010u64.to_be_bytes());
        assert_eq!(&bytes[66..], [0, 0]);
        assert_eq!(Publication::read_payload(&bytes), Ok(plain));

        let manifest = ContentId::of(b"manifest");
        let with = record(Some((manifest, UnixTime::from_secs(990))));
        let bytes = encode(&with);
        assert_eq!(bytes.len(), 1 + 33 + 16 + 8 + 8 + 1 + 33 + 8 + 1);
        assert_eq!(bytes[66], 1);
        assert_eq!(&bytes[67..100], manifest.to_bytes());
        assert_eq!(&bytes[100..108], 990u64.to_be_bytes());
        assert_eq!(Publication::read_payload(&bytes), Ok(with));
    }

    #[test]
    fn times_must_be_in_order() {
        let post = ContentId::of(b"post");
        let account = AccountId::from_bytes([1; 16]);
        let manifest = ContentId::of(b"manifest");
        // Published at the receipt time, and a manifest received at the
        // publication time, are allowed.
        assert!(Publication::new(post, account, Receipts::new(AT, None), AT).is_ok());
        assert!(
            Publication::new(post, account, Receipts::new(AT, Some((manifest, AT))), AT).is_ok()
        );
        assert_eq!(
            Publication::new(
                post,
                account,
                Receipts::new(AT, None),
                UnixTime::from_secs(999)
            ),
            Err(Error::Malformed)
        );
        assert_eq!(
            Publication::new(
                post,
                account,
                Receipts::new(AT, Some((manifest, UnixTime::from_secs(1_001)))),
                AT
            ),
            Err(Error::Malformed)
        );
    }

    #[test]
    fn parse_errors_in_order() {
        let base = encode(&record(Some((ContentId::of(b"m"), AT))));
        let with = |f: &dyn Fn(&mut Vec<u8>)| {
            let mut bytes = base.clone();
            f(&mut bytes);
            Publication::read_payload(&bytes)
        };
        assert_eq!(with(&|b| b[0] = 2), Err(Error::UnknownVersion));
        assert_eq!(with(&|b| b[1] = 2), Err(Error::UnsupportedAlgorithm));
        // Published before received.
        assert_eq!(
            with(&|b| b[58..66].copy_from_slice(&999u64.to_be_bytes())),
            Err(Error::Malformed)
        );
        assert_eq!(with(&|b| b[66] = 2), Err(Error::Malformed));
        assert_eq!(with(&|b| b[67] = 2), Err(Error::UnsupportedAlgorithm));
        // The manifest received after the publication time.
        assert_eq!(
            with(&|b| b[100..108].copy_from_slice(&1_011u64.to_be_bytes())),
            Err(Error::Malformed)
        );
        assert_eq!(with(&|b| b.push(0)), Err(Error::Malformed));
        assert_eq!(
            with(&|b| {
                b.pop();
            }),
            Err(Error::Malformed)
        );
        assert_eq!(
            with(&|b| {
                b.pop();
                b.extend([1, 0, 2, 0, 0]);
            }),
            Err(Error::UnknownCriticalExtension)
        );
        // Truncated anywhere before the end.
        for len in 0..base.len() {
            assert_eq!(
                Publication::read_payload(&base[..len]),
                Err(Error::Malformed),
                "{len}"
            );
        }
    }
}
