//! What a member accepts in a commit before it merges it.

use crate::support;

use openmls::prelude::{tls_codec::Deserialize as _, *};
use support::{
    CertifiedClient, ENCRYPTION_KEY_AT, NOW, account, lookup_for, serialize, serialize_key_package,
    with_broken_key,
};
use ws_mls::{CERTIFICATE_EXTENSION_TYPE, CIPHERSUITE, DeviceSigner, Error};

/// Alice, Bob and Eve. Alice and Bob share a group.
struct Scene {
    alice: CertifiedClient,
    bob: CertifiedClient,
    eve: CertifiedClient,
}

impl Scene {
    fn new() -> Self {
        let client = |n| CertifiedClient::new(account(n));
        let (mut alice, mut bob, eve) = (client(1), client(2), client(9));
        alice.create_group();
        let (_commit, welcome) = alice.add(&[bob.key_package()]);
        bob.join(&welcome);
        Self { alice, bob, eve }
    }

    /// Alice's check of `commit` by `committer`, with the true directory.
    fn check(&self, committer: &Sender, commit: &StagedCommit) -> Result<(), Error> {
        let clients = [&self.alice, &self.bob, &self.eve];
        let lookup = lookup_for(&clients);
        let crypto = self.alice.provider.crypto();
        ws_mls::verify_staged_commit_leaves(
            self.alice.group(),
            committer,
            commit,
            crypto,
            &lookup,
            NOW,
        )
    }

    /// Alice's check of the commit that `make` makes in her own group,
    /// before she merges it. She drops the commit afterwards.
    fn own(&mut self, make: impl FnOnce(&mut MlsGroup, &CertifiedClient)) -> Result<(), Error> {
        let mut group = self.alice.group.take().expect("in a group");
        make(&mut group, &self.alice);
        let group = self.alice.group.insert(group);
        let committer = Sender::Member(group.own_leaf_index());
        let commit = self.alice.group().pending_commit().expect("a commit");
        let result = self.check(&committer, commit);
        let group = self.alice.group.as_mut().expect("in a group");
        group
            .clear_pending_commit(self.alice.provider.storage())
            .expect("clear");
        result
    }

    fn own_add(&mut self, package: KeyPackage) -> Result<(), Error> {
        self.own(|group, alice| {
            group
                .add_members(&alice.provider, &alice.identity.signer, &[package])
                .expect("add");
        })
    }

    /// Alice's check of a commit she received.
    fn received(&mut self, commit: &[u8]) -> Result<(), Error> {
        let processed = process(&mut self.alice, commit);
        let committer = processed.sender().clone();
        let ProcessedMessageContent::StagedCommitMessage(staged) = processed.into_content() else {
            panic!("not a commit");
        };
        self.check(&committer, &staged)
    }
}

fn process(client: &mut CertifiedClient, message: &[u8]) -> ProcessedMessage {
    let message = MlsMessageIn::tls_deserialize_exact(message)
        .expect("encoding")
        .try_into_protocol_message()
        .expect("protocol message");
    let group = client.group.as_mut().expect("in a group");
    group
        .process_message(&client.provider, message)
        .expect("process")
}

/// Stores the proposal `message` in the client's group.
fn store_proposal(client: &mut CertifiedClient, message: &[u8]) {
    let processed = process(client, message);
    let ProcessedMessageContent::ProposalMessage(proposal) = processed.into_content() else {
        panic!("not a proposal");
    };
    let group = client.group.as_mut().expect("in a group");
    group
        .store_pending_proposal(client.provider.storage(), *proposal)
        .expect("store");
}

/// The capabilities of [`ws_mls::capabilities`] with other suites.
fn capabilities(suites: &[Ciphersuite]) -> Capabilities {
    let extensions = [CERTIFICATE_EXTENSION_TYPE];
    let credentials = [CredentialType::Basic];
    Capabilities::new(
        None,
        Some(suites),
        Some(&extensions),
        None,
        Some(&credentials),
    )
}

fn package(
    client: &CertifiedClient,
    suites: &[Ciphersuite],
    extensions: Extensions<LeafNode>,
) -> KeyPackage {
    let (signer, credential) = (&client.identity.signer, &client.identity.credential);
    KeyPackage::builder()
        .leaf_node_capabilities(capabilities(suites))
        .leaf_node_extensions(extensions)
        .build(CIPHERSUITE, &client.provider, signer, credential.clone())
        .expect("key package")
        .key_package()
        .clone()
}

#[test]
fn an_added_leaf_is_certified_post_quantum_and_usable() {
    let mut scene = Scene::new();
    let eve = &scene.eve;
    let certificate = eve.identity.leaf_extensions.clone();
    let classical = Ciphersuite::MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519;
    let good = eve.key_package();
    let bare = package(eve, &[CIPHERSUITE], Extensions::empty());
    let weak = package(eve, &[CIPHERSUITE, classical], certificate);
    let broken = with_broken_key(
        &serialize_key_package(&good),
        ENCRYPTION_KEY_AT,
        &eve.identity.signer,
    );
    let broken = KeyPackageIn::tls_deserialize_exact(&broken[..])
        .expect("encoding")
        .validate(eve.provider.crypto(), ProtocolVersion::Mls10)
        .expect("OpenMLS takes any bytes as an encryption key");

    assert_eq!(scene.own_add(good), Ok(()));
    assert_eq!(
        scene.own_add(bare),
        Err(Error::MissingCertificateExtension(0))
    );
    assert!(matches!(
        scene.own_add(weak),
        Err(Error::NotPostQuantum(why)) if why.contains("0x0001")
    ));
    assert_eq!(scene.own_add(broken), Err(Error::BadEncryptionKey(0)));
}

/// A commit of `client` that puts `signer`'s key, `credential` and the
/// contents of `leaf` into its leaf. The client does not merge it.
fn rotate(
    client: &mut CertifiedClient,
    signer: &DeviceSigner,
    credential_with_key: CredentialWithKey,
    leaf: LeafNodeParameters,
) -> Vec<u8> {
    let new_signer = NewSignerBundle {
        signer,
        credential_with_key,
    };
    let (provider, old_signer) = (&client.provider, &client.identity.signer);
    let group = client.group.as_mut().expect("in a group");
    let bundle = group
        .self_update_with_new_signer(provider, old_signer, new_signer, leaf)
        .expect("self update");
    group
        .clear_pending_commit(provider.storage())
        .expect("clear");
    serialize(&bundle.into_commit())
}

#[test]
fn a_committer_keeps_its_account_and_a_sound_leaf() {
    let mut scene = Scene::new();
    let bob = scene.bob.leaf_index().u32();
    let leaf = LeafNodeParameters::builder;

    let next = ws_mls::new_mls_identity(&scene.bob.device_key, scene.bob.account, NOW);
    let next = next.expect("identity");
    let certified = || leaf().with_extensions(next.leaf_extensions.clone());
    let credential = || next.credential.clone();
    let commit = rotate(
        &mut scene.bob,
        &next.signer,
        credential(),
        certified().build(),
    );
    assert_eq!(scene.received(&commit), Ok(()));

    let classical = Ciphersuite::MLS_128_DHKEMX25519_AES128GCM_SHA256_Ed25519;
    let weak = certified().with_capabilities(capabilities(&[CIPHERSUITE, classical]));
    let commit = rotate(&mut scene.bob, &next.signer, credential(), weak.build());
    assert!(matches!(
        scene.received(&commit),
        Err(Error::NotPostQuantum(why)) if why.contains("0x0001")
    ));

    // The leaf keeps the certificate of Bob's old key.
    let commit = rotate(&mut scene.bob, &next.signer, credential(), leaf().build());
    assert_eq!(
        scene.received(&commit),
        Err(Error::CertificateKeyMismatch(bob))
    );

    // Eve's own device certified this leaf, so only the change of account
    // is wrong.
    let eve = &scene.eve.identity;
    let eves = leaf().with_extensions(eve.leaf_extensions.clone());
    let commit = rotate(
        &mut scene.bob,
        &eve.signer,
        eve.credential.clone(),
        eves.build(),
    );
    assert_eq!(scene.received(&commit), Err(Error::AccountChanged(bob)));
}

#[test]
fn a_commit_holds_only_adds_and_removes_of_members() {
    let mut scene = Scene::new();
    let bob = scene.bob.leaf_index();
    let commit_pending = |group: &mut MlsGroup, alice: &CertifiedClient| {
        group
            .commit_to_pending_proposals(&alice.provider, &alice.identity.signer)
            .expect("commit");
    };

    let removed = scene.own(|group, alice| {
        group
            .remove_members(&alice.provider, &alice.identity.signer, &[bob])
            .expect("remove");
    });
    assert_eq!(removed, Ok(()));

    // Eve is no member, but her leaf is certified.
    let info = scene
        .alice
        .group()
        .export_group_info(
            scene.alice.provider.crypto(),
            &scene.alice.identity.signer,
            true,
        )
        .expect("group info");
    let MlsMessageBodyIn::GroupInfo(info) =
        MlsMessageIn::tls_deserialize_exact(&serialize(&info)[..])
            .expect("encoding")
            .extract()
    else {
        panic!("not a group info");
    };
    let (eve, provider) = (&scene.eve.identity, &scene.eve.provider);
    let leaf = LeafNodeParameters::builder()
        .with_capabilities(ws_mls::capabilities())
        .with_extensions(eve.leaf_extensions.clone());
    let (_group, commit) = MlsGroup::external_commit_builder()
        .build_group(provider, info, eve.credential.clone())
        .expect("group info")
        .leaf_node_parameters(leaf.build())
        .load_psks(provider.storage())
        .expect("no pre-shared keys")
        .build(provider.rand(), provider.crypto(), &eve.signer, |_| true)
        .expect("external commit")
        .finalize(provider)
        .expect("finalize");
    let commit = serialize(commit.commit());
    assert_eq!(scene.received(&commit), Err(Error::NotAMember));

    let provider = &scene.bob.provider;
    let (update, _reference) = scene
        .bob
        .group
        .as_mut()
        .expect("in a group")
        .propose_self_update(
            provider,
            &scene.bob.identity.signer,
            LeafNodeParameters::default(),
        )
        .expect("propose");
    store_proposal(&mut scene.alice, &serialize(&update));
    assert_eq!(scene.own(commit_pending), Err(Error::ForbiddenProposal));
    let group = scene.alice.group.as_mut().expect("in a group");
    group
        .clear_pending_proposals(scene.alice.provider.storage())
        .expect("clear");

    // Alice makes Eve an external sender, which a member must refuse. She
    // merges it all the same, and Eve then proposes to remove Bob.
    let eve = &scene.eve.identity;
    let sender = ExternalSender::new(eve.signer.public_key(), eve.credential.credential.clone());
    let senders = Extensions::single(Extension::ExternalSenders(vec![sender])).expect("extension");
    let admit = |group: &mut MlsGroup, alice: &CertifiedClient| {
        group
            .update_group_context_extensions(
                &alice.provider,
                senders.clone(),
                &alice.identity.signer,
            )
            .expect("extensions");
    };
    assert_eq!(scene.own(admit), Err(Error::ForbiddenProposal));
    let mut group = scene.alice.group.take().expect("in a group");
    admit(&mut group, &scene.alice);
    group
        .merge_pending_commit(&scene.alice.provider)
        .expect("merge");
    let removal = ExternalProposal::new_remove::<ws_mls::Provider>(
        bob,
        group.group_id().clone(),
        group.epoch(),
        &scene.eve.identity.signer,
        SenderExtensionIndex::new(0),
    )
    .expect("propose");
    scene.alice.group = Some(group);
    store_proposal(&mut scene.alice, &serialize(&removal));
    assert_eq!(scene.own(commit_pending), Err(Error::NotAMember));
}

/// Replaces the key of every parent node in `value`.
fn break_parents(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::Object(fields) => {
            if fields.contains_key("unmerged_leaves") {
                let key = serde_json::json!({ "key": { "vec": vec![0xff_u8; 1568] } });
                fields.insert("encryption_key".to_owned(), key);
            }
            fields.values_mut().for_each(break_parents);
        }
        serde_json::Value::Array(items) => items.iter_mut().for_each(break_parents),
        _ => {}
    }
}

/// OpenMLS takes any bytes as a parent node's key, from a commit's path and
/// from a welcome's tree. The test writes them into what Alice stored: first
/// into the commit she has not merged, then into her tree.
#[test]
fn a_parent_node_with_a_broken_key_is_refused() {
    let mut scene = Scene::new();
    let group_id = scene.alice.group().group_id().clone();
    let break_stored = |alice: &mut CertifiedClient, name: &[u8]| {
        let storage = alice.provider.storage();
        let mut values = storage.values.write().expect("lock");
        let (_, value) = values
            .iter_mut()
            .find(|(key, _)| key.starts_with(name))
            .expect("stored");
        let mut json = serde_json::from_slice(value).expect("JSON");
        break_parents(&mut json);
        *value = serde_json::to_vec(&json).expect("JSON");
        drop(values);
        alice.group = MlsGroup::load(storage, &group_id).expect("load");
    };
    let update = |group: &mut MlsGroup, alice: &CertifiedClient| {
        group
            .self_update(
                &alice.provider,
                &alice.identity.signer,
                LeafNodeParameters::default(),
            )
            .expect("self update");
    };
    assert_eq!(scene.own(update), Ok(()));

    let mut group = scene.alice.group.take().expect("in a group");
    update(&mut group, &scene.alice);
    break_stored(&mut scene.alice, b"GroupState");
    let committer = Sender::Member(group.own_leaf_index());
    let commit = scene.alice.group().pending_commit().expect("a commit");
    assert_eq!(scene.check(&committer, commit), Err(Error::BadParentNode));

    break_stored(&mut scene.alice, b"Tree");
    let clients = [&scene.alice, &scene.bob];
    let all = ws_mls::verify_all_leaves(scene.alice.group(), &lookup_for(&clients), NOW);
    assert_eq!(all, Err(Error::BadParentNode));
}

/// A joiner sees no commit, only the tree that it led to.
#[test]
fn a_tree_with_two_leaves_of_one_device_is_refused() {
    let mut scene = Scene::new();
    let identity = ws_mls::new_mls_identity(&scene.bob.device_key, scene.bob.account, NOW);
    scene.bob.identity = identity.expect("identity");
    scene.alice.add(&[scene.bob.key_package()]);
    let clients = [&scene.alice, &scene.bob];
    let all = ws_mls::verify_all_leaves(scene.alice.group(), &lookup_for(&clients), NOW);
    assert_eq!(all, Err(Error::DeviceTwice));
}
