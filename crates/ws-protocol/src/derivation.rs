//! Derivations: objects the hub makes from a creator's original.

use ws_crypto::{SigningKey, VerifyingKey};

use crate::{
    ContentId, Error, ObjectEntry, ObjectRole, UnixTime,
    codec::{Reader, Writer, narrow},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    ids::check_not_future,
    limits::MAX_DERIVED_OBJECTS,
    manifest::VerifiedManifest,
    object::{
        Extension, check_unique, normalize_extensions, read_entries, read_extensions,
        write_extensions,
    },
};

/// The derivation payload version this crate reads and writes.
pub const DERIVATION_VERSION: u8 = 1;

/// Objects derived from one original of one manifest, such as resized
/// images, a transcoded video and its HLS playlist and segments, signed by
/// the hub media key.
///
/// A derivation has no expiry time of its own. It verifies only against a
/// manifest that has not expired, so it ends with its manifest.
///
/// The creator cannot sign bytes they never saw, so the hub signs these.
/// The signature says: the hub vouches that these objects were made from
/// that original and that it scanned them. A viewer can check that each
/// object matches its content id, but cannot check that the hub derived it
/// faithfully. A viewer who doubts the hub can fetch the creator-signed
/// original instead.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Derivation {
    manifest: ContentId,
    source: ContentId,
    created_at: UnixTime,
    objects: Vec<ObjectEntry>,
    extensions: Vec<Extension>,
}

/// A derivation envelope that has not been verified.
pub type SignedDerivation = Signed<Derivation>;

/// A derivation whose signature and binding to its manifest have been
/// verified.
pub type VerifiedDerivation = Verified<Derivation>;

impl Derivation {
    /// Builds a derivation with no extensions.
    ///
    /// `manifest` is the manifest id from [`Verified::id`], and `source` the
    /// content id of the original the objects derive from.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] if `objects` is empty, lists a content id twice
    /// or contains an object with role [`ObjectRole::Original`], and
    /// [`Error::OverLimit`] for more than [`MAX_DERIVED_OBJECTS`] objects.
    pub fn new(
        manifest: ContentId,
        source: ContentId,
        created_at: UnixTime,
        objects: Vec<ObjectEntry>,
    ) -> Result<Self, Error> {
        check_count(objects.len())?;
        check_unique(&objects)?;
        if objects.iter().any(|e| e.role() == ObjectRole::Original) {
            return Err(Error::Malformed);
        }
        Ok(Self {
            manifest,
            source,
            created_at,
            objects,
            extensions: Vec::new(),
        })
    }

    /// Replaces the extensions of the derivation.
    ///
    /// # Errors
    ///
    /// As for [`ObjectEntry::with_extensions`].
    pub fn with_extensions(mut self, extensions: Vec<Extension>) -> Result<Self, Error> {
        self.extensions = normalize_extensions(extensions)?;
        Ok(self)
    }

    /// The id of the manifest this derivation extends.
    pub fn manifest(&self) -> ContentId {
        self.manifest
    }

    /// The content id of the original the objects derive from.
    pub fn source(&self) -> ContentId {
        self.source
    }

    /// When the hub made the derivation, by its clock.
    pub fn created_at(&self) -> UnixTime {
        self.created_at
    }

    /// The derived objects.
    pub fn objects(&self) -> &[ObjectEntry] {
        &self.objects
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

    /// Signs the derivation with the hub media key.
    ///
    /// # Errors
    ///
    /// As for [`Manifest::sign`](crate::Manifest::sign).
    pub fn sign(&self, key: &SigningKey) -> Result<SignedDerivation, Error> {
        envelope::sign(self, key)
    }
}

fn check_count(count: usize) -> Result<(), Error> {
    if count == 0 {
        Err(Error::Malformed)
    } else if count > MAX_DERIVED_OBJECTS {
        Err(Error::OverLimit)
    } else {
        Ok(())
    }
}

impl Sealed for Derivation {}

impl Codec for Derivation {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(DERIVATION_VERSION);
        self.manifest.write(w);
        self.source.write(w);
        w.u64(self.created_at.as_secs());
        w.u16(narrow(self.objects.len())?);
        for entry in &self.objects {
            entry.write(w)?;
        }
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != DERIVATION_VERSION {
            return Err(Error::UnknownVersion);
        }
        let manifest = ContentId::read(&mut r)?;
        let source = ContentId::read(&mut r)?;
        let created_at = UnixTime::from_secs(r.u64()?);
        let count = usize::from(r.u16()?);
        check_count(count)?;
        let objects = read_entries(&mut r, count)?;
        if objects.iter().any(|e| e.role() == ObjectRole::Original) {
            return Err(Error::Malformed);
        }
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            manifest,
            source,
            created_at,
            objects,
            extensions,
        })
    }
}

impl Structure for Derivation {
    const STRUCTURE_TYPE: StructureType = StructureType::Derivation;
}

impl Signed<Derivation> {
    /// Verifies the envelope against the hub media key `hub_media_key`,
    /// parses the derivation and checks that it extends `manifest`.
    ///
    /// # Errors
    ///
    /// The envelope and payload errors of
    /// [`Signed::<Manifest>::verify`](crate::SignedManifest::verify), then in
    /// this order: [`Error::ManifestMismatch`] if the derivation names
    /// another manifest, [`Error::UnknownSource`] if its source is not an
    /// object with role [`ObjectRole::Original`] in `manifest`,
    /// [`Error::NotYetValid`] if `created_at` is more than the allowed clock
    /// skew after `now`, and [`Error::Expired`] if `manifest` has expired at
    /// `now`. So a derivation never outlives its manifest, even when the
    /// caller verified the manifest earlier.
    ///
    /// `now` comes from the caller's [`TimeFloor`](crate::TimeFloor), as
    /// for [`SignedManifest::verify`](crate::SignedManifest::verify).
    pub fn verify(
        &self,
        hub_media_key: &VerifyingKey,
        manifest: &VerifiedManifest,
        now: UnixTime,
    ) -> Result<VerifiedDerivation, Error> {
        let derivation = envelope::open(self, hub_media_key)?;
        if derivation.manifest != manifest.id() {
            return Err(Error::ManifestMismatch);
        }
        let is_original = manifest
            .contents()
            .object(&derivation.source)
            .is_some_and(|entry| entry.role() == ObjectRole::Original);
        if !is_original {
            return Err(Error::UnknownSource);
        }
        check_not_future(derivation.created_at, now)?;
        manifest.contents().check_not_expired(now)?;
        Ok(Verified::new(self.clone(), derivation))
    }
}
