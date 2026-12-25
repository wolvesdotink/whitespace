//! The media manifest a creator signs.

use ws_crypto::{SigningKey, VerifyingKey};

use crate::{
    AccountId, ContentId, Error, ObjectEntry, UnixTime,
    codec::{Reader, Writer, narrow},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    ids::{check_not_ended, check_not_future},
    limits::{MAX_MANIFEST_LIFETIME_SECS, MAX_MANIFEST_OBJECTS, MAX_STORY_PUBLISH_DELAY_SECS},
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
/// this account, and suggested these locations, until the expiry time if
/// the manifest has one. It does not cover objects that others derive
/// later. Those come in a [`Derivation`](crate::Derivation).
///
/// A manifest with an expiry time is a story. It verifies only until that
/// time plus the clock skew, and derivations of it stop verifying with it.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Manifest {
    account: AccountId,
    created_at: UnixTime,
    /// [`UnixTime::NEVER`] for a manifest that does not expire.
    expires_at: UnixTime,
    objects: Vec<ObjectEntry>,
    extensions: Vec<Extension>,
}

/// A manifest envelope that has not been verified.
pub type SignedManifest = Signed<Manifest>;

/// A manifest whose signature has been verified, and that had not expired
/// at the time given to `verify`.
pub type VerifiedManifest = Verified<Manifest>;

impl Manifest {
    /// Builds a manifest that does not expire, with no extensions.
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
            expires_at: UnixTime::NEVER,
            objects,
            extensions: Vec::new(),
        })
    }

    /// Sets when the manifest expires. [`UnixTime::NEVER`] means that it
    /// does not expire.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] if `expires_at` is not after the created at,
    /// and [`Error::OverLimit`] if it lies more than
    /// [`MAX_MANIFEST_LIFETIME_SECS`] after it.
    pub fn with_expiry(mut self, expires_at: UnixTime) -> Result<Self, Error> {
        check_lifetime(self.created_at, expires_at)?;
        self.expires_at = expires_at;
        Ok(self)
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

    /// When the manifest expires, by the creator's clock, or `None` if it
    /// does not expire.
    pub fn expires_at(&self) -> Option<UnixTime> {
        (self.expires_at != UnixTime::NEVER).then_some(self.expires_at)
    }

    /// Checks that the manifest has not expired at `now`.
    ///
    /// A manifest has expired once `now` is at or after its expiry time
    /// plus [`MAX_CLOCK_SKEW_SECS`](crate::limits::MAX_CLOCK_SKEW_SECS).
    /// `verify` runs this check once. A viewer that keeps a verified
    /// manifest runs it again before each use.
    ///
    /// `now` comes from the viewer's [`TimeFloor`](crate::TimeFloor), never
    /// straight from the system clock. Outside post verification that is
    /// the storage time floor; as part of verifying a post it is the one
    /// reading of the directory time floor that posts section 11 requires.
    /// Store the floor before acting on the result. Then, while that
    /// floor remains nondecreasing, a manifest that has expired at one
    /// check stays expired at every later check that reads the same
    /// floor, also after the system clock went back. A storage floor that
    /// the app lowers gives no such guarantee from the lowered value on. A
    /// check that reads the other floor can find it unexpired until that
    /// floor reaches the deadline (storage section 13).
    ///
    /// # Errors
    ///
    /// [`Error::Expired`] if the manifest has expired.
    pub fn check_not_expired(&self, now: UnixTime) -> Result<(), Error> {
        check_not_ended(self.expires_at, now)
    }

    /// Checks that the hub may publish the manifest at `hub_now`, its own
    /// clock read in the step that publishes.
    ///
    /// A manifest without an expiry time passes. A story passes only while
    /// `hub_now` is before its expiry time, with no clock skew in the
    /// hub's favour, and before its created at plus
    /// [`MAX_STORY_PUBLISH_DELAY_SECS`]. So the hub lists a story it
    /// publishes for more than its lifetime minus that bound. The hub runs
    /// this after [`SignedManifest::verify`] and after every object passed
    /// the publish gate of section 8 of the specification.
    ///
    /// # Errors
    ///
    /// [`Error::Expired`] if the story has expired by `hub_now`, or its
    /// created at is too old.
    pub fn check_publishable(&self, hub_now: UnixTime) -> Result<(), Error> {
        if self.expires_at == UnixTime::NEVER {
            return Ok(());
        }
        let latest = self.created_at.saturating_add(MAX_STORY_PUBLISH_DELAY_SECS);
        if hub_now >= self.expires_at || hub_now >= latest {
            return Err(Error::Expired);
        }
        Ok(())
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

fn check_lifetime(created_at: UnixTime, expires_at: UnixTime) -> Result<(), Error> {
    if expires_at == UnixTime::NEVER {
        return Ok(());
    }
    match expires_at.as_secs().checked_sub(created_at.as_secs()) {
        None | Some(0) => Err(Error::Malformed),
        Some(lifetime) if lifetime > MAX_MANIFEST_LIFETIME_SECS => Err(Error::OverLimit),
        Some(_) => Ok(()),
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
        w.u64(self.expires_at.as_secs());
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
        let expires_at = UnixTime::from_secs(r.u64()?);
        check_lifetime(created_at, expires_at)?;
        let count = usize::from(r.u16()?);
        check_count(count)?;
        let objects = read_entries(&mut r, count)?;
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            account,
            created_at,
            expires_at,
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
    /// `now` is the caller's current time from a [`TimeFloor`](crate::TimeFloor):
    /// the later of the system time and every time the caller used before.
    /// A viewer that passes the raw system time can verify an expired
    /// story again after its clock went back. Outside post verification
    /// that is the storage time floor; as part of verifying a post it is
    /// the one reading of the directory time floor that posts section 11
    /// requires. Expiry stays in force only among checks that read the
    /// same floor, see [`Manifest::check_not_expired`].
    ///
    /// # Errors
    ///
    /// In this order: [`Error::WrongStructureType`],
    /// [`Error::UnsupportedAlgorithm`], [`Error::WrongSigner`],
    /// [`Error::BadSignature`], then the payload errors
    /// ([`Error::UnknownVersion`], [`Error::Malformed`],
    /// [`Error::OverLimit`], [`Error::UnsupportedAlgorithm`],
    /// [`Error::UnknownCriticalExtension`]), then [`Error::NotYetValid`] if
    /// `created_at` is more than the allowed clock skew after `now`, then
    /// [`Error::Expired`] if the manifest has expired at `now`, see
    /// [`Manifest::check_not_expired`].
    pub fn verify(
        &self,
        creator_key: &VerifyingKey,
        now: UnixTime,
    ) -> Result<VerifiedManifest, Error> {
        let manifest = envelope::open(self, creator_key)?;
        check_not_future(manifest.created_at, now)?;
        manifest.check_not_expired(now)?;
        Ok(Verified::new(self.clone(), manifest))
    }

    /// Verifies the envelope like [`verify`](Self::verify), but without
    /// the expiry check, for a retained copy of a story.
    ///
    /// Only its creator reads a story after it has expired, from the
    /// private archive. Their app uses this method and must not show the
    /// result anywhere else. A collaboration record keeps the approved
    /// draft, whose manifest lasts, and needs no such copy. The result is a
    /// [`RetainedManifest`], which no derivation verifies against, so
    /// renditions and HLS of an expired story stay unusable.
    ///
    /// # Errors
    ///
    /// As for [`verify`](Self::verify), without [`Error::Expired`].
    pub fn verify_retained(
        &self,
        creator_key: &VerifyingKey,
        now: UnixTime,
    ) -> Result<RetainedManifest, Error> {
        let manifest = envelope::open(self, creator_key)?;
        check_not_future(manifest.created_at, now)?;
        Ok(RetainedManifest {
            verified: Verified::new(self.clone(), manifest),
        })
    }
}

/// A manifest whose signature has been verified without the expiry check:
/// a retained copy of a story, for the creator's archive or a
/// collaboration record.
///
/// It is a separate type so that it cannot stand in for a
/// [`VerifiedManifest`]. No derivation verifies against it:
///
/// ```compile_fail,E0308
/// use ws_crypto::VerifyingKey;
/// use ws_protocol::{RetainedManifest, SignedDerivation, UnixTime};
///
/// fn derive(d: &SignedDerivation, key: &VerifyingKey, m: &RetainedManifest, now: UnixTime) {
///     let _ = d.verify(key, m, now);
/// }
/// ```
///
/// Only [`SignedManifest::verify_retained`] creates one:
///
/// ```compile_fail,E0451
/// use ws_protocol::{RetainedManifest, VerifiedManifest};
///
/// fn forge(verified: VerifiedManifest) -> RetainedManifest {
///     RetainedManifest { verified }
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RetainedManifest {
    verified: VerifiedManifest,
}

impl RetainedManifest {
    /// The verified contents. The expiry time may have passed.
    pub fn contents(&self) -> &Manifest {
        self.verified.contents()
    }

    /// The manifest id, as for [`Verified::<Manifest>::id`].
    pub fn id(&self) -> ContentId {
        self.verified.id()
    }

    /// The key id of the key that signed.
    pub fn signer(&self) -> crate::KeyId {
        self.verified.signer()
    }

    /// The envelope bytes, for storing.
    pub fn as_bytes(&self) -> &[u8] {
        self.verified.as_bytes()
    }
}

impl Verified<Manifest> {
    /// The manifest id: the content id of the envelope bytes. Derivations
    /// refer to the manifest by this id.
    pub fn id(&self) -> ContentId {
        self.content_id()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_manifest_lifetime_must_be_positive_and_at_most_the_longest_one() {
        let t = UnixTime::from_secs;
        let max = MAX_MANIFEST_LIFETIME_SECS;
        assert_eq!(check_lifetime(t(100), UnixTime::NEVER), Ok(()));
        assert_eq!(check_lifetime(t(100), t(100)), Err(Error::Malformed));
        assert_eq!(check_lifetime(t(100), t(99)), Err(Error::Malformed));
        assert_eq!(check_lifetime(t(100), t(101)), Ok(()));
        assert_eq!(check_lifetime(t(100), t(100 + max)), Ok(()));
        assert_eq!(check_lifetime(t(100), t(101 + max)), Err(Error::OverLimit));
    }
}
