//! Symmetric encryption with XChaCha20-Poly1305.
//!
//! [`SymmetricKey::seal`] draws a random 192-bit nonce for every message and
//! puts it in front of the ciphertext. A 192-bit random nonce is long enough
//! that two messages under one key will not share a nonce, so callers never
//! pick or track nonces.

use core::fmt;

use chacha20poly1305::{AeadInOut, KeyInit, Tag, XChaCha20Poly1305, XNonce};
use zeroize::{Zeroize, Zeroizing};

use crate::{Error, rng};

/// Length in bytes of a [`SymmetricKey`].
pub const SYMMETRIC_KEY_LEN: usize = 32;

/// Length in bytes of the nonce at the start of a sealed message.
pub const NONCE_LEN: usize = 24;

/// Length in bytes of the authentication tag at the end of a sealed message.
pub const TAG_LEN: usize = 16;

/// How many bytes [`SymmetricKey::seal`] adds to the plaintext.
pub const SEAL_OVERHEAD: usize = NONCE_LEN + TAG_LEN;

/// A 256-bit XChaCha20-Poly1305 key.
///
/// Wiped on drop. No `Clone`, no `PartialEq`, and a `Debug` that prints no
/// bytes.
pub struct SymmetricKey(Zeroizing<[u8; SYMMETRIC_KEY_LEN]>);

impl SymmetricKey {
    /// Generates a new key from the operating system random source.
    ///
    /// # Errors
    ///
    /// [`Error::Randomness`] if the random source fails.
    pub fn generate() -> Result<Self, Error> {
        Ok(Self(rng::random_array()?))
    }

    /// Restores a key from its 32 bytes.
    ///
    /// The bytes must come from a cryptographically secure random source,
    /// such as an earlier [`generate`](Self::generate) and
    /// [`export_bytes`](Self::export_bytes). Never pass a password or a hash
    /// of one: a password is not a key.
    pub fn from_random_bytes(bytes: &[u8; SYMMETRIC_KEY_LEN]) -> Self {
        Self(Zeroizing::new(*bytes))
    }

    /// The key bytes, for storage. Anyone who holds them holds the key.
    pub fn export_bytes(&self) -> &[u8; SYMMETRIC_KEY_LEN] {
        &self.0
    }

    /// Encrypts and authenticates `plaintext`, and authenticates
    /// `associated_data` without encrypting it.
    ///
    /// Returns the 24-byte nonce, then the ciphertext, then the 16-byte tag.
    /// The output is [`SEAL_OVERHEAD`] bytes longer than the plaintext.
    /// [`open`](Self::open) needs the same associated data.
    ///
    /// # Errors
    ///
    /// [`Error::Randomness`] if the random source fails, and
    /// [`Error::MessageTooLong`] if the plaintext exceeds the
    /// XChaCha20-Poly1305 limit of about 256 GiB.
    pub fn seal(&self, plaintext: &[u8], associated_data: &[u8]) -> Result<Vec<u8>, Error> {
        let nonce = rng::random_array::<NONCE_LEN>()?;
        self.seal_with_nonce(&nonce, plaintext, associated_data)
    }

    /// Seals with a caller-supplied nonce.
    ///
    /// Private: reusing a nonce under one key breaks confidentiality and
    /// authenticity, and only [`seal`](Self::seal) can promise a fresh one.
    fn seal_with_nonce(
        &self,
        nonce: &[u8; NONCE_LEN],
        plaintext: &[u8],
        associated_data: &[u8],
    ) -> Result<Vec<u8>, Error> {
        let mut out = Vec::with_capacity(plaintext.len().saturating_add(SEAL_OVERHEAD));
        out.extend_from_slice(nonce);
        out.extend_from_slice(plaintext);
        #[cfg_attr(
            not(test),
            expect(
                clippy::indexing_slicing,
                reason = "out starts with the nonce, so it holds NONCE_LEN bytes"
            )
        )]
        let tag = self
            .cipher()
            .encrypt_inout_detached(
                &XNonce::from(*nonce),
                associated_data,
                (&mut out[NONCE_LEN..]).into(),
            )
            .map_err(|_| {
                out.zeroize();
                Error::MessageTooLong
            })?;
        out.extend_from_slice(&tag);
        Ok(out)
    }

    /// Checks and decrypts a message made by [`seal`](Self::seal).
    ///
    /// # Errors
    ///
    /// [`Error::Decryption`] if the input is shorter than
    /// [`SEAL_OVERHEAD`], the key is wrong, the associated data differs, or
    /// any byte of the input was changed.
    pub fn open(&self, sealed: &[u8], associated_data: &[u8]) -> Result<Vec<u8>, Error> {
        // Shorter than SEAL_OVERHEAD fails one of the two splits.
        let (nonce, rest) = sealed
            .split_first_chunk::<NONCE_LEN>()
            .ok_or(Error::Decryption)?;
        let (ciphertext, tag) = rest
            .split_last_chunk::<TAG_LEN>()
            .ok_or(Error::Decryption)?;
        let mut out = ciphertext.to_vec();
        match self.cipher().decrypt_inout_detached(
            &XNonce::from(*nonce),
            associated_data,
            out.as_mut_slice().into(),
            &Tag::from(*tag),
        ) {
            Ok(()) => Ok(out),
            Err(_) => {
                out.zeroize();
                Err(Error::Decryption)
            }
        }
    }

    fn cipher(&self) -> XChaCha20Poly1305 {
        XChaCha20Poly1305::new((&*self.0).into())
    }
}

impl fmt::Debug for SymmetricKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SymmetricKey(..)")
    }
}

/// Test hook for the IETF test vector. Not compiled into the crate.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    /// Seals with the nonce from a test vector.
    pub(crate) fn seal_with_nonce(
        key: &SymmetricKey,
        nonce: &[u8; NONCE_LEN],
        plaintext: &[u8],
        associated_data: &[u8],
    ) -> Result<Vec<u8>, Error> {
        key.seal_with_nonce(nonce, plaintext, associated_data)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // draft-irtf-cfrg-xchacha-03, appendix A.3.1. The public `open` path is
    // tested against the same vector in tests/vectors.rs.
    #[test]
    fn seal_matches_ietf_draft_vector() {
        let key: [u8; 32] = core::array::from_fn(|i| 0x80 + i as u8);
        let nonce: [u8; 24] = core::array::from_fn(|i| 0x40 + i as u8);
        let aad = [
            0x50, 0x51, 0x52, 0x53, 0xc0, 0xc1, 0xc2, 0xc3, 0xc4, 0xc5, 0xc6, 0xc7,
        ];
        let plaintext = b"Ladies and Gentlemen of the class of '99: If I could offer you \
only one tip for the future, sunscreen would be it.";
        let sealed = testing::seal_with_nonce(
            &SymmetricKey::from_random_bytes(&key),
            &nonce,
            plaintext,
            &aad,
        )
        .unwrap();
        let expected_body = "bd6d179d3e83d43b9576579493c0e939572a1700252bfaccbed2902c21396cbb\
731c7f1b0b4aa6440bf3a82f4eda7e39ae64c6708c54c216cb96b72e1213b452\
2f8c9ba40db5d945b11b69b982c1bb9e3f3fac2bc369488f76b2383565d3fff9\
21f9664c97637da9768812f615c68b13b52e\
c0875924c1c7987947deafd8780acf49";
        assert_eq!(&sealed[..NONCE_LEN], &nonce);
        let body: String = sealed[NONCE_LEN..]
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        assert_eq!(body, expected_body);
    }
}
