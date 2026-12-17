//! Key encapsulation with ML-KEM (FIPS 203).
//!
//! A sender who holds an [`EncapsulationKey`] calls
//! [`EncapsulationKey::encapsulate`] and gets a [`KemCiphertext`] and a
//! [`SharedSecret`]. The sender transmits the ciphertext. The holder of the
//! matching [`DecapsulationKey`] calls [`DecapsulationKey::decapsulate`] and
//! gets the same shared secret.

use core::fmt;

#[cfg(feature = "ml-kem-768")]
use libcrux_ml_kem::mlkem768;
use libcrux_ml_kem::mlkem1024;
use subtle::ConstantTimeEq;
use zeroize::{Zeroize, Zeroizing};

use crate::{Error, encoding, rng};

/// Length in bytes of the seed a [`DecapsulationKey`] is derived from.
///
/// This is the FIPS 203 seed `d || z`.
pub const KEM_SEED_LEN: usize = 64;

/// Length in bytes of a [`SharedSecret`].
pub const SHARED_SECRET_LEN: usize = 32;

const ENCAPSULATION_RANDOMNESS_LEN: usize = 32;

/// An ML-KEM parameter set.
///
/// ML-KEM-768 exists only with the feature `ml-kem-768`, which is on by
/// default. No protocol of ours uses it yet, and builds that leave it out,
/// such as the WebAssembly client core, carry no code for it: there its
/// tags are unknown, so its keys and ciphertexts fail to parse with
/// [`Error::InvalidEncoding`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum KemAlgorithm {
    /// ML-KEM-768, NIST security category 3.
    #[cfg(feature = "ml-kem-768")]
    MlKem768,
    /// ML-KEM-1024, NIST security category 5.
    MlKem1024,
}

impl KemAlgorithm {
    /// Length in bytes of an encoded [`EncapsulationKey`], tag included.
    pub const fn encapsulation_key_len(self) -> usize {
        // The tag byte, then the key.
        match self {
            #[cfg(feature = "ml-kem-768")]
            Self::MlKem768 => 1 + 1184,
            Self::MlKem1024 => 1 + 1568,
        }
    }

    /// Length in bytes of an encoded [`KemCiphertext`], tag included.
    pub const fn ciphertext_len(self) -> usize {
        // The tag byte, then the ciphertext.
        match self {
            #[cfg(feature = "ml-kem-768")]
            Self::MlKem768 => 1 + 1088,
            Self::MlKem1024 => 1 + 1568,
        }
    }
}

/// The secret half of an ML-KEM key pair.
///
/// The key keeps its 64-byte FIPS 203 seed and the expanded key derived from
/// it. Only the seed leaves the type, through [`export_seed`](Self::export_seed).
/// Both are wiped when the key is dropped. Rust may leave copies on the stack
/// when it moves values, so wiping is best effort.
///
/// The type has no `Clone`, no `PartialEq`, and a `Debug` that prints only
/// the parameter set.
pub struct DecapsulationKey {
    seed: Zeroizing<[u8; KEM_SEED_LEN]>,
    inner: DecapsulationInner,
    encapsulation_key: EncapsulationKey,
}

// The backend private key types wipe themselves on drop.
enum DecapsulationInner {
    #[cfg(feature = "ml-kem-768")]
    MlKem768(Box<mlkem768::MlKem768PrivateKey>),
    MlKem1024(Box<mlkem1024::MlKem1024PrivateKey>),
}

impl DecapsulationKey {
    /// Generates a new key pair from the operating system random source.
    ///
    /// # Errors
    ///
    /// [`Error::Randomness`] if the random source fails.
    pub fn generate(algorithm: KemAlgorithm) -> Result<Self, Error> {
        let seed = rng::random_array::<KEM_SEED_LEN>()?;
        Ok(Self::from_random_seed(algorithm, &seed))
    }

    /// Derives a key pair from a 64-byte seed. The same seed always gives
    /// the same key pair.
    ///
    /// This exists to restore a key saved with
    /// [`export_seed`](Self::export_seed) and for key recovery. The seed is
    /// the whole secret. It must come from a cryptographically secure random
    /// source, such as an earlier [`generate`](Self::generate). Never pass a
    /// seed derived from a password, a counter, a timestamp or anything else
    /// an attacker could guess or enumerate. Use [`generate`](Self::generate)
    /// for new keys.
    pub fn from_random_seed(algorithm: KemAlgorithm, seed: &[u8; KEM_SEED_LEN]) -> Self {
        let seed = Zeroizing::new(*seed);
        match algorithm {
            #[cfg(feature = "ml-kem-768")]
            KemAlgorithm::MlKem768 => {
                let (sk, pk) = mlkem768::generate_key_pair(*seed).into_parts();
                Self {
                    seed,
                    encapsulation_key: EncapsulationKey::from_parts(
                        encoding::tagged(encoding::ML_KEM_768_ENCAPSULATION_KEY, pk.as_slice()),
                        EncapsulationInner::MlKem768(Box::new(pk)),
                    ),
                    inner: DecapsulationInner::MlKem768(Box::new(sk)),
                }
            }
            KemAlgorithm::MlKem1024 => {
                let (sk, pk) = mlkem1024::generate_key_pair(*seed).into_parts();
                Self {
                    seed,
                    encapsulation_key: EncapsulationKey::from_parts(
                        encoding::tagged(encoding::ML_KEM_1024_ENCAPSULATION_KEY, pk.as_slice()),
                        EncapsulationInner::MlKem1024(Box::new(pk)),
                    ),
                    inner: DecapsulationInner::MlKem1024(Box::new(sk)),
                }
            }
        }
    }

    /// The 64-byte seed this key derives from, for storage or backup.
    ///
    /// Anyone who holds the seed holds the key. Store it only in protected
    /// storage, and record [`algorithm`](Self::algorithm) next to it.
    pub fn export_seed(&self) -> &[u8; KEM_SEED_LEN] {
        &self.seed
    }

    /// The parameter set of this key.
    pub fn algorithm(&self) -> KemAlgorithm {
        self.encapsulation_key.algorithm()
    }

    /// The public half of this key pair.
    pub fn encapsulation_key(&self) -> &EncapsulationKey {
        &self.encapsulation_key
    }

    /// Recovers the shared secret from a ciphertext made for this key.
    ///
    /// ML-KEM uses implicit rejection. A ciphertext that was changed in
    /// transit does not cause an error. It yields a different shared secret
    /// that the sender does not know, so whatever the caller does with the
    /// secret next, such as opening a message sealed with it, fails there.
    ///
    /// # Errors
    ///
    /// [`Error::AlgorithmMismatch`] if the ciphertext belongs to another
    /// parameter set.
    pub fn decapsulate(&self, ciphertext: &KemCiphertext) -> Result<SharedSecret, Error> {
        let mut secret = match (&self.inner, &ciphertext.inner) {
            #[cfg(feature = "ml-kem-768")]
            (DecapsulationInner::MlKem768(sk), CiphertextInner::MlKem768(ct)) => {
                mlkem768::decapsulate(sk, ct)
            }
            (DecapsulationInner::MlKem1024(sk), CiphertextInner::MlKem1024(ct)) => {
                mlkem1024::decapsulate(sk, ct)
            }
            // With one parameter set, a key and a ciphertext always match.
            #[cfg(feature = "ml-kem-768")]
            _ => return Err(Error::AlgorithmMismatch),
        };
        let shared = SharedSecret(secret);
        secret.zeroize();
        Ok(shared)
    }

    /// The expanded FIPS 203 decapsulation key, for known-answer tests.
    #[cfg(test)]
    pub(crate) fn expanded_bytes(&self) -> &[u8] {
        match &self.inner {
            #[cfg(feature = "ml-kem-768")]
            DecapsulationInner::MlKem768(sk) => sk.as_slice(),
            DecapsulationInner::MlKem1024(sk) => sk.as_slice(),
        }
    }
}

impl fmt::Debug for DecapsulationKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DecapsulationKey")
            .field("algorithm", &self.algorithm())
            .finish_non_exhaustive()
    }
}

/// The public half of an ML-KEM key pair.
///
/// The encoding is one tag byte for the parameter set followed by the FIPS
/// 203 encapsulation key. [`from_bytes`](Self::from_bytes) runs the FIPS 203
/// modulus check, so a key that passes it is safe to encapsulate to.
#[derive(Clone)]
pub struct EncapsulationKey {
    encoded: Box<[u8]>,
    inner: EncapsulationInner,
}

#[derive(Clone)]
enum EncapsulationInner {
    #[cfg(feature = "ml-kem-768")]
    MlKem768(Box<mlkem768::MlKem768PublicKey>),
    MlKem1024(Box<mlkem1024::MlKem1024PublicKey>),
}

impl EncapsulationKey {
    fn from_parts(encoded: Box<[u8]>, inner: EncapsulationInner) -> Self {
        Self { encoded, inner }
    }

    /// Parses and validates an encoded encapsulation key.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidEncoding`] if the tag is not an encapsulation key tag,
    /// the length does not match the parameter set, or the key fails the
    /// FIPS 203 modulus check.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let (&tag, body) = bytes.split_first().ok_or(Error::InvalidEncoding)?;
        let inner = match tag {
            #[cfg(feature = "ml-kem-768")]
            encoding::ML_KEM_768_ENCAPSULATION_KEY => {
                let key = mlkem768::MlKem768PublicKey::try_from(body)
                    .map_err(|_| Error::InvalidEncoding)?;
                if !mlkem768::validate_public_key(&key) {
                    return Err(Error::InvalidEncoding);
                }
                EncapsulationInner::MlKem768(Box::new(key))
            }
            encoding::ML_KEM_1024_ENCAPSULATION_KEY => {
                let key = mlkem1024::MlKem1024PublicKey::try_from(body)
                    .map_err(|_| Error::InvalidEncoding)?;
                if !mlkem1024::validate_public_key(&key) {
                    return Err(Error::InvalidEncoding);
                }
                EncapsulationInner::MlKem1024(Box::new(key))
            }
            _ => return Err(Error::InvalidEncoding),
        };
        Ok(Self::from_parts(bytes.into(), inner))
    }

    /// The encoded key: tag byte, then the FIPS 203 encapsulation key.
    pub fn as_bytes(&self) -> &[u8] {
        &self.encoded
    }

    /// The parameter set of this key.
    pub fn algorithm(&self) -> KemAlgorithm {
        match self.inner {
            #[cfg(feature = "ml-kem-768")]
            EncapsulationInner::MlKem768(_) => KemAlgorithm::MlKem768,
            EncapsulationInner::MlKem1024(_) => KemAlgorithm::MlKem1024,
        }
    }

    /// Creates a fresh shared secret and the ciphertext that carries it to
    /// the holder of the decapsulation key.
    ///
    /// # Errors
    ///
    /// [`Error::Randomness`] if the random source fails.
    pub fn encapsulate(&self) -> Result<(KemCiphertext, SharedSecret), Error> {
        let randomness = rng::random_array::<ENCAPSULATION_RANDOMNESS_LEN>()?;
        Ok(self.encapsulate_with_randomness(&randomness))
    }

    /// FIPS 203 `ML-KEM.Encaps` with caller-supplied randomness `m`.
    ///
    /// Private: the randomness must be fresh for every call, which only
    /// [`encapsulate`](Self::encapsulate) can promise.
    fn encapsulate_with_randomness(
        &self,
        randomness: &[u8; ENCAPSULATION_RANDOMNESS_LEN],
    ) -> (KemCiphertext, SharedSecret) {
        let (ciphertext, mut secret) = match &self.inner {
            #[cfg(feature = "ml-kem-768")]
            EncapsulationInner::MlKem768(pk) => {
                let (ct, ss) = mlkem768::encapsulate(pk, *randomness);
                (
                    KemCiphertext {
                        encoded: encoding::tagged(encoding::ML_KEM_768_CIPHERTEXT, ct.as_slice()),
                        inner: CiphertextInner::MlKem768(Box::new(ct)),
                    },
                    ss,
                )
            }
            EncapsulationInner::MlKem1024(pk) => {
                let (ct, ss) = mlkem1024::encapsulate(pk, *randomness);
                (
                    KemCiphertext {
                        encoded: encoding::tagged(encoding::ML_KEM_1024_CIPHERTEXT, ct.as_slice()),
                        inner: CiphertextInner::MlKem1024(Box::new(ct)),
                    },
                    ss,
                )
            }
        };
        let shared = SharedSecret(secret);
        secret.zeroize();
        (ciphertext, shared)
    }
}

impl PartialEq for EncapsulationKey {
    fn eq(&self, other: &Self) -> bool {
        self.encoded == other.encoded
    }
}

impl Eq for EncapsulationKey {}

impl core::hash::Hash for EncapsulationKey {
    fn hash<H: core::hash::Hasher>(&self, state: &mut H) {
        self.encoded.hash(state);
    }
}

impl fmt::Debug for EncapsulationKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("EncapsulationKey")
            .field("algorithm", &self.algorithm())
            .finish_non_exhaustive()
    }
}

/// An ML-KEM ciphertext.
///
/// The encoding is one tag byte for the parameter set followed by the FIPS
/// 203 ciphertext. Every byte string of the right length is a valid FIPS 203
/// ciphertext, so [`from_bytes`](Self::from_bytes) checks the tag and the
/// length.
#[derive(Clone)]
pub struct KemCiphertext {
    encoded: Box<[u8]>,
    inner: CiphertextInner,
}

#[derive(Clone)]
enum CiphertextInner {
    #[cfg(feature = "ml-kem-768")]
    MlKem768(Box<mlkem768::MlKem768Ciphertext>),
    MlKem1024(Box<mlkem1024::MlKem1024Ciphertext>),
}

impl KemCiphertext {
    /// Parses an encoded ciphertext.
    ///
    /// # Errors
    ///
    /// [`Error::InvalidEncoding`] if the tag is not a ciphertext tag or the
    /// length does not match the parameter set.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, Error> {
        let (&tag, body) = bytes.split_first().ok_or(Error::InvalidEncoding)?;
        let inner = match tag {
            #[cfg(feature = "ml-kem-768")]
            encoding::ML_KEM_768_CIPHERTEXT => CiphertextInner::MlKem768(Box::new(
                mlkem768::MlKem768Ciphertext::try_from(body).map_err(|_| Error::InvalidEncoding)?,
            )),
            encoding::ML_KEM_1024_CIPHERTEXT => CiphertextInner::MlKem1024(Box::new(
                mlkem1024::MlKem1024Ciphertext::try_from(body)
                    .map_err(|_| Error::InvalidEncoding)?,
            )),
            _ => return Err(Error::InvalidEncoding),
        };
        Ok(Self {
            encoded: bytes.into(),
            inner,
        })
    }

    /// The encoded ciphertext: tag byte, then the FIPS 203 ciphertext.
    pub fn as_bytes(&self) -> &[u8] {
        &self.encoded
    }

    /// The parameter set of this ciphertext.
    pub fn algorithm(&self) -> KemAlgorithm {
        match self.inner {
            #[cfg(feature = "ml-kem-768")]
            CiphertextInner::MlKem768(_) => KemAlgorithm::MlKem768,
            CiphertextInner::MlKem1024(_) => KemAlgorithm::MlKem1024,
        }
    }
}

impl PartialEq for KemCiphertext {
    fn eq(&self, other: &Self) -> bool {
        self.encoded == other.encoded
    }
}

impl Eq for KemCiphertext {}

impl fmt::Debug for KemCiphertext {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("KemCiphertext")
            .field("algorithm", &self.algorithm())
            .finish_non_exhaustive()
    }
}

/// A 32-byte secret shared through ML-KEM.
///
/// Wiped on drop. [`ct_eq`](Self::ct_eq) compares in constant time. There is
/// no `PartialEq`, so `==` cannot creep in by accident. `Debug` prints no
/// bytes.
pub struct SharedSecret([u8; SHARED_SECRET_LEN]);

impl SharedSecret {
    /// The secret bytes.
    pub fn as_bytes(&self) -> &[u8; SHARED_SECRET_LEN] {
        &self.0
    }

    /// Compares two secrets in constant time.
    pub fn ct_eq(&self, other: &Self) -> bool {
        self.0.ct_eq(&other.0).into()
    }
}

impl Drop for SharedSecret {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

impl fmt::Debug for SharedSecret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("SharedSecret(..)")
    }
}

/// Test hooks for the NIST known-answer tests. Not compiled into the crate.
#[cfg(test)]
pub(crate) mod testing {
    use super::*;

    /// `ML-KEM.Encaps` with the randomness `m` from a test vector.
    pub(crate) fn encapsulate_with_randomness(
        key: &EncapsulationKey,
        randomness: &[u8; ENCAPSULATION_RANDOMNESS_LEN],
    ) -> (KemCiphertext, SharedSecret) {
        key.encapsulate_with_randomness(randomness)
    }

    /// `ML-KEM.Decaps` with an expanded decapsulation key from a test
    /// vector. The public API only builds keys from seeds.
    pub(crate) fn decapsulate_expanded(
        expanded: &[u8],
        ciphertext: &KemCiphertext,
    ) -> Option<SharedSecret> {
        let secret = match &ciphertext.inner {
            #[cfg(feature = "ml-kem-768")]
            CiphertextInner::MlKem768(ct) => {
                let sk = mlkem768::MlKem768PrivateKey::try_from(expanded).ok()?;
                mlkem768::decapsulate(&sk, ct)
            }
            CiphertextInner::MlKem1024(ct) => {
                let sk = mlkem1024::MlKem1024PrivateKey::try_from(expanded).ok()?;
                mlkem1024::decapsulate(&sk, ct)
            }
        };
        Some(SharedSecret(secret))
    }
}
