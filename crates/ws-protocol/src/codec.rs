//! Reading and writing the primitive values of the wire format.
//!
//! Integers are unsigned and big-endian. A reader that runs out of bytes
//! returns [`Error::Malformed`]. Nothing here panics on any input.

use crate::{Error, limits::MAX_ENVELOPE_LEN};

/// Reads values from a byte slice, front to back.
pub(crate) struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self { rest: bytes }
    }

    pub(crate) fn bytes(&mut self, len: usize) -> Result<&'a [u8], Error> {
        let (head, tail) = self.rest.split_at_checked(len).ok_or(Error::Malformed)?;
        self.rest = tail;
        Ok(head)
    }

    pub(crate) fn array<const N: usize>(&mut self) -> Result<[u8; N], Error> {
        let (head, tail) = self.rest.split_first_chunk::<N>().ok_or(Error::Malformed)?;
        self.rest = tail;
        Ok(*head)
    }

    pub(crate) fn u8(&mut self) -> Result<u8, Error> {
        Ok(u8::from_be_bytes(self.array()?))
    }

    pub(crate) fn u16(&mut self) -> Result<u16, Error> {
        Ok(u16::from_be_bytes(self.array()?))
    }

    pub(crate) fn u32(&mut self) -> Result<u32, Error> {
        Ok(u32::from_be_bytes(self.array()?))
    }

    pub(crate) fn u64(&mut self) -> Result<u64, Error> {
        Ok(u64::from_be_bytes(self.array()?))
    }

    /// Reads an embedded envelope: a `u32` length, 1 to [`MAX_ENVELOPE_LEN`],
    /// then the envelope, which section 6.2 of the storage protocol parses.
    pub(crate) fn embedded(&mut self) -> Result<&'a [u8], Error> {
        let len = usize::try_from(self.u32()?).map_err(|_| Error::OverLimit)?;
        if len == 0 {
            return Err(Error::Malformed);
        }
        if len > MAX_ENVELOPE_LEN {
            return Err(Error::OverLimit);
        }
        self.bytes(len)
    }

    /// Everything not read yet.
    pub(crate) fn remaining(&self) -> &'a [u8] {
        self.rest
    }

    /// Succeeds only if every byte has been read.
    pub(crate) fn finish(self) -> Result<(), Error> {
        if self.rest.is_empty() {
            Ok(())
        } else {
            Err(Error::Malformed)
        }
    }
}

/// Appends values to a byte vector.
pub(crate) struct Writer {
    out: Vec<u8>,
}

impl Writer {
    pub(crate) fn new() -> Self {
        Self { out: Vec::new() }
    }

    pub(crate) fn bytes(&mut self, bytes: &[u8]) {
        self.out.extend_from_slice(bytes);
    }

    pub(crate) fn u8(&mut self, value: u8) {
        self.out.push(value);
    }

    pub(crate) fn u16(&mut self, value: u16) {
        self.bytes(&value.to_be_bytes());
    }

    pub(crate) fn u32(&mut self, value: u32) {
        self.bytes(&value.to_be_bytes());
    }

    pub(crate) fn u64(&mut self, value: u64) {
        self.bytes(&value.to_be_bytes());
    }

    /// Writes an envelope as [`Reader::embedded`] reads it.
    pub(crate) fn embedded(&mut self, envelope: &[u8]) -> Result<(), Error> {
        self.u32(narrow(envelope.len())?);
        self.bytes(envelope);
        Ok(())
    }

    pub(crate) fn into_vec(self) -> Vec<u8> {
        self.out
    }
}

/// Converts a count that the caller has already checked against a limit
/// that fits the target type. Returns [`Error::OverLimit`] otherwise, so a
/// missed check never truncates silently.
pub(crate) fn narrow<T: TryFrom<usize>>(value: usize) -> Result<T, Error> {
    T::try_from(value).map_err(|_| Error::OverLimit)
}
