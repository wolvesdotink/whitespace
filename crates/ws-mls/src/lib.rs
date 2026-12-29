//! MLS (RFC 9420) with the pure post-quantum cipher suite.
//!
//! This crate runs OpenMLS with
//! `MLS_256_MLKEM1024_AES256GCM_SHA384_MLDSA87` (code point `0x0022` in
//! draft-ietf-mls-pq-ciphersuites-08) and ties MLS credentials to the
//! identity protocol through the MLS key certificate (messaging section
//! 5.2). [`DeviceState`] keeps a device's groups and private keys sealed in
//! a store of the platform, and [`Messenger`] runs its conversations, also
//! when the devices in them change. The crate has no delivery service and no
//! bindings.
//!
//! # What code beside the messenger must call and in which order
//!
//! For its own leaf: [`new_mls_identity`], with [`capabilities`].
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
//! The hub calls [`verify_key_package`] on each key package it stores, and
//! keeps a [`HubGroup`] for each group, which decides what it accepts.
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
    Capabilities, Ciphersuite, CredentialType, ExtensionType, LeafNode, MlsGroup,
};

mod guard;
mod hub_group;
mod hub_state;
mod identity;
mod key_package;
mod messenger;
mod state;
mod verify;

pub use guard::{ensure_post_quantum, is_post_quantum};
pub use hub_group::{
    CheckedCommit, CommitChange, GroupDevice, HubError, HubGroup, UncertifiedCommit,
};
pub use identity::{DeviceSigner, MlsIdentity, new_mls_identity};
pub use key_package::{KeyPackageCheckError, verify_key_package};
pub use messenger::{
    Basis, Content, ConversationId, Creation, Device, DirectoryAnswer, MOST_PACKAGES, Messenger,
    MessengerError, Outcome, Replaces, Request, Unsaved,
};
pub use state::{Changes, DeviceState, RecordName, Records, StateError};
pub use verify::{DeviceKeyAnswer, verify_all_leaves, verify_leaf, verify_staged_commit_leaves};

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

/// The OpenMLS provider of the hub and of tests: libcrux for the algorithms,
/// memory for storage. A device uses [`DeviceState`].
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

    /// The OpenMLS provider could not start or the random source failed.
    #[error("the OpenMLS provider or the random source failed")]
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

    /// The encryption key of a parent node is not a usable ML-KEM-1024 key,
    /// or OpenMLS cannot build the tree the commit leads to.
    #[error("the encryption key of a parent node is not an ML-KEM-1024 key")]
    BadParentNode,

    /// Two leaves carry certificates that the same device key signed.
    #[error("a device has two leaves")]
    DeviceTwice,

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

/// Drops the leading `ws-crypto` tag byte.
fn untagged(encoded: &[u8]) -> &[u8] {
    match encoded.split_first() {
        Some((_, rest)) => rest,
        None => &[],
    }
}

/// The leaves of the members of `group`, each with its index.
fn leaves(group: &MlsGroup) -> impl Iterator<Item = (u32, &LeafNode)> {
    let leaves = group.public_group().treesync().full_leaves();
    leaves.map(|(index, leaf)| (index.u32(), leaf))
}
