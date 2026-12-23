//! What the targets share with the program that writes their first inputs.

#[path = "../../crates/ws-mls/tests/support/mod.rs"]
pub mod support;

use openmls::prelude::Extensions;
use support::hub::{commit, group_info, message, package, removal, start, tree};
use support::{CertifiedClient, NOW, account, lookup_for, serialize_key_package};
use ws_mls::{HubGroup, capabilities};
use ws_protocol::{ENVELOPE_MAGIC, ENVELOPE_VERSION};

/// The bytes before the signature of an envelope of the structure `code`.
pub fn unsigned_envelope(code: u8, signer: &[u8; 32], payload: &[u8]) -> Vec<u8> {
    let len = u32::try_from(payload.len()).expect("a short input");
    let version = [ENVELOPE_VERSION, code];
    [
        &ENVELOPE_MAGIC,
        &version[..],
        signer,
        &len.to_be_bytes(),
        payload,
    ]
    .concat()
}

/// A group of two devices on the hub, and what one of them sends. The keys
/// are new in each process, the group's id, epoch and leaves are not. So a
/// message of one process gets as far as its signature in another.
pub struct Scene {
    pub alice: CertifiedClient,
    /// The epoch 0 of the group.
    pub info: Vec<u8>,
    pub tree: Vec<u8>,
    /// The group as the hub stores it, in epoch 1.
    pub group: Vec<u8>,
}

impl Scene {
    pub const GROUP: [u8; 32] = [7; 32];

    pub fn new() -> Self {
        let mut alice = CertifiedClient::new(account(1));
        let bob = CertifiedClient::new(account(2));
        start(&mut alice, &Self::GROUP, Extensions::empty());
        let (info, tree) = (group_info(&alice), tree(&alice));
        let added = commit(&mut alice, &[package(&bob, capabilities())], &[]);
        let answer = alice.device_key_answer();
        let hub = HubGroup::create(&answer, &info, &tree, NOW).expect("epoch 0");
        let checked = hub.check_commit(&answer, &added.0, added.1.as_deref(), NOW);
        let checked = checked.expect("a commit").certify(&lookup_for(&[&bob]));
        let group = checked.expect("a member").next.to_bytes().expect("bytes");
        let own = alice.group.as_mut().expect("in a group");
        own.merge_pending_commit(&alice.provider).expect("merge");
        Self {
            alice,
            info,
            tree,
            group,
        }
    }

    /// Real inputs of the target `mls`, each after the byte that says which
    /// call it is for.
    pub fn inputs(&mut self) -> Vec<Vec<u8>> {
        let package = serialize_key_package(&package(&self.alice, capabilities()));
        let sent = message(&mut self.alice, &[9; 32]);
        let own = self.alice.leaf_index();
        let leave = removal(&mut self.alice, own);
        support::hub::drop_pending(&mut self.alice);
        let carol = CertifiedClient::new(account(3));
        let add = [support::hub::package(&carol, capabilities())];
        let (commit, welcome) = commit(&mut self.alice, &add, &[]);
        let welcome = welcome.expect("a welcome");
        [
            (0, &package),
            (1, &self.info),
            (2, &self.tree),
            (3, &sent),
            (4, &leave),
            (5, &commit),
            (5, &welcome),
        ]
        .map(|(call, bytes)| [&[call], &bytes[..]].concat())
        .into()
    }
}
