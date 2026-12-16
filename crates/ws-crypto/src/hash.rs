//! Content hashing with BLAKE3.

use core::{fmt, fmt::Write as _, str::FromStr};
use std::io;

use crate::Error;

/// Length in bytes of a [`ContentHash`].
pub const CONTENT_HASH_LEN: usize = 32;

/// A 256-bit BLAKE3 hash that names a piece of content.
///
/// Two encodings exist. The byte form is the 32 hash bytes. The text form is
/// 64 lowercase hex digits. Each value has exactly one text form, so the text
/// is safe to use as a key or a path. [`from_hex`](Self::from_hex) rejects
/// uppercase digits.
///
/// Comparison with `==` is not constant time. Hashes of content are public,
/// so that is fine. Do not use this type to compare secrets.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ContentHash([u8; CONTENT_HASH_LEN]);

impl ContentHash {
    /// Hashes `data` in one call. Use [`ContentHasher`] for data that does
    /// not fit in memory.
    pub fn of(data: &[u8]) -> Self {
        Self(*blake3::hash(data).as_bytes())
    }

    /// Parses the 32-byte form.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidEncoding`] if `bytes` is not 32 bytes long.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        bytes
            .try_into()
            .map(Self)
            .map_err(|_| Error::InvalidEncoding)
    }

    /// The 32 hash bytes.
    pub fn as_bytes(&self) -> &[u8; CONTENT_HASH_LEN] {
        &self.0
    }

    /// Parses the text form: exactly 64 lowercase hex digits.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidEncoding`] for any other input.
    pub fn from_hex(text: &str) -> Result<Self, Error> {
        let text = text.as_bytes();
        if text.len() != 2 * CONTENT_HASH_LEN {
            return Err(Error::InvalidEncoding);
        }
        let mut out = [0u8; CONTENT_HASH_LEN];
        let (pairs, _) = text.as_chunks::<2>();
        for (byte, &[high, low]) in out.iter_mut().zip(pairs) {
            *byte = (hex_digit(high)? << 4) | hex_digit(low)?;
        }
        Ok(Self(out))
    }

    /// The text form: 64 lowercase hex digits.
    pub fn to_hex(&self) -> String {
        let mut out = String::with_capacity(2 * CONTENT_HASH_LEN);
        for byte in self.0 {
            // Writing to a String cannot fail.
            let _ = write!(out, "{byte:02x}");
        }
        out
    }
}

/// The value of a lowercase hex digit. Content hashes are public, so
/// branching on the digit leaks nothing.
fn hex_digit(c: u8) -> Result<u8, Error> {
    match c {
        b'0'..=b'9' | b'a'..=b'f' => char::from(c)
            .to_digit(16)
            .and_then(|d| u8::try_from(d).ok())
            .ok_or(Error::InvalidEncoding),
        _ => Err(Error::InvalidEncoding),
    }
}

impl fmt::Display for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_hex())
    }
}

impl fmt::Debug for ContentHash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "ContentHash({})", self.to_hex())
    }
}

impl FromStr for ContentHash {
    type Err = Error;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_hex(s)
    }
}

/// Hashes content that arrives in pieces, such as a large file.
///
/// Feeding the pieces gives the same [`ContentHash`] as hashing their
/// concatenation with [`ContentHash::of`]. The type implements
/// [`io::Write`], so [`io::copy`] can stream a file into it:
///
/// ```
/// use std::io;
/// use ws_crypto::{ContentHash, ContentHasher};
///
/// let mut file: &[u8] = b"pretend this is a large file";
/// let mut hasher = ContentHasher::new();
/// io::copy(&mut file, &mut hasher)?;
/// assert_eq!(hasher.finalize(), ContentHash::of(b"pretend this is a large file"));
/// # Ok::<(), io::Error>(())
/// ```
#[derive(Clone, Default)]
pub struct ContentHasher(blake3::Hasher);

impl ContentHasher {
    /// Starts an empty hash.
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds `data` to the hash.
    pub fn update(&mut self, data: &[u8]) -> &mut Self {
        self.0.update(data);
        self
    }

    /// The hash of everything added so far. The hasher stays usable, and
    /// more data can follow.
    pub fn finalize(&self) -> ContentHash {
        ContentHash(*self.0.finalize().as_bytes())
    }
}

impl io::Write for ContentHasher {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.update(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl fmt::Debug for ContentHasher {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("ContentHasher { .. }")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_hex_form_is_64_lowercase_digits_and_only_lowercase_parses() {
        // BLAKE3 of the empty input.
        let empty = "af1349b9f5f9a1a6a0404dea36dcc9499bcb25c9adc112b7cc9a93cae41f3262";
        assert_eq!(ContentHash::of(b"").to_hex(), empty);
        assert_eq!(ContentHash::from_hex(empty), Ok(ContentHash::of(b"")));
        assert_eq!(
            ContentHash::from_hex(&empty.to_uppercase()),
            Err(Error::InvalidEncoding)
        );
        for (c, value) in [(b'0', Ok(0)), (b'9', Ok(9)), (b'a', Ok(10)), (b'f', Ok(15))] {
            assert_eq!(hex_digit(c), value);
        }
        for &c in b"gAF/:`" {
            assert_eq!(hex_digit(c), Err(Error::InvalidEncoding));
        }
    }
}
