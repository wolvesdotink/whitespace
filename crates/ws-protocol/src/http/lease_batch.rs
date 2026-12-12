//! Lease batches: the leases the hub delivers in one request, and the
//! provider's answer.

use crate::{
    ContentId, Error, LeaseAcknowledgement,
    codec::{Reader, Writer, narrow},
    http::ProblemCode,
    limits::{MAX_ACKNOWLEDGEMENT_LEN, MAX_ENVELOPE_LEN, MAX_LEASE_BATCH, MAX_LEASE_BATCH_LEN},
    object::{Extension, normalize_extensions, read_extensions, write_extensions},
};

/// The lease batch version this crate reads and writes.
pub const LEASE_BATCH_VERSION: u8 = 1;

/// The lease batch answer version this crate reads and writes.
pub const LEASE_BATCH_ANSWER_VERSION: u8 = 1;

/// The lease envelopes the hub sends a provider in one request, section 6
/// of `docs/protocol/storage-http.md`.
///
/// The batch only frames the envelopes. It does not parse or verify them:
/// the provider verifies each lease on its own and answers each on its
/// own, so one bad lease does not hold up the others. The same envelope
/// may appear twice; accepting a lease twice changes nothing a single
/// acceptance does not.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LeaseBatch {
    leases: Vec<Vec<u8>>,
    extensions: Vec<Extension>,
}

impl LeaseBatch {
    /// A batch of lease envelopes, in the order the provider answers
    /// them, with no extensions.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] for no envelopes or an empty one, and
    /// [`Error::OverLimit`] for more than [`MAX_LEASE_BATCH`] envelopes or
    /// one longer than [`MAX_ENVELOPE_LEN`] bytes.
    pub fn new(leases: Vec<Vec<u8>>) -> Result<Self, Error> {
        if leases.is_empty() {
            return Err(Error::Malformed);
        }
        if leases.len() > MAX_LEASE_BATCH {
            return Err(Error::OverLimit);
        }
        for lease in &leases {
            if lease.is_empty() {
                return Err(Error::Malformed);
            }
            if lease.len() > MAX_ENVELOPE_LEN {
                return Err(Error::OverLimit);
            }
        }
        Ok(Self {
            leases,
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

    /// What a provider answers to the body of a lease batch request,
    /// section 6.1 of `docs/protocol/storage-http.md`: the batch, or the
    /// one problem code the request gets.
    ///
    /// In this order: a body longer than [`MAX_LEASE_BATCH_LEN`] gives
    /// `too_large` without being parsed, a body that [`from_bytes`]
    /// refuses gives that error's code, and a batch with more leases than
    /// `max_lease_batch`, the provider's advertised maximum, gives
    /// `too_large`. So a count of 17 is always `over_limit`, whatever the
    /// provider advertises, and every body has exactly one outcome.
    ///
    /// A provider enforces the byte cap while it reads the body, and calls
    /// this with what it read, or with a body one byte longer than the cap
    /// if the body did not end there.
    ///
    /// # Errors
    ///
    /// The problem code, as above.
    ///
    /// [`from_bytes`]: Self::from_bytes
    pub fn from_request_body(body: &[u8], max_lease_batch: u16) -> Result<Self, ProblemCode> {
        if body.len() > MAX_LEASE_BATCH_LEN {
            return Err(ProblemCode::too_large());
        }
        let batch = Self::from_bytes(body).map_err(ProblemCode::from)?;
        if batch.leases.len() > usize::from(max_lease_batch) {
            return Err(ProblemCode::too_large());
        }
        Ok(batch)
    }

    /// Parses a batch. It does not check the length of the whole body:
    /// [`from_request_body`](Self::from_request_body) does, before it
    /// calls this.
    ///
    /// # Errors
    ///
    /// In this order: [`Error::UnknownVersion`], [`Error::Malformed`] for a
    /// count of 0, [`Error::OverLimit`] for more than [`MAX_LEASE_BATCH`]
    /// envelopes, then for each envelope [`Error::Malformed`] for a length
    /// of 0 and [`Error::OverLimit`] for a length above
    /// [`MAX_ENVELOPE_LEN`], then the errors of the extension list, and
    /// [`Error::Malformed`] for truncated input or trailing bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != LEASE_BATCH_VERSION {
            return Err(Error::UnknownVersion);
        }
        let count = usize::from(r.u16()?);
        if count == 0 {
            return Err(Error::Malformed);
        }
        if count > MAX_LEASE_BATCH {
            return Err(Error::OverLimit);
        }
        let mut leases = Vec::with_capacity(count);
        for _ in 0..count {
            let len = usize::try_from(r.u32()?).map_err(|_| Error::OverLimit)?;
            if len == 0 {
                return Err(Error::Malformed);
            }
            if len > MAX_ENVELOPE_LEN {
                return Err(Error::OverLimit);
            }
            leases.push(r.bytes(len)?.to_vec());
        }
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self { leases, extensions })
    }

    /// The encoded batch.
    ///
    /// # Errors
    ///
    /// None for a value this crate built or parsed.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Error> {
        let mut w = Writer::new();
        w.u8(LEASE_BATCH_VERSION);
        w.u16(narrow(self.leases.len())?);
        for lease in &self.leases {
            w.u32(narrow(lease.len())?);
            w.bytes(lease);
        }
        write_extensions(&self.extensions, &mut w)?;
        Ok(w.into_vec())
    }

    /// The lease envelopes, in order. Each is unverified: parse it with
    /// [`SignedLease::from_bytes`](crate::SignedLease::from_bytes) and
    /// verify it.
    pub fn leases(&self) -> &[Vec<u8>] {
        &self.leases
    }

    /// The lease id of each envelope, in order: the content id of the
    /// envelope bytes, which an acknowledgement names.
    pub fn lease_ids(&self) -> Vec<ContentId> {
        self.leases
            .iter()
            .map(|lease| ContentId::of(lease))
            .collect()
    }

    /// The extensions, sorted by type.
    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }
}

/// What a provider answers to one lease of a batch.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum LeaseResult {
    /// The provider accepted the lease. Tag 1.
    Acknowledged(LeaseAcknowledgement),
    /// The provider refused the lease, for the reason the code gives, such
    /// as `expired` or `wrong_provider`. Tag 2.
    Refused(ProblemCode),
}

/// A provider's answer to a [`LeaseBatch`]: one [`LeaseResult`] per lease,
/// in the batch's order, section 6 of `docs/protocol/storage-http.md`.
///
/// Like an acknowledgement, the answer is not signed.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct LeaseBatchAnswer {
    results: Vec<LeaseResult>,
    extensions: Vec<Extension>,
}

const TAG_ACKNOWLEDGED: u8 = 1;
const TAG_REFUSED: u8 = 2;

impl LeaseBatchAnswer {
    /// An answer with these results, in the order of the batch's leases,
    /// and no extensions.
    ///
    /// # Errors
    ///
    /// [`Error::Malformed`] for no results, and [`Error::OverLimit`] for
    /// more than [`MAX_LEASE_BATCH`].
    pub fn new(results: Vec<LeaseResult>) -> Result<Self, Error> {
        if results.is_empty() {
            return Err(Error::Malformed);
        }
        if results.len() > MAX_LEASE_BATCH {
            return Err(Error::OverLimit);
        }
        Ok(Self {
            results,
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

    /// Parses an answer.
    ///
    /// # Errors
    ///
    /// In this order: [`Error::UnknownVersion`], [`Error::Malformed`] for a
    /// count of 0, [`Error::OverLimit`] for more than [`MAX_LEASE_BATCH`]
    /// results. Then for each result: [`Error::Malformed`] for a tag other
    /// than 1 or 2; for an acknowledgement, [`Error::Malformed`] for a
    /// length of 0, [`Error::OverLimit`] for a length above
    /// [`MAX_ACKNOWLEDGEMENT_LEN`], then the errors of
    /// [`LeaseAcknowledgement::from_bytes`] on exactly that many bytes; for
    /// a refusal, the errors of [`ProblemCode::new`] on the code, its
    /// length checked before its bytes are read. Then the errors of the
    /// extension list, and [`Error::Malformed`] for truncated input or
    /// trailing bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let mut r = Reader::new(bytes);
        if r.u8()? != LEASE_BATCH_ANSWER_VERSION {
            return Err(Error::UnknownVersion);
        }
        let count = usize::from(r.u16()?);
        if count == 0 {
            return Err(Error::Malformed);
        }
        if count > MAX_LEASE_BATCH {
            return Err(Error::OverLimit);
        }
        let mut results = Vec::with_capacity(count);
        for _ in 0..count {
            let result = match r.u8()? {
                TAG_ACKNOWLEDGED => {
                    let len = usize::from(r.u16()?);
                    if len == 0 {
                        return Err(Error::Malformed);
                    }
                    if len > MAX_ACKNOWLEDGEMENT_LEN {
                        return Err(Error::OverLimit);
                    }
                    LeaseResult::Acknowledged(LeaseAcknowledgement::from_bytes(r.bytes(len)?)?)
                }
                TAG_REFUSED => {
                    let len = usize::from(r.u8()?);
                    if len > crate::limits::MAX_PROBLEM_CODE_LEN {
                        return Err(Error::OverLimit);
                    }
                    LeaseResult::Refused(ProblemCode::from_ascii(r.bytes(len)?)?)
                }
                _ => return Err(Error::Malformed),
            };
            results.push(result);
        }
        let extensions = read_extensions(&mut r)?;
        r.finish()?;
        Ok(Self {
            results,
            extensions,
        })
    }

    /// The encoded answer.
    ///
    /// # Errors
    ///
    /// None for a value this crate built or parsed.
    pub fn to_bytes(&self) -> Result<Vec<u8>, Error> {
        let mut w = Writer::new();
        w.u8(LEASE_BATCH_ANSWER_VERSION);
        w.u16(narrow(self.results.len())?);
        for result in &self.results {
            match result {
                LeaseResult::Acknowledged(acknowledgement) => {
                    let bytes = acknowledgement.to_bytes()?;
                    w.u8(TAG_ACKNOWLEDGED);
                    w.u16(narrow(bytes.len())?);
                    w.bytes(&bytes);
                }
                LeaseResult::Refused(code) => {
                    w.u8(TAG_REFUSED);
                    w.u8(narrow(code.as_str().len())?);
                    w.bytes(code.as_str().as_bytes());
                }
            }
        }
        write_extensions(&self.extensions, &mut w)?;
        Ok(w.into_vec())
    }

    /// The results, in the order of the batch's leases.
    pub fn results(&self) -> &[LeaseResult] {
        &self.results
    }

    /// The extensions, sorted by type.
    pub fn extensions(&self) -> &[Extension] {
        &self.extensions
    }

    /// Checks that this answers `batch`: one result per lease, and each
    /// acknowledgement names the lease at its position. The hub then
    /// checks each acknowledgement against its verified lease with
    /// [`LeaseAcknowledgement::absent`].
    ///
    /// # Errors
    ///
    /// [`Error::LeaseMismatch`] for another number of results than the
    /// batch has leases, or an acknowledgement whose lease id is not the
    /// content id of the envelope at its position.
    pub fn check_answers(&self, batch: &LeaseBatch) -> Result<(), Error> {
        if self.results.len() != batch.leases().len() {
            return Err(Error::LeaseMismatch);
        }
        for (result, lease) in self.results.iter().zip(batch.leases()) {
            if let LeaseResult::Acknowledged(acknowledgement) = result
                && acknowledgement.lease() != ContentId::of(lease)
            {
                return Err(Error::LeaseMismatch);
            }
        }
        Ok(())
    }
}
