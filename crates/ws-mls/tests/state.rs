//! The sealed state of a device: groups that outlive the process, writes
//! that happen entirely or not at all, and secrets that go.

mod support;

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use openmls::prelude::{
    GroupId, KeyPackageBundle, MlsGroup, MlsMessageIn, ProcessedMessageContent,
    tls_codec::Deserialize as _,
};
use openmls_traits::OpenMlsProvider as _;
use openmls_traits::storage::StorageProvider as _;
use serde_json::Value;
use support::{CertifiedClient, account, serialize};
use ws_crypto::{SymmetricKey, derive_key};
use ws_mls::{Changes, DeviceState, RecordName, Records, StateError};

/// The platform's store: a map in place of a database, whose write is one
/// step.
#[derive(Clone, Default)]
struct Disk(Rc<RefCell<BTreeMap<RecordName, Vec<u8>>>>);

impl Records for Disk {
    fn read(&self, name: &RecordName) -> Result<Option<Vec<u8>>, StateError> {
        Ok(self.0.borrow().get(name).cloned())
    }
}

impl Disk {
    fn write(&self, changes: &Changes) {
        let mut records = self.0.borrow_mut();
        for (name, value) in changes.iter() {
            match value {
                Some(value) => records.insert(*name, value.to_vec()),
                None => records.remove(name),
            };
        }
    }

    /// Every value, opened with the format written out again: a change to it
    /// would lock people out of the stores they have.
    fn values(&self) -> Vec<Value> {
        let seal = derive_key(
            "whitespace/messaging/v1/state-record",
            &[key().export_bytes()],
        );
        let records = self.0.borrow();
        records
            .iter()
            .map(|(name, sealed)| seal.open(sealed, name).expect("a sealed record"))
            .map(|value| serde_json::from_slice(&value).expect("json"))
            .collect()
    }
}

fn key() -> SymmetricKey {
    SymmetricKey::from_random_bytes(&[7; 32])
}

type Device = CertifiedClient<DeviceState<Disk>>;

/// A new device whose identity is on `disk`.
fn device(n: u8, disk: &Disk) -> Device {
    let state = DeviceState::open(&key(), disk.clone()).expect("open");
    let device = CertifiedClient::with_provider(account(n), state);
    device
        .provider
        .set_identity(&device.identity)
        .expect("identity");
    save(&device, disk);
    device
}

fn save(device: &Device, disk: &Disk) {
    let changes = device.provider.changes();
    disk.write(&changes);
    device.provider.saved(&changes);
}

/// Ends the process of `device` and starts it again from `disk`.
fn reopen(device: Device, disk: &Disk) -> Device {
    let group = device.group.as_ref().map(|group| group.group_id().clone());
    let provider = DeviceState::open(&key(), disk.clone()).expect("open");
    let load = |id: GroupId| MlsGroup::load(provider.storage(), &id).expect("load");
    let identity = provider.identity().expect("read").expect("an identity");
    assert_eq!(identity.credential, device.identity.credential);
    assert_eq!(identity.leaf_extensions, device.identity.leaf_extensions);
    Device {
        account: device.account,
        device_key: device.device_key,
        identity,
        group: group.and_then(load),
        provider,
    }
}

/// Alice and Bob in one group, both on disk.
fn pair() -> ((Device, Disk), (Device, Disk)) {
    let disks = (Disk::default(), Disk::default());
    let mut alice = device(1, &disks.0);
    let mut bob = device(2, &disks.1);
    alice.create_group();
    let (_commit, welcome) = alice.add(&[bob.key_package()]);
    bob.join(&welcome);
    save(&alice, &disks.0);
    save(&bob, &disks.1);
    ((alice, disks.0), (bob, disks.1))
}

#[test]
fn a_device_reopened_after_every_step_goes_on() {
    let (disk_a, disk_b) = (Disk::default(), Disk::default());
    let mut alice = device(1, &disk_a);
    alice.create_group();
    save(&alice, &disk_a);
    let mut alice = reopen(alice, &disk_a);

    let bob = device(2, &disk_b);
    let package = bob.key_package();
    save(&bob, &disk_b);
    let mut bob = reopen(bob, &disk_b);

    // Alice stops between the commit she sent and the hub's answer.
    let group = alice.group.as_mut().expect("in a group");
    let (_commit, welcome, _info) = group
        .add_members(&alice.provider, &alice.identity.signer, &[package])
        .expect("add");
    save(&alice, &disk_a);
    let mut alice = reopen(alice, &disk_a);
    let group = alice.group.as_mut().expect("in a group");
    group.merge_pending_commit(&alice.provider).expect("merge");
    save(&alice, &disk_a);

    bob.join(&serialize(&welcome));
    save(&bob, &disk_b);

    for text in [&b"one"[..], b"two"] {
        alice = reopen(alice, &disk_a);
        bob = reopen(bob, &disk_b);
        let message = alice.send(text);
        assert_eq!(bob.receive(&message).expect("read").as_deref(), Some(text));
        let answer = bob.send(text);
        assert_eq!(alice.receive(&answer).expect("read").as_deref(), Some(text));
        save(&alice, &disk_a);
        save(&bob, &disk_b);
    }
}

#[test]
fn a_leave_outlives_the_process_and_is_committed_after_it() {
    let ((mut alice, disk_a), (mut bob, disk_b)) = pair();
    let leaf = bob.leaf_index();
    let group = bob.group.as_mut().expect("in a group");
    let (leave, _) = group
        .propose_remove_member(&bob.provider, &bob.identity.signer, leaf)
        .expect("propose");
    save(&bob, &disk_b);
    let mut bob = reopen(bob, &disk_b);

    let leave = MlsMessageIn::tls_deserialize_exact(serialize(&leave)).expect("decode");
    let leave = leave.try_into_protocol_message().expect("a handshake");
    let group = alice.group.as_mut().expect("in a group");
    let processed = group.process_message(&alice.provider, leave).expect("read");
    let ProcessedMessageContent::ProposalMessage(proposal) = processed.into_content() else {
        panic!("not a proposal");
    };
    group
        .store_pending_proposal(alice.provider.storage(), *proposal)
        .expect("queue");
    save(&alice, &disk_a);
    let mut alice = reopen(alice, &disk_a);

    let group = alice.group.as_mut().expect("in a group");
    let (commit, _, _) = group
        .commit_to_pending_proposals(&alice.provider, &alice.identity.signer)
        .expect("commit");
    group.merge_pending_commit(&alice.provider).expect("merge");
    assert_eq!(group.members().count(), 1);
    bob.receive(&serialize(&commit)).expect("merge the leave");
    assert!(!bob.is_active());
}

#[test]
fn a_write_that_fails_leaves_the_old_state_and_can_be_repeated() {
    let ((mut alice, _), (mut bob, disk)) = pair();
    let carol = CertifiedClient::new(account(3));
    let (commit, _welcome) = alice.add(&[carol.key_package()]);
    let message = alice.send(b"after the commit");

    // The platform refuses the write of the merge, and the process ends.
    bob.receive(&commit).expect("merge");
    let _refused = bob.provider.changes();
    let mut bob = reopen(bob, &disk);
    assert_eq!(bob.epoch(), 1);

    // The second time only the first write fails, and the message arrives
    // while the platform still writes the merge.
    bob.receive(&commit).expect("merge again");
    let _refused = bob.provider.changes();
    let merge = bob.provider.changes();
    let read = bob.receive(&message).expect("read");
    assert_eq!(read.as_deref(), Some(&b"after the commit"[..]));
    disk.write(&merge);
    bob.provider.saved(&merge);
    save(&bob, &disk);
    let mut bob = reopen(bob, &disk);
    assert_eq!(bob.epoch(), 2);
    let again = bob.receive(&message);
    assert!(again.is_err(), "the used message key came back");
}

/// The byte strings of a value that are long enough for a secret.
fn byte_strings(value: &Value) -> Vec<Vec<u64>> {
    match value {
        Value::Array(items) => match items.iter().map(Value::as_u64).collect() {
            Some(bytes) if items.len() >= 32 => vec![bytes],
            Some(_) | None => items.iter().flat_map(byte_strings).collect(),
        },
        Value::Object(fields) => fields.values().flat_map(byte_strings).collect(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => Vec::new(),
    }
}

/// The secrets of the current epoch on `disk`: the epoch and message secrets
/// and the private keys of the tree, apart from the one of the own leaf.
fn epoch_secrets(disk: &Disk, device: &Device) -> Vec<Vec<u64>> {
    let leaf = device.group().own_leaf_node().expect("own leaf");
    let leaf_key = serde_json::to_value(leaf.encryption_key()).expect("json");
    let mut secrets = Vec::new();
    for mut value in disk.values() {
        if value.get("init_secret").is_some() {
            // The one that may stay, see "Deletion" at `DeviceState`.
            value["resumption_psk"].take();
            secrets.extend(byte_strings(&value));
        } else if let Some(messages) = value.get_mut("message_secrets") {
            messages["serialized_context"].take();
            secrets.extend(byte_strings(messages));
        } else if let Some(pairs) = value.get(1).and_then(Value::as_array) {
            for pair in pairs.iter().filter(|pair| pair["public_key"] != leaf_key) {
                secrets.extend(byte_strings(&pair["private_key"]));
            }
        }
    }
    secrets
}

#[test]
fn a_merge_and_a_deleted_group_leave_no_old_secret() {
    let ((mut alice, disk_a), (mut bob, disk_b)) = pair();
    let old_a = epoch_secrets(&disk_a, &alice);
    let old_b = epoch_secrets(&disk_b, &bob);
    for old in [&old_a, &old_b] {
        assert!(old.len() >= 8, "found only {} secrets", old.len());
    }

    let carol = CertifiedClient::new(account(3));
    let (commit, _welcome) = alice.add(&[carol.key_package()]);
    bob.receive(&commit).expect("merge");
    save(&alice, &disk_a);
    save(&bob, &disk_b);
    for (who, disk, old) in [("alice", &disk_a, old_a), ("bob", &disk_b, old_b)] {
        let stored: Vec<_> = disk.values().iter().flat_map(byte_strings).collect();
        let left = old.iter().filter(|secret| stored.contains(secret)).count();
        assert_eq!(left, 0, "{who} keeps secrets of the epoch before");
    }

    // Out of the group, Bob keeps the head and his identity.
    let remove = alice.remove(&[bob.leaf_index()]);
    bob.receive(&remove).expect("merge the removal");
    let group = bob.group.as_mut().expect("in a group");
    group.delete(bob.provider.storage()).expect("delete");
    save(&bob, &disk_b);
    assert_eq!(disk_b.0.borrow().len(), 2);
}

#[test]
fn a_used_key_package_goes_and_a_kept_one_stays_until_it_is_forgotten() {
    for kept in [false, true] {
        let mut bob = device(2, &Disk::default());
        let package = bob.key_package();
        let reference = package.hash_ref(bob.provider.crypto()).expect("reference");
        let stored = |bob: &Device| {
            let package: Option<KeyPackageBundle> =
                bob.provider.key_package(&reference).expect("read");
            package.is_some()
        };
        if kept {
            bob.provider.keep_key_package(&reference).expect("keep");
        }
        let mut alice = CertifiedClient::new(account(1));
        alice.create_group();
        let (_commit, welcome) = alice.add(&[package]);
        bob.join(&welcome);
        assert_eq!(stored(&bob), kept, "after the welcome, kept: {kept}");

        bob.provider.forget_key_package(&reference).expect("forget");
        assert!(!stored(&bob), "after it was forgotten, kept: {kept}");
    }
}

#[test]
fn a_store_that_was_tampered_with_is_refused() {
    let (_, (bob, disk)) = pair();
    let id = bob.group().group_id().clone();
    let load = |key: &SymmetricKey, records| {
        let disk = Disk(Rc::new(RefCell::new(records)));
        let state = DeviceState::open(key, disk)?;
        MlsGroup::load(state.storage(), &id).map(|group| group.is_some())
    };
    let records = disk.0.borrow().clone();
    assert_eq!(load(&key(), records.clone()), Ok(true));

    let other = SymmetricKey::from_random_bytes(&[8; 32]);
    assert_eq!(load(&other, records.clone()), Err(StateError::Refused));

    let mut changed = records.clone();
    for sealed in changed.values_mut() {
        *sealed.last_mut().expect("a tag") ^= 1;
    }
    assert_eq!(load(&key(), changed), Err(StateError::Refused));

    // All but the head, so that the group's own records are what is refused.
    let mut swapped = records;
    let names: Vec<_> = swapped.keys().skip(1).copied().collect();
    let values: Vec<_> = swapped.values().skip(1).cloned().collect();
    swapped.extend(names.into_iter().zip(values.into_iter().rev()));
    assert_eq!(load(&key(), swapped), Err(StateError::Refused));
}
