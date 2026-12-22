//! The spike scenario, end to end with the pure post-quantum suite.
//!
//! A creates a group and adds B, who has two devices, then adds C. Everyone
//! sends a message that everyone else decrypts. A removes C. C cannot read
//! what follows, and A and B still can.

mod support;

use support::Client;
use ws_mls::{CIPHERSUITE, ensure_post_quantum};

/// Sends `plaintext` from `sender` and checks that every client in
/// `receivers` decrypts it.
fn send_to_all(sender: &mut Client, receivers: &mut [&mut Client], plaintext: &[u8]) {
    let message = sender.send(plaintext);
    for receiver in receivers.iter_mut() {
        let received = receiver
            .receive(&message)
            .unwrap_or_else(|e| panic!("{:?} failed to decrypt: {e}", receiver.identity));
        assert_eq!(received.as_deref(), Some(plaintext));
    }
}

#[test]
fn three_members_add_message_remove() {
    let mut a = Client::new(b"alice/phone");
    let mut b1 = Client::new(b"bob/phone");
    let mut b2 = Client::new(b"bob/laptop");
    let mut c = Client::new(b"carol/phone");

    // A creates the group.
    a.create_group();
    assert_eq!(a.group().ciphersuite(), CIPHERSUITE);

    // A adds both of B's devices in one commit.
    let (_commit, welcome) = a.add(&[b1.key_package(), b2.key_package()]);
    b1.join(&welcome);
    b2.join(&welcome);

    // A adds C. B's devices process the commit, C joins from the welcome.
    let (commit, welcome) = a.add(&[c.key_package()]);
    b1.receive(&commit).expect("b1 processes add");
    b2.receive(&commit).expect("b2 processes add");
    c.join(&welcome);

    for client in [&a, &b1, &b2, &c] {
        assert_eq!(client.epoch(), 2);
        assert_eq!(client.group().members().count(), 4);
        ensure_post_quantum(client.group()).expect("post-quantum group");
    }

    // B is one user with two leaves. Both carry B's user name in the
    // credential and have keys of their own.
    let bob_leaves: Vec<_> = a
        .group()
        .members()
        .filter(|m| m.credential.serialized_content().starts_with(b"bob/"))
        .collect();
    assert_eq!(bob_leaves.len(), 2);
    assert_ne!(bob_leaves[0].index, bob_leaves[1].index);
    assert_ne!(bob_leaves[0].signature_key, bob_leaves[1].signature_key);
    assert_ne!(bob_leaves[0].encryption_key, bob_leaves[1].encryption_key);

    // Everyone sends, everyone else decrypts.
    send_to_all(&mut a, &mut [&mut b1, &mut b2, &mut c], b"from alice");
    send_to_all(&mut b1, &mut [&mut a, &mut b2, &mut c], b"from bob's phone");
    send_to_all(
        &mut b2,
        &mut [&mut a, &mut b1, &mut c],
        b"from bob's laptop",
    );
    send_to_all(&mut c, &mut [&mut a, &mut b1, &mut b2], b"from carol");

    // A removes C. Keep a copy of C's state from before the removal, as an
    // attacker who stole C's device would.
    let c_index = c.leaf_index();
    let remove = a.remove(&[c_index]);
    b1.receive(&remove).expect("b1 processes remove");
    b2.receive(&remove).expect("b2 processes remove");
    c.receive(&remove).expect("c processes its own removal");
    assert!(!c.is_active(), "c must know it was removed");

    for client in [&a, &b1, &b2] {
        assert_eq!(client.epoch(), 3);
        assert_eq!(client.group().members().count(), 3);
        ensure_post_quantum(client.group()).expect("post-quantum group");
    }

    // A and B keep talking. C cannot decrypt. OpenMLS refuses before it
    // tries: the group is marked as evicted. The cryptographic reason is
    // that the removal commit encrypted the new path secrets to everyone
    // except C, so C never learns the epoch 3 secrets.
    let after = a.send(b"after carol left");
    assert_eq!(
        b1.receive(&after).expect("b1 decrypts").as_deref(),
        Some(&b"after carol left"[..])
    );
    assert_eq!(
        b2.receive(&after).expect("b2 decrypts").as_deref(),
        Some(&b"after carol left"[..])
    );
    let err = c.receive(&after).expect_err("removed member decrypted");
    assert!(err.contains("evicted"), "unexpected error: {err}");

    send_to_all(&mut b2, &mut [&mut a, &mut b1], b"still here");
}

/// A member who never processes the removal stays in epoch 2. OpenMLS
/// rejects the epoch 3 message on its epoch field before any decryption.
/// This test shows that refusal. It does not show that the epoch 2 keys
/// fail to decrypt.
#[test]
fn stale_member_rejects_new_epoch_message() {
    let mut a = Client::new(b"alice/phone");
    let mut b = Client::new(b"bob/phone");
    let mut c = Client::new(b"carol/phone");

    a.create_group();
    let (_commit, welcome) = a.add(&[b.key_package()]);
    b.join(&welcome);
    let (commit, welcome) = a.add(&[c.key_package()]);
    b.receive(&commit).expect("b processes add");
    c.join(&welcome);

    let remove = a.remove(&[c.leaf_index()]);
    b.receive(&remove).expect("b processes remove");

    // C ignores the removal and stays in epoch 2.
    let after = a.send(b"secret");
    assert_eq!(c.epoch(), 2);
    let err = c
        .receive(&after)
        .expect_err("member in epoch 2 accepted an epoch 3 message");
    assert!(
        err.contains("epoch"),
        "expected a refusal on the epoch field, got: {err}"
    );
    assert_eq!(
        b.receive(&after).expect("b decrypts").as_deref(),
        Some(&b"secret"[..])
    );
}

// --- Certified leaf tests ---

use openmls::prelude::{tls_codec::Deserialize as _, *};
use support::{CertifiedClient, lookup_for};
use ws_crypto::{SignatureAlgorithm, SigningKey};
use ws_mls::{verify_all_leaves, verify_staged_commit_leaves};
use ws_protocol::AccountId;
use ws_protocol::UnixTime;
use ws_protocol::post::KeyStatus;

fn test_account(n: u8) -> AccountId {
    let mut bytes = [0u8; 16];
    bytes[15] = n;
    AccountId::from_bytes(bytes)
}

const NOW: UnixTime = UnixTime::from_secs(1_700_000_000);

/// Two devices of two accounts form a group through a key package and a
/// welcome, and each side's check of all leaves passes.
#[test]
fn certified_group_passes_leaf_verification() {
    let mut alice = CertifiedClient::new(test_account(1));
    let mut bob = CertifiedClient::new(test_account(2));

    alice.create_group();
    let (_commit, welcome) = alice.add(&[bob.key_package()]);
    bob.join(&welcome);

    let clients: Vec<&CertifiedClient> = vec![&alice, &bob];
    let lk = lookup_for(&clients);
    verify_all_leaves(alice.group(), &lk, NOW).expect("alice verifies all leaves");
    verify_all_leaves(bob.group(), &lk, NOW).expect("bob verifies all leaves");
    ensure_post_quantum(alice.group()).expect("post-quantum");
    ensure_post_quantum(bob.group()).expect("post-quantum");
}

/// A key package whose leaf signs with `signer`, carries `credential` and,
/// if given, `extensions`.
fn leaf_package(
    signer: &ws_mls::DeviceSigner,
    credential: Credential,
    extensions: Option<&Extensions<LeafNode>>,
) -> KeyPackage {
    let provider = ws_mls::provider().expect("provider");
    let capabilities = Capabilities::new(
        None,
        Some(&[CIPHERSUITE]),
        Some(&[ws_mls::CERTIFICATE_EXTENSION_TYPE]),
        None,
        Some(&[CredentialType::Basic, CredentialType::X509]),
    );
    let mut builder = KeyPackage::builder().leaf_node_capabilities(capabilities);
    if let Some(extensions) = extensions {
        builder = builder.leaf_node_extensions(extensions.clone());
    }
    let credential = CredentialWithKey {
        credential,
        signature_key: signer.public_key(),
    };
    builder
        .build(CIPHERSUITE, &provider, signer, credential)
        .expect("key package")
        .key_package()
        .clone()
}

fn basic(identity: &[u8]) -> Credential {
    BasicCredential::new(identity.to_vec()).into()
}

/// Each leaf a verifier must refuse, with the directory's true answer for
/// the device key that signed its certificate.
#[test]
fn leaf_verification_refusals() {
    let device = |_: ()| SigningKey::generate(SignatureAlgorithm::MlDsa65).expect("random source");
    let (bob, eve) = (test_account(2), test_account(99));
    let (bob_device, eve_device) = (device(()), device(()));
    let identity = |device: &SigningKey, account| {
        ws_mls::new_mls_identity(device, account, NOW).expect("identity")
    };
    let bob_id = identity(&bob_device, bob);
    let bob_other = identity(&bob_device, bob);
    // Eve's device certifies a key under Bob's account.
    let forged = identity(&eve_device, bob);
    // Bob's device certifies a key for Eve's account.
    let misnamed = identity(&bob_device, eve);
    let revoked = KeyStatus::RevokedAt(UnixTime::from_secs(1_699_999_000));
    let bob_name = bob.as_bytes();

    type Refused = fn(&ws_mls::Error) -> bool;
    // The leaf, then what the directory says of the certificate's signer:
    // its key, its account and its standing.
    type Case<'a> = (
        &'a str,
        KeyPackage,
        &'a SigningKey,
        AccountId,
        KeyStatus,
        Option<Refused>,
    );
    let cases: [Case<'_>; 8] = [
        (
            "Bob's own certified leaf",
            leaf_package(
                &bob_id.signer,
                basic(bob_name),
                Some(&bob_id.leaf_extensions),
            ),
            &bob_device,
            bob,
            KeyStatus::Active,
            None,
        ),
        (
            "a credential that is not basic",
            leaf_package(
                &bob_id.signer,
                Credential::new(CredentialType::X509, bob_name.to_vec()),
                Some(&bob_id.leaf_extensions),
            ),
            &bob_device,
            bob,
            KeyStatus::Active,
            Some(|e| matches!(e, ws_mls::Error::NotBasicCredential(_))),
        ),
        (
            "an identity of 15 bytes",
            leaf_package(
                &bob_id.signer,
                basic(&[0; 15]),
                Some(&bob_id.leaf_extensions),
            ),
            &bob_device,
            bob,
            KeyStatus::Active,
            Some(|e| matches!(e, ws_mls::Error::BadIdentityLength(_))),
        ),
        (
            "no certificate extension",
            leaf_package(&bob_id.signer, basic(bob_name), None),
            &bob_device,
            bob,
            KeyStatus::Active,
            Some(|e| matches!(e, ws_mls::Error::MissingCertificateExtension(_))),
        ),
        (
            "Eve's device certifies a key for Bob's account, and the credential names Bob",
            leaf_package(
                &forged.signer,
                basic(bob_name),
                Some(&forged.leaf_extensions),
            ),
            &eve_device,
            eve,
            KeyStatus::Active,
            Some(|e| {
                matches!(
                    e,
                    ws_mls::Error::CertificateInvalid(_, ws_protocol::Error::WrongSigner)
                )
            }),
        ),
        (
            "Bob's device certifies a key for Eve's account, and the credential names Bob",
            leaf_package(
                &misnamed.signer,
                basic(bob_name),
                Some(&misnamed.leaf_extensions),
            ),
            &bob_device,
            bob,
            KeyStatus::Active,
            Some(|e| {
                matches!(
                    e,
                    ws_mls::Error::CertificateInvalid(_, ws_protocol::Error::WrongAccount)
                )
            }),
        ),
        (
            "a certificate for another MLS key than the leaf signs with",
            leaf_package(
                &bob_other.signer,
                basic(bob_name),
                Some(&bob_id.leaf_extensions),
            ),
            &bob_device,
            bob,
            KeyStatus::Active,
            Some(|e| matches!(e, ws_mls::Error::CertificateKeyMismatch(_))),
        ),
        (
            "a revoked device key",
            leaf_package(
                &bob_id.signer,
                basic(bob_name),
                Some(&bob_id.leaf_extensions),
            ),
            &bob_device,
            bob,
            revoked,
            Some(|e| {
                matches!(
                    e,
                    ws_mls::Error::CertificateInvalid(_, ws_protocol::Error::WrongSigner)
                )
            }),
        ),
    ];
    for (what, package, signer_device, signer_account, status, refused) in cases {
        // The directory's answer for the key that signed the certificate.
        let directory = |_: &ws_protocol::KeyId| {
            Some(ws_mls::DeviceKeyAnswer {
                key: signer_device.verifying_key(),
                account: signer_account,
                status,
            })
        };
        let result = ws_mls::verify_leaf(package.leaf_node(), 0, &directory, NOW);
        match (result, refused) {
            (Ok(()), None) => {}
            (Err(e), Some(expected)) => assert!(expected(&e), "{what}: wrong refusal: {e}"),
            (result, _) => panic!("{what}: {result:?}"),
        }
    }

    // A member whose capabilities lack 0xF001 is refused by the guard.
    let plain = ws_mls::DeviceSigner::new(
        SigningKey::generate(SignatureAlgorithm::MlDsa87).expect("random source"),
    )
    .expect("signer");
    let provider = ws_mls::provider().expect("provider");
    let without_capability = KeyPackage::builder()
        .leaf_node_capabilities(Capabilities::new(
            None,
            Some(&[CIPHERSUITE]),
            None,
            None,
            Some(&[CredentialType::Basic]),
        ))
        .build(
            CIPHERSUITE,
            &provider,
            &plain,
            plain.credential(bob_name.to_vec()),
        )
        .expect("key package")
        .key_package()
        .clone();
    let mut alice = CertifiedClient::new(test_account(1));
    alice.create_group();
    alice.add(&[without_capability]);
    let err = ensure_post_quantum(alice.group()).expect_err("should fail");
    assert!(
        matches!(err, ws_mls::Error::NotPostQuantum(ref why) if why.contains("0xF001")),
        "expected NotPostQuantum with 0xF001, got: {err}"
    );
}

/// What `client` holds after it processed `commit` and before it merges.
fn stage(client: &mut CertifiedClient, commit: &[u8]) -> StagedCommit {
    let protocol = MlsMessageIn::tls_deserialize_exact(commit)
        .expect("commit encoding")
        .try_into_protocol_message()
        .expect("protocol message");
    let processed = client
        .group
        .as_mut()
        .expect("in a group")
        .process_message(&client.provider, protocol)
        .expect("process message");
    match processed.into_content() {
        ProcessedMessageContent::StagedCommitMessage(staged) => *staged,
        _ => panic!("expected a staged commit"),
    }
}

/// Every way a leaf enters or changes is checked before the merge: an
/// added member, and the leaf in the committer's own update path.
#[test]
fn staged_commit_leaf_verification() {
    let mut alice = CertifiedClient::new(test_account(1));
    let mut bob = CertifiedClient::new(test_account(2));
    let carol = CertifiedClient::new(test_account(3));
    alice.create_group();
    let (_commit, welcome) = alice.add(&[bob.key_package()]);
    bob.join(&welcome);

    // Bob's check of a staged commit of Alice's, with the true directory.
    let check = |alice: &CertifiedClient, bob: &CertifiedClient, staged: &StagedCommit| {
        let clients = [alice, bob, &carol];
        verify_staged_commit_leaves(staged, &lookup_for(&clients), NOW)
    };
    let merge = |bob: &mut CertifiedClient, staged: StagedCommit| {
        let provider = &bob.provider;
        bob.group
            .as_mut()
            .expect("in a group")
            .merge_staged_commit(provider, staged)
            .expect("merge");
    };

    // A certified member is added.
    let (commit, _welcome) = alice.add(&[carol.key_package()]);
    let staged = stage(&mut bob, &commit);
    check(&alice, &bob, &staged).expect("a certified add passes");
    merge(&mut bob, staged);

    // Alice updates her own leaf in the commit's path and keeps her key.
    let commit = {
        let (provider, signer) = (&alice.provider, &alice.identity.signer);
        let group = alice.group.as_mut().expect("in a group");
        let bundle = group
            .self_update(provider, signer, LeafNodeParameters::builder().build())
            .expect("self update");
        group.merge_pending_commit(provider).expect("merge update");
        support::serialize(&bundle.into_commit())
    };
    let staged = stage(&mut bob, &commit);
    assert!(staged.update_path_leaf_node().is_some());
    check(&alice, &bob, &staged).expect("a path with the certified key passes");
    merge(&mut bob, staged);

    // Alice rotates to a key no device certified. She keeps her own group
    // at the old epoch, so the next commit still fits Bob's.
    let rogue = ws_mls::DeviceSigner::new(
        SigningKey::generate(SignatureAlgorithm::MlDsa87).expect("random source"),
    )
    .expect("signer");
    let commit = {
        let (provider, signer) = (&alice.provider, &alice.identity.signer);
        let group = alice.group.as_mut().expect("in a group");
        let bundle = group
            .self_update_with_new_signer(
                provider,
                signer,
                NewSignerBundle {
                    signer: &rogue,
                    credential_with_key: rogue.credential(alice.account.as_bytes().to_vec()),
                },
                LeafNodeParameters::builder().build(),
            )
            .expect("self update with a new signer");
        group
            .clear_pending_commit(provider.storage())
            .expect("clear");
        support::serialize(&bundle.into_commit())
    };
    let staged = stage(&mut bob, &commit);
    let err = check(&alice, &bob, &staged).expect_err("an uncertified key in the path");
    assert!(
        matches!(err, ws_mls::Error::CertificateKeyMismatch(_)),
        "wrong refusal: {err}"
    );

    // Alice adds a member whose leaf carries no certificate.
    let dave = ws_mls::DeviceSigner::new(
        SigningKey::generate(SignatureAlgorithm::MlDsa87).expect("random source"),
    )
    .expect("signer");
    let uncertified = leaf_package(&dave, basic(test_account(4).as_bytes()), None);
    let (commit, _welcome) = alice.add(&[uncertified]);
    let staged = stage(&mut bob, &commit);
    let err = check(&alice, &bob, &staged).expect_err("an uncertified add");
    assert!(
        matches!(err, ws_mls::Error::MissingCertificateExtension(_)),
        "wrong refusal: {err}"
    );

    // Alice merged that add, so her own group now holds the bad leaf: the
    // check a device runs on a whole tree, after a welcome, refuses it.
    let err = verify_all_leaves(alice.group(), &lookup_for(&[&alice, &bob, &carol]), NOW)
        .expect_err("a tree with an uncertified leaf");
    assert!(
        matches!(err, ws_mls::Error::MissingCertificateExtension(_)),
        "wrong refusal: {err}"
    );
}
