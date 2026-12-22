//! The stored form of a [`HubGroup`]: one value per group.

use openmls::group::{GroupContext, InterimTranscriptHash, PublicGroup, QueuedProposal};
use openmls::messages::ConfirmationTag;
use openmls::prelude::hash_ref::ProposalRef;
use openmls::prelude::{
    RatchetTreeIn,
    tls_codec::{Deserialize as _, Serialize as _},
};
use openmls_traits::OpenMlsProvider as _;
use openmls_traits::crypto::OpenMlsCrypto as _;
use openmls_traits::storage::{CURRENT_VERSION, Entity, StorageProvider as _, traits};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use ws_crypto::ContentHash;

use crate::hub_group::{HubError, HubGroup};
use crate::{CIPHERSUITE, provider};

impl HubGroup {
    /// The group as one value, to store with each commit and each leave.
    ///
    /// The value is a BLAKE3 hash of the rest, then the tree, the group
    /// context and the confirmation tag in their MLS form, then the waiting
    /// proposals in OpenMLS's JSON.
    ///
    /// Decision: the MLS form. Rejected: the values OpenMLS writes to its
    /// storage, JSON with each byte as a number, which is over three times as
    /// long and in a layout of OpenMLS's own.
    ///
    /// # Errors
    ///
    /// [`HubError::BrokenState`].
    pub fn to_bytes(&self) -> Result<Vec<u8>, HubError> {
        let mut rest = self.tree()?;
        let state = (self.group.group_context(), self.group.confirmation_tag());
        state.tls_serialize(&mut rest).map_err(broken)?;
        let waiting = self.group.queued_proposals(self.provider.storage());
        serde_json::to_writer(&mut rest, &waiting.map_err(broken)?).map_err(broken)?;
        Ok([&ContentHash::of(&rest).as_bytes()[..], &rest].concat())
    }

    /// Reads what [`HubGroup::to_bytes`] wrote.
    ///
    /// # Errors
    ///
    /// [`HubError::BrokenState`] for any other value.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, HubError> {
        let (hash, mut rest) = bytes
            .split_first_chunk::<32>()
            .ok_or(HubError::BrokenState)?;
        if ContentHash::of(rest).as_bytes() != hash {
            return Err(HubError::BrokenState);
        }
        let tree = RatchetTreeIn::tls_deserialize(&mut rest).map_err(broken)?;
        let context = GroupContext::tls_deserialize(&mut rest).map_err(broken)?;
        let tag = ConfirmationTag::tls_deserialize(&mut rest).map_err(broken)?;
        let waiting: Vec<(ProposalRef, QueuedProposal)> =
            serde_json::from_slice(rest).map_err(broken)?;

        let provider = provider()?;
        // RFC 9420, section 8.2.
        let mut transcript = context.confirmed_transcript_hash().to_vec();
        tag.tls_serialize(&mut transcript).map_err(broken)?;
        let interim = provider
            .crypto()
            .hash(CIPHERSUITE.hash_algorithm(), &transcript)
            .map_err(broken)?;

        let tree = StoredTree::new(&tree, context.tree_hash())?;
        let (id, storage) = (context.group_id(), provider.storage());
        let load = || {
            storage.write_tree(id, &tree)?;
            storage.write_context(id, &context)?;
            storage.write_confirmation_tag(id, &tag)?;
            storage.write_interim_transcript_hash(id, &InterimTranscriptHash(interim))?;
            for (reference, proposal) in &waiting {
                storage.queue_proposal(id, reference, proposal)?;
            }
            PublicGroup::load(storage, id)
        };
        let group = load().map_err(broken)?.ok_or(HubError::BrokenState)?;
        Ok(Self { group, provider })
    }
}

fn broken<E>(_: E) -> HubError {
    HubError::BrokenState
}

/// The layout in which OpenMLS reads its `TreeSync` from storage. OpenMLS
/// makes one from a plain tree only together with a signed group info, which
/// the hub has for epoch 0 alone.
#[derive(Serialize, Deserialize)]
struct StoredTree {
    tree: StoredNodes,
    tree_hash: Vec<u8>,
}

#[derive(Serialize, Deserialize)]
struct StoredNodes {
    leaf_nodes: Vec<StoredNode>,
    parent_nodes: Vec<StoredNode>,
    default_leaf: StoredNode,
    default_parent: StoredNode,
}

/// A node as OpenMLS's JSON has it. It reads the form of a `RatchetTreeIn`,
/// which names the kind of the node, and writes the form of a `TreeSync`.
#[derive(Default, Serialize, Deserialize)]
struct StoredNode {
    #[serde(alias = "LeafNode", alias = "ParentNode")]
    node: Option<Box<RawValue>>,
}

impl Entity<CURRENT_VERSION> for StoredTree {}
impl traits::TreeSync<CURRENT_VERSION> for StoredTree {}

impl StoredTree {
    fn new(tree: &RatchetTreeIn, tree_hash: &[u8]) -> Result<Self, HubError> {
        let json = serde_json::to_vec(tree).map_err(broken)?;
        let nodes: Vec<Option<StoredNode>> = serde_json::from_slice(&json).map_err(broken)?;
        let (mut leaf_nodes, mut parent_nodes) = (Vec::new(), Vec::new());
        for (index, node) in nodes.into_iter().enumerate() {
            let nodes = if index.is_multiple_of(2) {
                &mut leaf_nodes
            } else {
                &mut parent_nodes
            };
            nodes.push(node.unwrap_or_default());
        }
        // The MLS form ends at the last node that is not blank. In memory the
        // tree is full: 2^k leaves and one parent less.
        let full = leaf_nodes.len().next_power_of_two();
        leaf_nodes.resize_with(full, StoredNode::default);
        parent_nodes.resize_with(full.saturating_sub(1), StoredNode::default);
        Ok(Self {
            tree: StoredNodes {
                leaf_nodes,
                parent_nodes,
                default_leaf: StoredNode::default(),
                default_parent: StoredNode::default(),
            },
            tree_hash: tree_hash.to_vec(),
        })
    }
}
