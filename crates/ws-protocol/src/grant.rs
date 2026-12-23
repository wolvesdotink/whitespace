//! Upload grants: the hub's permission for one upload to one provider.

use ws_crypto::{SigningKey, VerifyingKey};

use crate::{
    AccountId, ContentId, Error, GrantId, KeyId, MediaType, ObjectVerifier, ProviderId, UnixTime,
    codec::{Reader, Writer},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    ids::check_not_future,
    limits::{
        MAX_CLOCK_SKEW_SECS, MAX_GRANT_EXTENSION_LIST_LEN, MAX_GRANT_LIFETIME_SECS, MAX_OBJECT_SIZE,
    },
    object::{Extension, normalize_extensions, read_extensions, write_extensions},
};

/// The grant payload version this crate reads and writes.
pub const GRANT_VERSION: u8 = 1;

/// Permission, signed by the hub grant key, to upload exactly one object to
/// exactly one storage provider within a short time.
///
/// The grant binds the exact content id and size, so a stolen grant only
/// lets the thief upload the bytes the creator meant to upload.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct UploadGrant {
    fields: UploadGrantFields,
    extensions: Vec<Extension>,
}

/// The fields of an [`UploadGrant`], for building one with
/// [`UploadGrant::new`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct UploadGrantFields {
    /// Unique id for replay protection, from a secure random source.
    pub id: GrantId,
    /// The account the upload is for.
    pub account: AccountId,
    /// The device key that asked for the grant, or the hub grant key when the
    /// account is an organisation's or the hub uploads itself.
    pub device_key: KeyId,
    /// The only provider that may accept the upload.
    pub provider: ProviderId,
    /// The exact content id of the bytes.
    pub object: ContentId,
    /// The exact size of the bytes.
    pub size: u64,
    /// The media type the provider stores with the staged generation if it
    /// attaches that generation. Reusing an attached generation leaves its
    /// stored media type unchanged. Viewers decode by the signed object
    /// entry.
    pub media_type: MediaType,
    /// When the hub issued the grant. The grant is valid from then on.
    pub issued_at: UnixTime,
    /// When the grant stops being valid.
    pub expires_at: UnixTime,
}

/// A grant envelope that has not been verified.
pub type SignedGrant = Signed<UploadGrant>;

/// A grant whose signature, target and validity period have been verified.
pub type VerifiedGrant = Verified<UploadGrant>;

impl UploadGrant {
    /// Builds a grant with no extensions.
    ///
    /// # Errors
    ///
    /// - [`Error::Malformed`] if `size` is 0, `expires_at` is not after
    ///   `issued_at`, or the media type was built from code 0.
    /// - [`Error::OverLimit`] if `size` is above [`MAX_OBJECT_SIZE`] or the
    ///   grant is valid for longer than [`MAX_GRANT_LIFETIME_SECS`].
    /// - [`Error::UnknownMediaType`] for a media type this version does not
    ///   know.
    pub fn new(fields: UploadGrantFields) -> Result<Self, Error> {
        check_size(fields.size)?;
        let parsed = MediaType::from_code(fields.media_type.code())?;
        if parsed != fields.media_type {
            return Err(Error::Malformed);
        }
        check_media_type(parsed)?;
        check_period(fields.issued_at, fields.expires_at)?;
        Ok(Self {
            fields,
            extensions: Vec::new(),
        })
    }

    /// Replaces the extensions of the grant.
    ///
    /// # Errors
    ///
    /// As for [`ObjectEntry::with_extensions`](crate::ObjectEntry::with_extensions),
    /// plus [`Error::OverLimit`] if the encoded extension list is longer
    /// than [`MAX_GRANT_EXTENSION_LIST_LEN`] bytes, so that every grant fits
    /// the `Whitespace-Grant` header of the HTTP binding.
    pub fn with_extensions(mut self, extensions: Vec<Extension>) -> Result<Self, Error> {
        let extensions = normalize_extensions(extensions)?;
        check_extension_list_len(&extensions)?;
        self.extensions = extensions;
        Ok(self)
    }

    /// The fields of the grant.
    pub fn fields(&self) -> &UploadGrantFields {
        &self.fields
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

    /// Signs the grant with the hub grant key.
    ///
    /// # Errors
    ///
    /// As for [`Manifest::sign`](crate::Manifest::sign).
    pub fn sign(&self, key: &SigningKey) -> Result<SignedGrant, Error> {
        envelope::sign(self, key)
    }

    /// A verifier for the uploaded bytes: it accepts exactly the content id
    /// and size this grant names.
    pub fn object_verifier(&self) -> ObjectVerifier {
        ObjectVerifier::new(self.fields.object, self.fields.size)
    }
}

fn check_size(size: u64) -> Result<(), Error> {
    if size == 0 {
        Err(Error::Malformed)
    } else if size > MAX_OBJECT_SIZE {
        Err(Error::OverLimit)
    } else {
        Ok(())
    }
}

fn check_media_type(media_type: MediaType) -> Result<(), Error> {
    if media_type.is_known() {
        Ok(())
    } else {
        Err(Error::UnknownMediaType)
    }
}

/// Section 10.2: the encoded list, with its count byte and each
/// extension's type and length, is at most [`MAX_GRANT_EXTENSION_LIST_LEN`]
/// bytes.
fn check_extension_list_len(extensions: &[Extension]) -> Result<(), Error> {
    let len = extensions
        .iter()
        .try_fold(1usize, |len, e| {
            len.checked_add(4)?.checked_add(e.value().len())
        })
        .unwrap_or(usize::MAX);
    if len > MAX_GRANT_EXTENSION_LIST_LEN {
        Err(Error::OverLimit)
    } else {
        Ok(())
    }
}

fn check_period(issued_at: UnixTime, expires_at: UnixTime) -> Result<(), Error> {
    match expires_at.as_secs().checked_sub(issued_at.as_secs()) {
        None | Some(0) => Err(Error::Malformed),
        Some(lifetime) if lifetime > MAX_GRANT_LIFETIME_SECS => Err(Error::OverLimit),
        Some(_) => Ok(()),
    }
}

impl Sealed for UploadGrant {}

impl Codec for UploadGrant {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        let f = &self.fields;
        w.u8(GRANT_VERSION);
        w.bytes(f.id.as_bytes());
        w.bytes(f.account.as_bytes());
        w.bytes(f.device_key.as_bytes());
        w.bytes(f.provider.as_bytes());
        f.object.write(w);
        w.u64(f.size);
        w.u16(f.media_type.code());
        w.u64(f.issued_at.as_secs());
        w.u64(f.expires_at.as_secs());
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != GRANT_VERSION {
            return Err(Error::UnknownVersion);
        }
        let id = GrantId::from_bytes(r.array()?);
        let account = AccountId::from_bytes(r.array()?);
        let device_key = KeyId::from_bytes(r.array()?);
        let provider = ProviderId::from_bytes(r.array()?);
        let object = ContentId::read(&mut r)?;
        let size = r.u64()?;
        check_size(size)?;
        let media_type = MediaType::from_code(r.u16()?)?;
        check_media_type(media_type)?;
        let issued_at = UnixTime::from_secs(r.u64()?);
        let expires_at = UnixTime::from_secs(r.u64()?);
        check_period(issued_at, expires_at)?;
        let extensions = read_extensions(&mut r)?;
        check_extension_list_len(&extensions)?;
        r.finish()?;
        Ok(Self {
            fields: UploadGrantFields {
                id,
                account,
                device_key,
                provider,
                object,
                size,
                media_type,
                issued_at,
                expires_at,
            },
            extensions,
        })
    }
}

impl Structure for UploadGrant {
    const STRUCTURE_TYPE: StructureType = StructureType::UploadGrant;
}

impl Signed<UploadGrant> {
    /// Verifies the envelope against the hub grant key, parses the grant,
    /// and checks that it names `this_provider` and is valid at `now`.
    ///
    /// The grant is valid while `issued_at - skew <= now < expires_at +
    /// skew`, with the skew [`MAX_CLOCK_SKEW_SECS`]. Replay protection needs
    /// state and is the caller's job. Before it accepts the first byte, a
    /// provider must reserve the [`GrantId`] in one atomic step. That step
    /// reads the provider clock, which is stored durably and never
    /// goes back, checks the expiry again, and fails if the grant has
    /// expired or a record for the id already exists. A call to this method
    /// alone is not enough, because time passes between it and the
    /// reservation. The provider keeps the record until the provider clock
    /// reaches `expires_at` plus [`MAX_CLOCK_SKEW_SECS`]. Section 10.3 of
    /// the specification defines the provider clock, the order of steps and
    /// what to do after a crash.
    ///
    /// # Errors
    ///
    /// The envelope and payload errors of
    /// [`Signed::<Manifest>::verify`](crate::SignedManifest::verify), plus
    /// [`Error::UnknownMediaType`] for an unknown media type, then in this
    /// order: [`Error::WrongProvider`], [`Error::NotYetValid`],
    /// [`Error::Expired`].
    pub fn verify(
        &self,
        hub_grant_key: &VerifyingKey,
        this_provider: &ProviderId,
        now: UnixTime,
    ) -> Result<VerifiedGrant, Error> {
        let grant = envelope::open(self, hub_grant_key)?;
        if grant.fields.provider != *this_provider {
            return Err(Error::WrongProvider);
        }
        check_not_future(grant.fields.issued_at, now)?;
        if now >= grant.fields.expires_at.saturating_add(MAX_CLOCK_SKEW_SECS) {
            return Err(Error::Expired);
        }
        Ok(Verified::new(self.clone(), grant))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_grant_period_must_be_positive_and_at_most_the_longest_lifetime() {
        let t = UnixTime::from_secs;
        let max = MAX_GRANT_LIFETIME_SECS;
        assert_eq!(check_period(t(100), t(100)), Err(Error::Malformed));
        assert_eq!(check_period(t(100), t(99)), Err(Error::Malformed));
        assert_eq!(check_period(t(100), t(101)), Ok(()));
        assert_eq!(check_period(t(100), t(100 + max)), Ok(()));
        assert_eq!(check_period(t(100), t(101 + max)), Err(Error::OverLimit));
    }
}
