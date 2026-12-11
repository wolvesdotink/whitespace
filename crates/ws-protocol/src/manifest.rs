//! The media manifest a creator signs.

use ws_crypto::{SigningKey, VerifyingKey};

use crate::{
    AccountId, ContentId, Error, ObjectEntry, UnixTime,
    codec::{Reader, Writer, narrow},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    ids::check_not_future,
    limits::MAX_MANIFEST_OBJECTS,
    object::{
        Extension, check_unique, normalize_extensions, read_entries, read_extensions,
        write_extensions,
    },
};

/// The manifest payload version this crate reads and writes.
pub const MANIFEST_VERSION: u8 = 1;

/// A list of objects a creator publishes together, usually the media of one
/// post, signed by one of the creator's device keys.
///
/// The signature says: the holder of this device key chose exactly these
/// bytes (by content id and size), with these media types and roles, for
/// this account, and suggested these locations. It does not cover objects
/// that others derive later. Those come in a [`Derivation`](crate::Derivation).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Manifest {
    account: AccountId,
    created_at: UnixTime,
    objects: Vec<ObjectEntry>,
    extensions: Vec<Extension>,
}

/// A manifest envelope that has not been verified.
pub type SignedManifest = Signed<Manifest>;

/// A manifest whose signature has been verified.
pub type VerifiedManifest = Verified<Manifest>;

impl Manifest {
    /// Builds a manifest with no extensions.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] if `objects` is empty or lists a content id
    /// twice, and [`Error::OverLimit`] for more than
    /// [`MAX_MANIFEST_OBJECTS`] objects.
    pub fn new(
        account: AccountId,
        created_at: UnixTime,
        objects: Vec<ObjectEntry>,
    ) -> Result<Self, Error> {
        check_count(objects.len())?;
        check_unique(&objects)?;
        Ok(Self {
            account,
            created_at,
            objects,
            extensions: Vec::new(),
        })
    }

    /// Replaces the extensions of the manifest.
    ///
    /// # Errors
    ///
    /// As for [`ObjectEntry::with_extensions`].
    pub fn with_extensions(mut self, extensions: Vec<Extension>) -> Result<Self, Error> {
        self.extensions = normalize_extensions(extensions)?;
        Ok(self)
    }

    /// The account that publishes the objects.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// When the creator's device made the manifest, by its own clock.
    pub fn created_at(&self) -> UnixTime {
        self.created_at
    }

    /// The objects, in the order the creator listed them.
    pub fn objects(&self) -> &[ObjectEntry] {
        &self.objects
    }

    /// The entry for `id`, if the manifest lists it.
    pub fn object(&self, id: &ContentId) -> Option<&ObjectEntry> {
        self.objects.iter().find(|entry| entry.id() == *id)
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

    /// Signs the manifest with a creator device key.
    ///
    /// # Errors
    ///
    /// [`Error::UnsupportedAlgorithm`] if `key` is not ML-DSA-65,
    /// [`Error::OverLimit`] if the payload is too long, and
    /// [`Error::Signing`] if signing fails.
    pub fn sign(&self, key: &SigningKey) -> Result<SignedManifest, Error> {
        envelope::sign(self, key)
    }
}

fn check_count(count: usize) -> Result<(), Error> {
    if count == 0 {
        Err(Error::Malformed)
    } else if count > MAX_MANIFEST_OBJECTS {
        Err(Error::OverLimit)
    } else {
        Ok(())
    }
}

impl Sealed for Manifest {}

impl Codec for Manifest {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(MANIFEST_VERSION);
        w.bytes(self.account.as_bytes());
        w.u64(self.created_at.as_secs());
        w.u16(narrow(self.objects.len())?);
        for entry in &self.objects {
            entry.write(w)?;
        }
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != MANIFEST_VERSION {
            return Err(Error::UnknownVersion);
        }
        let account = AccountId::from_bytes(r.array()?);
        let created_at = UnixTime::from_secs(r.u64()?);
        let count = usize::from(r.u16()?);
        check_count(count)?;
        let objects = read_entries(&mut r, count)?;
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            account,
            created_at,
            objects,
            extensions,
        })
    }
}

impl Structure for Manifest {
    const STRUCTURE_TYPE: StructureType = StructureType::MediaManifest;
}

impl Signed<Manifest> {
    /// Verifies the envelope against the creator device key `creator_key`
    /// and parses the manifest.
    ///
    /// The caller must have established, through the key directory, that
    /// `creator_key` is a device key of the account the manifest names, or
    /// check [`Manifest::account`] against the directory afterwards.
    ///
    /// # Errors
    ///
    /// In this order: [`Error::WrongStructureType`],
    /// [`Error::UnsupportedAlgorithm`], [`Error::WrongSigner`],
    /// [`Error::BadSignature`], then the payload errors
    /// ([`Error::UnknownVersion`], [`Error::Malformed`],
    /// [`Error::OverLimit`], [`Error::UnsupportedAlgorithm`],
    /// [`Error::UnknownCriticalExtension`]), then [`Error::NotYetValid`] if
    /// `created_at` is more than the allowed clock skew after `now`.
    pub fn verify(
        &self,
        creator_key: &VerifyingKey,
        now: UnixTime,
    ) -> Result<VerifiedManifest, Error> {
        let manifest = envelope::open(self, creator_key)?;
        check_not_future(manifest.created_at, now)?;
        Ok(Verified::new(self.clone(), manifest))
    }
}

impl Verified<Manifest> {
    /// The manifest id: the content id of the envelope bytes. Derivations
    /// refer to the manifest by this id.
    pub fn id(&self) -> ContentId {
        self.content_id()
    }
}
