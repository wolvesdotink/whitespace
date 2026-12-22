//! A group as the hub sees it (messaging sections 7.3, 7.8, 8.6 and 8.7):
//! its public state, and what the hub accepts for it.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use openmls::group::{
    LeafNodeLifetimePolicy, ProposalStore, ProposalValidationError as BadProposal, PublicGroup,
    PublicProcessMessageError as Unprocessed, StageCommitError as BadCommit, ValidationError,
};
use openmls::prelude::{
    ContentType, CreationFromExternalError as BadEpoch, GroupId, KeyPackage,
    KeyPackageVerifyError as BadPackage, LeafNode, LeafNodeIndex, MlsMessageBodyIn, MlsMessageIn,
    ProcessedMessageContent, Proposal, ProtocolMessage, RatchetTreeIn, Sender, StagedCommit,
    tls_codec::{Deserialize as _, Serialize as _},
};
use openmls_traits::OpenMlsProvider as _;
use ws_protocol::{AccountId, Error as Invalid, KeyId, UnixTime};

use crate::verify::{claims, verify_parents};
use crate::{
    CIPHERSUITE, DeviceKeyAnswer, Error, KeyPackageCheckError, Provider, capabilities, provider,
    verify_key_package, verify_leaf,
};

/// The limits of messaging sections 7.5, 8.7 and 13.2. The last one is for a
/// welcome and for an application message.
const MAX_LEAVES: usize = 100;
const MAX_ADDS: usize = 32;
const MAX_COMMIT_LEN: usize = 1024 * 1024;
const MAX_OTHER_LEN: usize = 256 * 1024;

/// The public state of one group, and the proposals that wait in it.
///
/// It reads no clock, no directory and no database. The caller loads it with
/// [`HubGroup::from_bytes`], runs one request on it and stores
/// [`HubGroup::to_bytes`] in the same transaction.
pub struct HubGroup {
    pub(crate) group: PublicGroup,
    /// Its storage is the one place of the waiting proposals.
    pub(crate) provider: Provider,
}

/// A leaf of a group and the device it belongs to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GroupDevice {
    /// The index of the leaf.
    pub leaf: u32,
    /// The account the leaf's credential names.
    pub account: AccountId,
    /// The device key that signed the leaf's certificate.
    pub key_id: KeyId,
    /// Whether the account has left and waits for the commit that removes
    /// it. The hub queues no application message for such a device.
    pub leaving: bool,
}

/// What a commit does to a group.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitChange {
    /// The devices it adds, each of which gets the welcome.
    pub added: Vec<GroupDevice>,
    /// The accounts of `added` that had no leaf before. The rules for blocks
    /// and message requests (messaging section 7.2) apply to these alone.
    pub new_accounts: Vec<AccountId>,
    /// The devices it removes.
    pub removed: Vec<GroupDevice>,
}

/// A commit that passed every check but those of the certificates it adds,
/// which need the directory's answers for [`UncertifiedCommit::signers`].
pub struct UncertifiedCommit {
    commit: CheckedCommit,
    packages: Vec<KeyPackage>,
    now: UnixTime,
}

/// A commit that passed every check this crate can make. The caller applies
/// the rules that need a database to `change` and then stores `next`, whose
/// epoch and devices are those after the commit.
pub struct CheckedCommit {
    /// The group after the commit.
    pub next: HubGroup,
    /// What the commit does.
    pub change: CommitChange,
}

impl HubGroup {
    /// Starts a group from its epoch 0: the serialized `GroupInfo` message
    /// and the serialized tree, which is the creator's one leaf. `creator` is
    /// the directory's answer for the device that signed the request.
    ///
    /// # Errors
    ///
    /// The first check of messaging section 8.6 that fails.
    pub fn create(
        creator: &DeviceKeyAnswer<'_>,
        group_info: &[u8],
        tree: &[u8],
        now: UnixTime,
    ) -> Result<Self, HubError> {
        let MlsMessageBodyIn::GroupInfo(info) = message(group_info)? else {
            return Err(HubError::Malformed);
        };
        let tree = RatchetTreeIn::tls_deserialize_exact(tree).map_err(|_| HubError::Malformed)?;
        let extensions = info.group_context().extensions();
        if info.ciphersuite() != CIPHERSUITE || extensions.external_senders().is_some() {
            return Err(HubError::PostQuantumGuard);
        }
        if extensions.iter().next().is_some()
            || info.extensions().external_pub().is_some()
            || info.group_id().as_slice().len() != 32
            || info.epoch().as_u64() != 0
        {
            return Err(HubError::Malformed);
        }
        let provider = provider()?;
        // OpenMLS checks both signatures and that the tree has the hash the
        // group info names.
        let (group, _) = PublicGroup::from_external_with_lifetime_policy(
            provider.crypto(),
            provider.storage(),
            tree,
            info,
            ProposalStore::new(),
            LeafNodeLifetimePolicy::VerifyAt(now.as_secs()),
        )
        .map_err(|error| match error {
            BadEpoch::InvalidGroupInfoSignature => HubError::Protocol(Invalid::BadSignature),
            _ => HubError::Malformed,
        })?;
        let leaves: Vec<_> = group.treesync().full_leaves().collect();
        let [(_, leaf)] = leaves[..] else {
            return Err(HubError::Malformed);
        };
        verify_own_leaf(leaf, creator, now)?;
        Ok(Self { group, provider })
    }

    /// The group id, 32 bytes.
    pub fn group_id(&self) -> &[u8] {
        self.group.group_id().as_slice()
    }

    /// The current epoch.
    pub fn epoch(&self) -> u64 {
        self.group.group_context().epoch().as_u64()
    }

    /// The hash of the current tree, as the group info of a welcome of this
    /// epoch has it.
    pub fn tree_hash(&self) -> &[u8] {
        self.group.group_context().tree_hash()
    }

    /// The current tree in the form of RFC 9420, section 12.4.3.3, which a
    /// joiner fetches.
    ///
    /// # Errors
    ///
    /// [`HubError::BrokenState`].
    pub fn tree(&self) -> Result<Vec<u8>, HubError> {
        let tree = self.group.export_ratchet_tree();
        tree.tls_serialize_detached()
            .map_err(|_| HubError::BrokenState)
    }

    /// The device of each leaf, in the order of the leaves.
    ///
    /// # Errors
    ///
    /// Only if the stored value holds a leaf that no check let in.
    pub fn devices(&self) -> Result<Vec<GroupDevice>, HubError> {
        let waiting = self
            .group
            .queued_proposals(self.provider.storage())
            .map_err(|_| HubError::BrokenState)?;
        let leaves = self.group.treesync().full_leaves();
        leaves
            .map(|(index, leaf)| {
                let (account, certificate) = claims(leaf, index.u32())?;
                Ok(GroupDevice {
                    leaf: index.u32(),
                    account,
                    key_id: certificate.signer_key_id(),
                    leaving: waiting
                        .iter()
                        .any(|(_, queued)| removed_leaf(queued.proposal()) == Some(index.u32())),
                })
            })
            .collect()
    }

    /// Checks a commit and the welcome that came with it (messaging section
    /// 8.7), apart from the certificates of the devices it adds. `sender` is
    /// the directory's answer for the device that signed the request.
    ///
    /// Decision: the check takes the group and leads to the next one, so
    /// nobody can merge two commits of one epoch, and a refused commit leaves
    /// the stored value as it is. Rejected: a check that borrows the group.
    /// OpenMLS shows the keys of a commit's path only in the merged tree, so
    /// each check would need a copy of the group.
    ///
    /// # Errors
    ///
    /// The first check that fails.
    pub fn check_commit(
        mut self,
        sender: &DeviceKeyAnswer<'_>,
        commit: &[u8],
        welcome: Option<&[u8]>,
        now: UnixTime,
    ) -> Result<UncertifiedCommit, HubError> {
        if commit.len() > MAX_COMMIT_LEN || welcome.is_some_and(|w| w.len() > MAX_OTHER_LEN) {
            return Err(HubError::OverLimit);
        }
        let before = self.devices()?;
        let lifetimes = LeafNodeLifetimePolicy::VerifyAt(now.as_secs());
        let (content, committer) =
            self.handshake(&KeyId::of(sender.key), &before, commit, lifetimes)?;
        let ProcessedMessageContent::StagedCommitMessage(staged) = content else {
            return Err(HubError::Malformed);
        };

        let (packages, removed) = proposals(&staged)?;
        let (removed, kept): (Vec<GroupDevice>, Vec<_>) = before
            .iter()
            .copied()
            .partition(|d| removed.contains(&d.leaf));
        if kept.iter().any(|device| device.leaving) {
            return Err(HubError::EpochConflict);
        }
        if let Some(leaf) = staged.update_path_leaf_node() {
            let old = self.group.leaf(committer);
            if old.map(LeafNode::credential) != Some(leaf.credential()) {
                return Err(HubError::Protocol(Invalid::WrongAccount));
            }
            verify_own_leaf(leaf, sender, now)?;
        }
        self.check_welcome(welcome, &packages)?;

        self.group
            .merge_commit(self.provider.storage(), *staged)
            .map_err(|_| HubError::BrokenState)?;
        verify_parents(&self.group)?;
        let mut added = self.devices()?;
        if added.len() > MAX_LEAVES {
            return Err(HubError::GroupFull);
        }
        // A new leaf can take the place of one that the commit removes.
        added.retain(|device| !kept.iter().any(|old| old.leaf == device.leaf));
        let had: BTreeSet<_> = before.iter().map(|device| device.account).collect();
        let accounts: BTreeSet<_> = added.iter().map(|device| device.account).collect();
        let new_accounts = accounts.difference(&had).copied().collect();
        let change = CommitChange {
            added,
            new_accounts,
            removed,
        };
        Ok(UncertifiedCommit {
            commit: CheckedCommit { next: self, change },
            packages,
            now,
        })
    }

    /// Holds the proposals by which an account leaves (messaging section
    /// 7.8): one Remove for each leaf of the account, all or none. From then
    /// on the group refuses what the account sends, and every commit that
    /// does not remove these leaves. `sender` is the device that signed the
    /// request. An account that already left gets
    /// [`HubError::NotAMember`].
    ///
    /// # Errors
    ///
    /// The first check that fails; no proposal is then held.
    pub fn leave(&mut self, sender: &KeyId, messages: &[&[u8]]) -> Result<(), HubError> {
        let devices = self.devices()?;
        let account = member(sender, &devices)?.account;
        let own = devices.iter().filter(|device| device.account == account);
        let mut own: BTreeSet<_> = own.map(|device| device.leaf).collect();
        if messages.len() != own.len() {
            return Err(HubError::Malformed);
        }
        let mut proposals = Vec::with_capacity(own.len());
        for bytes in messages {
            // A Remove brings no leaf, so there is no lifetime to check.
            let lifetimes = LeafNodeLifetimePolicy::Skip;
            let (content, _) = self.handshake(sender, &devices, bytes, lifetimes)?;
            let ProcessedMessageContent::ProposalMessage(proposal) = content else {
                return Err(HubError::Malformed);
            };
            // Each message takes one leaf out, so none is left at the end.
            if !removed_leaf(proposal.proposal()).is_some_and(|leaf| own.remove(&leaf)) {
                return Err(HubError::ForbiddenProposal);
            }
            proposals.push(*proposal);
        }
        proposals.into_iter().try_for_each(|proposal| {
            let storage = self.provider.storage();
            self.group
                .add_proposal(storage, proposal)
                .map_err(|_| HubError::BrokenState)
        })
    }

    /// Checks an application message from the device `sender` and returns its
    /// `authenticated_data`, the franking commitment (messaging section 12.2).
    ///
    /// The leaf that encrypted the message is hidden from the hub, so this
    /// says that the device is a member, not that the message is from it.
    ///
    /// # Errors
    ///
    /// The first check that fails.
    pub fn check_application(&self, sender: &KeyId, bytes: &[u8]) -> Result<[u8; 32], HubError> {
        if bytes.len() > MAX_OTHER_LEN {
            return Err(HubError::OverLimit);
        }
        member(sender, &self.devices()?)?;
        let MlsMessageBodyIn::PrivateMessage(message) = message(bytes)? else {
            return Err(HubError::Malformed);
        };
        if message.content_type() != ContentType::Application {
            return Err(HubError::Malformed);
        }
        let epoch = message.epoch().as_u64();
        self.current(message.group_id(), epoch, HubError::StaleEpoch)?;
        <[u8; 32]>::try_from(message.aad()).map_err(|_| HubError::Malformed)
    }

    /// Refuses another group's message, and one of another epoch: `earlier`
    /// is the answer for a past one.
    fn current(&self, group: &GroupId, epoch: u64, earlier: HubError) -> Result<(), HubError> {
        if group != self.group.group_id() {
            return Err(HubError::Malformed);
        }
        match epoch.cmp(&self.epoch()) {
            Ordering::Less => Err(earlier),
            Ordering::Equal => Ok(()),
            Ordering::Greater => Err(HubError::FutureEpoch),
        }
    }

    /// Reads a `PublicMessage` of this epoch from a leaf of the device
    /// `sender`, which must not be leaving, and lets OpenMLS check its
    /// signature and apply it to the tree. Returns the sender's leaf too.
    fn handshake(
        &self,
        sender: &KeyId,
        devices: &[GroupDevice],
        bytes: &[u8],
        lifetimes: LeafNodeLifetimePolicy,
    ) -> Result<(ProcessedMessageContent, LeafNodeIndex), HubError> {
        let MlsMessageBodyIn::PublicMessage(message) = message(bytes)? else {
            return Err(HubError::Malformed);
        };
        let epoch = message.epoch().as_u64();
        self.current(message.group_id(), epoch, HubError::EpochConflict)?;
        let Sender::Member(leaf) = *message.sender() else {
            return Err(HubError::NotAMember);
        };
        let device = devices.iter().find(|device| device.leaf == leaf.u32());
        if !device.is_some_and(|device| device.key_id == *sender && !device.leaving) {
            return Err(HubError::NotAMember);
        }
        let message = ProtocolMessage::from(message);
        self.group
            .process_message_with_lifetime_policy(self.provider.crypto(), message, lifetimes)
            .map(|processed| (processed.into_content(), leaf))
            .map_err(|error| refusal(&error))
    }

    /// Checks that there is a welcome when the commit adds devices, that it
    /// names each of their key packages (`added`) once, and no other.
    fn check_welcome(&self, welcome: Option<&[u8]>, added: &[KeyPackage]) -> Result<(), HubError> {
        let mut expected = added
            .iter()
            .map(|package| package.hash_ref(self.provider.crypto()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| HubError::BrokenState)?;
        let mut named = match welcome.map(message).transpose()? {
            None => Vec::new(),
            Some(MlsMessageBodyIn::Welcome(welcome)) if !added.is_empty() => welcome
                .secrets()
                .iter()
                .map(|secrets| secrets.new_member())
                .collect(),
            Some(_) => return Err(HubError::Malformed),
        };
        expected.sort_unstable();
        named.sort_unstable();
        (named == expected).then_some(()).ok_or(HubError::Malformed)
    }
}

impl UncertifiedCommit {
    /// The device keys that signed the certificates of the added devices. The
    /// caller asks the directory for these.
    pub fn signers(&self) -> impl Iterator<Item = KeyId> + '_ {
        self.commit.change.added.iter().map(|device| device.key_id)
    }

    /// Checks each added device as a key package it publishes itself
    /// (messaging sections 5.3 and 6.1). `lookup` answers a key id as in
    /// [`verify_leaf`](crate::verify_leaf).
    ///
    /// Decision: a call of its own. Rejected: a lookup in
    /// [`HubGroup::check_commit`], which is not async and cannot ask a database.
    ///
    /// # Errors
    ///
    /// The first check that fails.
    pub fn certify<'a>(
        self,
        lookup: &dyn Fn(&KeyId) -> Option<DeviceKeyAnswer<'a>>,
    ) -> Result<CheckedCommit, HubError> {
        for package in &self.packages {
            let (_, certificate) = claims(package.leaf_node(), 0)?;
            let device = lookup(&certificate.signer_key_id())
                .ok_or(HubError::Protocol(Invalid::WrongSigner))?;
            let bytes = package
                .tls_serialize_detached()
                .map_err(|_| HubError::BrokenState)?;
            verify_key_package(&self.commit.next.provider, &bytes, &device, self.now)?;
        }
        Ok(self.commit)
    }
}

/// Reads one MLS message without a byte after it.
fn message(bytes: &[u8]) -> Result<MlsMessageBodyIn, HubError> {
    MlsMessageIn::tls_deserialize_exact(bytes)
        .map(MlsMessageIn::extract)
        .map_err(|_| HubError::Malformed)
}

/// The device `sender` in `devices`, unless its account is leaving.
fn member<'a>(sender: &KeyId, devices: &'a [GroupDevice]) -> Result<&'a GroupDevice, HubError> {
    devices
        .iter()
        .find(|device| device.key_id == *sender && !device.leaving)
        .ok_or(HubError::NotAMember)
}

/// The leaf that a Remove proposal removes, `None` for any other kind.
fn removed_leaf(proposal: &Proposal) -> Option<u32> {
    match proposal {
        Proposal::Remove(remove) => Some(remove.removed().u32()),
        _ => None,
    }
}

/// The key packages a commit adds and the leaves it removes. No Add ever
/// waits in the group, so each one here came by value.
fn proposals(commit: &StagedCommit) -> Result<(Vec<KeyPackage>, Vec<u32>), HubError> {
    let (mut added, mut removed) = (Vec::new(), Vec::new());
    for queued in commit.queued_proposals() {
        match queued.proposal() {
            Proposal::Add(add) => added.push(add.key_package().clone()),
            proposal => {
                removed.push(removed_leaf(proposal).ok_or(HubError::ForbiddenProposal)?);
            }
        }
    }
    if added.len() > MAX_ADDS {
        return Err(HubError::OverLimit);
    }
    Ok((added, removed))
}

/// Checks a leaf that the requesting device made for itself. A key package
/// has the same rules (messaging section 6.1).
fn verify_own_leaf(
    leaf: &LeafNode,
    device: &DeviceKeyAnswer<'_>,
    now: UnixTime,
) -> Result<(), HubError> {
    if leaf.capabilities() != &capabilities() {
        return Err(HubError::PostQuantumGuard);
    }
    // The answer is for the requesting device whoever signed the certificate,
    // so a certificate of another device fails as `WrongSigner`. The index
    // would only name the leaf in an error that this module drops.
    Ok(verify_leaf(leaf, 0, &|_| Some(*device), now)?)
}

/// Why OpenMLS did not process a handshake message.
fn refusal(error: &Unprocessed) -> HubError {
    match error {
        Unprocessed::ValidationError(
            ValidationError::InvalidSignature
            | ValidationError::InvalidLeafNodeSignature
            | ValidationError::KeyPackageVerifyError(
                BadPackage::InvalidSignature | BadPackage::InvalidLeafNodeSignature,
            ),
        ) => HubError::Protocol(Invalid::BadSignature),
        Unprocessed::InvalidCommit(
            BadCommit::GroupContextExtensionsProposalValidationError(_)
            | BadCommit::PskError(_)
            | BadCommit::ProposalValidationError(
                BadProposal::CommitterIncludedOwnUpdate
                | BadProposal::Psk(_)
                | BadProposal::UnsupportedProposalType
                | BadProposal::ExternalInitProposalInRegularCommit
                | BadProposal::ReInitProposalNotAlone
                | BadProposal::ReInitDowngrade
                | BadProposal::ReInitUnsupportedVersion,
            ),
        ) => HubError::ForbiddenProposal,
        _ => HubError::Malformed,
    }
}

/// Why the hub refuses a request for a group.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("{}", self.code().unwrap_or("the stored group is broken"))]
#[non_exhaustive]
pub enum HubError {
    /// The bytes are not the message the request needs, or do not apply to
    /// the group.
    Malformed,
    /// A message is too long, or a commit has more than 32 Adds.
    OverLimit,
    /// The commit or proposal is for an epoch that has passed, or the commit
    /// leaves out the leaves of an account that has left.
    EpochConflict,
    /// A proposal is of a kind the hub does not allow there.
    ForbiddenProposal,
    /// The application message is for an epoch that has passed.
    StaleEpoch,
    /// The message is for an epoch the group has not reached.
    FutureEpoch,
    /// The commit leads to more than 100 leaves.
    GroupFull,
    /// The device has no leaf in the group, its account has left, or the
    /// message names another leaf as its sender.
    NotAMember,
    /// The group or a leaf would fail the guard of messaging section 5.4.
    PostQuantumGuard,
    /// A certificate is refused, or an MLS structure for a reason that
    /// `ws-protocol` has a code for: its suite, its signature, its account.
    Protocol(Invalid),
    /// The stored value is broken, or OpenMLS or the random source failed.
    /// The request is not at fault.
    BrokenState,
}

impl HubError {
    /// The code of messaging section 15, or `None` for an error of the hub
    /// itself.
    pub const fn code(self) -> Option<&'static str> {
        Some(match self {
            Self::Malformed => "malformed",
            Self::OverLimit => "over_limit",
            Self::EpochConflict => "epoch_conflict",
            Self::ForbiddenProposal => "forbidden_proposal",
            Self::StaleEpoch => "stale_epoch",
            Self::FutureEpoch => "future_epoch",
            Self::GroupFull => "group_full",
            Self::NotAMember => "not_a_member",
            Self::PostQuantumGuard => "post_quantum_guard",
            Self::Protocol(error) => error.code(),
            Self::BrokenState => return None,
        })
    }
}

impl From<Error> for HubError {
    fn from(error: Error) -> Self {
        match error {
            Error::Provider => Self::BrokenState,
            Error::WrongSignatureAlgorithm
            | Error::NotPostQuantum(_)
            | Error::ExternalSenders
            | Error::NotBasicCredential(_) => Self::PostQuantumGuard,
            Error::BadIdentityLength(_)
            | Error::MissingCertificateExtension(_)
            | Error::CertificateKeyMismatch(_)
            | Error::BadEncryptionKey(_)
            | Error::BadParentNode => Self::Malformed,
            Error::AccountChanged(_) => Self::Protocol(Invalid::WrongAccount),
            Error::NotAMember => Self::NotAMember,
            Error::ForbiddenProposal => Self::ForbiddenProposal,
            Error::CertificateInvalid(_, error) => Self::Protocol(error),
        }
    }
}

impl From<KeyPackageCheckError> for HubError {
    fn from(error: KeyPackageCheckError) -> Self {
        match error {
            KeyPackageCheckError::Malformed | KeyPackageCheckError::Lifetime => Self::Malformed,
            KeyPackageCheckError::WrongSuite => Self::Protocol(Invalid::UnsupportedAlgorithm),
            KeyPackageCheckError::BadSignature => Self::Protocol(Invalid::BadSignature),
            KeyPackageCheckError::WrongCapabilities => Self::PostQuantumGuard,
            KeyPackageCheckError::Leaf(error) => error.into(),
        }
    }
}
