//! The post-quantum guard of messaging section 5.4.

use openmls::prelude::{Ciphersuite, CredentialType, LeafNode, MlsGroup, SignatureScheme};
use openmls_traits::types::{AeadType, HashType, HpkeAeadType, HpkeKdfType, HpkeKemType};
use ws_crypto::SignatureAlgorithm;

use crate::{CERTIFICATE_EXTENSION_TYPE, CIPHERSUITE, Error, leaves};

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
/// It checks six things, in this order:
///
/// - The group cipher suite is [`CIPHERSUITE`].
/// - The group context has no external senders. An external sender brings
///   its own signature key and credential into the group. OpenMLS verifies
///   external proposals with the group suite but leaves the credential to
///   the caller, and Whitespace does not use external senders.
/// - Every member's signature key is an ML-DSA-87 public key.
/// - Every member's credential is a basic credential. Other credential
///   types, such as X.509, could carry a classical certificate chain.
/// - Every member advertises only post-quantum cipher suites, apart from
///   GREASE values, which carry no algorithm.
/// - Every member's capabilities list extension type `0xF001` (messaging
///   section 5.4).
///
/// It does not check:
///
/// - Leaf encryption keys. The group suite fixes their algorithm to
///   ML-KEM-1024, and [`verify_leaf`](crate::verify_leaf) checks that they
///   are such keys.
/// - Other group context extensions. Unknown extensions are opaque bytes
///   that OpenMLS ignores. The required capabilities extension names types,
///   not keys.
/// - Proposals that are not yet committed.
///   [`verify_staged_commit_leaves`](crate::verify_staged_commit_leaves)
///   checks them with the commit that holds them.
/// - Pre-shared keys. They are symmetric secrets that the application puts
///   in the provider's storage, outside the group state.
///
/// # Errors
///
/// [`Error::NotPostQuantum`] naming the first problem found in the suite or
/// a member, and [`Error::ExternalSenders`] if the group has external
/// senders.
pub fn ensure_post_quantum(group: &MlsGroup) -> Result<(), Error> {
    let ciphersuite = group.ciphersuite();
    if ciphersuite != CIPHERSUITE {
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
    leaves(group).try_for_each(|(index, leaf)| ensure_leaf_post_quantum(leaf, index))
}

/// The checks of [`ensure_post_quantum`] on one member's leaf.
pub(crate) fn ensure_leaf_post_quantum(leaf: &LeafNode, index: u32) -> Result<(), Error> {
    // Every byte string of this length is an ML-DSA-87 key, and no other
    // parameter set has it.
    let tagged_len = leaf.signature_key().as_slice().len().saturating_add(1);
    if tagged_len != SignatureAlgorithm::MlDsa87.verifying_key_len() {
        return Err(Error::NotPostQuantum(format!(
            "signature key of leaf {index} is not ML-DSA-87"
        )));
    }
    if leaf.credential().credential_type() != CredentialType::Basic {
        return Err(Error::NotPostQuantum(format!(
            "credential of leaf {index} is not a basic credential"
        )));
    }
    for advertised in leaf.capabilities().ciphersuites() {
        let value = advertised.value();
        if openmls_traits::grease::is_grease_value(value) {
            continue;
        }
        if !Ciphersuite::try_from(value).is_ok_and(is_post_quantum) {
            return Err(Error::NotPostQuantum(format!(
                "leaf {index} advertises cipher suite {value:#06x}"
            )));
        }
    }
    if !leaf
        .capabilities()
        .extensions()
        .contains(&CERTIFICATE_EXTENSION_TYPE)
    {
        return Err(Error::NotPostQuantum(format!(
            "leaf {index} does not list extension 0xF001 in capabilities"
        )));
    }
    Ok(())
}
