//! Leases: the hub's statement that a provider keeps objects until a time.

use ws_crypto::{SigningKey, VerifyingKey};

use crate::{
    AccountId, ContentId, Error, ProviderId, UnixTime,
    codec::{Reader, Writer, narrow},
    envelope::{self, Codec, Signed, Structure, StructureType, Verified, private::Sealed},
    ids::{check_not_ended, check_not_future},
    limits::{MAX_CLOCK_SKEW_SECS, MAX_LEASE_DELIVERY_SECS, MAX_LEASE_OBJECTS},
    object::{Extension, normalize_extensions, read_extensions, write_extensions},
};

/// The lease payload version this crate reads and writes.
pub const LEASE_VERSION: u8 = 1;

/// The statement, signed by the hub grant key, that one storage provider
/// keeps the listed objects at least until a time.
///
/// A provider keeps, for each content id, the latest retain until of any
/// lease it accepted, and deletes the object once that time and the
/// upload hold have passed. A lease only ever makes an object live longer.
/// No message shortens it; only a delisting, or the ending of the lease's
/// account at a provider that ends accounts (section 10.4), stops it
/// earlier, so a lost, late or replayed lease can at worst leave an object
/// to be deleted at the time an earlier lease set.
///
/// The reference names the creator-signed manifest the lease serves, so
/// that each lease can be traced to a statement of the creator. The
/// provider does not check it. Section 10.4 of `docs/protocol/storage.md`
/// says what a provider does with a lease.
///
/// As for every structure, an unverified lease cannot be read:
///
/// ```compile_fail,E0599
/// use ws_protocol::SignedLease;
///
/// fn peek(signed: &SignedLease) {
///     let _ = signed.contents();
/// }
/// ```
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Lease {
    account: AccountId,
    provider: ProviderId,
    reference: ContentId,
    issued_at: UnixTime,
    /// [`UnixTime::NEVER`] for a lease that does not end.
    retain_until: UnixTime,
    objects: Vec<ContentId>,
    extensions: Vec<Extension>,
}

/// A lease envelope that has not been verified.
pub type SignedLease = Signed<Lease>;

/// A lease whose signature, provider and timing have been verified.
pub type VerifiedLease = Verified<Lease>;

impl Lease {
    /// Builds a lease with no extensions.
    ///
    /// `reference` is the manifest id the lease serves. `retain_until` is
    /// [`UnixTime::NEVER`] for a lease that does not end.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] if `retain_until` is not after `issued_at`, if
    /// `objects` is empty or lists a content id twice, and
    /// [`Error::OverLimit`] for more than [`MAX_LEASE_OBJECTS`] objects.
    pub fn new(
        account: AccountId,
        provider: ProviderId,
        reference: ContentId,
        issued_at: UnixTime,
        retain_until: UnixTime,
        objects: Vec<ContentId>,
    ) -> Result<Self, Error> {
        check_period(issued_at, retain_until)?;
        check_count(objects.len())?;
        for (i, id) in objects.iter().enumerate() {
            if objects.iter().take(i).any(|other| other == id) {
                return Err(Error::Malformed);
            }
        }
        Ok(Self {
            account,
            provider,
            reference,
            issued_at,
            retain_until,
            objects,
            extensions: Vec::new(),
        })
    }

    /// Replaces the extensions of the lease.
    ///
    /// # Errors
    ///
    /// As for [`ObjectEntry::with_extensions`](crate::ObjectEntry::with_extensions).
    pub fn with_extensions(mut self, extensions: Vec<Extension>) -> Result<Self, Error> {
        self.extensions = normalize_extensions(extensions)?;
        Ok(self)
    }

    /// The account whose objects the lease keeps, for accounting.
    pub fn account(&self) -> AccountId {
        self.account
    }

    /// The only provider the lease is for.
    pub fn provider(&self) -> ProviderId {
        self.provider
    }

    /// The manifest id of the manifest the lease serves.
    pub fn reference(&self) -> ContentId {
        self.reference
    }

    /// When the hub issued the lease, by its clock.
    pub fn issued_at(&self) -> UnixTime {
        self.issued_at
    }

    /// Until when the provider keeps the objects, before the clock skew,
    /// or `None` if the lease does not end.
    pub fn retain_until(&self) -> Option<UnixTime> {
        (self.retain_until != UnixTime::NEVER).then_some(self.retain_until)
    }

    /// The content ids the lease keeps, in the order the hub listed them.
    pub fn objects(&self) -> &[ContentId] {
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

    /// Signs the lease with the hub grant key.
    ///
    /// # Errors
    ///
    /// As for [`Manifest::sign`](crate::Manifest::sign).
    pub fn sign(&self, key: &SigningKey) -> Result<SignedLease, Error> {
        envelope::sign(self, key)
    }
}

fn check_period(issued_at: UnixTime, retain_until: UnixTime) -> Result<(), Error> {
    if retain_until <= issued_at {
        Err(Error::Malformed)
    } else {
        Ok(())
    }
}

fn check_count(count: usize) -> Result<(), Error> {
    if count == 0 {
        Err(Error::Malformed)
    } else if count > MAX_LEASE_OBJECTS {
        Err(Error::OverLimit)
    } else {
        Ok(())
    }
}

impl Sealed for Lease {}

impl Codec for Lease {
    fn write_payload(&self, w: &mut Writer) -> Result<(), Error> {
        w.u8(LEASE_VERSION);
        w.bytes(self.account.as_bytes());
        w.bytes(self.provider.as_bytes());
        self.reference.write(w);
        w.u64(self.issued_at.as_secs());
        w.u64(self.retain_until.as_secs());
        w.u16(narrow(self.objects.len())?);
        for id in &self.objects {
            id.write(w);
        }
        write_extensions(&self.extensions, w)
    }

    fn read_payload(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != LEASE_VERSION {
            return Err(Error::UnknownVersion);
        }
        let account = AccountId::from_bytes(r.array()?);
        let provider = ProviderId::from_bytes(r.array()?);
        let reference = ContentId::read(&mut r)?;
        let issued_at = UnixTime::from_secs(r.u64()?);
        let retain_until = UnixTime::from_secs(r.u64()?);
        check_period(issued_at, retain_until)?;
        let count = usize::from(r.u16()?);
        check_count(count)?;
        let mut objects: Vec<ContentId> = Vec::with_capacity(count);
        for _ in 0..count {
            let id = ContentId::read(&mut r)?;
            if objects.contains(&id) {
                return Err(Error::Malformed);
            }
            objects.push(id);
        }
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            account,
            provider,
            reference,
            issued_at,
            retain_until,
            objects,
            extensions,
        })
    }
}

impl Structure for Lease {
    const STRUCTURE_TYPE: StructureType = StructureType::Lease;
}

impl Signed<Lease> {
    /// Verifies the envelope against the hub grant key, parses the lease,
    /// and checks that it names `this_provider` and may be accepted at
    /// `now`.
    ///
    /// A provider accepts a lease while `issued_at - skew <= now <
    /// issued_at + delivery + skew` and `now < retain_until + skew`, with
    /// the skew [`MAX_CLOCK_SKEW_SECS`] and the delivery window [`MAX_LEASE_DELIVERY_SECS`]. The provider
    /// then raises the retain until it keeps for each listed content id to
    /// the lease's, in one atomic step that reads its provider clock and
    /// checks the timing again, and answers with a
    /// [`LeaseAcknowledgement`](crate::LeaseAcknowledgement). `now` is the
    /// provider clock, which never goes back. In that step the provider
    /// can still refuse a lease that passes these checks: one signed by a
    /// retired hub grant key at or after its cut-off, one that would take
    /// its account over a byte limit, or one of an account the provider
    /// ended. Section 10.4 of the specification gives the steps.
    ///
    /// # Errors
    ///
    /// The envelope and payload errors of
    /// [`Signed::<Manifest>::verify`](crate::SignedManifest::verify), then in
    /// this order: [`Error::WrongProvider`], [`Error::NotYetValid`],
    /// [`Error::Expired`] if the delivery window has passed, and
    /// [`Error::Expired`] if the retain until has passed.
    pub fn verify(
        &self,
        hub_grant_key: &VerifyingKey,
        this_provider: &ProviderId,
        now: UnixTime,
    ) -> Result<VerifiedLease, Error> {
        let lease = envelope::open(self, hub_grant_key)?;
        if lease.provider != *this_provider {
            return Err(Error::WrongProvider);
        }
        check_not_future(lease.issued_at, now)?;
        let delivery_end = lease
            .issued_at
            .saturating_add(MAX_LEASE_DELIVERY_SECS + MAX_CLOCK_SKEW_SECS);
        if now >= delivery_end {
            return Err(Error::Expired);
        }
        check_not_ended(lease.retain_until, now)?;
        Ok(Verified::new(self.clone(), lease))
    }
}
