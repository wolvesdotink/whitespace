//! Key derivation and keyed hashing with BLAKE3.

use zeroize::Zeroize;

use crate::aead::SymmetricKey;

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
///
/// # Copies of the material
///
/// The BLAKE3 hasher buffers the material it has not yet compressed, and
/// its finalized output is the key. This function wipes both before it
/// returns: the hasher state and the finalized hash, once the returned
/// key holds its own copy, which it wipes when dropped. It does not
/// control the caller's `parts`, which the caller wipes, or copies that
/// the compiler leaves in registers or on the stack.
pub fn derive_key(context: &'static str, parts: &[&[u8]]) -> SymmetricKey {
    let mut hasher = blake3::Hasher::new_derive_key(context);
    for part in parts {
        hasher.update(part);
    }
    let mut hash = hasher.finalize();
    hasher.zeroize();
    let key = SymmetricKey::from_random_bytes(hash.as_bytes());
    hash.zeroize();
    key
}

/// BLAKE3 in its keyed mode. Nobody without `key` can tell it from random
/// bytes. Under a fresh key that is shown later it is a commitment to `data`
/// (messaging section 12.2).
pub fn keyed_hash(key: &SymmetricKey, data: &[u8]) -> [u8; 32] {
    let mut hasher = blake3::Hasher::new_keyed(key.export_bytes());
    hasher.update(data);
    let hash = *hasher.finalize().as_bytes();
    hasher.zeroize();
    hash
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_keyed_hash_is_the_one_of_the_blake3_test_vectors() {
        // `test_vectors.json` of the BLAKE3 repository, `input_len` 1.
        let key = SymmetricKey::from_random_bytes(b"whats the Elvish word for friend");
        let hash = crate::ContentHash::from_bytes(&keyed_hash(&key, &[0])).unwrap();
        let expected = "6d7878dfff2f485635d39013278ae14f1454b8c0a3a2d34bc1ab38228a80c95b";
        assert_eq!(hash.to_hex(), expected);
    }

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
