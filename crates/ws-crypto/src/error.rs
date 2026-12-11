//! The one error type of this crate.

/// Everything that can go wrong in `ws-crypto`.
///
/// Decryption and signature verification each fail with a single variant
/// that carries no detail. A caller, and an attacker watching the caller,
/// learns that the operation failed and nothing about why.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// Input bytes or text do not encode a value of the expected type.
    ///
    /// The length is wrong, the type tag is unknown or belongs to another
    /// type, or the content fails a structural check.
    #[error("invalid encoding")]
    InvalidEncoding,

    /// A key and a ciphertext belong to different parameter sets.
    #[error("parameter set mismatch")]
    AlgorithmMismatch,

    /// Opening a sealed message failed.
    ///
    /// The key is wrong, the input is too short, or the nonce, ciphertext,
    /// tag or associated data were changed.
    #[error("decryption failed")]
    Decryption,

    /// A signature did not verify.
    #[error("invalid signature")]
    InvalidSignature,

    /// The operating system random source failed.
    #[error("random source failed")]
    Randomness,

    /// Signing gave up after the rejection sampling bound.
    ///
    /// FIPS 204 puts the chance of this below 2^-128 for each signature.
    #[error("signing failed")]
    Signing,

    /// The plaintext is longer than XChaCha20-Poly1305 can encrypt.
    #[error("message too long")]
    MessageTooLong,
}
