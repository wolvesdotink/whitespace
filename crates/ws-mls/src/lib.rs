//! MLS (RFC 9420) with the pure post-quantum cipher suite.
//!
//! This crate runs OpenMLS with
//! `MLS_256_MLKEM1024_AES256GCM_SHA384_MLDSA87` (code point `0x0022` in
//! draft-ietf-mls-pq-ciphersuites-08) and ties MLS credentials to the
//! identity protocol through the MLS key certificate (messaging section
//! 5.2). It has no storage beyond the in-memory store OpenMLS ships, no
//! delivery service and no bindings.
//!
//! # What it offers
//!
//! - [`CIPHERSUITE`]: the one cipher suite we allow, and [`capabilities`],
//!   the leaf capabilities that advertise only that suite and the MLS key
//!   certificate extension.
//! - [`DeviceSigner`]: an OpenMLS signer backed by a `ws-crypto` ML-DSA-87
//!   [`SigningKey`]. OpenMLS never sees the secret key.
//! - [`new_mls_identity`]: generates an MLS signing key, certifies it with
//!   a device key, and returns the signer, the credential, and the leaf
//!   extension that carries the certificate.
//! - [`verify_leaf`]: the seven checks of messaging section 5.3 on one
//!   leaf of the ratchet tree.
//! - [`verify_all_leaves`]: runs [`verify_leaf`] on every leaf in a group.
//! - [`verify_staged_commit_leaves`]: runs the same checks on every leaf a
//!   staged commit brings in, before the merge: added leaves, updated
//!   leaves and the leaf in the committer's update path.
//! - [`ensure_post_quantum`]: checks that a group, and every member in it,
//!   uses only post-quantum and symmetric algorithms, that the group has
//!   no external senders, and that every member's capabilities list the
//!   certificate extension.
//!
//! # What a client must call and in which order
//!
//! After processing a message with `MlsGroup::process_message`:
//!
//! 1. If the result is a `StagedCommitMessage`, call
//!    [`verify_staged_commit_leaves`] on the staged commit. If it fails,
//!    do not merge the commit: the sender or an added member has a bad
//!    credential. The group stays at the previous epoch.
//! 2. Merge the staged commit with `MlsGroup::merge_staged_commit`.
//! 3. Call [`ensure_post_quantum`] on the merged group.
//!
//! After joining through a welcome:
//!
//! 1. Call [`verify_all_leaves`] on the group.
//! 2. Call [`ensure_post_quantum`] on the group.
//!
//! Nothing in OpenMLS forces a client to call these. A client that skips
//! them accepts leaves whose certificates may be invalid.
//!
//! # Algorithms
//!
//! OpenMLS does the protocol. The libcrux provider
//! (`openmls_libcrux_crypto`) does HPKE with ML-KEM-1024, HKDF-SHA384,
//! AES-256-GCM, SHA-384 and ML-DSA-87 verification. `ws-crypto` signs.
//! This crate contains no algorithm code of its own.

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

use openmls::prelude::{
    BasicCredential, Capabilities, Ciphersuite, CredentialType, CredentialWithKey, ExtensionType,
    LeafNode, MlsGroup, Sender, SignaturePublicKey, SignatureScheme, StagedCommit,
    UnknownExtension,
};
use openmls_traits::{
    signatures::{Signer, SignerError},
    types::{AeadType, HashType, HpkeAeadType, HpkeKdfType, HpkeKemType},
};
use ws_crypto::{SignatureAlgorithm, SigningContext, SigningKey, VerifyingKey};
use ws_protocol::identity::{MlsKeyCertificate, SignedMlsKeyCertificate};
use ws_protocol::post::KeyStatus;
use ws_protocol::{AccountId, Signed, UnixTime};

/// The cipher suite of every Whitespace group.
///
/// ML-KEM-1024 for HPKE, HKDF-SHA384, AES-256-GCM, SHA-384 and ML-DSA-87.
/// Code point `0x0022`, from draft-ietf-mls-pq-ciphersuites-08. The code
/// point is not final until the draft becomes an RFC.
pub const CIPHERSUITE: Ciphersuite = Ciphersuite::MLS_256_MLKEM1024_AES256GCM_SHA384_MLDSA87;

/// The MLS key certificate leaf extension type (`0xF001`).
///
/// This is a private-use code point of the MLS extension type registry.
/// Every leaf carries the MLS key certificate in an extension of this
/// type, and every member's capabilities must list it (messaging section
/// 5.4). The certificate bytes are the signed envelope of the MLS key
/// certificate (messaging section 5.2), as `ws-protocol` serializes it.
pub const CERTIFICATE_EXTENSION_TYPE: ExtensionType = ExtensionType::Unknown(0xF001);

/// The `u16` value of [`CERTIFICATE_EXTENSION_TYPE`], for OpenMLS calls
/// that take the raw code point.
const CERTIFICATE_EXTENSION_TYPE_ID: u16 = 0xF001;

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

    /// The credential is not a basic credential.
    #[error("leaf {0}: credential is not basic")]
    NotBasicCredential(u32),

    /// The credential identity is not 16 bytes.
    #[error("leaf {0}: identity is not 16 bytes")]
    BadIdentityLength(u32),

    /// The leaf does not carry the MLS key certificate extension.
    #[error("leaf {0}: missing certificate extension 0xF001")]
    MissingCertificateExtension(u32),

    /// The MLS key in the certificate differs from the leaf signature key.
    #[error("leaf {0}: certificate MLS key differs from leaf key")]
    CertificateKeyMismatch(u32),

    /// The certificate failed to parse or verify (wraps the protocol error).
    #[error("leaf {0}: {1}")]
    CertificateInvalid(u32, ws_protocol::Error),
}

/// The leaf capabilities every Whitespace client advertises.
///
/// They list [`CIPHERSUITE`], extension type `0xF001` (the MLS key
/// certificate), and basic credentials only.
pub fn capabilities() -> Capabilities {
    Capabilities::new(
        None,
        Some(&[CIPHERSUITE]),
        Some(&[CERTIFICATE_EXTENSION_TYPE]),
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
    match encoded.split_first() {
        Some((_, rest)) => rest,
        None => &[],
    }
}

/// A device's MLS identity: the signer, the credential, and the leaf
/// extension that carries the MLS key certificate.
pub struct MlsIdentity {
    /// The MLS signer, backed by a fresh ML-DSA-87 key.
    pub signer: DeviceSigner,
    /// A basic credential whose identity is the 16-byte account id.
    pub credential: CredentialWithKey,
    /// The leaf extension `0xF001` that carries the signed MLS key
    /// certificate.
    pub leaf_extensions: openmls::prelude::Extensions<LeafNode>,
}

/// Generates a device's MLS identity.
///
/// 1. Generates a fresh ML-DSA-87 MLS signing key.
/// 2. Has `device_key` certify it as an MLS key for `account` at time
///    `now`.
/// 3. Returns the signer, the basic credential with the account id as
///    identity, and the leaf extension with the signed certificate.
///
/// # Errors
///
/// [`Error::CertificateInvalid`] with the protocol's error if the
/// certificate cannot be made or signed, for example
/// `UnsupportedAlgorithm` when `device_key` is not ML-DSA-65.
pub fn new_mls_identity(
    device_key: &SigningKey,
    account: AccountId,
    now: UnixTime,
) -> Result<MlsIdentity, Error> {
    let mls_key = SigningKey::generate(SignatureAlgorithm::MlDsa87).map_err(|_| Error::Provider)?;
    let signer = DeviceSigner::new(mls_key)?;

    let certificate = MlsKeyCertificate::new(account, signer.verifying_key().as_bytes(), now)
        .map_err(|e| Error::CertificateInvalid(0, e))?;

    let signed = certificate
        .sign(device_key)
        .map_err(|e| Error::CertificateInvalid(0, e))?;

    let cert_bytes = signed.as_bytes().to_vec();
    let leaf_extensions =
        openmls::prelude::Extensions::single(openmls::prelude::Extension::Unknown(
            CERTIFICATE_EXTENSION_TYPE_ID,
            UnknownExtension(cert_bytes),
        ))
        .map_err(|_| Error::Provider)?;

    let credential = signer.credential(account.as_bytes().to_vec());

    Ok(MlsIdentity {
        signer,
        credential,
        leaf_extensions,
    })
}

/// The standing of a device key, as the directory answered.
pub struct DeviceKeyAnswer<'a> {
    /// The device key.
    pub key: &'a VerifyingKey,
    /// The account the key acts for.
    pub account: AccountId,
    /// Whether the key is revoked.
    pub status: KeyStatus,
}

/// Checks one leaf against the seven steps of messaging section 5.3.
///
/// The checks, in the order this function runs them:
///
/// 1. The credential is basic.
/// 2. The identity is 16 bytes: the account the leaf claims.
/// 3. The leaf carries extension `0xF001`, and it parses as a signed
///    certificate.
/// 6. The signer is a device key of the claimed account: the directory's
///    account for the signer is that account, and the key is not revoked.
/// 7. The certificate verifies under the signer's key (messaging section
///    5.2).
/// 4. The certificate names the claimed account.
/// 5. The certificate's MLS key is the leaf's signature key.
///
/// Steps 4, 7 and the revocation half of step 6 are inside
/// `messaging_key::verify`.
///
/// `lookup` is the directory: for the key id that signed the certificate
/// it answers the device key, the account that key acts for and whether
/// it is revoked, or `None` for a key id it does not know. The account in
/// the answer must come from the directory, never from the leaf: it is
/// what stops a device of one account from certifying a key under
/// another account's name. `now` is the verifier's current time. This
/// crate reads no directory and no clock.
///
/// # Errors
///
/// One of the leaf-check errors, with the leaf index.
pub fn verify_leaf<'a>(
    leaf: &LeafNode,
    leaf_index: u32,
    lookup: &dyn Fn(&ws_protocol::KeyId) -> Option<DeviceKeyAnswer<'a>>,
    now: UnixTime,
) -> Result<(), Error> {
    let claim = LeafClaim::read(leaf, leaf_index)?;
    let answer = lookup(&claim.certificate.signer_key_id()).ok_or(Error::CertificateInvalid(
        leaf_index,
        ws_protocol::Error::WrongSigner,
    ))?;
    claim.check(leaf, leaf_index, &answer, now)
}

/// What a leaf claims before the directory is asked: the account in its
/// credential and the certificate in its extension (steps 1 to 3).
struct LeafClaim {
    account: AccountId,
    certificate: SignedMlsKeyCertificate,
}

impl LeafClaim {
    fn read(leaf: &LeafNode, leaf_index: u32) -> Result<Self, Error> {
        // Step 1: basic credential.
        if leaf.credential().credential_type() != CredentialType::Basic {
            return Err(Error::NotBasicCredential(leaf_index));
        }

        // Step 2: the identity is the 16 bytes of an account id.
        let identity = <[u8; 16]>::try_from(leaf.credential().serialized_content())
            .map_err(|_| Error::BadIdentityLength(leaf_index))?;

        // Step 3: the leaf carries extension 0xF001.
        let extension = leaf
            .extensions()
            .unknown(CERTIFICATE_EXTENSION_TYPE_ID)
            .ok_or(Error::MissingCertificateExtension(leaf_index))?;
        let certificate = Signed::from_bytes(&extension.0)
            .map_err(|e| Error::CertificateInvalid(leaf_index, e))?;

        Ok(Self {
            account: AccountId::from_bytes(identity),
            certificate,
        })
    }

    /// Steps 4 to 7, with the directory's answer for the certificate's
    /// signer.
    fn check(
        &self,
        leaf: &LeafNode,
        leaf_index: u32,
        signer: &DeviceKeyAnswer<'_>,
        now: UnixTime,
    ) -> Result<(), Error> {
        // Step 6: the signer is a device of the account the credential
        // names. Without this a device of one account could certify a key
        // under another account's name.
        if signer.account != self.account {
            return Err(Error::CertificateInvalid(
                leaf_index,
                ws_protocol::Error::WrongSigner,
            ));
        }

        // Steps 7, 4 and the rest of 6: the signature, the account the
        // certificate names, its time and the device key's standing.
        let verified = self
            .certificate
            .verify(signer.key, &self.account, signer.status, now)
            .map_err(|e| Error::CertificateInvalid(leaf_index, e))?;

        // Step 5: the certified MLS key is the key this leaf signs with.
        let certified = untagged(verified.contents().mls_key().as_bytes());
        if certified != leaf.signature_key().as_slice() {
            return Err(Error::CertificateKeyMismatch(leaf_index));
        }
        Ok(())
    }
}

/// Checks every leaf in a group (messaging section 5.3).
///
/// Call this after joining through a welcome, once the ratchet tree is
/// available. `lookup` resolves each certificate's signer key id to the
/// device key and its standing; return `None` for an unknown key id.
///
/// # Errors
///
/// The first leaf that fails, with its leaf index.
pub fn verify_all_leaves<'a>(
    group: &MlsGroup,
    lookup: &dyn Fn(&ws_protocol::KeyId) -> Option<DeviceKeyAnswer<'a>>,
    now: UnixTime,
) -> Result<(), Error> {
    for member in group.members() {
        let leaf = group
            .public_group()
            .leaf(member.index)
            .ok_or(Error::NotBasicCredential(member.index.u32()))?;
        verify_leaf(leaf, member.index.u32(), lookup, now)?;
    }
    Ok(())
}

/// Checks every leaf a staged commit brings into the group, before the
/// merge (messaging section 5.3): the leaves of its Add proposals, of its
/// Update proposals, and the leaf in the committer's own update path,
/// which is also how an external commit enters.
///
/// Call this after `MlsGroup::process_message` returns a staged commit
/// and before `merge_staged_commit`. If this fails, do not merge: the
/// group stays at the previous epoch.
///
/// # Errors
///
/// The first bad leaf. The index is the sender's leaf for an Update
/// proposal and 0 for an added leaf and for the path's leaf, whose place
/// in the tree the staged commit does not give.
pub fn verify_staged_commit_leaves<'a>(
    commit: &StagedCommit,
    lookup: &dyn Fn(&ws_protocol::KeyId) -> Option<DeviceKeyAnswer<'a>>,
    now: UnixTime,
) -> Result<(), Error> {
    for add in commit.add_proposals() {
        let leaf = add.add_proposal().key_package().leaf_node();
        verify_leaf(leaf, 0, lookup, now)?;
    }
    for update in commit.update_proposals() {
        let index = match update.sender() {
            Sender::Member(index) => index.u32(),
            _ => 0,
        };
        verify_leaf(update.update_proposal().leaf_node(), index, lookup, now)?;
    }
    if let Some(leaf) = commit.update_path_leaf_node() {
        verify_leaf(leaf, 0, lookup, now)?;
    }
    Ok(())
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
/// It checks six things, in this order:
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
/// - Every member's capabilities list extension type `0xF001` (messaging
///   section 5.4).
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
        let mut tagged = Vec::with_capacity(member.signature_key.len().saturating_add(1));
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
        if !leaf
            .capabilities()
            .extensions()
            .contains(&CERTIFICATE_EXTENSION_TYPE)
        {
            return Err(Error::NotPostQuantum(format!(
                "leaf {index} does not list extension 0xF001 in capabilities"
            )));
        }
    }
    Ok(())
}

/// Verifies a serialized key package for publication on the hub.
///
/// Runs the seven checks of messaging section 6.1:
///
/// 1. The key package is well-formed MLS for the suite.
/// 2. The credential is a basic credential with the publishing account's id.
/// 3. The capabilities are exactly those of [`capabilities`].
/// 4. The MLS signing key matches the certificate's MLS key.
/// 5. The certificate's signer is the device that signed the request.
/// 6. The certificate verifies with the device key the directory lists.
/// 7. The device key is not revoked.
///
/// Checks 2, 4, 5, 6 and 7 are inside [`verify_leaf`]. Checks 1 and 3
/// are here.
///
/// # Errors
///
/// [`KeyPackageCheckError`] naming the first check that fails.
pub fn verify_key_package<'a>(
    provider: &Provider,
    bytes: &[u8],
    account: AccountId,
    lookup: &dyn Fn(&ws_protocol::KeyId) -> Option<DeviceKeyAnswer<'a>>,
    now: UnixTime,
) -> Result<(), KeyPackageCheckError> {
    use openmls::prelude::tls_codec::Deserialize as _;
    use openmls_traits::OpenMlsProvider as _;
    // Check 1: well-formed MLS for the suite.
    let key_package_in = openmls::prelude::KeyPackageIn::tls_deserialize_exact(bytes)
        .map_err(|_| KeyPackageCheckError::Malformed)?;
    let key_package = key_package_in
        .validate(provider.crypto(), openmls::prelude::ProtocolVersion::Mls10)
        .map_err(|_| KeyPackageCheckError::Malformed)?;
    if key_package.ciphersuite() != CIPHERSUITE {
        return Err(KeyPackageCheckError::WrongSuite);
    }
    // Check 3: capabilities match.
    let leaf = key_package.leaf_node();
    let caps = leaf.capabilities();
    let expected = capabilities();
    if !caps_match(caps, &expected) {
        return Err(KeyPackageCheckError::WrongCapabilities);
    }
    // Checks 2, 4, 5, 6, 7: credential and certificate through verify_leaf.
    // The leaf index 0 is a placeholder; key packages have no index.
    verify_leaf(leaf, 0, lookup, now).map_err(KeyPackageCheckError::Leaf)?;
    // Verify the credential names the account.
    let identity = leaf.credential().serialized_content();
    if <[u8; 16]>::try_from(identity)
        .map(AccountId::from_bytes)
        .ok()
        != Some(account)
    {
        return Err(KeyPackageCheckError::Leaf(Error::CertificateInvalid(
            0,
            ws_protocol::Error::WrongAccount,
        )));
    }
    Ok(())
}

/// What can go wrong verifying a key package for publication.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum KeyPackageCheckError {
    /// The bytes do not parse as a valid MLS key package for the suite.
    #[error("the key package is malformed")]
    Malformed,
    /// The key package is not for [`CIPHERSUITE`].
    #[error("the key package is for the wrong suite")]
    WrongSuite,
    /// The capabilities do not match [`capabilities`].
    #[error("the key package has wrong capabilities")]
    WrongCapabilities,
    /// A leaf check failed.
    #[error("{0}")]
    Leaf(Error),
}

/// Whether `caps` matches what [`capabilities`] returns: only
/// [`CIPHERSUITE`], extension [`CERTIFICATE_EXTENSION_TYPE`], and basic
/// credentials.
fn caps_match(caps: &Capabilities, expected: &Capabilities) -> bool {
    let suites_ok = {
        let mut ok = true;
        for suite in caps.ciphersuites() {
            let value = suite.value();
            if openmls_traits::grease::is_grease_value(value) {
                continue;
            }
            if value != u16::from(CIPHERSUITE) {
                ok = false;
                break;
            }
        }
        ok && caps
            .ciphersuites()
            .iter()
            .any(|s| s.value() == u16::from(CIPHERSUITE))
    };
    let extensions_ok = caps.extensions().contains(&CERTIFICATE_EXTENSION_TYPE)
        && expected.extensions().contains(&CERTIFICATE_EXTENSION_TYPE);
    let credentials_ok = caps
        .credentials()
        .iter()
        .all(|c| *c == CredentialType::Basic)
        && caps.credentials().contains(&CredentialType::Basic);
    suites_ok && extensions_ok && credentials_ok
}

/// The `ws-crypto` tag of an encoded ML-DSA-87 verifying key.
const ML_DSA_87_VERIFYING_KEY_TAG: u8 = 0x41;
