//! The storage calls of OpenMLS, each on the record it names.

use openmls_traits::storage::{CURRENT_VERSION, StorageProvider, traits};
use serde::de::IgnoredAny;
use serde_json::{Value, from_value, to_value};

use super::{DeviceState, Kind, Records, StateError};

const V: u16 = CURRENT_VERSION;

fn format<E>(_: E) -> StateError {
    StateError::Format
}

/// An epoch as its number, which is how OpenMLS serializes it.
fn number(epoch: &impl traits::EpochKey<V>) -> Result<u64, StateError> {
    let epoch = to_value(epoch).map_err(format)?;
    epoch.as_u64().ok_or(StateError::Format)
}

/// The three calls for a value with a record of its own. Each row gives the
/// kind, the calls to write, read and delete it with their type parameters in
/// the order OpenMLS declares them, and which of those is the value.
macro_rules! records {
    ($($kind:ident:
        $write:ident<$W1:ident, $W2:ident>,
        $read:ident<$R1:ident, $R2:ident>,
        $delete:ident<$Key:ident> => $Value:ident;)*) => {$(
        fn $write<$W1: traits::$W1<V>, $W2: traits::$W2<V>>(
            &self,
            key: &$Key,
            value: &$Value,
        ) -> Result<(), StateError> {
            self.put(Kind::$kind, key, value)
        }

        fn $read<$R1: traits::$R1<V>, $R2: traits::$R2<V>>(
            &self,
            key: &$Key,
        ) -> Result<Option<$Value>, StateError> {
            self.get(Kind::$kind, key)
        }

        fn $delete<$Key: traits::$Key<V>>(&self, key: &$Key) -> Result<(), StateError> {
            self.remove(Kind::$kind, key)
        }
    )*};
}

impl<R: Records> DeviceState<R> {
    /// The proposals of a group that wait for a commit, each with its
    /// reference.
    fn proposals(
        &self,
        group: &impl traits::GroupId<V>,
    ) -> Result<Vec<(Value, Value)>, StateError> {
        Ok(self.get(Kind::Proposals, group)?.unwrap_or_default())
    }
}

impl<R: Records> StorageProvider<V> for DeviceState<R> {
    type Error = StateError;

    records! {
        JoinConfig: write_mls_join_config<GroupId, MlsGroupJoinConfig>,
            mls_group_join_config<GroupId, MlsGroupJoinConfig>,
            delete_group_config<GroupId> => MlsGroupJoinConfig;
        Tree: write_tree<GroupId, TreeSync>, tree<GroupId, TreeSync>,
            delete_tree<GroupId> => TreeSync;
        InterimTranscriptHash: write_interim_transcript_hash<GroupId, InterimTranscriptHash>,
            interim_transcript_hash<GroupId, InterimTranscriptHash>,
            delete_interim_transcript_hash<GroupId> => InterimTranscriptHash;
        GroupContext: write_context<GroupId, GroupContext>,
            group_context<GroupId, GroupContext>,
            delete_context<GroupId> => GroupContext;
        ConfirmationTag: write_confirmation_tag<GroupId, ConfirmationTag>,
            confirmation_tag<GroupId, ConfirmationTag>,
            delete_confirmation_tag<GroupId> => ConfirmationTag;
        GroupState: write_group_state<GroupState, GroupId>,
            group_state<GroupState, GroupId>,
            delete_group_state<GroupId> => GroupState;
        MessageSecrets: write_message_secrets<GroupId, MessageSecrets>,
            message_secrets<GroupId, MessageSecrets>,
            delete_message_secrets<GroupId> => MessageSecrets;
        ResumptionPsks: write_resumption_psk_store<GroupId, ResumptionPskStore>,
            resumption_psk_store<GroupId, ResumptionPskStore>,
            delete_all_resumption_psk_secrets<GroupId> => ResumptionPskStore;
        OwnLeafIndex: write_own_leaf_index<GroupId, LeafNodeIndex>,
            own_leaf_index<GroupId, LeafNodeIndex>,
            delete_own_leaf_index<GroupId> => LeafNodeIndex;
        EpochSecrets: write_group_epoch_secrets<GroupId, GroupEpochSecrets>,
            group_epoch_secrets<GroupId, GroupEpochSecrets>,
            delete_group_epoch_secrets<GroupId> => GroupEpochSecrets;
        SignatureKeyPair: write_signature_key_pair<SignaturePublicKey, SignatureKeyPair>,
            signature_key_pair<SignaturePublicKey, SignatureKeyPair>,
            delete_signature_key_pair<SignaturePublicKey> => SignatureKeyPair;
        EncryptionKeyPair: write_encryption_key_pair<EncryptionKey, HpkeKeyPair>,
            encryption_key_pair<HpkeKeyPair, EncryptionKey>,
            delete_encryption_key_pair<EncryptionKey> => HpkeKeyPair;
        Psk: write_psk<PskId, PskBundle>, psk<PskBundle, PskId>,
            delete_psk<PskId> => PskBundle;
    }

    fn write_key_package<Ref: traits::HashReference<V>, Package: traits::KeyPackage<V>>(
        &self,
        reference: &Ref,
        package: &Package,
    ) -> Result<(), StateError> {
        self.put(Kind::KeyPackage, reference, package)
    }

    fn key_package<Ref: traits::HashReference<V>, Package: traits::KeyPackage<V>>(
        &self,
        reference: &Ref,
    ) -> Result<Option<Package>, StateError> {
        self.get(Kind::KeyPackage, reference)
    }

    /// OpenMLS calls this when a welcome used the package.
    fn delete_key_package<Ref: traits::HashReference<V>>(
        &self,
        reference: &Ref,
    ) -> Result<(), StateError> {
        match self.get::<bool>(Kind::KeptKeyPackage, reference)? {
            Some(_) => Ok(()),
            None => self.remove(Kind::KeyPackage, reference),
        }
    }

    // OpenMLS names the key pairs by group, epoch and leaf. Here the record
    // is named by the group alone and holds the epoch, so that the keys of an
    // epoch cannot outlive it under a name nobody asks for again.

    fn write_encryption_epoch_key_pairs<
        GroupId: traits::GroupId<V>,
        EpochKey: traits::EpochKey<V>,
        HpkeKeyPair: traits::HpkeKeyPair<V>,
    >(
        &self,
        group: &GroupId,
        epoch: &EpochKey,
        _leaf_index: u32,
        key_pairs: &[HpkeKeyPair],
    ) -> Result<(), StateError> {
        self.put(Kind::EpochKeyPairs, group, &(number(epoch)?, key_pairs))
    }

    fn encryption_epoch_key_pairs<
        GroupId: traits::GroupId<V>,
        EpochKey: traits::EpochKey<V>,
        HpkeKeyPair: traits::HpkeKeyPair<V>,
    >(
        &self,
        group: &GroupId,
        epoch: &EpochKey,
        _leaf_index: u32,
    ) -> Result<Vec<HpkeKeyPair>, StateError> {
        let epoch = number(epoch)?;
        Ok(
            match self.get::<(u64, Vec<HpkeKeyPair>)>(Kind::EpochKeyPairs, group)? {
                Some((stored, key_pairs)) if stored == epoch => key_pairs,
                Some(_) | None => Vec::new(),
            },
        )
    }

    /// Deletes the keys of `epoch` and of any before it. A device that was
    /// removed asks for the epoch of its removal, whose keys it never got,
    /// when it deletes the group; the store holds those of the one before.
    fn delete_encryption_epoch_key_pairs<
        GroupId: traits::GroupId<V>,
        EpochKey: traits::EpochKey<V>,
    >(
        &self,
        group: &GroupId,
        epoch: &EpochKey,
        _leaf_index: u32,
    ) -> Result<(), StateError> {
        let epoch = number(epoch)?;
        match self.get::<(u64, IgnoredAny)>(Kind::EpochKeyPairs, group)? {
            Some((stored, _)) if stored <= epoch => self.remove(Kind::EpochKeyPairs, group),
            Some(_) | None => Ok(()),
        }
    }

    fn append_own_leaf_node<GroupId: traits::GroupId<V>, LeafNode: traits::LeafNode<V>>(
        &self,
        group: &GroupId,
        leaf_node: &LeafNode,
    ) -> Result<(), StateError> {
        let mut nodes: Vec<Value> = self.get(Kind::OwnLeafNodes, group)?.unwrap_or_default();
        nodes.push(to_value(leaf_node).map_err(format)?);
        self.put(Kind::OwnLeafNodes, group, &nodes)
    }

    fn own_leaf_nodes<GroupId: traits::GroupId<V>, LeafNode: traits::LeafNode<V>>(
        &self,
        group: &GroupId,
    ) -> Result<Vec<LeafNode>, StateError> {
        Ok(self.get(Kind::OwnLeafNodes, group)?.unwrap_or_default())
    }

    fn delete_own_leaf_nodes<GroupId: traits::GroupId<V>>(
        &self,
        group: &GroupId,
    ) -> Result<(), StateError> {
        self.remove(Kind::OwnLeafNodes, group)
    }

    fn queue_proposal<
        GroupId: traits::GroupId<V>,
        ProposalRef: traits::ProposalRef<V>,
        QueuedProposal: traits::QueuedProposal<V>,
    >(
        &self,
        group: &GroupId,
        reference: &ProposalRef,
        proposal: &QueuedProposal,
    ) -> Result<(), StateError> {
        let reference = to_value(reference).map_err(format)?;
        let mut proposals = self.proposals(group)?;
        proposals.retain(|(queued, _)| *queued != reference);
        proposals.push((reference, to_value(proposal).map_err(format)?));
        self.put(Kind::Proposals, group, &proposals)
    }

    fn queued_proposal_refs<GroupId: traits::GroupId<V>, ProposalRef: traits::ProposalRef<V>>(
        &self,
        group: &GroupId,
    ) -> Result<Vec<ProposalRef>, StateError> {
        let proposals = self.proposals(group)?.into_iter();
        proposals
            .map(|(reference, _)| from_value(reference).map_err(format))
            .collect()
    }

    fn queued_proposals<
        GroupId: traits::GroupId<V>,
        ProposalRef: traits::ProposalRef<V>,
        QueuedProposal: traits::QueuedProposal<V>,
    >(
        &self,
        group: &GroupId,
    ) -> Result<Vec<(ProposalRef, QueuedProposal)>, StateError> {
        Ok(self.get(Kind::Proposals, group)?.unwrap_or_default())
    }

    fn remove_proposal<GroupId: traits::GroupId<V>, ProposalRef: traits::ProposalRef<V>>(
        &self,
        group: &GroupId,
        reference: &ProposalRef,
    ) -> Result<(), StateError> {
        let reference = to_value(reference).map_err(format)?;
        let mut proposals = self.proposals(group)?;
        proposals.retain(|(queued, _)| *queued != reference);
        if proposals.is_empty() {
            return self.remove(Kind::Proposals, group);
        }
        self.put(Kind::Proposals, group, &proposals)
    }

    fn clear_proposal_queue<GroupId: traits::GroupId<V>, ProposalRef: traits::ProposalRef<V>>(
        &self,
        group: &GroupId,
    ) -> Result<(), StateError> {
        self.remove(Kind::Proposals, group)
    }
}
