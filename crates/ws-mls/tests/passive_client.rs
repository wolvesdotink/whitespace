//! Checks a stored group in the suite of ours: a device that only reads joins
//! by the welcome and follows five epochs. The vector has the content of the
//! "passive client" vectors of the MLS working group, which have none for
//! this suite. `tests/vectors/README.md` says what else has read it.
//!
//! Keys and signatures are random, so a new run makes another group. To
//! replace the file after a deliberate change of the format:
//!
//! ```sh
//! WS_MLS_WRITE_VECTORS=1 cargo test -p ws-mls passive_client
//! ```

use openmls::prelude::{
    tls_codec::{Deserialize as _, Serialize as _},
    *,
};
use openmls_traits::storage::StorageProvider as _;
use serde_json::{Value, json};
use ws_crypto::VerifyingKey;
use ws_mls::{
    DeviceKeyAnswer, ensure_post_quantum, verify_all_leaves, verify_staged_commit_leaves,
};
use ws_protocol::{AccountId, KeyId, post::KeyStatus};

use crate::support::{
    CertifiedClient, NOW, account,
    hub::{commit, join, package, start, tree},
};

const FILE: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/vectors/passive-client-mlkem1024-mldsa87.json"
);

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn bytes(text: &Value) -> Vec<u8> {
    let text = text.as_str().expect("a string");
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).expect("hex digit"))
        .collect()
}

/// The members: the index of the leaf and the name of the device.
fn members(group: &MlsGroup, devices: &[Value]) -> Vec<Value> {
    let name = |member: Member| {
        // The credential holds the account.
        let account = json!(hex(member.credential.serialized_content()));
        let device = devices.iter().find(|device| device["account"] == account);
        json!([member.index.u32(), device.expect("a known device")["name"]])
    };
    group.members().map(name).collect()
}

/// What the group is after `commit`, with a message of each of `senders`.
fn epoch(commit: &[u8], devices: &[Value], senders: &mut [&mut CertifiedClient]) -> Value {
    let group = senders[0].group();
    let mut epoch = json!({
        "commit": hex(commit),
        "epoch": group.epoch().as_u64(),
        "epoch_authenticator": hex(group.epoch_authenticator().as_slice()),
        "members": members(group, devices),
    });
    let messages = senders.iter_mut().map(|sender| {
        let plaintext = format!("epoch {} of {}", sender.epoch(), sender.leaf_index());
        let data = [sender.leaf_index().u32() as u8; 32];
        sender
            .group
            .as_mut()
            .expect("in a group")
            .set_aad(data.to_vec());
        json!({
            "message": hex(&sender.send(plaintext.as_bytes())),
            "sender": sender.leaf_index().u32(),
            "authenticated_data": hex(&data),
            "plaintext": hex(plaintext.as_bytes()),
        })
    });
    epoch["messages"] = messages.collect();
    epoch
}

/// A new group of Alice, in which Bob is the device that only reads.
fn generate() -> Value {
    let [mut alice, bob, mut carol] = [1, 2, 3].map(|n| CertifiedClient::new(account(n)));
    let named = [("alice", &alice), ("bob", &bob), ("carol", &carol)];
    let devices = named.map(|(name, client)| {
        let key = client.device_key.verifying_key();
        json!({
            "name": name,
            "account": hex(client.account.as_bytes()),
            "device_key": hex(key.as_bytes()),
        })
    });
    start(&mut alice, &[7; 32], Extensions::empty());
    let merge = |client: &mut CertifiedClient| {
        let group = client.group.as_mut().expect("in a group");
        group.merge_pending_commit(&client.provider).expect("merge");
    };

    let read = package(&bob, ws_mls::capabilities());
    let (first, welcome) = commit(&mut alice, std::slice::from_ref(&read), &[]);
    merge(&mut alice);
    let ratchet_tree = tree(&alice);
    let mut epochs = vec![epoch(&first, &devices, &mut [&mut alice])];

    let (update, _) = commit(&mut alice, &[], &[]);
    merge(&mut alice);
    epochs.push(epoch(&update, &devices, &mut [&mut alice]));

    let add = [package(&carol, ws_mls::capabilities())];
    let (add, for_carol) = commit(&mut alice, &add, &[]);
    merge(&mut alice);
    join(&mut carol, &for_carol.expect("a welcome"), &tree(&alice));
    epochs.push(epoch(&add, &devices, &mut [&mut alice, &mut carol]));

    let (update, _) = commit(&mut carol, &[], &[]);
    merge(&mut carol);
    alice.receive(&update).expect("the commit of Carol");
    epochs.push(epoch(&update, &devices, &mut [&mut carol, &mut alice]));

    let (remove, _) = commit(&mut alice, &[], &[&carol]);
    merge(&mut alice);
    epochs.push(epoch(&remove, &devices, &mut [&mut alice]));

    let hash = read.hash_ref(bob.provider.crypto()).expect("hash");
    let bundle: Option<KeyPackageBundle> = bob.provider.storage().key_package(&hash).expect("read");
    let bundle = serde_json::to_value(bundle.expect("a key package")).expect("serialize");
    let secret = |value: &Value| {
        let key: HpkePrivateKey = serde_json::from_value(value.clone()).expect("a private key");
        hex(&key)
    };
    json!({
        "about": "A group in the MLS cipher suite 0x0022 as one of its members, \
            bob, reads it. See README.md.",
        "regenerate": "WS_MLS_WRITE_VECTORS=1 cargo test -p ws-mls passive_client",
        "devices": devices,
        "key_package": hex(&read.tls_serialize_detached().expect("serialize")),
        "init_private_key": secret(&bundle["private_init_key"]),
        "encryption_private_key": secret(&bundle["private_encryption_key"]["key"]),
        "welcome": hex(&welcome.expect("a welcome")),
        "ratchet_tree": hex(&ratchet_tree),
        "epochs": epochs,
    })
}

/// A device that holds nothing but the key package of `file` and its two
/// private keys.
fn passive_client(file: &Value) -> CertifiedClient {
    let client = CertifiedClient::new(account(2));
    let package = bytes(&file["key_package"]);
    let package = KeyPackageIn::tls_deserialize_exact(package).expect("a key package");
    let crypto = client.provider.crypto();
    let package = package.validate(crypto, ProtocolVersion::Mls10);
    let package = package.expect("a valid key package");
    let secret = |name: &str| HpkePrivateKey::from(bytes(&file[name]));
    let bundle: KeyPackageBundle = serde_json::from_value(json!({
        "key_package": package,
        "private_init_key": secret("init_private_key"),
        "private_encryption_key": { "key": secret("encryption_private_key") },
    }))
    .expect("the serialized form of OpenMLS");
    let hash = package.hash_ref(crypto).expect("hash");
    let stored = client.provider.storage().write_key_package(&hash, &bundle);
    stored.expect("store");
    client
}

#[test]
fn a_device_that_only_reads_follows_the_stored_group() {
    if std::env::var_os("WS_MLS_WRITE_VECTORS").is_some() {
        let mut text = serde_json::to_string_pretty(&generate()).expect("serialize");
        text.push('\n');
        std::fs::write(FILE, text).expect("write the vector");
    }
    let file: Value = serde_json::from_str(&std::fs::read_to_string(FILE).expect("read"))
        .expect("the vector file");
    let devices = file["devices"].as_array().expect("devices");
    let keys: Vec<(AccountId, VerifyingKey)> = devices
        .iter()
        .map(|device| {
            let account = bytes(&device["account"]).try_into().expect("16 bytes");
            let key = VerifyingKey::from_bytes(&bytes(&device["device_key"]));
            (AccountId::from_bytes(account), key.expect("a device key"))
        })
        .collect();
    let lookup = |id: &KeyId| {
        let (account, key) = keys.iter().find(|(_, key)| KeyId::of(key) == *id)?;
        Some(DeviceKeyAnswer {
            key,
            account: *account,
            status: KeyStatus::Active,
        })
    };

    let mut client = passive_client(&file);
    join(
        &mut client,
        &bytes(&file["welcome"]),
        &bytes(&file["ratchet_tree"]),
    );
    let CertifiedClient {
        group, provider, ..
    } = &mut client;
    let group = group.as_mut().expect("in a group");
    let process = |group: &mut MlsGroup, message: &Value| {
        let message = MlsMessageIn::tls_deserialize_exact(bytes(message)).expect("a message");
        let message = message.try_into_protocol_message().expect("a message");
        group.process_message(provider, message).expect("process")
    };

    for (n, epoch) in file["epochs"]
        .as_array()
        .expect("epochs")
        .iter()
        .enumerate()
    {
        // The first commit is the one that the welcome came from.
        if n > 0 {
            let commit = process(group, &epoch["commit"]);
            let sender = commit.sender().clone();
            let ProcessedMessageContent::StagedCommitMessage(staged) = commit.into_content() else {
                panic!("not a commit");
            };
            let crypto = provider.crypto();
            verify_staged_commit_leaves(group, &sender, &staged, crypto, &lookup, NOW)
                .expect("certified leaves");
            group.merge_staged_commit(provider, *staged).expect("merge");
        }
        assert_eq!(epoch["epoch"], group.epoch().as_u64());
        let authenticator = hex(group.epoch_authenticator().as_slice());
        assert_eq!(epoch["epoch_authenticator"], authenticator, "epoch {n}");
        assert_eq!(epoch["members"], json!(members(group, devices)));
        verify_all_leaves(group, &lookup, NOW).expect("certified leaves");
        ensure_post_quantum(group).expect("a post-quantum group");

        for message in epoch["messages"].as_array().expect("messages") {
            let read = process(group, &message["message"]);
            assert_eq!(message["authenticated_data"], hex(read.aad()));
            let Sender::Member(sender) = read.sender() else {
                panic!("not of a member");
            };
            assert_eq!(message["sender"], sender.u32());
            let ProcessedMessageContent::ApplicationMessage(read) = read.into_content() else {
                panic!("not an application message");
            };
            assert_eq!(message["plaintext"], hex(&read.into_bytes()));
        }
    }
}
