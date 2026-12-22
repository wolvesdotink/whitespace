//! A client in the form the hub asks for (messaging section 8):
//! `PublicMessage` for handshakes, no tree in a welcome, and an epoch 0
//! without an `external_pub` extension.

use openmls::prelude::{
    tls_codec::{Deserialize as _, Serialize as _, VLBytes},
    *,
};
use ws_mls::CIPHERSUITE;
use ws_protocol::KeyId;

use super::{CertifiedClient, NOW, serialize, sign_with_label};

/// A serialized commit and its welcome.
pub type Commit = (Vec<u8>, Option<Vec<u8>>);

/// From before the time of the tests until 2096. It also holds now, where
/// the OpenMLS of a member reads the clock.
pub fn lifetime() -> Lifetime {
    Lifetime::init(NOW.as_secs() - 3600, 4_000_000_000)
}

pub fn package(client: &CertifiedClient, capabilities: Capabilities) -> KeyPackage {
    let identity = &client.identity;
    KeyPackage::builder()
        .key_package_lifetime(lifetime())
        .leaf_node_capabilities(capabilities)
        .leaf_node_extensions(identity.leaf_extensions.clone())
        .build(
            CIPHERSUITE,
            &client.provider,
            &identity.signer,
            identity.credential.clone(),
        )
        .expect("key package")
        .key_package()
        .clone()
}

/// Starts a group of one with `client`, in the form section 8 asks for:
/// `PublicMessage` for handshakes and no tree in a welcome.
pub fn start(client: &mut CertifiedClient, id: &[u8], context: Extensions<GroupContext>) {
    let config = MlsGroupCreateConfig::builder()
        .ciphersuite(CIPHERSUITE)
        .capabilities(ws_mls::capabilities())
        .lifetime(lifetime())
        .with_leaf_node_extensions(client.identity.leaf_extensions.clone())
        .expect("leaf extensions")
        .with_group_context_extensions(context)
        .wire_format_policy(PURE_PLAINTEXT_WIRE_FORMAT_POLICY)
        .build();
    let group = MlsGroup::new_with_group_id(
        &client.provider,
        &client.identity.signer,
        &config,
        GroupId::from_slice(id),
        client.identity.credential.clone(),
    );
    client.group = Some(group.expect("create group"));
}

pub fn tree(client: &CertifiedClient) -> Vec<u8> {
    let tree = client.group().export_ratchet_tree();
    tree.tls_serialize_detached().expect("serialize tree")
}

/// The signed `GroupInfo` of the client's epoch without an `external_pub`
/// extension, which OpenMLS always adds: the context, no extension, the
/// confirmation tag and the signer.
pub fn group_info(client: &CertifiedClient) -> Vec<u8> {
    let group = client.group().public_group();
    let end = (group.confirmation_tag(), client.leaf_index().u32());
    let content = (group.group_context(), 0_u8, end);
    sign_group_info(
        client,
        &content.tls_serialize_detached().expect("serialize"),
    )
}

pub fn sign_group_info(client: &CertifiedClient, content: &[u8]) -> Vec<u8> {
    let signature = sign_with_label(&client.identity.signer, "GroupInfoTBS", content);
    let signature = VLBytes::new(signature).tls_serialize_detached();
    // The version and the wire format of an `MLSMessage`.
    [&[0, 1, 0, 4], content, &signature.expect("serialize")].concat()
}

/// A commit of `client` that it has not merged, and its welcome.
pub fn commit(
    client: &mut CertifiedClient,
    add: &[KeyPackage],
    remove: &[&CertifiedClient],
) -> Commit {
    let (provider, signer) = (&client.provider, &client.identity.signer);
    let bundle = client
        .group
        .as_mut()
        .expect("in a group")
        .commit_builder()
        .propose_adds(add.to_vec())
        .propose_removals(remove.iter().map(|member| member.leaf_index()))
        .force_self_update(true)
        .load_psks(provider.storage())
        .expect("no pre-shared keys")
        .build(provider.rand(), provider.crypto(), signer, |_| true)
        .expect("commit")
        .stage_commit(provider)
        .expect("stage");
    let welcome = bundle.to_welcome_msg().as_ref().map(serialize);
    (serialize(bundle.commit()), welcome)
}

pub fn drop_pending_commit(client: &mut CertifiedClient) {
    let group = client.group.as_mut().expect("in a group");
    group
        .clear_pending_commit(client.provider.storage())
        .expect("clear");
}

/// Drops the commit and the proposals that wait in the client's group.
pub fn drop_pending(client: &mut CertifiedClient) {
    drop_pending_commit(client);
    let group = client.group.as_mut().expect("in a group");
    group
        .clear_pending_proposals(client.provider.storage())
        .expect("clear");
}

/// Joins with the tree that the hub serves.
pub fn join(client: &mut CertifiedClient, welcome: &[u8], tree: &[u8]) {
    let message = MlsMessageIn::tls_deserialize_exact(welcome).expect("welcome encoding");
    let tree = RatchetTreeIn::tls_deserialize_exact(tree).expect("tree encoding");
    let config = MlsGroupJoinConfig::builder()
        .wire_format_policy(PURE_PLAINTEXT_WIRE_FORMAT_POLICY)
        .build();
    let MlsMessageBodyIn::Welcome(welcome) = message.extract() else {
        panic!("not a welcome");
    };
    let group = StagedWelcome::new_from_welcome(&client.provider, &config, welcome, Some(tree))
        .expect("stage welcome")
        .into_group(&client.provider);
    client.group = Some(group.expect("join group"));
}

/// A proposal of `client` to remove the leaf of `target`.
pub fn removal(client: &mut CertifiedClient, target: LeafNodeIndex) -> Vec<u8> {
    let group = client.group.as_mut().expect("in a group");
    let (message, _) = group
        .propose_remove_member(&client.provider, &client.identity.signer, target)
        .expect("propose");
    serialize(&message)
}

pub fn message(client: &mut CertifiedClient, aad: &[u8]) -> Vec<u8> {
    client
        .group
        .as_mut()
        .expect("in a group")
        .set_aad(aad.to_vec());
    client.send(b"hello")
}

pub fn key_id(client: &CertifiedClient) -> KeyId {
    KeyId::of(client.device_key.verifying_key())
}
