//! The checks of messaging section 5.3: one leaf, a whole tree, a commit.

use openmls::prelude::{
    CredentialType, LeafNode, MlsGroup, OpenMlsCrypto, Proposal, PublicGroup, Sender, StagedCommit,
    tls_codec::{Deserialize as _, Serialize, VLBytes},
};
use ws_crypto::{EncapsulationKey, VerifyingKey};
use ws_protocol::identity::SignedMlsKeyCertificate;
use ws_protocol::post::KeyStatus;
use ws_protocol::{AccountId, UnixTime};

use crate::guard::ensure_leaf_post_quantum;
use crate::{CERTIFICATE_EXTENSION_TYPE_ID, Error, leaves, untagged};

/// The `ws-crypto` tag of an encoded ML-KEM-1024 encapsulation key.
const ML_KEM_1024_ENCAPSULATION_KEY_TAG: u8 = 0x21;

/// The standing of a device key, as the directory answered.
#[derive(Clone, Copy)]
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
/// It also refuses an encryption key that is not a usable ML-KEM-1024 key.
/// OpenMLS takes any bytes there, and once such a leaf is in a group, no
/// other member can encrypt a commit to it, so nobody can change the group.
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
    let invalid = |error| Error::CertificateInvalid(leaf_index, error);

    if !starts_with_ml_kem_1024_key(leaf.encryption_key()) {
        return Err(Error::BadEncryptionKey(leaf_index));
    }

    // Steps 1 to 3.
    let (account, certificate) = claims(leaf, leaf_index)?;

    // Step 6: the signer is a device of the account the credential names.
    // Without this a device of one account could certify a key under
    // another account's name.
    let signer = lookup(&certificate.signer_key_id())
        .filter(|signer| signer.account == account)
        .ok_or(invalid(ws_protocol::Error::WrongSigner))?;

    // Steps 7, 4 and the rest of 6: the signature, the account the
    // certificate names, its time and the device key's standing.
    let verified = certificate
        .verify(signer.key, &account, signer.status, now)
        .map_err(invalid)?;

    // Step 5: the certified MLS key is the key this leaf signs with.
    if untagged(verified.contents().mls_key().as_bytes()) != leaf.signature_key().as_slice() {
        return Err(Error::CertificateKeyMismatch(leaf_index));
    }
    Ok(())
}

/// What a leaf claims to be: the account of its credential, and the
/// certificate it carries, whose signature nobody checked yet.
pub(crate) fn claims(
    leaf: &LeafNode,
    leaf_index: u32,
) -> Result<(AccountId, SignedMlsKeyCertificate), Error> {
    if leaf.credential().credential_type() != CredentialType::Basic {
        return Err(Error::NotBasicCredential(leaf_index));
    }
    let account = <[u8; 16]>::try_from(leaf.credential().serialized_content())
        .map(AccountId::from_bytes)
        .map_err(|_| Error::BadIdentityLength(leaf_index))?;
    let extension = leaf
        .extensions()
        .unknown(CERTIFICATE_EXTENSION_TYPE_ID)
        .ok_or(Error::MissingCertificateExtension(leaf_index))?;
    let certificate = SignedMlsKeyCertificate::from_bytes(&extension.0)
        .map_err(|error| Error::CertificateInvalid(leaf_index, error))?;
    Ok((account, certificate))
}

/// Whether `bytes` are a FIPS 203 ML-KEM-1024 encapsulation key, as MLS
/// carries it: without the `ws-crypto` tag.
pub(crate) fn is_ml_kem_1024_key(bytes: &[u8]) -> bool {
    EncapsulationKey::from_bytes(&[&[ML_KEM_1024_ENCAPSULATION_KEY_TAG], bytes].concat()).is_ok()
}

/// The first field of `node`: the encryption key of a leaf, or the key of a
/// parent node. OpenMLS shows the bytes of these keys only in the TLS form.
pub(crate) fn first_key(node: &impl Serialize) -> Option<VLBytes> {
    let bytes = node.tls_serialize_detached().ok()?;
    VLBytes::tls_deserialize(&mut &bytes[..]).ok()
}

/// Whether [`first_key`] of `node` is an ML-KEM-1024 key.
fn starts_with_ml_kem_1024_key(node: &impl Serialize) -> bool {
    first_key(node).is_some_and(|key| is_ml_kem_1024_key(key.as_slice()))
}

/// Checks every leaf in a group (messaging section 5.3), and that the
/// encryption key of every parent node is an ML-KEM-1024 key.
///
/// OpenMLS takes any bytes as a parent node's key too. A member below
/// another branch encrypts its next commit to that node, so one bad key
/// there stops those members from changing the group.
///
/// Call this after joining through a welcome, once the ratchet tree is
/// available. `lookup` resolves each certificate's signer key id to the
/// device key and its standing; return `None` for an unknown key id.
///
/// # Errors
///
/// The first leaf that fails, with its leaf index, and
/// [`Error::BadParentNode`].
pub fn verify_all_leaves<'a>(
    group: &MlsGroup,
    lookup: &dyn Fn(&ws_protocol::KeyId) -> Option<DeviceKeyAnswer<'a>>,
    now: UnixTime,
) -> Result<(), Error> {
    leaves(group).try_for_each(|(index, leaf)| verify_leaf(leaf, index, lookup, now))?;
    verify_parents(group.public_group())
}

/// Checks that the encryption key of every parent node of `group` is an
/// ML-KEM-1024 key.
pub(crate) fn verify_parents(group: &PublicGroup) -> Result<(), Error> {
    let mut parents = group.treesync().full_parents();
    if !parents.all(|(_, parent)| starts_with_ml_kem_1024_key(parent)) {
        return Err(Error::BadParentNode);
    }
    Ok(())
}

/// Checks a commit before the merge: who sent it, what it proposes and
/// every leaf it brings into the group.
///
/// - The committer and the sender of every proposal are members. An
///   external commit and the proposal of an external sender are refused.
/// - Every proposal is an Add or a Remove. Whitespace sends no other kind,
///   and some of them change the group for every member at once, such as
///   its external senders.
/// - Every added leaf and the leaf in the committer's update path pass
///   [`verify_leaf`] and the member checks of
///   [`ensure_post_quantum`](crate::ensure_post_quantum), so a commit that
///   passes cannot make that guard fail after the merge.
/// - The update path leaves the committer's leaf with the same account.
///   Otherwise a member could hand its place to an account that nobody
///   added.
/// - Every parent node of the tree the commit leads to has an ML-KEM-1024
///   key, as in [`verify_all_leaves`].
///
/// `group` is the group before the merge. `committer` is
/// `ProcessedMessage::sender` for a commit that was received, and the own
/// leaf for a commit this device made, whose staged commit is
/// `MlsGroup::pending_commit`. `crypto` is the provider's. If this fails, do not merge: the group stays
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
    crypto: &impl OpenMlsCrypto,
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
    // There is no such tree when the commit removes this device.
    let tree = commit
        .export_ratchet_tree(crypto, group.export_ratchet_tree())
        .map_err(|_| Error::BadParentNode)?;
    if tree.is_some_and(|tree| !tree.parents().all(starts_with_ml_kem_1024_key)) {
        return Err(Error::BadParentNode);
    }
    Ok(())
}
