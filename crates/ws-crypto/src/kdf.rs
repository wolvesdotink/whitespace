//! Key derivation with BLAKE3 in its key derivation mode.

use zeroize::Zeroizing;

use crate::aead::{SYMMETRIC_KEY_LEN, SymmetricKey};

/// Derives a [`SymmetricKey`] from secret key material, for one purpose
/// named by `context`.
///
/// This is BLAKE3's `derive_key` mode: a hash keyed by the context string,
/// over the material. Two different contexts give unrelated keys from the
/// same material. The context must be a constant that names the protocol,
/// its version and the purpose, such as
/// `whitespace/identity/v1/export-key`, and must never come from input.
///
/// The material is the concatenation of `parts`, so a caller need not copy
/// a secret into a buffer of its own. It must hold at least 256 bits of
/// secret entropy, such as an ML-KEM shared secret. Anything else in it,
/// such as a hash of a transcript that binds the key to a conversation,
/// may be public. A password is not key material.
pub fn derive_key(context: &'static str, parts: &[&[u8]]) -> SymmetricKey {
    let mut hasher = blake3::Hasher::new_derive_key(context);
    for part in parts {
        hasher.update(part);
    }
    let bytes: Zeroizing<[u8; SYMMETRIC_KEY_LEN]> = Zeroizing::new(*hasher.finalize().as_bytes());
    SymmetricKey::from_random_bytes(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contexts_and_material_separate_keys() {
        let a = derive_key("whitespace/test/v1/a", &[&[1; 16], &[1; 16]]);
        let same = derive_key("whitespace/test/v1/a", &[&[1; 32]]);
        let other_context = derive_key("whitespace/test/v1/b", &[&[1; 32]]);
        let other_material = derive_key("whitespace/test/v1/a", &[&[2; 32]]);
        assert_eq!(a.export_bytes(), same.export_bytes());
        assert_ne!(a.export_bytes(), other_context.export_bytes());
        assert_ne!(a.export_bytes(), other_material.export_bytes());
        assert_eq!(
            a.export_bytes(),
            &blake3::derive_key("whitespace/test/v1/a", &[1; 32])
        );
    }
}
