//! Identifiers the provider picks for itself.

use core::{fmt, fmt::Write as _};

use crate::error::StorageError;

const ID_LEN: usize = 16;

/// Names one stored copy of an object's bytes, section 10.4 "Storage
/// generations".
///
/// The provider picks a new random 128-bit value for each upload and never
/// takes one from a request. Bytes are stored under a key made from this
/// id, never from the content id alone, so a cleanup that deletes an old
/// generation never touches newer bytes of the same content id.
///
/// The text form is 32 lowercase hex digits. It is the only part of a
/// file name the filesystem backend builds, so it is safe in a path.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct GenerationId([u8; ID_LEN]);

/// Tells one upload apart from any later upload of the same grant id,
/// section 10.3. A reserved grant record holds it.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct UploadId([u8; ID_LEN]);

/// Names one backend directory. The filesystem backend keeps it in a file
/// of its root, and the state store notes the one it belongs to, so a
/// provider never runs on state and bytes that were not kept together.
/// See [`PgStateStore::claim`](crate::PgStateStore::claim).
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct BackendId([u8; ID_LEN]);

macro_rules! random_id {
    ($name:ident) => {
        impl $name {
            /// A new value from the operating system random source.
            ///
            /// # Errors
            ///
            /// [`StorageError::Randomness`] if the random source fails.
            pub fn random() -> Result<Self, StorageError> {
                ws_crypto::random_bytes::<ID_LEN>()
                    .map(Self)
                    .map_err(|_| StorageError::Randomness)
            }

            /// Wraps 16 bytes, for example read back from the state store.
            pub const fn from_bytes(bytes: [u8; ID_LEN]) -> Self {
                Self(bytes)
            }

            /// Parses 16 bytes from a slice.
            ///
            /// # Errors
            ///
            /// [`StorageError::Corrupt`] if the slice is not 16 bytes long.
            pub fn from_slice(bytes: &[u8]) -> Result<Self, StorageError> {
                <[u8; ID_LEN]>::try_from(bytes)
                    .map(Self)
                    .map_err(|_| StorageError::Corrupt(concat!(stringify!($name), " length")))
            }

            /// The 16 bytes.
            pub const fn as_bytes(&self) -> &[u8; ID_LEN] {
                &self.0
            }
        }

        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, concat!(stringify!($name), "({})"), hex(&self.0))
            }
        }
    };
}

random_id!(GenerationId);
random_id!(UploadId);
random_id!(BackendId);

impl GenerationId {
    /// The text form: 32 lowercase hex digits.
    pub fn to_text(&self) -> String {
        hex(&self.0)
    }

    /// Parses the text form. Anything but exactly 32 lowercase hex digits
    /// gives `None`, so a file name that the provider did not write is
    /// never mistaken for a generation.
    pub fn from_text(text: &str) -> Option<Self> {
        let bytes = text.as_bytes();
        if bytes.len() != 2 * ID_LEN {
            return None;
        }
        let mut out = [0u8; ID_LEN];
        for (byte, &[high, low]) in out.iter_mut().zip(bytes.as_chunks::<2>().0) {
            *byte = (digit(high)? << 4) | digit(low)?;
        }
        Some(Self(out))
    }
}

impl fmt::Display for GenerationId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.to_text())
    }
}

fn digit(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' | b'a'..=b'f' => char::from(c)
            .to_digit(16)
            .and_then(|d| u8::try_from(d).ok()),
        _ => None,
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len().saturating_mul(2));
    for byte in bytes {
        // Writing to a String cannot fail.
        let _ = write!(out, "{byte:02x}");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_form_round_trips() {
        let id = GenerationId::random().unwrap();
        let text = id.to_text();
        assert_eq!(text.len(), 32);
        assert_eq!(GenerationId::from_text(&text), Some(id));
    }

    #[test]
    fn text_form_rejects_everything_else() {
        let good = "00112233445566778899aabbccddeeff";
        assert_eq!(
            GenerationId::from_text(good)
                .map(|id| id.to_text())
                .as_deref(),
            Some(good)
        );
        for bad in [
            "",
            "00112233445566778899AABBCCDDEEFF",
            "00112233445566778899aabbccddeef",
            "00112233445566778899aabbccddeeff0",
            "../../../../../../../../etc/pass",
            "00112233445566778899aabbccdd/eff",
            "00112233445566778899aabbccddeeff.part",
            "0011223344556677889\u{e9}aabbccddeef",
        ] {
            assert_eq!(GenerationId::from_text(bad), None, "{bad:?}");
        }
    }

    #[test]
    fn random_ids_differ() {
        assert_ne!(
            GenerationId::random().unwrap(),
            GenerationId::random().unwrap()
        );
        assert_ne!(UploadId::random().unwrap(), UploadId::random().unwrap());
    }
}
