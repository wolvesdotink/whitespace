//! Lease acknowledgements: a provider's answer to a lease.

use crate::{
    ContentId, Error,
    codec::{Reader, Writer, narrow},
    lease::VerifiedLease,
    limits::MAX_LEASE_OBJECTS,
    object::{Extension, normalize_extensions, read_extensions, write_extensions},
};

/// The lease acknowledgement version this crate reads and writes.
pub const ACKNOWLEDGEMENT_VERSION: u8 = 1;

/// Whether a provider holds an object when it accepts a lease for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ObjectState {
    /// The provider holds the object and serves it. Code 1.
    Present,
    /// The provider does not serve the object: it never had it, deleted
    /// it, or stopped serving it after a delisting. Code 2.
    Absent,
}

impl ObjectState {
    /// The code of the state on the wire.
    pub const fn code(self) -> u8 {
        match self {
            Self::Present => 1,
            Self::Absent => 2,
        }
    }

    fn from_code(code: u8) -> Result<Self, Error> {
        match code {
            1 => Ok(Self::Present),
            2 => Ok(Self::Absent),
            _ => Err(Error::Malformed),
        }
    }
}

/// A provider's answer to a lease: for each content id the lease lists, in
/// the lease's order, whether the provider holds the object.
///
/// The provider decides the initial states in the atomic step that
/// applies the lease and sends the answer only after that step is
/// durable. A file check after commit can change a present decision to
/// absent. An object it reports present stays live at least until the
/// lease's retain until, unless the provider breaks the protocol, the
/// object is delisted, or the hub deleted the lease's account at a
/// provider that ends accounts. The hub publishes a manifest, or serves a
/// derivation, only when every object it needs is present by such an
/// answer. Section 10.5 of `docs/protocol/storage.md` gives the rules.
///
/// An acknowledgement is not signed. A false answer can only make the hub
/// publish a post whose bytes a provider does not serve, which a provider
/// or a network attacker can cause in other ways, or make the app upload
/// again. The specification gives the reasons.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LeaseAcknowledgement {
    lease: ContentId,
    states: Vec<ObjectState>,
    extensions: Vec<Extension>,
}

impl LeaseAcknowledgement {
    /// Builds the answer to `lease`, with one state per object of the
    /// lease, in the lease's order, and no extensions.
    ///
    /// # Errors
    ///
    /// [`Error::LeaseMismatch`] if `states` does not have one state for
    /// each object of the lease.
    pub fn new(lease: &VerifiedLease, states: Vec<ObjectState>) -> Result<Self, Error> {
        if states.len() != lease.contents().objects().len() {
            return Err(Error::LeaseMismatch);
        }
        Ok(Self {
            lease: lease.content_id(),
            states,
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

    /// Parses an acknowledgement.
    ///
    /// # Errors
    ///
    /// In this order: [`Error::UnknownVersion`],
    /// [`Error::UnsupportedAlgorithm`] for a lease id with another hash
    /// algorithm, [`Error::Malformed`] for an object count of 0,
    /// [`Error::OverLimit`] for more than [`MAX_LEASE_OBJECTS`] objects,
    /// [`Error::Malformed`] for a state code other than 1 or 2, then the
    /// errors of the extension list, and [`Error::Malformed`] for
    /// truncated input or trailing bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != ACKNOWLEDGEMENT_VERSION {
            return Err(Error::UnknownVersion);
        }
        let lease = ContentId::read(&mut r)?;
        let count = usize::from(r.u16()?);
        if count == 0 {
            return Err(Error::Malformed);
        }
        if count > MAX_LEASE_OBJECTS {
            return Err(Error::OverLimit);
        }
        let mut states = Vec::with_capacity(count);
        for _ in 0..count {
            states.push(ObjectState::from_code(r.u8()?)?);
        }
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            lease,
            states,
            extensions,
        })
    }

    /// The encoded acknowledgement.
    ///
    /// # Errors
    ///
    /// None for a value this crate built or parsed. The constructors keep
    /// every count within its limit.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Error> {
        let mut w = Writer::new();
        w.u8(ACKNOWLEDGEMENT_VERSION);
        self.lease.write(&mut w);
        w.u16(narrow(self.states.len())?);
        for state in &self.states {
            w.u8(state.code());
        }
        write_extensions(&self.extensions, &mut w)?;
        Ok(w.into_vec())
    }

    /// The lease id: the content id of the lease envelope this answers.
    pub fn lease(&self) -> ContentId {
        self.lease
    }

    /// The states, in the order of the lease's objects.
    pub fn states(&self) -> &[ObjectState] {
        &self.states
    }

    /// The extensions, sorted by type.
    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }

    /// Checks that this answers `lease`, and returns the content ids the
    /// provider reported absent, in the lease's order. An empty list means
    /// that the provider holds every object of the lease.
    ///
    /// # Errors
    ///
    /// [`Error::LeaseMismatch`] if the acknowledgement names another lease
    /// or has another number of states than the lease has objects.
    pub fn absent(&self, lease: &VerifiedLease) -> Result<Vec<ContentId>, Error> {
        let objects = lease.contents().objects();
        if self.lease != lease.content_id() || self.states.len() != objects.len() {
            return Err(Error::LeaseMismatch);
        }
        Ok(objects
            .iter()
            .zip(&self.states)
            .filter(|(_, state)| **state == ObjectState::Absent)
            .map(|(id, _)| *id)
            .collect())
    }
}
