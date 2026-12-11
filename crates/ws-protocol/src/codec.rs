//! Reading and writing the primitive values of the wire format.
//!
//! Integers are unsigned and big-endian. A reader that runs out of bytes
//! returns [`Error::Malformed`]. Nothing here panics on any input.

use crate::Error;

/// Reads values from a byte slice, front to back.
pub struct Reader<'a> {
    rest: &'a [u8],
}

impl<'a> Reader<'a> {
    pub(crate) fn new(bytes: &'a [u8]) -> Self {
        Self { rest: bytes }
    }

    pub(crate) fn bytes(&mut self, len: usize) -> Result<&'a [u8], Error> {
        if len > self.rest.len() {
            return Err(Error::Malformed);
        }
        let (head, tail) = self.rest.split_at(len);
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

/// Appends values to a byte vector. Public only so the sealed trait can
/// name it. The module is private, so no other crate can.
pub struct Writer {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_big_endian_values_in_order() {
        let bytes = [1, 0, 2, 0, 0, 0, 3, 0, 0, 0, 0, 0, 0, 0, 4, 9, 9];
        let mut r = Reader::new(&bytes);
        assert_eq!(r.u8(), Ok(1));
        assert_eq!(r.u16(), Ok(2));
        assert_eq!(r.u32(), Ok(3));
        assert_eq!(r.u64(), Ok(4));
        assert_eq!(r.remaining(), &[9, 9]);
        assert_eq!(r.bytes(2), Ok(&[9u8, 9][..]));
        assert_eq!(r.finish(), Ok(()));
    }

    #[test]
    fn running_out_of_bytes_is_malformed() {
        assert_eq!(Reader::new(&[]).u8(), Err(Error::Malformed));
        assert_eq!(Reader::new(&[1]).u16(), Err(Error::Malformed));
        assert_eq!(Reader::new(&[1, 2, 3]).u32(), Err(Error::Malformed));
        assert_eq!(Reader::new(&[0; 7]).u64(), Err(Error::Malformed));
        assert_eq!(Reader::new(&[0; 3]).bytes(4), Err(Error::Malformed));
        assert_eq!(
            Reader::new(&[0; 3]).bytes(usize::MAX),
            Err(Error::Malformed)
        );
    }

    #[test]
    fn trailing_bytes_are_malformed() {
        let mut r = Reader::new(&[1, 2]);
        r.u8().unwrap();
        assert_eq!(r.finish(), Err(Error::Malformed));
    }

    #[test]
    fn writer_matches_reader() {
        let mut w = Writer::new();
        w.u8(0xab);
        w.u16(0x0102);
        w.u32(0x0304_0506);
        w.u64(0x0708_090a_0b0c_0d0e);
        w.bytes(b"xy");
        let bytes = w.into_vec();
        let mut r = Reader::new(&bytes);
        assert_eq!(r.u8(), Ok(0xab));
        assert_eq!(r.u16(), Ok(0x0102));
        assert_eq!(r.u32(), Ok(0x0304_0506));
        assert_eq!(r.u64(), Ok(0x0708_090a_0b0c_0d0e));
        assert_eq!(r.bytes(2), Ok(&b"xy"[..]));
        assert_eq!(r.finish(), Ok(()));
    }

    #[test]
    fn narrow_rejects_values_that_do_not_fit() {
        assert_eq!(narrow::<u8>(255), Ok(255u8));
        assert_eq!(narrow::<u8>(256), Err(Error::OverLimit));
    }
}
