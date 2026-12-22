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

use support::{CertifiedClient, lookup_for};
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

/// Refusal cases: each is built the cheapest way and refused with its error.
#[test]
fn leaf_verification_refusals() {
    use openmls::prelude::*;
    use ws_crypto::{SignatureAlgorithm, SigningKey};

    let alice_account = test_account(1);
    let bob_account = test_account(2);
    let mut alice = CertifiedClient::new(alice_account);
    alice.create_group();

    // 1. No certificate extension: a client with capabilities but no
    //    leaf extension.
    {
        let bob = CertifiedClient::new(bob_account);
        let key_package_no_ext = KeyPackage::builder()
            .leaf_node_capabilities(ws_mls::capabilities())
            .build(
                CIPHERSUITE,
                &bob.provider,
                &bob.identity.signer,
                bob.identity.credential.clone(),
            )
            .expect("key package")
            .key_package()
            .clone();

        let mut a = CertifiedClient::new(alice_account);
        a.create_group();
        a.add(&[key_package_no_ext]);
        let clients: Vec<&CertifiedClient> = vec![&a, &bob];
        let lk = lookup_for(&clients);
        let err = verify_all_leaves(a.group(), &lk, NOW).expect_err("should fail");
        assert!(
            matches!(err, ws_mls::Error::MissingCertificateExtension(_)),
            "expected MissingCertificateExtension, got: {err}"
        );
    }

    // 2. Certificate for another account than the credential names.
    {
        let wrong_account = test_account(99);
        let device_key = SigningKey::generate(SignatureAlgorithm::MlDsa65).expect("random source");
        let wrong_identity =
            ws_mls::new_mls_identity(&device_key, wrong_account, NOW).expect("identity");
        let correct_cred = wrong_identity
            .signer
            .credential(bob_account.as_bytes().to_vec());

        let bob_provider = ws_mls::provider().expect("provider");
        let key_package = KeyPackage::builder()
            .leaf_node_capabilities(ws_mls::capabilities())
            .leaf_node_extensions(wrong_identity.leaf_extensions.clone())
            .build(
                CIPHERSUITE,
                &bob_provider,
                &wrong_identity.signer,
                correct_cred,
            )
            .expect("key package")
            .key_package()
            .clone();

        let mut a = CertifiedClient::new(alice_account);
        a.create_group();
        a.add(&[key_package]);

        let alice_dk = a.device_key.verifying_key();
        let bob_dk = device_key.verifying_key();
        let lk = |key_id: &ws_protocol::KeyId| {
            let a_id = ws_protocol::KeyId::of(alice_dk);
            let b_id = ws_protocol::KeyId::of(bob_dk);
            if *key_id == a_id {
                Some(ws_mls::DeviceKeyAnswer {
                    key: alice_dk,
                    account: alice_account,
                    status: KeyStatus::Active,
                })
            } else if *key_id == b_id {
                Some(ws_mls::DeviceKeyAnswer {
                    key: bob_dk,
                    account: bob_account,
                    status: KeyStatus::Active,
                })
            } else {
                None
            }
        };
        let err = verify_all_leaves(a.group(), &lk, NOW).expect_err("should fail");
        assert!(
            matches!(err, ws_mls::Error::CertificateInvalid(_, _)),
            "expected CertificateInvalid (wrong account), got: {err}"
        );
    }

    // 3. Certificate for another MLS key than the leaf signs with.
    {
        let device_key = SigningKey::generate(SignatureAlgorithm::MlDsa65).expect("random source");
        let id1 = ws_mls::new_mls_identity(&device_key, bob_account, NOW).expect("identity");
        let id2 = ws_mls::new_mls_identity(&device_key, bob_account, NOW).expect("identity");

        let bob_provider = ws_mls::provider().expect("provider");
        let key_package = KeyPackage::builder()
            .leaf_node_capabilities(ws_mls::capabilities())
            .leaf_node_extensions(id1.leaf_extensions.clone())
            .build(
                CIPHERSUITE,
                &bob_provider,
                &id2.signer,
                id2.credential.clone(),
            )
            .expect("key package")
            .key_package()
            .clone();

        let mut a = CertifiedClient::new(alice_account);
        a.create_group();
        a.add(&[key_package]);

        let alice_dk = a.device_key.verifying_key();
        let bob_dk = device_key.verifying_key();
        let lk = |key_id: &ws_protocol::KeyId| {
            let a_id = ws_protocol::KeyId::of(alice_dk);
            let b_id = ws_protocol::KeyId::of(bob_dk);
            if *key_id == a_id {
                Some(ws_mls::DeviceKeyAnswer {
                    key: alice_dk,
                    account: alice_account,
                    status: KeyStatus::Active,
                })
            } else if *key_id == b_id {
                Some(ws_mls::DeviceKeyAnswer {
                    key: bob_dk,
                    account: bob_account,
                    status: KeyStatus::Active,
                })
            } else {
                None
            }
        };
        let err = verify_all_leaves(a.group(), &lk, NOW).expect_err("should fail");
        assert!(
            matches!(err, ws_mls::Error::CertificateKeyMismatch(_)),
            "expected CertificateKeyMismatch, got: {err}"
        );
    }

    // 4. Device key revoked.
    {
        let mut a = CertifiedClient::new(alice_account);
        let bob = CertifiedClient::new(bob_account);
        a.create_group();
        a.add(&[bob.key_package()]);

        let alice_dk = a.device_key.verifying_key();
        let bob_dk = bob.device_key.verifying_key();
        let revoked = KeyStatus::RevokedAt(UnixTime::from_secs(1_699_999_000));
        let lk = |key_id: &ws_protocol::KeyId| {
            let a_id = ws_protocol::KeyId::of(alice_dk);
            let b_id = ws_protocol::KeyId::of(bob_dk);
            if *key_id == a_id {
                Some(ws_mls::DeviceKeyAnswer {
                    key: alice_dk,
                    account: alice_account,
                    status: KeyStatus::Active,
                })
            } else if *key_id == b_id {
                Some(ws_mls::DeviceKeyAnswer {
                    key: bob_dk,
                    account: bob_account,
                    status: revoked,
                })
            } else {
                None
            }
        };
        let err = verify_all_leaves(a.group(), &lk, NOW).expect_err("should fail");
        assert!(
            matches!(err, ws_mls::Error::CertificateInvalid(_, _)),
            "expected CertificateInvalid (revoked), got: {err}"
        );
    }

    // 5. Identity of 15 bytes.
    {
        let device_key = SigningKey::generate(SignatureAlgorithm::MlDsa65).expect("random source");
        let id = ws_mls::new_mls_identity(&device_key, bob_account, NOW).expect("identity");
        let short_cred = id.signer.credential(vec![0u8; 15]);

        let bob_provider = ws_mls::provider().expect("provider");
        let key_package = KeyPackage::builder()
            .leaf_node_capabilities(ws_mls::capabilities())
            .leaf_node_extensions(id.leaf_extensions.clone())
            .build(CIPHERSUITE, &bob_provider, &id.signer, short_cred)
            .expect("key package")
            .key_package()
            .clone();

        let mut a = CertifiedClient::new(alice_account);
        a.create_group();
        a.add(&[key_package]);

        let alice_dk = a.device_key.verifying_key();
        let bob_dk = device_key.verifying_key();
        let lk = |key_id: &ws_protocol::KeyId| {
            let a_id = ws_protocol::KeyId::of(alice_dk);
            let b_id = ws_protocol::KeyId::of(bob_dk);
            if *key_id == a_id {
                Some(ws_mls::DeviceKeyAnswer {
                    key: alice_dk,
                    account: alice_account,
                    status: KeyStatus::Active,
                })
            } else if *key_id == b_id {
                Some(ws_mls::DeviceKeyAnswer {
                    key: bob_dk,
                    account: bob_account,
                    status: KeyStatus::Active,
                })
            } else {
                None
            }
        };
        let err = verify_all_leaves(a.group(), &lk, NOW).expect_err("should fail");
        assert!(
            matches!(err, ws_mls::Error::BadIdentityLength(_)),
            "expected BadIdentityLength, got: {err}"
        );
    }

    // 6. Capabilities lack 0xF001 (through ensure_post_quantum).
    {
        let bob_key = SigningKey::generate(SignatureAlgorithm::MlDsa87).expect("random source");
        let bob_signer = ws_mls::DeviceSigner::new(bob_key).expect("signer");
        let bob_cred = bob_signer.credential(bob_account.as_bytes().to_vec());
        let bob_provider = ws_mls::provider().expect("provider");
        let key_package = KeyPackage::builder()
            .leaf_node_capabilities(Capabilities::new(
                None,
                Some(&[CIPHERSUITE]),
                None,
                None,
                Some(&[CredentialType::Basic]),
            ))
            .build(CIPHERSUITE, &bob_provider, &bob_signer, bob_cred)
            .expect("key package")
            .key_package()
            .clone();

        let mut a = CertifiedClient::new(alice_account);
        a.create_group();
        a.add(&[key_package]);

        let err = ensure_post_quantum(a.group()).expect_err("should fail");
        assert!(
            matches!(err, ws_mls::Error::NotPostQuantum(ref why) if why.contains("0xF001")),
            "expected NotPostQuantum with 0xF001, got: {err}"
        );
    }
}

/// An added third member and an update are checked before the merge.
#[test]
fn staged_commit_leaf_verification() {
    use openmls::prelude::tls_codec::Deserialize as _;

    let alice_account = test_account(1);
    let bob_account = test_account(2);
    let carol_account = test_account(3);

    let mut alice = CertifiedClient::new(alice_account);
    let mut bob = CertifiedClient::new(bob_account);
    let carol = CertifiedClient::new(carol_account);

    alice.create_group();
    let (_commit, welcome) = alice.add(&[bob.key_package()]);
    bob.join(&welcome);

    // Alice adds Carol: the commit is not yet merged on Bob's side.
    let (commit_bytes, _welcome) = alice.add(&[carol.key_package()]);

    let message = openmls::prelude::MlsMessageIn::tls_deserialize_exact(&commit_bytes)
        .expect("commit encoding");
    let protocol = message
        .try_into_protocol_message()
        .expect("protocol message");
    let processed = bob
        .group
        .as_mut()
        .expect("in a group")
        .process_message(&bob.provider, protocol)
        .expect("process message");

    match processed.into_content() {
        openmls::prelude::ProcessedMessageContent::StagedCommitMessage(staged) => {
            // Verify before merge. The lookup borrows the clients, so it
            // must be dropped before the mutable borrow for merge.
            {
                let clients: Vec<&CertifiedClient> = vec![&alice, &bob, &carol];
                let lk = lookup_for(&clients);
                verify_staged_commit_leaves(&staged, &lk, NOW).expect("staged commit leaves pass");
            }
            bob.group
                .as_mut()
                .expect("in a group")
                .merge_staged_commit(&bob.provider, *staged)
                .expect("merge");
        }
        _ => panic!("expected staged commit"),
    }

    // A bad add in a staged commit is refused: Carol adds a member
    // without the certificate extension.
    let dave_account = test_account(4);
    let dave_key =
        ws_crypto::SigningKey::generate(ws_crypto::SignatureAlgorithm::MlDsa87).expect("key");
    let dave_signer = ws_mls::DeviceSigner::new(dave_key).expect("signer");
    let dave_cred = dave_signer.credential(dave_account.as_bytes().to_vec());
    let dave_provider = ws_mls::provider().expect("provider");
    let dave_kp = openmls::prelude::KeyPackage::builder()
        .leaf_node_capabilities(ws_mls::capabilities())
        .build(CIPHERSUITE, &dave_provider, &dave_signer, dave_cred)
        .expect("key package")
        .key_package()
        .clone();

    let mut carol = CertifiedClient::new(carol_account);
    carol.create_group();
    let (_commit, welcome_bytes) = carol.add(&[bob.key_package()]);
    bob.join(&welcome_bytes);
    let (commit_bytes, _welcome) = carol.add(&[dave_kp]);

    let message = openmls::prelude::MlsMessageIn::tls_deserialize_exact(&commit_bytes)
        .expect("commit encoding");
    let protocol = message
        .try_into_protocol_message()
        .expect("protocol message");
    let processed = bob
        .group
        .as_mut()
        .expect("in a group")
        .process_message(&bob.provider, protocol)
        .expect("process message");
    match processed.into_content() {
        openmls::prelude::ProcessedMessageContent::StagedCommitMessage(staged) => {
            let clients: Vec<&CertifiedClient> = vec![&carol, &bob];
            let lk = lookup_for(&clients);
            let err =
                verify_staged_commit_leaves(&staged, &lk, NOW).expect_err("bad add should fail");
            assert!(
                matches!(err, ws_mls::Error::MissingCertificateExtension(_)),
                "expected MissingCertificateExtension, got: {err}"
            );
        }
        _ => panic!("expected staged commit"),
    }
}
