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
//! - [`verify_staged_commit_leaves`]: checks a commit before the merge: its
//!   sender, the kinds of its proposals, and every leaf it brings in.
//! - [`ensure_post_quantum`]: checks that a group, and every member in it,
//!   uses only post-quantum and symmetric algorithms, that the group has
//!   no external senders, and that every member's capabilities list the
//!   certificate extension.
//!
//! # What a client must call and in which order
//!
//! Before merging a commit, also one this device made itself:
//!
//! 1. Call [`verify_staged_commit_leaves`]. The staged commit comes from
//!    `MlsGroup::process_message`, or from `MlsGroup::pending_commit` for an
//!    own commit. The key packages of an own Add come from the hub, and
//!    nobody else checks them before they are in the group. If the check
//!    fails, do not merge and do not send: the group stays at the previous
//!    epoch.
//! 2. Merge the commit.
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

use openmls::group::LeafNodeLifetimePolicy;
use openmls::prelude::{
    BasicCredential, Capabilities, Ciphersuite, CredentialType, CredentialWithKey, ExtensionType,
    LeafNode, MlsGroup, Proposal, Sender, SignaturePublicKey, SignatureScheme, StagedCommit,
    UnknownExtension,
    tls_codec::{Deserialize as _, Serialize as _, VLBytes},
};
use openmls_traits::{
    signatures::{Signer, SignerError},
    types::{AeadType, HashType, HpkeAeadType, HpkeKdfType, HpkeKemType},
};
use ws_crypto::{EncapsulationKey, SignatureAlgorithm, SigningContext, SigningKey, VerifyingKey};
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

    /// The leaf's encryption key is not a usable ML-KEM-1024 key.
    #[error("leaf {0}: the encryption key is not an ML-KEM-1024 key")]
    BadEncryptionKey(u32),

    /// The commit gives a member's leaf to another account.
    #[error("leaf {0}: the commit gives it to another account")]
    AccountChanged(u32),

    /// The commit, or a proposal in it, does not come from a member.
    #[error("the commit or one of its proposals does not come from a member")]
    NotAMember,

    /// The commit holds a proposal that is neither an Add nor a Remove.
    #[error("the commit holds a proposal that is neither an Add nor a Remove")]
    ForbiddenProposal,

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
/// It signs with the empty FIPS 204 context, as the draft requires, and is
/// the only code that may (messaging section 5.1). MLS wants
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
            .sign(&SigningContext::mls(), payload)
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
/// It also refuses an encryption key that is not a usable ML-KEM-1024 key.
/// OpenMLS takes any bytes there, and once such a leaf is in a group, no
/// other member can encrypt a commit to it, so nobody can change the group.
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

/// Whether `bytes` are a FIPS 203 ML-KEM-1024 encapsulation key, as MLS
/// carries it: without the `ws-crypto` tag.
fn is_ml_kem_1024_key(bytes: &[u8]) -> bool {
    EncapsulationKey::from_bytes(&[&[ML_KEM_1024_ENCAPSULATION_KEY_TAG], bytes].concat()).is_ok()
}

/// What a leaf claims before the directory is asked: the account in its
/// credential and the certificate in its extension (steps 1 to 3).
struct LeafClaim {
    account: AccountId,
    certificate: SignedMlsKeyCertificate,
}

impl LeafClaim {
    fn read(leaf: &LeafNode, leaf_index: u32) -> Result<Self, Error> {
        // OpenMLS shows the bytes of an encryption key only in its TLS form.
        let encryption_key = leaf
            .encryption_key()
            .tls_serialize_detached()
            .and_then(|bytes| VLBytes::tls_deserialize_exact(&bytes[..]))
            .map_err(|_| Error::BadEncryptionKey(leaf_index))?;
        if !is_ml_kem_1024_key(encryption_key.as_slice()) {
            return Err(Error::BadEncryptionKey(leaf_index));
        }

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

/// Checks a commit before the merge: who sent it, what it proposes and
/// every leaf it brings into the group.
///
/// - The committer and the sender of every proposal are members. An
///   external commit and the proposal of an external sender are refused.
/// - Every proposal is an Add or a Remove. Any other kind could change what
///   the group is, such as its external senders, for all members at once.
/// - Every added leaf and the leaf in the committer's update path pass
///   [`verify_leaf`] and the member checks of [`ensure_post_quantum`], so a
///   commit that passes cannot make that guard fail after the merge.
/// - The update path leaves the committer's leaf with the same account.
///   Otherwise a member could hand its place to an account that nobody
///   added.
///
/// `group` is the group before the merge. `committer` is
/// `ProcessedMessage::sender` for a commit that was received, and the own
/// leaf for a commit this device made, whose staged commit is
/// `MlsGroup::pending_commit`. If this fails, do not merge: the group stays
/// at the previous epoch.
///
/// # Errors
///
/// The first check that fails. The index is the committer's leaf for the
/// path's leaf and 0 for an added leaf, whose place in the tree the staged
/// commit does not give.
pub fn verify_staged_commit_leaves<'a>(
    group: &MlsGroup,
    committer: &Sender,
    commit: &StagedCommit,
    lookup: &dyn Fn(&ws_protocol::KeyId) -> Option<DeviceKeyAnswer<'a>>,
    now: UnixTime,
) -> Result<(), Error> {
    let Sender::Member(committer) = *committer else {
        return Err(Error::NotAMember);
    };
    let before = group
        .public_group()
        .leaf(committer)
        .ok_or(Error::NotAMember)?;
    for queued in commit.queued_proposals() {
        if !matches!(queued.sender(), Sender::Member(_)) {
            return Err(Error::NotAMember);
        }
        match queued.proposal() {
            Proposal::Add(add) => {
                let leaf = add.key_package().leaf_node();
                ensure_leaf_post_quantum(leaf, 0)?;
                verify_leaf(leaf, 0, lookup, now)?;
            }
            Proposal::Remove(_) => {}
            _ => return Err(Error::ForbiddenProposal),
        }
    }
    if let Some(leaf) = commit.update_path_leaf_node() {
        let index = committer.u32();
        if leaf.credential() != before.credential() {
            return Err(Error::AccountChanged(index));
        }
        ensure_leaf_post_quantum(leaf, index)?;
        verify_leaf(leaf, index, lookup, now)?;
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
/// - Leaf encryption keys. The group suite fixes their algorithm to
///   ML-KEM-1024, and [`verify_leaf`] checks that they are such keys.
/// - Other group context extensions. Unknown extensions are opaque bytes
///   that OpenMLS ignores. The required capabilities extension names types,
///   not keys.
/// - Proposals that are not yet committed. [`verify_staged_commit_leaves`]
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
        let leaf = group
            .public_group()
            .leaf(member.index)
            .ok_or_else(|| Error::NotPostQuantum(format!("leaf {index} is missing")))?;
        ensure_leaf_post_quantum(leaf, index)?;
    }
    Ok(())
}

/// The checks of [`ensure_post_quantum`] on one member's leaf.
fn ensure_leaf_post_quantum(leaf: &LeafNode, index: u32) -> Result<(), Error> {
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

/// Checks a serialized key package before the hub stores it (messaging
/// section 6.1). `device` is the directory's answer for the device that
/// publishes it, `now` the hub's time. Returns when the leaf's lifetime
/// ends.
///
/// The leaf's capabilities must equal those of [`capabilities`]. Decision:
/// equality, not a superset. Rejected: accepting more than the hub asks
/// for, which lets a package advertise the extensions and proposals the
/// rule keeps out of groups.
///
/// # Errors
///
/// [`KeyPackageCheckError`] naming the first check that fails.
pub fn verify_key_package(
    provider: &Provider,
    bytes: &[u8],
    device: &DeviceKeyAnswer<'_>,
    now: UnixTime,
) -> Result<UnixTime, KeyPackageCheckError> {
    use openmls::prelude::{KeyPackageIn, KeyPackageVerifyError as Refused, ProtocolVersion};
    use openmls_traits::OpenMlsProvider as _;

    let key_package = KeyPackageIn::tls_deserialize_exact(bytes)
        .map_err(|_| KeyPackageCheckError::Malformed)?
        .validate_with_lifetime_policy(
            provider.crypto(),
            ProtocolVersion::Mls10,
            LeafNodeLifetimePolicy::VerifyAt(now.as_secs()),
        )
        .map_err(|error| match error {
            Refused::UnsupportedCiphersuite(_) => KeyPackageCheckError::WrongSuite,
            Refused::InvalidSignature | Refused::InvalidLeafNodeSignature => {
                KeyPackageCheckError::BadSignature
            }
            Refused::LifetimeError(_) => KeyPackageCheckError::Lifetime,
            _ => KeyPackageCheckError::Malformed,
        })?;
    if key_package.ciphersuite() != CIPHERSUITE {
        return Err(KeyPackageCheckError::WrongSuite);
    }
    if !is_ml_kem_1024_key(key_package.hpke_init_key().as_slice()) {
        return Err(KeyPackageCheckError::Malformed);
    }
    let leaf = key_package.leaf_node();
    if leaf.capabilities() != &capabilities() {
        return Err(KeyPackageCheckError::WrongCapabilities);
    }
    // Only the publishing device may have signed the certificate. A key
    // package has no leaf index; 0 stands in for it.
    let publisher = ws_protocol::KeyId::of(device.key);
    let lookup = |signer: &ws_protocol::KeyId| {
        (*signer == publisher).then_some(DeviceKeyAnswer {
            key: device.key,
            account: device.account,
            status: device.status,
        })
    };
    verify_leaf(leaf, 0, &lookup, now)?;
    Ok(UnixTime::from_secs(key_package.life_time().not_after()))
}

/// Why [`verify_key_package`] refused a key package.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum KeyPackageCheckError {
    /// The bytes are not one valid MLS key package.
    #[error("it is not a well-formed MLS key package")]
    Malformed,
    /// The key package is not for [`CIPHERSUITE`].
    #[error("it is for the wrong cipher suite")]
    WrongSuite,
    /// The signature of the key package or of its leaf is not valid.
    #[error("its MLS signature is not valid")]
    BadSignature,
    /// The leaf's lifetime is over or has not begun.
    #[error("its lifetime does not hold the current time")]
    Lifetime,
    /// The capabilities are not those of [`capabilities`].
    #[error("its capabilities are not the ones every client advertises")]
    WrongCapabilities,
    /// The leaf's credential or certificate failed [`verify_leaf`].
    #[error("its credential or certificate was refused: {0}")]
    Leaf(#[from] Error),
}

/// The `ws-crypto` tag of an encoded ML-KEM-1024 encapsulation key.
const ML_KEM_1024_ENCAPSULATION_KEY_TAG: u8 = 0x21;
