//! Checking object bytes against their content id and size.

use ws_crypto::ContentHasher;

use crate::{ContentId, Error, ObjectEntry};

/// Checks that bytes arriving in pieces are exactly the object named by a
/// content id and size.
///
/// Feed the bytes in order with [`update`](Self::update), then call
/// [`finish`](Self::finish). The verifier rejects as soon as more bytes
/// arrive than declared, so a hostile provider cannot make a client read
/// without end. Whether the bytes are right is known only at the end:
/// callers must not show, play, store as final or pass on any of the bytes
/// before `finish` succeeds. To resume an interrupted download, keep the
/// verifier and feed the bytes of the next range request.
#[derive(Debug, Clone)]
pub struct ObjectVerifier {
    expected: ContentId,
    size: u64,
    received: u64,
    hasher: ContentHasher,
    /// The first error `update` returned. Once set, `update` and `finish`
    /// return it and accept nothing more.
    failed: Option<Error>,
}

impl ObjectVerifier {
    /// A verifier for the object `expected` of exactly `size` bytes.
    pub fn new(expected: ContentId, size: u64) -> Self {
        Self {
            expected,
            size,
            received: 0,
            hasher: ContentHasher::new(),
            failed: None,
        }
    }

    /// A verifier for the object a manifest or derivation entry describes.
    pub fn for_entry(entry: &ObjectEntry) -> Self {
        Self::new(entry.id(), entry.size())
    }

    /// Adds the next piece of the object.
    ///
    /// # Errors
    ///
    /// [`Error::SizeMismatch`] once the total is above the declared size.
    /// The failure is final: every later `update` and [`finish`](Self::finish)
    /// returns the same error. Drop the verifier and the bytes.
    pub fn update(&mut self, data: &[u8]) -> Result<(), Error> {
        if let Some(error) = self.failed {
            return Err(error);
        }
        let total = u64::try_from(data.len())
            .ok()
            .and_then(|len| self.received.checked_add(len))
            .filter(|total| *total <= self.size);
        let Some(total) = total else {
            self.failed = Some(Error::SizeMismatch);
            return Err(Error::SizeMismatch);
        };
        self.received = total;
        self.hasher.update(data);
        Ok(())
    }

    /// Bytes accepted so far. A resumed download asks for the range that
    /// starts here.
    pub fn received(&self) -> u64 {
        self.received
    }

    /// Checks the size and the hash of everything fed.
    ///
    /// # Errors
    ///
    /// The error of an earlier failed [`update`](Self::update), if any.
    /// Otherwise [`Error::SizeMismatch`] if fewer bytes arrived than
    /// declared, and [`Error::HashMismatch`] if the hash differs.
    pub fn finish(self) -> Result<(), Error> {
        if let Some(error) = self.failed {
            return Err(error);
        }
        if self.received != self.size {
            return Err(Error::SizeMismatch);
        }
        if ContentId::from_hash(self.hasher.finalize()) != self.expected {
            return Err(Error::HashMismatch);
        }
        Ok(())
    }
}

/// Checks that `data` is exactly the object `expected` of `size` bytes.
///
/// # Errors
///
/// [`Error::SizeMismatch`] if the length differs, and
/// [`Error::HashMismatch`] if the hash differs.
pub fn verify_object(expected: &ContentId, size: u64, data: &[u8]) -> Result<(), Error> {
    let mut verifier = ObjectVerifier::new(*expected, size);
    verifier.update(data)?;
    verifier.finish()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_object() {
        let data = b"some media bytes";
        let id = ContentId::of(data);
        let size = data.len() as u64;
        assert_eq!(verify_object(&id, size, data), Ok(()));
        assert_eq!(verify_object(&id, size - 1, data), Err(Error::SizeMismatch));
        assert_eq!(verify_object(&id, size + 1, data), Err(Error::SizeMismatch));
        let mut altered = data.to_vec();
        altered[0] ^= 1;
        assert_eq!(verify_object(&id, size, &altered), Err(Error::HashMismatch));
        assert_eq!(
            verify_object(&ContentId::of(b"other"), size, data),
            Err(Error::HashMismatch)
        );
    }

    #[test]
    fn pieces_and_resumption() {
        let data: Vec<u8> = (0..10_000u32).map(|i| (i % 251) as u8).collect();
        let id = ContentId::of(&data);
        let mut verifier = ObjectVerifier::new(id, data.len() as u64);
        verifier.update(&data[..1234]).unwrap();
        assert_eq!(verifier.received(), 1234);
        // A resumed download continues from `received`.
        let start = usize::try_from(verifier.received()).unwrap();
        for piece in data[start..].chunks(999) {
            verifier.update(piece).unwrap();
        }
        assert_eq!(verifier.finish(), Ok(()));
    }

    #[test]
    fn too_many_bytes_fail_early() {
        let data = b"abc";
        let mut verifier = ObjectVerifier::new(ContentId::of(data), 3);
        verifier.update(b"ab").unwrap();
        assert_eq!(verifier.update(b"cd"), Err(Error::SizeMismatch));
        assert_eq!(verifier.received(), 2);
    }

    #[test]
    fn extra_bytes_after_the_whole_object_fail_finish() {
        let data = b"abc";
        let mut verifier = ObjectVerifier::new(ContentId::of(data), 3);
        verifier.update(data).unwrap();
        assert_eq!(verifier.update(b"d"), Err(Error::SizeMismatch));
        assert_eq!(verifier.finish(), Err(Error::SizeMismatch));
    }

    #[test]
    fn a_failed_update_keeps_failing() {
        let data = b"abc";
        let mut verifier = ObjectVerifier::new(ContentId::of(data), 3);
        verifier.update(b"ab").unwrap();
        assert_eq!(verifier.update(b"cd"), Err(Error::SizeMismatch));
        // The rest of the object would now fit, but the verifier stays failed.
        assert_eq!(verifier.update(b"c"), Err(Error::SizeMismatch));
        assert_eq!(verifier.update(b""), Err(Error::SizeMismatch));
        assert_eq!(verifier.received(), 2);
        assert_eq!(verifier.finish(), Err(Error::SizeMismatch));
    }

    #[test]
    fn too_few_bytes() {
        let data = b"abc";
        let mut verifier = ObjectVerifier::new(ContentId::of(data), 3);
        verifier.update(b"ab").unwrap();
        assert_eq!(verifier.finish(), Err(Error::SizeMismatch));
    }
}
