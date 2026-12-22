//! Signatures with ML-DSA (FIPS 204).
//!
//! This is pure ML-DSA, not the pre-hash variant HashML-DSA. Every signature
//! is bound to a [`SigningContext`], so a signature made for one purpose does
//! not verify for another.

use core::fmt;

use libcrux_ml_dsa::{ml_dsa_65, ml_dsa_87};
use zeroize::{Zeroize, Zeroizing};

use crate::{Error, encoding, rng};

/// Length in bytes of the seed a [`SigningKey`] is derived from.
///
/// This is the FIPS 204 seed `xi`.
pub const SIGNING_SEED_LEN: usize = 32;

/// The longest context FIPS 204 allows, in bytes.
pub const MAX_CONTEXT_LEN: usize = 255;

const SIGNING_RANDOMNESS_LEN: usize = 32;

/// An ML-DSA parameter set.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SignatureAlgorithm {
    /// ML-DSA-65, NIST security category 3.
    MlDsa65,
    /// ML-DSA-87, NIST security category 5.
    MlDsa87,
}

impl SignatureAlgorithm {
    /// Length in bytes of an encoded [`VerifyingKey`], tag included.
    pub const fn verifying_key_len(self) -> usize {
        // The tag byte, then the key.
        match self {
            Self::MlDsa65 => 1 + 1952,
            Self::MlDsa87 => 1 + 2592,
        }
    }

    /// Length in bytes of an encoded [`Signature`], tag included.
    pub const fn signature_len(self) -> usize {
        // The tag byte, then the signature.
        match self {
            Self::MlDsa65 => 1 + 3309,
            Self::MlDsa87 => 1 + 4627,
        }
    }
}

/// The FIPS 204 context string that says what a signature is for.
///
/// Define one constant per purpose and use it at every call site that signs
/// or verifies for that purpose:
///
/// ```
/// use ws_crypto::SigningContext;
///
/// const POST_MANIFEST: SigningContext = SigningContext::new(b"whitespace/post-manifest/v1");
/// ```
///
/// Two purposes must never share a context. The context may be empty, as
/// FIPS 204 allows, but an empty context separates nothing.
///
/// The bytes must be `'static` on purpose. A context names a purpose that
/// the protocol fixes in code. A verifier that let the message decide the
/// context would let the sender choose the purpose, and the separation
/// would be gone. So the verifier picks the context from the operation it
/// is performing or from protocol state it already trusts, never from the
/// message. If the message also names a purpose and that name differs from
/// the expected one, reject the message. Then verify with the expected
/// constant.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SigningContext(&'static [u8]);

impl SigningContext {
    /// Wraps a static context string.
    ///
    /// # Panics
    ///
    /// If `context` is empty or longer than [`MAX_CONTEXT_LEN`] bytes. In a
    /// `const` item, as above, that panic is a compile error. Use
    /// [`mls`](Self::mls) for the one purpose that signs with the empty
    /// context.
    pub const fn new(context: &'static [u8]) -> Self {
        // The `let` gives the exception a statement to sit on.
        #[cfg_attr(
            not(test),
            expect(
                clippy::disallowed_macros,
                reason = "every context is a string literal of this program, far below 255 bytes"
            )
        )]
        let () = assert!(
            context.len() <= MAX_CONTEXT_LEN,
            "a FIPS 204 context is at most 255 bytes"
        );
        #[cfg_attr(
            not(test),
            expect(
                clippy::disallowed_macros,
                reason = "every context is a string literal; an empty one is a build-time error"
            )
        )]
        let () = assert!(
            !context.is_empty(),
            "use SigningContext::mls() for the empty context"
        );
        Self(context)
    }

    /// The empty FIPS 204 context, for MLS signing only.
    ///
    /// draft-ietf-mls-pq-ciphersuites requires that ML-DSA signs with the
    /// empty context. FIPS 204 mixes the context into the signed message,
    /// so a signature under the empty context does not verify under any
    /// nonempty context and the reverse. Every non-MLS purpose in this
    /// crate uses a nonempty context through [`new`](Self::new), which
    /// refuses the empty string. Nothing but MLS signing may use this
    /// constructor. See `docs/decisions/0002-mls.md`, answer 7.
    pub const fn mls() -> Self {
        Self(b"")
    }

    /// The context bytes.
    pub const fn as_bytes(&self) -> &'static [u8] {
        self.0
    }
}

/// The secret half of an ML-DSA key pair.
///
/// The key keeps its 32-byte FIPS 204 seed and the expanded signing key
/// derived from it. Only the seed leaves the type, through
/// [`export_seed`](Self::export_seed). Both are wiped when the key is dropped.
/// Rust may leave copies on the stack when it moves values, and the backend
/// does not wipe its own intermediate values, so wiping is best effort.
///
/// The type has no `Clone`, no `PartialEq`, and a `Debug` that prints only
/// the parameter set.
pub struct SigningKey {
    seed: Zeroizing<[u8; SIGNING_SEED_LEN]>,
    inner: SigningInner,
    verifying_key: VerifyingKey,
}

enum SigningInner {
    MlDsa65(Box<ml_dsa_65::MLDSA65SigningKey>),
    MlDsa87(Box<ml_dsa_87::MLDSA87SigningKey>),
}

impl SigningKey {
    /// Generates a new key pair from the operating system random source.
    ///
    /// # Errors
    ///
    /// [`Error::Randomness`] if the random source fails.
    pub fn generate(algorithm: SignatureAlgorithm) -> Result<Self, Error> {
        let seed = rng::random_array::<SIGNING_SEED_LEN>()?;
        Ok(Self::from_random_seed(algorithm, &seed))
    }

    /// Derives a key pair from a 32-byte seed. The same seed always gives
    /// the same key pair.
    ///
    /// This exists to restore a key saved with
    /// [`export_seed`](Self::export_seed) and for key recovery. The seed is
    /// the whole secret. It must come from a cryptographically secure random
    /// source, such as an earlier [`generate`](Self::generate). Never pass a
    /// seed derived from a password, a counter, a timestamp or anything else
    /// an attacker could guess or enumerate. Use [`generate`](Self::generate)
    /// for new keys.
    pub fn from_random_seed(algorithm: SignatureAlgorithm, seed: &[u8; SIGNING_SEED_LEN]) -> Self {
        let seed = Zeroizing::new(*seed);
        match algorithm {
            SignatureAlgorithm::MlDsa65 => {
                let mut pair = ml_dsa_65::generate_key_pair(*seed);
                let mut sk = Box::new(ml_dsa_65::MLDSA65SigningKey::zero());
                // Both arrays have the key's size, so zip copies every byte,
                // in place: a copy through a temporary would leave the
                // secret on the stack.
                for (to, from) in sk.as_ref_mut().iter_mut().zip(pair.signing_key.as_ref()) {
                    *to = *from;
                }
                pair.signing_key.as_mut_slice().zeroize();
                Self {
                    seed,
                    inner: SigningInner::MlDsa65(sk),
                    verifying_key: VerifyingKey::from_parts(
                        encoding::tagged(
                            encoding::ML_DSA_65_VERIFYING_KEY,
                            pair.verification_key.as_slice(),
                        ),
                        VerifyingInner::MlDsa65(Box::new(pair.verification_key)),
                    ),
                }
            }
            SignatureAlgorithm::MlDsa87 => {
                let mut pair = ml_dsa_87::generate_key_pair(*seed);
                let mut sk = Box::new(ml_dsa_87::MLDSA87SigningKey::zero());
                // Both arrays have the key's size, so zip copies every byte,
                // in place: a copy through a temporary would leave the
                // secret on the stack.
                for (to, from) in sk.as_ref_mut().iter_mut().zip(pair.signing_key.as_ref()) {
                    *to = *from;
                }
                pair.signing_key.as_mut_slice().zeroize();
                Self {
                    seed,
                    inner: SigningInner::MlDsa87(sk),
                    verifying_key: VerifyingKey::from_parts(
                        encoding::tagged(
                            encoding::ML_DSA_87_VERIFYING_KEY,
                            pair.verification_key.as_slice(),
                        ),
                        VerifyingInner::MlDsa87(Box::new(pair.verification_key)),
                    ),
                }
            }
        }
    }

    /// The 32-byte seed this key derives from, for storage or backup.
    ///
    /// Anyone who holds the seed holds the key. Store it only in protected
    /// storage, and record [`algorithm`](Self::algorithm) next to it.
    pub fn export_seed(&self) -> &[u8; SIGNING_SEED_LEN] {
        &self.seed
    }

    /// The parameter set of this key.
    pub fn algorithm(&self) -> SignatureAlgorithm {
        self.verifying_key.algorithm()
    }

    /// The public half of this key pair.
    pub fn verifying_key(&self) -> &VerifyingKey {
        &self.verifying_key
    }

    /// Signs `message` for the purpose named by `context`.
    ///
    /// Signing is hedged: it mixes 32 fresh random bytes into the signature,
    /// as FIPS 204 recommends. Signing the same message twice gives two
    /// different signatures, and both verify.
    ///
    /// # Errors
    ///
    /// [`Error::Randomness`] if the random source fails, and
    /// [`Error::Signing`] in the negligible case that FIPS 204 rejection
    /// sampling runs past its bound.
    pub fn sign(&self, context: &SigningContext, message: &[u8]) -> Result<Signature, Error> {
        let randomness = rng::random_array::<SIGNING_RANDOMNESS_LEN>()?;
        self.sign_with_randomness(context, message, &randomness)
    }

    /// Signs `message` with the deterministic variant of FIPS 204, where the
    /// randomness `rnd` is 32 zero bytes.
    ///
    /// The same key, context and message always give the same signature.
    /// This exists so that published test vectors can be regenerated byte
    /// for byte. Do not use it for anything else: hedged signing through
    /// [`sign`](Self::sign) resists fault and side-channel attacks that
    /// deterministic signing does not. The method is only compiled with the
    /// `deterministic-signing` feature, which no production crate enables.
    ///
    /// # Errors
    ///
    /// [`Error::Signing`] in the negligible case that FIPS 204 rejection
    /// sampling runs past its bound.
    #[cfg(feature = "deterministic-signing")]
    pub fn sign_deterministic(
        &self,
        context: &SigningContext,
        message: &[u8],
    ) -> Result<Signature, Error> {
        self.sign_with_randomness(context, message, &[0u8; SIGNING_RANDOMNESS_LEN])
    }

    /// FIPS 204 `ML-DSA.Sign` with caller-supplied randomness `rnd`.
    ///
    /// Private: only [`sign`](Self::sign) can promise fresh randomness.
    fn sign_with_randomness(
        &self,
        context: &SigningContext,
        message: &[u8],
        randomness: &[u8; SIGNING_RANDOMNESS_LEN],
    ) -> Result<Signature, Error> {
        match &self.inner {
            SigningInner::MlDsa65(sk) => {
                sign_65(sk, context.as_bytes(), message, randomness).ok_or(Error::Signing)
            }
            SigningInner::MlDsa87(sk) => {
                sign_87(sk, context.as_bytes(), message, randomness).ok_or(Error::Signing)
            }
        }
    }

    /// The expanded FIPS 204 signing key, for known-answer tests.
    #[cfg(test)]
    pub(crate) fn expanded_bytes(&self) -> &[u8] {
        match &self.inner {
            SigningInner::MlDsa65(sk) => sk.as_slice(),
            SigningInner::MlDsa87(sk) => sk.as_slice(),
        }
    }
}

fn sign_65(
    sk: &ml_dsa_65::MLDSA65SigningKey,
    context: &[u8],
    message: &[u8],
    randomness: &[u8; SIGNING_RANDOMNESS_LEN],
) -> Option<Signature> {
    let sig = ml_dsa_65::sign(sk, message, context, *randomness).ok()?;
    Some(Signature {
        encoded: encoding::tagged(encoding::ML_DSA_65_SIGNATURE, sig.as_slice()),
        inner: SignatureInner::MlDsa65(Box::new(sig)),
    })
}

fn sign_87(
    sk: &ml_dsa_87::MLDSA87SigningKey,
    context: &[u8],
    message: &[u8],
    randomness: &[u8; SIGNING_RANDOMNESS_LEN],
) -> Option<Signature> {
    let sig = ml_dsa_87::sign(sk, message, context, *randomness).ok()?;
    Some(Signature {
        encoded: encoding::tagged(encoding::ML_DSA_87_SIGNATURE, sig.as_slice()),
        inner: SignatureInner::MlDsa87(Box::new(sig)),
    })
}

impl Drop for SigningKey {
    fn drop(&mut self) {
        // The backend signing key type does not wipe itself.
        match &mut self.inner {
            SigningInner::MlDsa65(sk) => sk.as_mut_slice().zeroize(),
            SigningInner::MlDsa87(sk) => sk.as_mut_slice().zeroize(),
        }
    }
}

impl fmt::Debug for SigningKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SigningKey")
            .field("algorithm", &self.algorithm())
            .finish_non_exhaustive()
    }
}

/// The public half of an ML-DSA key pair.
///
/// The encoding is one tag byte for the parameter set followed by the FIPS
/// 204 public key. Every byte string of the right length decodes to a FIPS
/// 204 public key, so [`from_bytes`](Self::from_bytes) checks the tag and the
/// length.
#[derive(Clone)]
pub struct VerifyingKey {
    encoded: Box<[u8]>,
    inner: VerifyingInner,
}

#[derive(Clone)]
enum VerifyingInner {
    MlDsa65(Box<ml_dsa_65::MLDSA65VerificationKey>),
    MlDsa87(Box<ml_dsa_87::MLDSA87VerificationKey>),
}

impl VerifyingKey {
    fn from_parts(encoded: Box<[u8]>, inner: VerifyingInner) -> Self {
        Self { encoded, inner }
    }

    /// Parses an encoded verifying key.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidEncoding`] if the tag is not a verifying key tag or
    /// the length does not match the parameter set.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let (&tag, body) = bytes.split_first().ok_or(Error::InvalidEncoding)?;
        let inner = match tag {
            encoding::ML_DSA_65_VERIFYING_KEY => VerifyingInner::MlDsa65(Box::new(
                ml_dsa_65::MLDSA65VerificationKey::new(array(body)?),
            )),
            encoding::ML_DSA_87_VERIFYING_KEY => VerifyingInner::MlDsa87(Box::new(
                ml_dsa_87::MLDSA87VerificationKey::new(array(body)?),
            )),
            _ => return Err(Error::InvalidEncoding),
        };
        Ok(Self::from_parts(bytes.into(), inner))
    }

    /// The encoded key: tag byte, then the FIPS 204 public key.
    pub fn as_bytes(&self) -> &[u8] {
        &self.encoded
    }

    /// The parameter set of this key.
    pub fn algorithm(&self) -> SignatureAlgorithm {
        match self.inner {
            VerifyingInner::MlDsa65(_) => SignatureAlgorithm::MlDsa65,
            VerifyingInner::MlDsa87(_) => SignatureAlgorithm::MlDsa87,
        }
    }

    /// Checks that `signature` is a valid signature by this key over
    /// `message` for the purpose named by `context`.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidSignature`] for every kind of failure: wrong key,
    /// wrong message, wrong context, a malformed or altered signature, or a
    /// signature of another parameter set.
    pub fn verify(
        &self,
        context: &SigningContext,
        message: &[u8],
        signature: &Signature,
    ) -> Result<(), Error> {
        let ok = match (&self.inner, &signature.inner) {
            (VerifyingInner::MlDsa65(vk), SignatureInner::MlDsa65(sig)) => {
                ml_dsa_65::verify(vk, message, context.as_bytes(), sig).is_ok()
            }
            (VerifyingInner::MlDsa87(vk), SignatureInner::MlDsa87(sig)) => {
                ml_dsa_87::verify(vk, message, context.as_bytes(), sig).is_ok()
            }
            _ => false,
        };
        if ok {
            Ok(())
        } else {
            Err(Error::InvalidSignature)
        }
    }
}

impl PartialEq for VerifyingKey {
    fn eq(&self, other: &Self) -> bool {
        self.encoded == other.encoded
    }
}

impl Eq for VerifyingKey {}

impl core::hash::Hash for VerifyingKey {
    fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
        self.encoded.hash(state);
    }
}

impl fmt::Debug for VerifyingKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("VerifyingKey")
            .field("algorithm", &self.algorithm())
            .finish_non_exhaustive()
    }
}

/// An ML-DSA signature.
///
/// The encoding is one tag byte for the parameter set followed by the FIPS
/// 204 signature. [`from_bytes`](Self::from_bytes) checks the tag and the
/// length. The hint part of a signature has an inner structure that only
/// [`VerifyingKey::verify`] checks, and a malformed hint fails verification.
#[derive(Clone)]
pub struct Signature {
    encoded: Box<[u8]>,
    inner: SignatureInner,
}

#[derive(Clone)]
enum SignatureInner {
    MlDsa65(Box<ml_dsa_65::MLDSA65Signature>),
    MlDsa87(Box<ml_dsa_87::MLDSA87Signature>),
}

impl Signature {
    /// Parses an encoded signature.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidEncoding`] if the tag is not a signature tag or the
    /// length does not match the parameter set.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let (&tag, body) = bytes.split_first().ok_or(Error::InvalidEncoding)?;
        let inner = match tag {
            encoding::ML_DSA_65_SIGNATURE => {
                SignatureInner::MlDsa65(Box::new(ml_dsa_65::MLDSA65Signature::new(array(body)?)))
            }
            encoding::ML_DSA_87_SIGNATURE => {
                SignatureInner::MlDsa87(Box::new(ml_dsa_87::MLDSA87Signature::new(array(body)?)))
            }
            _ => return Err(Error::InvalidEncoding),
        };
        Ok(Self {
            encoded: bytes.into(),
            inner,
        })
    }

    /// The encoded signature: tag byte, then the FIPS 204 signature.
    pub fn as_bytes(&self) -> &[u8] {
        &self.encoded
    }

    /// The parameter set of this signature.
    pub fn algorithm(&self) -> SignatureAlgorithm {
        match self.inner {
            SignatureInner::MlDsa65(_) => SignatureAlgorithm::MlDsa65,
            SignatureInner::MlDsa87(_) => SignatureAlgorithm::MlDsa87,
        }
    }
}

impl PartialEq for Signature {
    fn eq(&self, other: &Self) -> bool {
        self.encoded == other.encoded
    }
}

impl Eq for Signature {}

impl fmt::Debug for Signature {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Signature")
            .field("algorithm", &self.algorithm())
            .finish_non_exhaustive()
    }
}

fn array<const N: usize>(bytes: &[u8]) -> Result<[u8; N], Error> {
    bytes.try_into().map_err(|_| Error::InvalidEncoding)
}

/// Test hooks for the NIST known-answer tests. Not compiled into the crate.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    /// `ML-DSA.Sign` with the randomness `rnd` from a test vector.
    pub(crate) fn sign_with_randomness(
        key: &SigningKey,
        context: &SigningContext,
        message: &[u8],
        randomness: &[u8; SIGNING_RANDOMNESS_LEN],
    ) -> Result<Signature, Error> {
        key.sign_with_randomness(context, message, randomness)
    }

    /// `ML-DSA.Sign` with an expanded signing key and the randomness `rnd`
    /// from a test vector. The public API only builds keys from seeds.
    pub(crate) fn sign_expanded(
        algorithm: SignatureAlgorithm,
        expanded: &[u8],
        context: &[u8],
        message: &[u8],
        randomness: &[u8; SIGNING_RANDOMNESS_LEN],
    ) -> Option<Signature> {
        match algorithm {
            SignatureAlgorithm::MlDsa65 => {
                let sk = ml_dsa_65::MLDSA65SigningKey::new(array(expanded).ok()?);
                sign_65(&sk, context, message, randomness)
            }
            SignatureAlgorithm::MlDsa87 => {
                let sk = ml_dsa_87::MLDSA87SigningKey::new(array(expanded).ok()?);
                sign_87(&sk, context, message, randomness)
            }
        }
    }
}

#[cfg(all(test, feature = "deterministic-signing"))]
mod deterministic_tests {
    use super::*;

    const CONTEXT: SigningContext = SigningContext::new(b"ws-crypto/deterministic-test");

    #[test]
    fn deterministic_signing_is_hedged_signing_with_zero_randomness() {
        for algorithm in [SignatureAlgorithm::MlDsa65, SignatureAlgorithm::MlDsa87] {
            let key = SigningKey::from_random_seed(algorithm, &[7u8; SIGNING_SEED_LEN]);
            let first = key.sign_deterministic(&CONTEXT, b"message").unwrap();
            let second = key.sign_deterministic(&CONTEXT, b"message").unwrap();
            let zero = testing::sign_with_randomness(
                &key,
                &CONTEXT,
                b"message",
                &[0u8; SIGNING_RANDOMNESS_LEN],
            )
            .unwrap();
            assert_eq!(first, second);
            assert_eq!(first, zero);
            assert_eq!(
                key.verifying_key().verify(&CONTEXT, b"message", &first),
                Ok(())
            );
            assert_eq!(
                key.verifying_key().verify(&CONTEXT, b"other", &first),
                Err(Error::InvalidSignature)
            );
        }
    }
}
