//! The spike scenario, end to end with the pure post-quantum suite.
//!
//! A creates a group and adds B, who has two devices, then adds C. Everyone
//! sends a message that everyone else decrypts. A removes C. C cannot read
//! what follows, and A and B still can.

use crate::support;

use support::{CertifiedClient, NOW, account, lookup_for};
use ws_mls::{CIPHERSUITE, ensure_post_quantum, verify_all_leaves};

/// Sends `plaintext` from `sender` and checks that every client in
/// `receivers` decrypts it.
fn send_to_all(
    sender: &mut CertifiedClient,
    receivers: &mut [&mut CertifiedClient],
    plaintext: &[u8],
) {
    let message = sender.send(plaintext);
    for receiver in receivers.iter_mut() {
        let received = receiver
            .receive(&message)
            .unwrap_or_else(|e| panic!("{:?} failed to decrypt: {e}", receiver.account));
        assert_eq!(received.as_deref(), Some(plaintext));
    }
}

#[test]
fn three_members_add_message_remove() {
    let mut a = CertifiedClient::new(account(1));
    let mut b1 = CertifiedClient::new(account(2));
    let mut b2 = CertifiedClient::new(account(2));
    let mut c = CertifiedClient::new(account(3));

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
        verify_all_leaves(client.group(), &lookup_for(&[&a, &b1, &b2, &c]), NOW)
            .expect("certified leaves");
    }

    // B is one account with two leaves, each with keys of its own.
    let bob_leaves: Vec<_> = a
        .group()
        .members()
        .filter(|m| m.credential.serialized_content() == b1.account.as_bytes())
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
    let mut a = CertifiedClient::new(account(1));
    let mut b = CertifiedClient::new(account(2));
    let mut c = CertifiedClient::new(account(3));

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
