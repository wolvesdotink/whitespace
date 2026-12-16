//! The provider description: protocol versions and limits.

use crate::{
    Error, ProviderId,
    codec::{Reader, Writer, narrow},
    limits::{MAX_LEASE_BATCH, MAX_OBJECT_SIZE, MAX_PROTOCOL_VERSIONS},
    object::{Extension, normalize_extensions, read_extensions, write_extensions},
};

/// The provider description version this crate reads and writes.
pub const DESCRIPTION_VERSION: u8 = 1;

/// What a provider says about itself, section 3 of
/// `docs/protocol/storage-http.md`.
///
/// It is not signed: the provider identity key signs nothing in version 1.
/// So a client uses it only to choose a protocol version and to stay within
/// limits, never to decide whom it talks to. The provider id in it is a
/// claim that a client compares with the id it expected, to find a
/// misconfigured address.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ProviderDescription {
    provider: ProviderId,
    versions: Vec<u8>,
    max_object_size: u64,
    max_lease_batch: u16,
    extensions: Vec<Extension>,
}

impl ProviderDescription {
    /// A description with no extensions.
    ///
    /// `versions` are the protocol versions the provider speaks. They are
    /// sorted here, so their order does not matter.
    ///
    /// # Errors
    ///
    /// - [`Error::Malformed`] for no versions, a version 0, a version
    ///   listed twice, a `max_object_size` of 0 or a `max_lease_batch` of
    ///   0.
    /// - [`Error::OverLimit`] for more than [`MAX_PROTOCOL_VERSIONS`]
    ///   versions, a `max_object_size` above [`MAX_OBJECT_SIZE`] or a
    ///   `max_lease_batch` above [`MAX_LEASE_BATCH`].
    pub fn new(
        provider: ProviderId,
        mut versions: Vec<u8>,
        max_object_size: u64,
        max_lease_batch: u16,
    ) -> Result<Self, Error> {
        if versions.is_empty() {
            return Err(Error::Malformed);
        }
        if versions.len() > MAX_PROTOCOL_VERSIONS {
            return Err(Error::OverLimit);
        }
        versions.sort_unstable();
        if versions.first() == Some(&0) || versions.array_windows().any(|[a, b]| a == b) {
            return Err(Error::Malformed);
        }
        check_max_object_size(max_object_size)?;
        check_max_lease_batch(max_lease_batch)?;
        Ok(Self {
            provider,
            versions,
            max_object_size,
            max_lease_batch,
            extensions: Vec::new(),
        })
    }

    /// Replaces the extensions.
    ///
    /// # Errors
    ///
    /// As for [`ObjectEntry::with_extensions`](crate::ObjectEntry::with_extensions).
    pub fn with_extensions(mut self, extensions: Vec<Extension>) -> Result<Self, Error> {
        self.extensions = normalize_extensions(extensions)?;
        Ok(self)
    }

    /// Parses a description.
    ///
    /// # Errors
    ///
    /// In this order: [`Error::UnknownVersion`] for a description version
    /// other than 1; [`Error::Malformed`] for a version count of 0;
    /// [`Error::OverLimit`] for more than [`MAX_PROTOCOL_VERSIONS`]; for
    /// each protocol version, [`Error::Malformed`] for 0 or for a version
    /// not above the one before it; [`Error::Malformed`] for a largest
    /// object size of 0 and [`Error::OverLimit`] for one above
    /// [`MAX_OBJECT_SIZE`]; the same for a largest lease batch of 0 or
    /// above [`MAX_LEASE_BATCH`]; then the errors of the extension list,
    /// and [`Error::Malformed`] for truncated input or trailing bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != DESCRIPTION_VERSION {
            return Err(Error::UnknownVersion);
        }
        let provider = ProviderId::from_bytes(r.array()?);
        let count = usize::from(r.u8()?);
        if count == 0 {
            return Err(Error::Malformed);
        }
        if count > MAX_PROTOCOL_VERSIONS {
            return Err(Error::OverLimit);
        }
        let mut versions: Vec<u8> = Vec::with_capacity(count);
        for _ in 0..count {
            let version = r.u8()?;
            if version == 0 || versions.last().is_some_and(|previous| *previous >= version) {
                return Err(Error::Malformed);
            }
            versions.push(version);
        }
        let max_object_size = r.u64()?;
        check_max_object_size(max_object_size)?;
        let max_lease_batch = r.u16()?;
        check_max_lease_batch(max_lease_batch)?;
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            provider,
            versions,
            max_object_size,
            max_lease_batch,
            extensions,
        })
    }

    /// The encoded description.
    ///
    /// # Errors
    ///
    /// None for a value this crate built or parsed.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Error> {
        let mut w = Writer::new();
        w.u8(DESCRIPTION_VERSION);
        w.bytes(self.provider.as_bytes());
        w.u8(narrow(self.versions.len())?);
        for version in &self.versions {
            w.u8(*version);
        }
        w.u64(self.max_object_size);
        w.u16(self.max_lease_batch);
        write_extensions(&self.extensions, &mut w)?;
        Ok(w.into_vec())
    }

    /// The provider id the provider claims. Not verified.
    pub fn provider(&self) -> ProviderId {
        self.provider
    }

    /// The protocol versions the provider speaks, ascending.
    pub fn versions(&self) -> &[u8] {
        &self.versions
    }

    /// The highest protocol version that both the provider and the caller
    /// speak, or `None` if they share none.
    pub fn best_version(&self, supported: &[u8]) -> Option<u8> {
        self.versions
            .iter()
            .rev()
            .find(|version| supported.contains(version))
            .copied()
    }

    /// The largest object the provider accepts an upload of, in bytes.
    pub fn max_object_size(&self) -> u64 {
        self.max_object_size
    }

    /// The most leases the provider takes in one batch.
    pub fn max_lease_batch(&self) -> u16 {
        self.max_lease_batch
    }

    /// The extensions, sorted by type.
    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }
}

fn check_max_object_size(size: u64) -> Result<(), Error> {
    match size {
        0 => Err(Error::Malformed),
        size if size > MAX_OBJECT_SIZE => Err(Error::OverLimit),
        _ => Ok(()),
    }
}

fn check_max_lease_batch(count: u16) -> Result<(), Error> {
    match usize::from(count) {
        0 => Err(Error::Malformed),
        count if count > MAX_LEASE_BATCH => Err(Error::OverLimit),
        _ => Ok(()),
    }
}
