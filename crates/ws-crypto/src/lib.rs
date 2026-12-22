//! Cryptography for Whitespace.
//!
//! This crate is the one place in the codebase that touches cryptographic
//! algorithms. Everything else calls it. It offers:
//!
//! - Key encapsulation with ML-KEM-768 and ML-KEM-1024 (FIPS 203):
//!   [`DecapsulationKey`], [`EncapsulationKey`], [`KemCiphertext`],
//!   [`SharedSecret`]. ML-KEM-768 only with the default feature
//!   `ml-kem-768`, see [`KemAlgorithm`].
//! - Signatures with ML-DSA-65 and ML-DSA-87 (FIPS 204), pure mode, hedged,
//!   with a mandatory context: [`SigningKey`], [`VerifyingKey`],
//!   [`Signature`], [`SigningContext`]. The empty context is for MLS only
//!   ([`SigningContext::mls`]).
//! - Symmetric encryption with XChaCha20-Poly1305: [`SymmetricKey`].
//! - Content hashing with BLAKE3: [`ContentHash`], [`ContentHasher`].
//! - Key derivation from secret material with BLAKE3's key derivation
//!   mode: [`derive_key`].
//! - Commitments and MACs with BLAKE3's keyed mode: [`keyed_hash`].
//!
//! It does not offer password hashing, a combined KEM-and-AEAD box, HPKE
//! or MLS. Those arrive with their first user.
//!
//! # Parameter sets travel with the bytes
//!
//! Each parameter set has its own key and ciphertext sizes, so we had two
//! options. One type per parameter set catches mix-ups at compile time. One
//! type per kind of value, with the parameter set in a tag byte, catches
//! them at run time. We chose the tag, for three reasons:
//!
//! - Protocols keep keys of different parameter sets side by side. An
//!   account root key is ML-DSA-87 and a device key is ML-DSA-65, and the
//!   code that checks a chain of certificates handles both with one
//!   [`VerifyingKey`] type.
//! - Stored bytes describe themselves. A manifest saved today still parses
//!   after we add a parameter set, and nobody needs a separate column or
//!   field to say which set a key belongs to.
//! - The tag also names the kind of value. An ML-KEM-1024 public key and an
//!   ML-KEM-1024 ciphertext are both 1569 bytes long. Their tags differ, so
//!   one cannot be parsed as the other.
//!
//! Mixing parameter sets fails safely. Decapsulating a ciphertext of
//! another set returns [`Error::AlgorithmMismatch`]. Verifying a signature
//! of another set returns [`Error::InvalidSignature`]. Code that requires a
//! particular set, such as ML-DSA-87 for root keys, checks
//! [`VerifyingKey::algorithm`].
//!
//! Every encoded public key, ciphertext and signature is one tag byte
//! followed by the FIPS encoding. The tags are part of the stored format and
//! never change:
//!
//! | Tag    | Value                          | Length in bytes |
//! |--------|--------------------------------|-----------------|
//! | `0x11` | ML-KEM-768 encapsulation key   | 1 + 1184        |
//! | `0x12` | ML-KEM-768 ciphertext          | 1 + 1088        |
//! | `0x21` | ML-KEM-1024 encapsulation key  | 1 + 1568        |
//! | `0x22` | ML-KEM-1024 ciphertext         | 1 + 1568        |
//! | `0x31` | ML-DSA-65 verifying key        | 1 + 1952        |
//! | `0x32` | ML-DSA-65 signature            | 1 + 3309        |
//! | `0x41` | ML-DSA-87 verifying key        | 1 + 2592        |
//! | `0x42` | ML-DSA-87 signature            | 1 + 4627        |
//!
//! Without the feature `ml-kem-768`, tags `0x11` and `0x12` are unknown and
//! fail with [`Error::InvalidEncoding`].
//!
//! A sealed message from [`SymmetricKey::seal`] is the 24-byte nonce, the
//! ciphertext and the 16-byte tag, with no type byte. A [`ContentHash`] is 32
//! bytes or 64 lowercase hex digits.
//!
//! # Untrusted input
//!
//! Every type that arrives from outside has a `from_bytes` that checks the
//! tag, the length and whatever structure can be checked before use, and
//! returns [`Error::InvalidEncoding`] otherwise. No input makes this crate
//! panic. Decryption and verification failures carry no detail.
//!
//! # Secret keys
//!
//! A secret key is stored as its FIPS seed: 64 bytes for ML-KEM, 32 bytes for
//! ML-DSA. The `export_seed` methods return it and the `from_random_seed`
//! constructors derive the same key from it. Those constructors are
//! deterministic and exist for loading saved keys and for key recovery. A
//! seed must be 32 or 64 bytes from a secure random source. A seed made from
//! a password or other guessable input gives a key anyone can rebuild.
//!
//! Secret types wipe their bytes on drop, print nothing secret through
//! `Debug`, and implement neither `Clone` nor `PartialEq`.
//! [`SharedSecret::ct_eq`] compares in constant time. Wiping is best effort:
//! Rust may leave copies on the stack when it moves a value, and the ML-DSA
//! backend does not wipe its intermediate values.
//!
//! # Randomness
//!
//! All randomness comes from the operating system through the `getrandom`
//! crate: the `getrandom` system call on Linux and Android, and
//! `CCRandomGenerateBytes` on iOS and macOS. Callers cannot pass their own generator.
//! [`random_bytes`] hands out bytes from the same source, for public values
//! such as request nonces. The only way to fix
//! the output is the seed constructors above, plus
//! `SigningKey::sign_deterministic`. That method exists only with the
//! `deterministic-signing` Cargo feature, which is meant for generating
//! reproducible test vectors and stays off in production builds.
//!
//! ## Randomness on WebAssembly
//!
//! The target `wasm32-unknown-unknown` does not say what environment the
//! code runs in, so `getrandom` has no default source there and refuses to
//! compile. Our web app runs this crate in a browser, where the right source
//! is the Web Crypto call `crypto.getRandomValues`. `Cargo.toml` turns on
//! `getrandom`'s `wasm_js` feature for that target only, which reaches Web
//! Crypto through `wasm-bindgen`. The code therefore needs a JavaScript host
//! with Web Crypto: a browser, a web worker or Node.js 19 or later. In a
//! host without it, every call that needs randomness returns
//! [`Error::Randomness`]. Nothing falls back to a weaker source.
//!
//! # Backend
//!
//! ML-KEM and ML-DSA come from libcrux, XChaCha20-Poly1305 from RustCrypto
//! and BLAKE3 from the reference crate. The reasons are in
//! `docs/decisions/0001-crypto-library.md`. No backend type appears in the
//! public API, so the backend can change without touching callers. Only the
//! encodings above are a contract.

// Bytes from strangers reach this crate. In code outside tests, no index,
// slice, arithmetic, cast or call in the lists of clippy.toml may panic or
// wrap: use get, checked_*, try_from and iterators. See docs/engineering.md,
// "Types that refuse wrong states".
#![cfg_attr(
    not(test),
    warn(
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::string_slice,
        clippy::disallowed_methods,
        clippy::disallowed_macros
    )
)]

mod aead;
mod encoding;
mod error;
mod hash;
mod kdf;
mod kem;
mod mac;
mod rng;
mod sign;

#[cfg(test)]
mod acvp_tests;

pub use aead::{NONCE_LEN, SEAL_OVERHEAD, SYMMETRIC_KEY_LEN, SymmetricKey, TAG_LEN};
pub use error::Error;
pub use hash::{CONTENT_HASH_LEN, ContentHash, ContentHasher};
pub use kdf::{derive_key, keyed_hash};
pub use kem::{
    DecapsulationKey, EncapsulationKey, KEM_SEED_LEN, KemAlgorithm, KemCiphertext,
    SHARED_SECRET_LEN, SharedSecret,
};
pub use mac::keyed_hash_matches;
pub use rng::random_bytes;
pub use sign::{
    MAX_CONTEXT_LEN, SIGNING_SEED_LEN, Signature, SignatureAlgorithm, SigningContext, SigningKey,
    VerifyingKey,
};
