//! What the hub accepts for a group, with the real messages of its members.

mod support;

use openmls::prelude::{
    tls_codec::{Deserialize as _, Serialize as _, VLBytes},
    *,
};
use support::{
    CertifiedClient, ENCRYPTION_KEY_AT, NOW, account, lookup_for, serialize, serialize_key_package,
    sign_with_label, with_key,
};
use ws_mls::{CIPHERSUITE, CheckedCommit, CommitChange, GroupDevice, HubError, HubGroup};
use ws_protocol::post::KeyStatus;
use ws_protocol::{AccountId, KeyId, UnixTime};

/// A serialized commit and its welcome.
type Commit = (Vec<u8>, Option<Vec<u8>>);

/// From before the time of the tests until 2096. It also holds now, where
/// the OpenMLS of a member reads the clock.
fn lifetime() -> Lifetime {
    Lifetime::init(NOW.as_secs() - 3600, 4_000_000_000)
}

fn client(n: u8) -> CertifiedClient {
    CertifiedClient::new(account(n))
}

fn package(client: &CertifiedClient, capabilities: Capabilities) -> KeyPackage {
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
fn start(client: &mut CertifiedClient, id: &[u8], context: Extensions<GroupContext>) {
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

fn tree(client: &CertifiedClient) -> Vec<u8> {
    let tree = client.group().export_ratchet_tree();
    tree.tls_serialize_detached().expect("serialize tree")
}

/// The signed `GroupInfo` of the client's epoch without an `external_pub`
/// extension, which OpenMLS always adds: the context, no extension, the
/// confirmation tag and the signer.
fn group_info(client: &CertifiedClient) -> Vec<u8> {
    let group = client.group().public_group();
    let end = (group.confirmation_tag(), client.leaf_index().u32());
    let content = (group.group_context(), 0_u8, end);
    sign_group_info(
        client,
        &content.tls_serialize_detached().expect("serialize"),
    )
}

fn sign_group_info(client: &CertifiedClient, content: &[u8]) -> Vec<u8> {
    let signature = sign_with_label(&client.identity.signer, "GroupInfoTBS", content);
    let signature = VLBytes::new(signature).tls_serialize_detached();
    // The version and the wire format of an `MLSMessage`.
    [&[0, 1, 0, 4], content, &signature.expect("serialize")].concat()
}

/// Epoch 0 of `client` with its leaf in the second place of the tree and a
/// blank in the first, with every hash and signature right.
fn behind_a_blank(client: &CertifiedClient) -> (Vec<u8>, Vec<u8>) {
    let hash = |parts: &[&[u8]]| {
        let crypto = client.provider.crypto();
        let hash = crypto.hash(HashType::Sha2_384, &parts.concat());
        hash.expect("hash")
    };
    let leaf = client.group().public_group().leaf(client.leaf_index());
    let leaf = leaf.expect("a leaf").tls_serialize_detached();
    let leaf = leaf.expect("serialize");
    // The kind of a node, the index of a leaf, and whether the node is there
    // (RFC 9420, section 7.8). A hash has its length of 48 before it.
    let blank = hash(&[&[1, 0, 0, 0, 0, 0]]);
    let placed = hash(&[&[1, 0, 0, 0, 1, 1], &leaf]);
    let root = hash(&[&[2, 0, 48], &blank, &[48], &placed]);

    let info = group_info(client);
    let mut content = info[4..info.len() - 4629].to_vec();
    let context = client.group().public_group().group_context();
    let old = context.tree_hash();
    let place = content.windows(48).position(|window| window == old);
    let place = place.expect("the tree hash");
    content[place..place + 48].copy_from_slice(&root);
    *content.last_mut().expect("the signer's leaf") = 1;
    // Two blanks, then a node that is a leaf.
    let nodes = VLBytes::new([&[0, 0, 1, 1], &leaf[..]].concat());
    let tree = nodes.tls_serialize_detached().expect("serialize");
    (sign_group_info(client, &content), tree)
}

/// A commit of `client` that it has not merged, and its welcome.
fn commit(client: &mut CertifiedClient, add: &[KeyPackage], remove: &[&CertifiedClient]) -> Commit {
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

fn drop_pending_commit(client: &mut CertifiedClient) {
    let group = client.group.as_mut().expect("in a group");
    group
        .clear_pending_commit(client.provider.storage())
        .expect("clear");
}

/// Drops the commit and the proposals that wait in the client's group.
fn drop_pending(client: &mut CertifiedClient) {
    drop_pending_commit(client);
    let group = client.group.as_mut().expect("in a group");
    group
        .clear_pending_proposals(client.provider.storage())
        .expect("clear");
}

/// Joins with the tree that the hub serves.
fn join(client: &mut CertifiedClient, welcome: &[u8], tree: &[u8]) {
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
fn removal(client: &mut CertifiedClient, target: LeafNodeIndex) -> Vec<u8> {
    let group = client.group.as_mut().expect("in a group");
    let (message, _) = group
        .propose_remove_member(&client.provider, &client.identity.signer, target)
        .expect("propose");
    serialize(&message)
}

fn message(client: &mut CertifiedClient, aad: &[u8]) -> Vec<u8> {
    client
        .group
        .as_mut()
        .expect("in a group")
        .set_aad(aad.to_vec());
    client.send(b"hello")
}

fn key_id(client: &CertifiedClient) -> KeyId {
    KeyId::of(client.device_key.verifying_key())
}

fn device(client: &CertifiedClient, leaf: u32) -> GroupDevice {
    GroupDevice {
        leaf,
        account: client.account,
        key_id: key_id(client),
        leaving: false,
    }
}

/// The hub as its database holds it: each request loads the stored value,
/// and only an accepted one replaces it.
struct Hub(Vec<u8>);

impl Hub {
    fn create(creator: &CertifiedClient) -> Self {
        let (info, tree) = (group_info(creator), tree(creator));
        let group = HubGroup::create(&creator.device_key_answer(), &info, &tree, NOW);
        Self(group.expect("epoch 0").to_bytes().expect("bytes"))
    }

    fn load(&self) -> HubGroup {
        HubGroup::from_bytes(&self.0).expect("stored group")
    }

    fn check(
        &self,
        sender: &CertifiedClient,
        (commit, welcome): &Commit,
        directory: &[&CertifiedClient],
    ) -> Result<CheckedCommit, HubError> {
        self.load()
            .check_commit(&sender.device_key_answer(), commit, welcome.as_deref(), NOW)?
            .certify(&lookup_for(directory))
    }

    fn commit(
        &mut self,
        sender: &mut CertifiedClient,
        commit: &Commit,
        directory: &[&CertifiedClient],
    ) -> CommitChange {
        let checked = self.check(sender, commit, directory).expect("accepted");
        self.0 = checked.next.to_bytes().expect("bytes");
        let group = sender.group.as_mut().expect("in a group");
        group
            .merge_pending_commit(&sender.provider)
            .expect("merge own commit");
        checked.change
    }

    /// Asserts that the hub and every member have the same tree and epoch.
    fn agrees_with(&self, epoch: u64, members: &[&CertifiedClient]) {
        let hub = self.load();
        assert_eq!(hub.epoch(), epoch);
        assert_eq!(hub.devices().expect("devices").len(), members.len());
        for member in members {
            assert_eq!(member.epoch(), epoch);
            let context = member.group().public_group().group_context();
            assert_eq!(context.tree_hash(), hub.tree_hash());
        }
    }
}

fn accounts<const N: usize>(numbers: [u8; N]) -> Vec<AccountId> {
    numbers.map(account).to_vec()
}

#[test]
fn the_hub_follows_a_group_through_its_life() {
    let (mut alice, mut bob, mut tablet, mut carol, mut phone) =
        (client(1), client(2), client(2), client(3), client(3));
    let own = ws_mls::capabilities;
    start(&mut alice, &[7; 32], Extensions::empty());
    let mut hub = Hub::create(&alice);
    assert_eq!(hub.load().group_id(), [7; 32]);
    hub.agrees_with(0, &[&alice]);

    let packages = [&bob, &tablet, &carol].map(|client| package(client, own()));
    let add = commit(&mut alice, &packages, &[]);
    let change = hub.commit(&mut alice, &add, &[&bob, &tablet, &carol]);
    assert_eq!(
        change,
        CommitChange {
            added: vec![device(&bob, 1), device(&tablet, 2), device(&carol, 3)],
            new_accounts: accounts([2, 3]),
            removed: vec![],
        }
    );
    let (welcome, tree) = (add.1.expect("welcome"), hub.load().tree().expect("tree"));
    for joiner in [&mut bob, &mut tablet, &mut carol] {
        join(joiner, &welcome, &tree);
    }
    hub.agrees_with(1, &[&alice, &bob, &tablet, &carol]);

    let empty = commit(&mut bob, &[], &[]);
    let change = hub.commit(&mut bob, &empty, &[]);
    assert!(change.added.is_empty() && change.removed.is_empty());
    for member in [&mut alice, &mut tablet, &mut carol] {
        member.receive(&empty.0).expect("commit");
    }
    hub.agrees_with(2, &[&alice, &bob, &tablet, &carol]);

    // Carol's phone takes the place of the device she lost.
    let replace = commit(&mut bob, &[package(&phone, own())], &[&carol]);
    let change = hub.commit(&mut bob, &replace, &[&phone]);
    assert_eq!(
        change,
        CommitChange {
            added: vec![device(&phone, 3)],
            new_accounts: vec![],
            removed: vec![device(&carol, 3)],
        }
    );
    let tree = hub.load().tree().expect("tree");
    join(&mut phone, &replace.1.expect("welcome"), &tree);
    for member in [&mut alice, &mut tablet] {
        member.receive(&replace.0).expect("commit");
    }
    hub.agrees_with(3, &[&alice, &bob, &tablet, &phone]);

    let before = commit(&mut alice, &[], &[]);
    drop_pending(&mut alice);
    let leaves = [bob.leaf_index(), tablet.leaf_index()];
    let leave = leaves.map(|leaf| removal(&mut bob, leaf));
    let mut group = hub.load();
    group
        .leave(&key_id(&bob), &[&leave[0], &leave[1]])
        .expect("leave");
    hub.0 = group.to_bytes().expect("bytes");
    let leaving = hub.load().devices().expect("devices");
    let leaving: Vec<_> = leaving.iter().map(|device| device.leaving).collect();
    assert_eq!(leaving, [false, true, true, false]);

    // The group goes on only without Bob, and takes nothing more from him.
    let refused = hub.check(&alice, &before, &[]).err();
    assert_eq!(refused, Some(HubError::EpochConflict));
    let empty = commit(&mut tablet, &[], &[]);
    let refused = hub.check(&tablet, &empty, &[]).err();
    assert_eq!(refused, Some(HubError::NotAMember));
    for messages in [&[&leave[0][..], &leave[1]][..], &[]] {
        let refused = hub.load().leave(&key_id(&bob), messages);
        assert_eq!(refused, Err(HubError::NotAMember));
    }

    for proposal in &leave {
        alice.receive(proposal).expect("proposal");
        phone.receive(proposal).expect("proposal");
    }
    let back = commit(&mut alice, &[package(&bob, own())], &[]);
    drop_pending_commit(&mut alice);
    let back = hub.check(&alice, &back, &[&bob]).expect("accepted");
    assert_eq!(back.change.new_accounts, accounts([2]));
    let removal = commit(&mut alice, &[], &[]);
    let change = hub.commit(&mut alice, &removal, &[]);
    let gone = [device(&bob, 1), device(&tablet, 2)];
    let gone = gone.map(|device| GroupDevice {
        leaving: true,
        ..device
    });
    assert_eq!(change.removed, gone);
    phone.receive(&removal.0).expect("commit");
    hub.agrees_with(4, &[&alice, &phone]);
}

/// Alice and Bob in one group, each at its current epoch.
fn pair() -> (Hub, CertifiedClient, CertifiedClient) {
    let (mut alice, mut bob) = (client(1), client(2));
    start(&mut alice, &[7; 32], Extensions::empty());
    let mut hub = Hub::create(&alice);
    let add = commit(&mut alice, &[package(&bob, ws_mls::capabilities())], &[]);
    hub.commit(&mut alice, &add, &[&bob]);
    let tree = hub.load().tree().expect("tree");
    join(&mut bob, &add.1.expect("welcome"), &tree);
    (hub, alice, bob)
}

/// A commit of `client` that gives its leaf the key, the account and the
/// certificate of `identity`.
fn rotate(
    client: &mut CertifiedClient,
    identity: &ws_mls::MlsIdentity,
    capabilities: Capabilities,
) -> Commit {
    let new_signer = NewSignerBundle {
        signer: &identity.signer,
        credential_with_key: identity.credential.clone(),
    };
    let leaf = LeafNodeParameters::builder()
        .with_capabilities(capabilities)
        .with_extensions(identity.leaf_extensions.clone());
    let (provider, signer) = (&client.provider, &client.identity.signer);
    let group = client.group.as_mut().expect("in a group");
    let bundle = group
        .self_update_with_new_signer(provider, signer, new_signer, leaf.build())
        .expect("self update");
    let commit = serialize(bundle.commit());
    drop_pending(client);
    (commit, None)
}

/// Capabilities that name one extension type more than ours.
fn wide() -> Capabilities {
    let extensions = [
        ws_mls::CERTIFICATE_EXTENSION_TYPE,
        ExtensionType::Unknown(0xF002),
    ];
    let credentials = [CredentialType::Basic];
    Capabilities::new(
        None,
        Some(&[CIPHERSUITE]),
        Some(&extensions),
        None,
        Some(&credentials),
    )
}

/// A commit of `alice`, who shares a group with `bob` alone, whose path has
/// bytes that are no ML-KEM-1024 key, with every hash and signature right.
/// OpenMLS makes no such commit, so this writes into the message: 54 bytes
/// before the leaf, then the path's one node, then the signature and two tags.
fn with_broken_path_key(alice: &CertifiedClient, bob: &CertifiedClient, commit: &Commit) -> Commit {
    let (mut bytes, group) = (commit.0.clone(), alice.group().public_group());
    let vector = |bytes: &[u8]| {
        let vector = VLBytes::new(bytes.to_vec());
        vector.tls_serialize_detached().expect("serialize")
    };
    let hash = |input: Vec<u8>| {
        let crypto = alice.provider.crypto();
        crypto.hash(HashType::Sha2_384, &input).expect("hash")
    };
    let sibling = group.leaf(bob.leaf_index()).expect("a leaf");
    let sibling = sibling.tls_serialize_detached().expect("serialize");
    let sibling = hash([&[1, 0, 0, 0, 1, 1], &sibling[..]].concat());
    let parent_hash = |key: &[u8]| hash([&vector(key), &[0][..], &vector(&sibling)].concat());

    // An ML-DSA-87 signature has 4627 bytes, a key and an ML-KEM-1024
    // ciphertext 1568, a sealed path secret 64, each after 2 for the length.
    let content_end = bytes.len() - 98 - 4629;
    let key_end = content_end - 2 - 1570 - 66;
    let key = key_end - 1568..key_end;
    let leaf_end = key.start - 4;
    let old = parent_hash(&bytes[key.clone()]);
    let place = bytes.windows(48).position(|window| window == old);
    let place = place.expect("the parent hash");
    bytes[key.clone()].fill(0xff);
    let new = parent_hash(&bytes[key]);
    bytes[place..place + 48].copy_from_slice(&new);

    let signer = &alice.identity.signer;
    let id = vector(group.group_id().as_slice());
    let leaf = [&bytes[54..leaf_end - 4629], &id, &[0; 4]].concat();
    let signature = sign_with_label(signer, "LeafNodeTBS", &leaf);
    bytes[leaf_end - 4627..leaf_end].copy_from_slice(&signature);
    let context = group.group_context().tls_serialize_detached();
    let content = [&bytes[..content_end], &context.expect("serialize")].concat();
    let signature = sign_with_label(signer, "FramedContentTBS", &content);
    bytes[content_end + 2..content_end + 4629].copy_from_slice(&signature);
    (bytes, None)
}

fn code<T>(result: Result<T, HubError>) -> &'static str {
    let refused = result.err().expect("refused");
    refused.code().expect("a code")
}

/// A group context that lets `client` send proposals from outside.
fn open_to(client: &CertifiedClient) -> Extensions<GroupContext> {
    let (signer, credential) = (&client.identity.signer, &client.identity.credential);
    let sender = ExternalSender::new(signer.public_key(), credential.credential.clone());
    Extensions::single(Extension::ExternalSenders(vec![sender])).expect("extension")
}

#[test]
fn a_refused_commit_has_the_code_of_its_fault() {
    let own = ws_mls::capabilities;
    let (hub, mut alice, mut bob) = pair();
    let (eve, carol) = (client(9), client(3));
    let check = |sender, commit: &Commit| code(hub.check(sender, commit, &[&eve, &carol]));

    let other = commit(&mut alice, &[package(&carol, own())], &[]);
    drop_pending(&mut alice);
    let wide_package = commit(&mut alice, &[package(&carol, wide())], &[]);
    drop_pending(&mut alice);
    let next = |device: &CertifiedClient, account| {
        ws_mls::new_mls_identity(&device.device_key, account, NOW).expect("identity")
    };
    let (alices, lent) = (next(&alice, alice.account), next(&eve, alice.account));
    let new_key = rotate(&mut alice, &alices, own());
    hub.check(&alice, &new_key, &[]).expect("accepted");
    let wide_leaf = rotate(&mut alice, &alices, wide());
    let certified_by_eve = rotate(&mut alice, &lent, own());
    let given_to_eve = rotate(&mut alice, &eve.identity, own());
    let (provider, signer) = (&alice.provider, &alice.identity.signer);
    let group = alice.group.as_mut().expect("in a group");
    let (opened, ..) = group
        .update_group_context_extensions(provider, open_to(&eve), signer)
        .expect("extensions");
    let external_sender = (serialize(&opened), None);
    drop_pending(&mut alice);
    let leaf = alice.leaf_index();
    bob.receive(&removal(&mut alice, leaf)).expect("proposal");
    let of_a_proposal_past_the_hub = commit(&mut bob, &[], &[]);
    drop_pending(&mut alice);

    let empty = commit(&mut alice, &[], &[]);
    let broken_path_key = with_broken_path_key(&alice, &bob, &empty);
    drop_pending(&mut alice);

    let good = commit(&mut alice, &[package(&carol, own())], &[]);
    let (bytes, welcome) = good.clone();
    // Two tags of 49 bytes follow the signature.
    let mut forged = good.clone();
    let inside = bytes.len() - 200;
    forged.0[inside] ^= 1;
    // In 2096 the leaves of the group stay, and a new one is too old.
    let at = |commit: &Commit| {
        let (sender, now) = (
            alice.device_key_answer(),
            UnixTime::from_secs(4_000_000_001),
        );
        let group = hub.load();
        let commit = group.check_commit(&sender, &commit.0, commit.1.as_deref(), now)?;
        commit.certify(&lookup_for(&[&carol]))
    };
    at(&new_key).expect("accepted");
    assert_eq!(code(at(&good)), "malformed");
    let mut of_a_revoked_device = alice.device_key_answer();
    of_a_revoked_device.status = KeyStatus::RevokedAt(NOW);
    let revoked = hub.load();
    let revoked = revoked.check_commit(&of_a_revoked_device, &new_key.0, None, NOW);
    assert_eq!(code(revoked), "not_a_member");
    let without_welcome = (bytes.clone(), None);
    // The suite follows the version and the wire format.
    let mut classical = welcome.clone().expect("welcome");
    classical[4..6].copy_from_slice(&[0, 1]);
    let with_a_classical_welcome = (bytes.clone(), Some(classical));
    // It names no key package and has one byte of group info.
    let suite = u16::from(CIPHERSUITE).to_be_bytes();
    let for_nobody = [&[0, 1, 0, 3][..], &suite, &[0, 1, 0]].concat();
    let with_an_empty_welcome = (new_key.0.clone(), Some(for_nobody));
    let with_another_welcome = (bytes.clone(), other.1);
    let with_a_welcome_for_nobody = (new_key.0, welcome);
    let too_long = (vec![0; 1024 * 1024 + 1], None);
    let welcome_too_long = (bytes, Some(vec![0; 256 * 1024 + 1]));
    let mut later = Hub(hub.0.clone());
    later.commit(&mut alice, &good, &[&carol]);
    let ahead = commit(&mut alice, &[], &[]);

    assert_eq!(code(later.check(&alice, &good, &[])), "epoch_conflict");
    assert_eq!(check(&alice, &ahead), "future_epoch");
    assert_eq!(check(&bob, &good), "not_a_member");
    assert_eq!(check(&alice, &forged), "bad_signature");
    assert_eq!(check(&alice, &too_long), "over_limit");
    assert_eq!(check(&alice, &welcome_too_long), "over_limit");
    assert_eq!(check(&alice, &without_welcome), "malformed");
    assert_eq!(check(&alice, &with_another_welcome), "malformed");
    assert_eq!(check(&alice, &with_a_welcome_for_nobody), "malformed");
    assert_eq!(check(&alice, &with_an_empty_welcome), "malformed");
    let classical = check(&alice, &with_a_classical_welcome);
    assert_eq!(classical, "post_quantum_guard");
    assert_eq!(check(&bob, &of_a_proposal_past_the_hub), "malformed");
    assert_eq!(check(&alice, &broken_path_key), "malformed");
    assert_eq!(check(&alice, &external_sender), "forbidden_proposal");
    assert_eq!(check(&alice, &wide_package), "post_quantum_guard");
    assert_eq!(check(&alice, &wide_leaf), "post_quantum_guard");
    assert_eq!(check(&alice, &given_to_eve), "wrong_account");
    assert_eq!(check(&alice, &certified_by_eve), "wrong_signer");
    // The directory does not list the device that the commit adds.
    assert_eq!(code(hub.check(&alice, &good, &[])), "wrong_signer");
}

#[test]
fn no_new_leaf_takes_the_key_of_a_parent_node() {
    let own = ws_mls::capabilities;
    let (mut hub, mut alice, mut bob) = pair();
    let (mut carol, dave) = (client(3), client(4));
    let add = commit(&mut alice, &[package(&carol, own())], &[]);
    hub.commit(&mut alice, &add, &[&carol]);
    bob.receive(&add.0).expect("commit");
    let tree = hub.load().tree().expect("tree");
    join(&mut carol, &add.1.expect("welcome"), &tree);

    // Carol's own path leaves the node above Alice and Bob as it is.
    let group = carol.group().public_group();
    let (_, parent) = group.treesync().full_parents().next().expect("a parent");
    let parent = parent.tls_serialize_detached().expect("serialize");
    let package = serialize_key_package(&package(&dave, own()));
    let signer = &dave.identity.signer;
    let package = with_key(&package, ENCRYPTION_KEY_AT, &parent[2..1570], signer);
    let package = KeyPackageIn::tls_deserialize_exact(package).expect("package");
    let crypto = dave.provider.crypto();
    let package = package.validate(crypto, ProtocolVersion::Mls10);
    let copied = commit(&mut carol, &[package.expect("valid alone")], &[]);
    alice.receive(&copied.0).expect("OpenMLS takes the commit");
    assert_eq!(code(hub.check(&carol, &copied, &[&dave])), "malformed");
}

#[test]
fn a_commit_adds_at_most_32_devices_and_a_group_holds_100() {
    let mut alice = client(1);
    start(&mut alice, &[7; 32], Extensions::empty());
    let mut hub = Hub::create(&alice);
    let guests: Vec<_> = (0..100).map(|_| client(2)).collect();
    let guests: Vec<_> = guests.iter().collect();
    let packages = guests.iter().map(|g| package(g, ws_mls::capabilities()));
    let packages: Vec<_> = packages.collect();

    let many = commit(&mut alice, &packages[..33], &[]);
    assert_eq!(code(hub.check(&alice, &many, &guests)), "over_limit");
    drop_pending(&mut alice);
    for range in [0..32, 32..64, 64..96, 96..99] {
        let add = commit(&mut alice, &packages[range], &[]);
        hub.commit(&mut alice, &add, &guests);
    }
    let last = commit(&mut alice, &packages[99..], &[]);
    assert_eq!(code(hub.check(&alice, &last, &guests)), "group_full");
}

#[test]
fn a_group_starts_with_the_creators_leaf_alone() {
    let (mut alice, eve) = (client(1), client(9));
    let create = |creator: &CertifiedClient, (info, tree): &(Vec<u8>, Vec<u8>)| {
        code(HubGroup::create(
            &creator.device_key_answer(),
            info,
            tree,
            NOW,
        ))
    };
    let epoch = |client: &CertifiedClient| (group_info(client), tree(client));

    start(&mut alice, &[7; 31], Extensions::empty());
    assert_eq!(create(&alice, &epoch(&alice)), "malformed");
    start(&mut alice, &[7; 32], open_to(&eve));
    assert_eq!(create(&alice, &epoch(&alice)), "post_quantum_guard");

    start(&mut alice, &[8; 32], Extensions::empty());
    let (info, tree) = epoch(&alice);
    let (crypto, signer) = (alice.provider.crypto(), &alice.identity.signer);
    let external_pub = alice.group().export_group_info(crypto, signer, false);
    let external_pub = serialize(&external_pub.expect("group info"));
    assert_eq!(create(&alice, &(external_pub, tree.clone())), "malformed");
    assert_eq!(create(&alice, &behind_a_blank(&alice)), "malformed");
    let long = vec![0; 256 * 1024 + 1];
    assert_eq!(create(&alice, &(long.clone(), tree.clone())), "over_limit");
    assert_eq!(create(&alice, &(info.clone(), long)), "over_limit");
    let mut forged = info.clone();
    *forged.last_mut().expect("a signature") ^= 1;
    assert_eq!(create(&alice, &(forged, tree.clone())), "bad_signature");
    assert_eq!(create(&eve, &(info.clone(), tree)), "wrong_signer");

    let update = commit(&mut alice, &[], &[]);
    Hub::create(&alice).commit(&mut alice, &update, &[]);
    let (_, later_tree) = epoch(&alice);
    assert_eq!(create(&alice, &(info, later_tree)), "malformed");
    assert_eq!(create(&alice, &epoch(&alice)), "malformed");
}

#[test]
fn a_leave_holds_the_leaves_of_the_sender_alone() {
    let (hub, mut alice, mut bob) = pair();
    let (bobs, first, second) = (key_id(&bob), alice.leaf_index(), bob.leaf_index());
    let leave = |messages: &[&[u8]]| code(hub.load().leave(&bobs, messages));

    let own = removal(&mut bob, second);
    hub.load().leave(&bobs, &[&own]).expect("leave");
    assert_eq!(leave(&[]), "malformed");
    assert_eq!(leave(&[&vec![0; 32 * 1024 + 1]]), "over_limit");
    assert_eq!(leave(&[&removal(&mut bob, first)]), "forbidden_proposal");
    assert_eq!(leave(&[&removal(&mut alice, second)]), "not_a_member");
    drop_pending(&mut bob);
    assert_eq!(leave(&[&commit(&mut bob, &[], &[]).0]), "malformed");
}

#[test]
fn an_application_message_is_of_this_epoch_and_has_a_commitment() {
    let (_, mut alice, _) = pair();
    let check = |epoch, message: &[u8]| HubGroup::check_application(&[7; 32], epoch, message);

    let hello = message(&mut alice, &[5; 32]);
    assert_eq!(check(1, &hello), Ok([5; 32]));
    assert_eq!(code(check(2, &hello)), "stale_epoch");
    assert_eq!(code(check(0, &hello)), "future_epoch");
    let other_group = HubGroup::check_application(&[8; 32], 1, &hello);
    assert_eq!(code(other_group), "malformed");
    let short = message(&mut alice, &[5; 31]);
    assert_eq!(code(check(1, &short)), "malformed");
    assert_eq!(code(check(1, &vec![0; 256 * 1024 + 1])), "over_limit");
    let handshake = commit(&mut alice, &[], &[]);
    assert_eq!(code(check(1, &handshake.0)), "malformed");
}

#[test]
fn a_broken_stored_value_is_an_error_of_the_hub() {
    let (Hub(bytes), ..) = pair();
    let mut flipped = bytes.clone();
    flipped[bytes.len() / 2] ^= 1;
    for broken in [&[][..], &bytes[..32], &bytes[..bytes.len() - 1], &flipped] {
        let error = HubGroup::from_bytes(broken).err().expect("refused");
        assert_eq!((error, error.code()), (HubError::BrokenState, None));
    }
}
