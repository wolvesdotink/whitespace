//! Spike: MLS (RFC 9420) with the pure post-quantum cipher suite.
//!
//! This crate answers one question with running code: can OpenMLS run
//! `MLS_256_MLKEM1024_AES256GCM_SHA384_MLDSA87` (code point `0x0022` in
//! draft-ietf-mls-pq-ciphersuites-08) today, on every target our apps build
//! for? The tests in `tests/` run a small group end to end. The findings and
//! the recommendation are in `docs/decisions/0002-mls.md`.
//!
//! It is a spike, not the messaging module. It has no storage beyond the
//! in-memory store OpenMLS ships, no delivery service and no bindings.
//!
//! # What it offers
//!
//! - [`CIPHERSUITE`]: the one cipher suite we allow, and [`capabilities`],
//!   the leaf capabilities that advertise only that suite.
//! - [`DeviceSigner`]: an OpenMLS signer backed by a `ws-crypto` ML-DSA-87
//!   [`SigningKey`]. OpenMLS never sees the secret key.
//! - [`ensure_post_quantum`]: checks that a group, and every member in it,
//!   uses only post-quantum and symmetric algorithms, and that the group
//!   has no external senders.
//!
//! # Algorithms
//!
//! OpenMLS does the protocol. The libcrux provider
//! (`openmls_libcrux_crypto`) does HPKE with ML-KEM-1024, HKDF-SHA384,
//! AES-256-GCM, SHA-384 and ML-DSA-87 verification. `ws-crypto` signs.
//! This crate contains no algorithm code of its own.

use openmls::prelude::{
    BasicCredential, Capabilities, Ciphersuite, CredentialType, CredentialWithKey, MlsGroup,
    SignaturePublicKey, SignatureScheme,
};
use openmls_traits::{
    signatures::{Signer, SignerError},
    types::{AeadType, HashType, HpkeAeadType, HpkeKdfType, HpkeKemType},
};
use ws_crypto::{SignatureAlgorithm, SigningContext, SigningKey, VerifyingKey};

/// The cipher suite of every Whitespace group.
///
/// ML-KEM-1024 for HPKE, HKDF-SHA384, AES-256-GCM, SHA-384 and ML-DSA-87.
/// Code point `0x0022`, from draft-ietf-mls-pq-ciphersuites-08. The code
/// point is not final until the draft becomes an RFC.
pub const CIPHERSUITE: Ciphersuite = Ciphersuite::MLS_256_MLKEM1024_AES256GCM_SHA384_MLDSA87;

/// The FIPS 204 context for MLS signatures.
///
/// The draft fixes it to the empty string. MLS separates its own signatures
/// with the label inside `SignContent` (RFC 9420, section 5.1.2). The empty
/// context also keeps MLS signatures apart from other `ws-crypto`
/// signatures, as long as every other purpose uses a non-empty context.
/// `SigningContext::new` refuses the empty context, so only
/// `SigningContext::mls()` gives it. See `docs/decisions/0002-mls.md`.
pub const MLS_SIGNING_CONTEXT: SigningContext = SigningContext::mls();

/// The OpenMLS provider: libcrux for the algorithms, memory for storage.
pub type Provider = openmls_libcrux_crypto::Provider;

/// Creates a provider with an empty in-memory store.
///
/// # Errors
///
/// [`Error::Provider`] if the provider cannot seed its random generator.
pub fn provider() -> Result<Provider, Error> {
    Provider::new().map_err(|_| Error::Provider)
}

/// What can go wrong in this crate.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum Error {
    /// The signing key is not ML-DSA-87, the scheme [`CIPHERSUITE`] needs.
    #[error("the signing key must be ML-DSA-87")]
    WrongSignatureAlgorithm,

    /// The group or a member uses an algorithm that is not post-quantum.
    #[error("not post-quantum: {0}")]
    NotPostQuantum(String),

    /// The group context lists external senders. Their keys and credentials
    /// are not checked, so the group is refused.
    #[error("the group has external senders")]
    ExternalSenders,

    /// The OpenMLS provider could not start.
    #[error("the OpenMLS provider could not start")]
    Provider,
}

/// The leaf capabilities every Whitespace client advertises.
///
/// They list [`CIPHERSUITE`] and nothing else, and basic credentials only.
/// Without this, OpenMLS would advertise whatever it derives from the leaf,
/// and a later version could widen that list.
pub fn capabilities() -> Capabilities {
    Capabilities::new(
        None,
        Some(&[CIPHERSUITE]),
        None,
        None,
        Some(&[CredentialType::Basic]),
    )
}

/// An OpenMLS [`Signer`] backed by a `ws-crypto` ML-DSA-87 signing key.
///
/// It signs with [`MLS_SIGNING_CONTEXT`], as the draft requires. MLS wants
/// the bare FIPS 204 encodings, so the signer strips the one-byte
/// `ws-crypto` tag from the public key and from each signature.
pub struct DeviceSigner {
    key: SigningKey,
}

impl DeviceSigner {
    /// Wraps an ML-DSA-87 signing key.
    ///
    /// # Errors
    ///
    /// [`Error::WrongSignatureAlgorithm`] for any other parameter set.
    pub fn new(key: SigningKey) -> Result<Self, Error> {
        if key.algorithm() != SignatureAlgorithm::MlDsa87 {
            return Err(Error::WrongSignatureAlgorithm);
        }
        Ok(Self { key })
    }

    /// The public key in the form MLS carries it: the FIPS 204 encoding,
    /// without the `ws-crypto` tag.
    pub fn public_key(&self) -> SignaturePublicKey {
        SignaturePublicKey::from(untagged(self.key.verifying_key().as_bytes()).to_vec())
    }

    /// A basic credential for `identity`, bound to this signer's key.
    ///
    /// The credential carries only the identity. The signature key next to
    /// it is what members verify.
    pub fn credential(&self, identity: impl Into<Vec<u8>>) -> CredentialWithKey {
        CredentialWithKey {
            credential: BasicCredential::new(identity.into()).into(),
            signature_key: self.public_key(),
        }
    }

    /// The `ws-crypto` verifying key of this signer.
    pub fn verifying_key(&self) -> &VerifyingKey {
        self.key.verifying_key()
    }
}

impl Signer for DeviceSigner {
    fn sign(&self, payload: &[u8]) -> Result<Vec<u8>, SignerError> {
        let signature = self
            .key
            .sign(&MLS_SIGNING_CONTEXT, payload)
            .map_err(|_| SignerError::SigningError)?;
        Ok(untagged(signature.as_bytes()).to_vec())
    }

    fn signature_scheme(&self) -> SignatureScheme {
        SignatureScheme::MLDSA87
    }
}

/// Drops the leading `ws-crypto` tag byte.
fn untagged(encoded: &[u8]) -> &[u8] {
    encoded.get(1..).unwrap_or_default()
}

/// Whether every algorithm of `ciphersuite` is post-quantum or symmetric.
///
/// The KEM must be pure ML-KEM and the signature ML-DSA. A hybrid KEM such
/// as X-Wing fails, because its security rests partly on a classical
/// algorithm and our rule allows none.
pub fn is_post_quantum(ciphersuite: Ciphersuite) -> bool {
    let kem = matches!(
        ciphersuite.hpke_kem_algorithm(),
        HpkeKemType::MlKem768 | HpkeKemType::MlKem1024
    );
    let signature = matches!(
        ciphersuite.signature_algorithm(),
        SignatureScheme::MLDSA44 | SignatureScheme::MLDSA65 | SignatureScheme::MLDSA87
    );
    let kdf = matches!(
        ciphersuite.hpke_kdf_algorithm(),
        HpkeKdfType::HkdfSha256 | HpkeKdfType::HkdfSha384 | HpkeKdfType::HkdfSha512
    );
    let aead = matches!(
        ciphersuite.hpke_aead_algorithm(),
        HpkeAeadType::AesGcm256 | HpkeAeadType::ChaCha20Poly1305
    ) && matches!(
        ciphersuite.aead_algorithm(),
        AeadType::Aes256Gcm | AeadType::ChaCha20Poly1305
    );
    let hash = matches!(
        ciphersuite.hash_algorithm(),
        HashType::Sha2_384 | HashType::Sha2_512
    );
    kem && signature && kdf && aead && hash
}

/// Checks that `group` uses only post-quantum and symmetric algorithms.
///
/// It checks five things, in this order:
///
/// - The group cipher suite is [`CIPHERSUITE`] and passes
///   [`is_post_quantum`].
/// - The group context has no external senders. An external sender brings
///   its own signature key and credential into the group. OpenMLS verifies
///   external proposals with the group suite but leaves the credential to
///   the caller, and Whitespace does not use external senders.
/// - Every member's signature key is an ML-DSA-87 public key.
/// - Every member's credential is a basic credential. Other credential
///   types, such as X.509, could carry a classical certificate chain.
/// - Every member advertises only post-quantum cipher suites, apart from
///   GREASE values, which carry no algorithm.
///
/// It does not check:
///
/// - Leaf encryption keys and key package init keys. The group suite fixes
///   their algorithm to ML-KEM-1024, and the check does not parse them.
/// - Other group context extensions. Unknown extensions are opaque bytes
///   that OpenMLS ignores. The required capabilities extension names types,
///   not keys.
/// - Proposals that are not yet committed, such as a ReInit proposal that
///   names another suite, or a group context extensions proposal that adds
///   external senders. Call the check again after every merged commit.
/// - Pre-shared keys. They are symmetric secrets that the application puts
///   in the provider's storage, outside the group state.
///
/// A member that joins through an external commit becomes an ordinary leaf,
/// so the member checks cover it once the commit is merged.
///
/// # Errors
///
/// [`Error::NotPostQuantum`] naming the first problem found in the suite or
/// a member, and [`Error::ExternalSenders`] if the group has external
/// senders.
pub fn ensure_post_quantum(group: &MlsGroup) -> Result<(), Error> {
    let ciphersuite = group.ciphersuite();
    if ciphersuite != CIPHERSUITE || !is_post_quantum(ciphersuite) {
        return Err(Error::NotPostQuantum(format!(
            "group cipher suite {ciphersuite}"
        )));
    }
    if group
        .extensions()
        .external_senders()
        .is_some_and(|senders| !senders.is_empty())
    {
        return Err(Error::ExternalSenders);
    }
    for member in group.members() {
        let index = member.index.u32();
        let mut tagged = Vec::with_capacity(1 + member.signature_key.len());
        tagged.push(ML_DSA_87_VERIFYING_KEY_TAG);
        tagged.extend_from_slice(&member.signature_key);
        let key = VerifyingKey::from_bytes(&tagged).map_err(|_| {
            Error::NotPostQuantum(format!("signature key of leaf {index} is not ML-DSA-87"))
        })?;
        if key.algorithm() != SignatureAlgorithm::MlDsa87 {
            return Err(Error::NotPostQuantum(format!(
                "signature key of leaf {index} is not ML-DSA-87"
            )));
        }
        if member.credential.credential_type() != CredentialType::Basic {
            return Err(Error::NotPostQuantum(format!(
                "credential of leaf {index} is not a basic credential"
            )));
        }
        let leaf = group
            .public_group()
            .leaf(member.index)
            .ok_or_else(|| Error::NotPostQuantum(format!("leaf {index} is missing")))?;
        for advertised in leaf.capabilities().ciphersuites() {
            let value = advertised.value();
            if openmls_traits::grease::is_grease_value(value) {
                continue;
            }
            match Ciphersuite::try_from(value) {
                Ok(suite) if is_post_quantum(suite) => {}
                _ => {
                    return Err(Error::NotPostQuantum(format!(
                        "leaf {index} advertises cipher suite {value:#06x}"
                    )));
                }
            }
        }
    }
    Ok(())
}

/// The `ws-crypto` tag of an encoded ML-DSA-87 verifying key.
const ML_DSA_87_VERIFYING_KEY_TAG: u8 = 0x41;
