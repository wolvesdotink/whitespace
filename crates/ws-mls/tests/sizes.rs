//! Message and key package sizes with the pure post-quantum suite.
//!
//! Run with
//! `cargo test -p ws-mls --release --test sizes -- --include-ignored --nocapture`
//! to print the table for 2, 10 and 100 members. The 100-member case is
//! ignored by default because it takes over a minute in a debug build and
//! about a second in a release build. The numbers are bytes on the wire as TLS-serialized
//! `MLSMessage` structures (RFC 9420, section 6), except the key package,
//! which is the bare `KeyPackage`.
//!
//! How each group is built: A creates it and adds the other N - 1 members
//! in one commit. That leaves the tree as sparse as it gets, because only
//! A's direct path holds keys. Commits in a sparse tree encrypt path secrets
//! to more nodes, so these commit sizes lean high. Only A and the newest
//! member keep state, so the test stays fast for 100 members.

mod support;

use openmls::prelude::tls_codec::Serialize as _;
use support::{CertifiedClient, serialize_key_package};
use ws_protocol::AccountId;

const APPLICATION_PLAINTEXT_LEN: usize = 100;

struct Sizes {
    members: usize,
    key_package: usize,
    add_commit: usize,
    welcome: usize,
    ratchet_tree: usize,
    remove_commit: usize,
    application_overhead: usize,
}

fn test_account(n: u8) -> AccountId {
    let mut bytes = [0u8; 16];
    bytes[15] = n;
    AccountId::from_bytes(bytes)
}

/// Builds a group of `members`, the last of them added in a commit of its
/// own, then removes one member.
fn measure(members: usize) -> Sizes {
    assert!(members >= 2);
    let mut a = CertifiedClient::new(test_account(0));
    a.create_group();

    // Everyone but A and the last member, in one commit.
    let others: Vec<_> = (1..members - 1)
        .map(|i| {
            #[expect(
                clippy::cast_possible_truncation,
                reason = "test with small member counts"
            )]
            let c = CertifiedClient::new(test_account(i as u8));
            c.key_package()
        })
        .collect();
    if !others.is_empty() {
        a.add(&others);
    }

    // The last member: a commit that adds one member to a group of
    // `members - 1`, and the welcome for it.
    #[expect(
        clippy::cast_possible_truncation,
        reason = "test with small member counts"
    )]
    let mut last = CertifiedClient::new(test_account((members - 1) as u8));
    let key_package = last.key_package();
    let key_package_len = serialize_key_package(&key_package).len();
    let (add_commit, welcome) = a.add(&[key_package]);
    last.join(&welcome);
    assert_eq!(a.group().members().count(), members);
    let ratchet_tree = a
        .group()
        .export_ratchet_tree()
        .tls_serialize_detached()
        .expect("serialize tree")
        .len();

    // One application message.
    let message = a.send(&[0x2a; APPLICATION_PLAINTEXT_LEN]);
    assert_eq!(
        last.receive(&message).expect("decrypt").map(|m| m.len()),
        Some(APPLICATION_PLAINTEXT_LEN)
    );

    // A removes one member, the newest one when there is no other.
    let removed = if members > 2 {
        a.group()
            .members()
            .find(|m| m.index != a.leaf_index() && m.index != last.leaf_index())
            .map(|m| m.index)
            .expect("another member")
    } else {
        last.leaf_index()
    };
    let remove_commit = a.remove(&[removed]);
    if removed != last.leaf_index() {
        last.receive(&remove_commit).expect("process remove");
        assert_eq!(last.epoch(), a.epoch());
    }

    Sizes {
        members,
        key_package: key_package_len,
        add_commit: add_commit.len(),
        welcome: welcome.len(),
        ratchet_tree,
        remove_commit: remove_commit.len(),
        application_overhead: message.len() - APPLICATION_PLAINTEXT_LEN,
    }
}

#[expect(clippy::print_stdout, reason = "the table is what this test reports")]
fn print(rows: &[Sizes]) {
    println!(
        "| Members | Key package | Add commit | Welcome | of which ratchet tree | Remove commit | Application overhead |"
    );
    println!("|---:|---:|---:|---:|---:|---:|---:|");
    for row in rows {
        println!(
            "| {} | {} | {} | {} | {} | {} | {} |",
            row.members,
            row.key_package,
            row.add_commit,
            row.welcome,
            row.ratchet_tree,
            row.remove_commit,
            row.application_overhead,
        );
    }
}

/// Checks what does not depend on the group size.
///
/// A key package carries the MLS key certificate (about 5,971 bytes) in
/// the leaf extension. It has two ML-KEM-1024 public keys (the init key
/// and the leaf encryption key), one ML-DSA-87 public key and two
/// ML-DSA-87 signatures, plus about 50 bytes of framing. An application
/// message carries one encrypted ML-DSA-87 signature and about 80 bytes
/// of framing. These values hold as long as the identity in the
/// credential has the same length.
fn check(row: &Sizes) {
    assert_eq!(row.application_overhead, 4_709, "application overhead");
    assert!(row.welcome > row.ratchet_tree);
    // The key package with the certificate is about 21 KB. The exact size
    // depends on the certificate envelope, which carries a 2619-byte
    // payload and a 3310-byte ML-DSA-65 signature.
    assert!(
        row.key_package > 20_000 && row.key_package < 22_000,
        "key package {} not in expected range 20000..22000",
        row.key_package
    );
}

#[test]
fn sizes_2_and_10() {
    let rows: Vec<Sizes> = [2, 10].into_iter().map(measure).collect();
    print(&rows);
    rows.iter().for_each(check);
}

#[test]
#[ignore = "slow in debug builds; run with --release"]
fn sizes_100() {
    let rows = [measure(100)];
    print(&rows);
    rows.iter().for_each(check);
}
