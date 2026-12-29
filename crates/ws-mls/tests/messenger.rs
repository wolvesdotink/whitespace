//! Devices that talk through the checks of the hub, each with its own disk.
//! After every write the process of the device ends and starts again.

use crate::support;

use std::collections::VecDeque;
use std::mem::take;
use std::slice::from_ref;

use openmls::group::LeafNodeLifetimePolicy;
use openmls::prelude::{
    Extensions, GroupId, KeyPackageIn, LeafNodeIndex, LeafNodeParameters, MlsGroup,
    OpenMlsProvider as _, ProtocolVersion,
    tls_codec::{Deserialize as _, Serialize as _},
};
use openmls_traits::storage::{CURRENT_VERSION, Entity, StorageProvider as _, traits};
use serde::{Deserialize, Serialize};
use support::disk::Disk;
use support::{NOW, account, serialize};
use ws_crypto::{SignatureAlgorithm, SigningKey, SymmetricKey};
use ws_mls::{
    Basis, Content, Device, DeviceKeyAnswer, DeviceSigner, DeviceState, DirectoryAnswer, Error,
    HubError, HubGroup, MOST_PACKAGES, Messenger, MessengerError, Outcome, Replaces, Request,
    StateError, Unsaved,
};
use ws_protocol::message::{Message, MessageContent, MessageId, frank};
use ws_protocol::{Error as Invalid, KeyId, UnixTime, post::KeyStatus};

fn state(disk: &Disk) -> DeviceState<Disk> {
    let key = SymmetricKey::from_random_bytes(&[7; 32]);
    DeviceState::open(&key, disk.clone()).expect("open")
}

/// The secrets of an epoch, which OpenMLS shows to nobody but the store.
#[derive(Serialize, Deserialize)]
struct Secrets(serde_json::Value);

impl Entity<CURRENT_VERSION> for Secrets {}
impl traits::GroupEpochSecrets<CURRENT_VERSION> for Secrets {}

struct Phone {
    me: Device,
    key: SigningKey,
    /// What the directory says of the key, `None` when it was not asked.
    listed: Option<KeyStatus>,
    /// The directory was asked and lists no such key.
    unlisted: bool,
    disk: Disk,
    /// The number of the last entry of its queue.
    last: u64,
    /// What waits in its queue, with the time the hub received it.
    queue: VecDeque<(UnixTime, Content)>,
}

/// Phones and the last conversation that one of them started, the hub's state
/// of it, the time, whether the hub calls the conversation a group, and what it
/// says that this one replaces.
struct World(
    Vec<Phone>,
    [u8; 32],
    Vec<u8>,
    UnixTime,
    bool,
    Option<Replaces>,
);

fn at(second: u64) -> UnixTime {
    UnixTime::from_secs(NOW.as_secs() + second)
}

impl World {
    fn new<const N: usize>(accounts: [u8; N]) -> Self {
        let phone = |n| {
            let key = SigningKey::generate(SignatureAlgorithm::MlDsa65).expect("random source");
            let key_id = KeyId::of(key.verifying_key());
            let account = account(n);
            Phone {
                me: Device { account, key_id },
                key,
                listed: Some(KeyStatus::Active),
                unlisted: false,
                disk: Disk::default(),
                last: 0,
                queue: VecDeque::new(),
            }
        };
        let phones = accounts.map(phone).into();
        Self(phones, [0; 32], Vec::new(), NOW, false, None)
    }

    fn answer(&self, id: &KeyId) -> Option<DeviceKeyAnswer<'_>> {
        let mut phones = self.0.iter().filter(|phone| !phone.unlisted);
        let phone = phones.find(|phone| phone.me.key_id == *id)?;
        Some(DeviceKeyAnswer {
            key: phone.key.verifying_key(),
            account: phone.me.account,
            status: phone.listed?,
        })
    }

    /// Starts the process of a phone and runs something in it.
    fn run<T>(&self, n: usize, run: impl FnOnce(&Messenger<Disk>, Basis<'_, '_>) -> T) -> T {
        let phone = &self.0[n];
        let account = phone.me.account;
        let identity = || ws_mls::new_mls_identity(&phone.key, account, NOW);
        let opened = Messenger::open(state(&phone.disk), account, identity);
        let (messenger, unsaved) = opened.expect("open");
        phone.disk.write(unsaved.changes());
        messenger.saved(unsaved);
        let directory = &|device: &Device| match self.answer(&device.key_id) {
            Some(answer) => DirectoryAnswer::Listed(answer),
            None if self
                .0
                .iter()
                .any(|p| p.unlisted && p.me.key_id == device.key_id) =>
            {
                DirectoryAnswer::NotListed
            }
            None => DirectoryAnswer::Unasked,
        };
        let now = self.3;
        run(&messenger, Basis { now, directory })
    }

    /// Runs an operation and writes its changes.
    fn save<T, F>(&self, n: usize, run: F) -> Result<T, MessengerError>
    where
        F: FnOnce(&Messenger<Disk>, Basis<'_, '_>) -> Result<Unsaved<T>, MessengerError>,
    {
        self.run(n, |messenger, basis| {
            let unsaved = run(messenger, basis)?;
            self.0[n].disk.write(unsaved.changes());
            Ok(messenger.saved(unsaved))
        })
    }

    fn package(&self, n: usize, last_resort: bool, now: UnixTime) -> Vec<u8> {
        let package = self.save(n, |m, _| m.key_package(last_resort, now));
        package.expect("key package")
    }

    /// The first phone starts a conversation with account 2 through the
    /// checks of the hub. Returns the welcome and its tree.
    fn start(&mut self, packages: &[Vec<u8>]) -> Content {
        self.start_with(&[2], false, packages)
    }

    fn start_with(&mut self, with: &[u8], group: bool, packages: &[Vec<u8>]) -> Content {
        let with: Vec<_> = with.iter().map(|n| account(*n)).collect();
        self.4 = group;
        let id = self.save(0, |m, basis| m.create(&with, group, packages, basis));
        self.1 = id.expect("create");
        let early = self.send(0, 1).err();
        assert_eq!(early, Some(MessengerError::UnknownConversation));
        let (confirmed, welcome) = self.found(0);
        assert_eq!(confirmed, Outcome::Joined((!self.4).then(|| with[0])));
        welcome
    }

    /// The hub takes the creation that a phone made, which hears so. Returns
    /// the welcome too.
    fn found(&mut self, n: usize) -> (Outcome, Content) {
        let Some(Request::Create(new)) = self.request(n) else {
            panic!("no creation");
        };
        let lookup = |id: &KeyId| self.answer(id);
        let sender = lookup(&self.0[n].me.key_id).expect("listed");
        let group = HubGroup::create(&sender, &new.group_info, &new.tree, NOW).expect("epoch 0");
        let checked = group.check_commit(&sender, &new.commit, Some(&new.welcome), NOW);
        let next = checked.and_then(|commit| commit.certify(&lookup));
        let next = next.expect("commit").next;
        (self.2, self.5) = (next.to_bytes().expect("state"), new.replaces);
        let tree = next.tree().expect("tree");
        let confirmed = self.get(n, &Content::Commit(new.commit));
        let welcome = Content::Welcome(new.welcome, tree, self.4, self.5);
        (confirmed, welcome)
    }

    /// Accounts 1 and 2 in a conversation.
    fn pair() -> Self {
        let mut world = Self::new([1, 2]);
        let welcome = world.start(&[world.package(1, true, NOW)]);
        assert_eq!(world.get(1, &welcome), Outcome::Joined(Some(account(1))));
        world
    }

    /// A phone processes the next entry of its queue. What a report of a
    /// text needs is there and left out, as its key is a new one each time.
    fn get(&mut self, n: usize, content: &Content) -> Outcome {
        self.0[n].last += 1;
        let (id, last, at) = (&self.1, self.0[n].last, self.3);
        let outcome = self.save(n, |m, basis| m.process(last, at, id, content, basis));
        match outcome.expect("process") {
            Outcome::Message(message, evidence) => {
                let text = matches!(message.content, MessageContent::Text { .. });
                assert_eq!(evidence.is_some(), text);
                Outcome::Message(message, None)
            }
            outcome => outcome,
        }
    }

    /// A conversation of these phones, which the first one starts with account
    /// 2, the last `out` of them left out.
    fn of<const N: usize>(accounts: [u8; N], out: usize) -> Self {
        let mut world = Self::new(accounts);
        let packages: Vec<_> = (1..N - out).map(|n| world.package(n, false, NOW)).collect();
        let welcome = world.start(&packages);
        for n in 1..N - out {
            assert!(matches!(world.get(n, &welcome), Outcome::Joined(_)));
        }
        world
    }

    fn request(&self, n: usize) -> Option<Request> {
        self.run(n, |m, _| m.request(&self.1)).expect("read")
    }

    fn change(&self, n: usize, packages: &[Vec<u8>]) -> Result<(), MessengerError> {
        self.save(n, |m, basis| m.change(&self.1, packages, basis))
    }

    /// Puts an entry into the queues of `to`, or of all but `from`.
    fn deliver(&mut self, content: &Content, to: impl Fn(&Device) -> bool) {
        for phone in self.0.iter_mut().filter(|phone| to(&phone.me)) {
            phone.queue.push_back((self.3, content.clone()));
        }
    }

    /// The hub takes the request of a phone or refuses it, and its answer is
    /// lost.
    fn post(&mut self, n: usize) -> Result<(), HubError> {
        let request = self.request(n).expect("a request");
        let mut group = HubGroup::from_bytes(&self.2).expect("state");
        let members = group.devices().expect("devices");
        let was = |device: &Device| members.iter().any(|m| m.key_id == device.key_id);
        let me = self.0[n].me;
        match request {
            Request::Create(_) => panic!("a creation"),
            Request::Commit { commit, welcome } => {
                let lookup = |id: &KeyId| self.answer(id);
                let sender = lookup(&me.key_id).expect("listed");
                let checked = group.check_commit(&sender, &commit, welcome.as_deref(), self.3)?;
                let checked = checked.certify(&lookup)?;
                self.2 = checked.next.to_bytes().expect("state");
                let tree = checked.next.tree().expect("tree");
                let new = checked.change.added;
                let new = |device: &Device| new.iter().any(|n| n.key_id == device.key_id);
                self.deliver(&Content::Commit(commit), |to| was(to) && !new(to));
                if let Some(welcome) = welcome {
                    self.deliver(&Content::Welcome(welcome, tree, self.4, self.5), new);
                }
            }
            Request::Leave(proposals) => {
                let messages: Vec<_> = proposals.iter().map(Vec::as_slice).collect();
                group.leave(&me.key_id, &messages)?;
                self.2 = group.to_bytes().expect("state");
                for proposal in proposals {
                    self.deliver(&Content::Leave(proposal), |to| was(to) && *to != me);
                }
            }
        }
        Ok(())
    }

    /// Sends the request of a phone, which gets the hub's answer.
    fn exchange(&mut self, n: usize) -> Option<&'static str> {
        let refusal = self.post(n).err().and_then(HubError::code);
        let answered = self.save(n, |m, basis| m.answered(&self.1, refusal, basis.now));
        answered.expect("answered");
        refusal
    }

    /// A phone reads its whole queue.
    fn read(&mut self, n: usize) -> Vec<Outcome> {
        let mut outcomes = Vec::new();
        let now = self.3;
        while let Some((received_at, content)) = self.0[n].queue.pop_front() {
            self.3 = received_at;
            outcomes.push(self.get(n, &content));
        }
        self.3 = now;
        outcomes
    }

    /// A phone sends a message, which reaches the queues of the others.
    fn say(&mut self, n: usize, message: u8) {
        let sent = self.send(n, message).expect("encrypt");
        let me = self.0[n].me;
        self.deliver(&sent, |to| *to != me);
    }

    fn revoke(&mut self, n: usize, at: UnixTime) {
        self.0[n].listed = Some(KeyStatus::RevokedAt(at));
    }

    /// What a commit brings that adds and removes these phones.
    fn changed(&self, added: &[usize], removed: &[usize]) -> Outcome {
        let devices = |phones: &[usize]| phones.iter().map(|n| self.0[*n].me).collect();
        let (added, removed) = (devices(added), devices(removed));
        let (came, went) = (Vec::new(), Vec::new());
        Outcome::Changed {
            added,
            removed,
            came,
            went,
        }
    }

    /// [`changed`](Self::changed), with the accounts that came and went by it.
    fn moved(&self, added: &[usize], removed: &[usize], who: [&[u8]; 2]) -> Outcome {
        let mut outcome = self.changed(added, removed);
        if let Outcome::Changed { came, went, .. } = &mut outcome {
            [*came, *went] = who.map(|who| who.iter().map(|n| account(*n)).collect());
        }
        outcome
    }

    fn send(&self, n: usize, message: u8) -> Result<Content, MessengerError> {
        let message = MessageId::from_bytes([message; 16]);
        let sent = self.save(n, |m, basis| {
            m.encrypt(&self.1, message, "hello", None, basis)
        })?;
        let epoch = HubGroup::from_bytes(&self.2).map_or(1, |group| group.epoch());
        HubGroup::check_application(&self.1, epoch, &sent).expect("the hub takes it");
        Ok(Content::Message(self.0[n].me, sent))
    }

    /// The state, the key and the conversation of the first phone, for what the
    /// messenger does not do.
    fn hostile(&self) -> (DeviceState<Disk>, DeviceSigner, MlsGroup) {
        let state = state(&self.0[0].disk);
        let signer = state.identity().expect("read").expect("identity").signer;
        let group = MlsGroup::load(&state, &GroupId::from_slice(&self.1)).expect("load");
        (state, signer, group.expect("a group"))
    }

    /// A commit of the first phone that passes the hub and that nobody else can
    /// go on with: it rests on wrong secrets.
    fn broken(&self) -> Vec<u8> {
        let (state, _, group) = self.hostile();
        let id = group.group_id();
        let secrets = state.group_epoch_secrets(id).expect("read");
        let Some(Secrets(mut secrets)) = secrets else {
            panic!("no secrets");
        };
        secrets["init_secret"] = secrets["exporter_secret"].clone();
        let written = state.write_group_epoch_secrets(id, &Secrets(secrets));
        written.expect("write");
        self.0[0].disk.write(&state.changes());
        let commit = self.forge(&[], None, None);
        let sender = self.answer(&self.0[0].me.key_id).expect("listed");
        let hub = HubGroup::from_bytes(&self.2).expect("state");
        assert!(hub.check_commit(&sender, &commit, None, NOW).is_ok());
        commit
    }

    /// A phone starts a conversation in place of `old`, `without` an account.
    fn replace(
        &mut self,
        n: usize,
        (old, without): ([u8; 32], Option<u8>),
        (with, group): (&[u8], bool),
        packages: &[Vec<u8>],
    ) -> Result<(), MessengerError> {
        let without = without.map(account);
        let replaces = Replaces {
            group: old,
            without,
        };
        let with: Vec<_> = with.iter().map(|n| account(*n)).collect();
        let id = self.save(n, |m, basis| {
            m.replace(replaces, &with, group, packages, basis)
        })?;
        (self.1, self.4) = (id, group);
        let Some(Request::Create(new)) = self.request(n) else {
            panic!("no creation");
        };
        assert_eq!(new.replaces, Some(replaces));
        Ok(())
    }

    /// What the first phone sends without checks: a message with `data`, or
    /// else a commit, which it merges and which adds the device of `package`.
    fn forge(&self, commitment: &[u8], data: Option<&[u8]>, package: Option<&[u8]>) -> Vec<u8> {
        let (state, signer, mut group) = self.hostile();
        group.set_aad(commitment.to_vec());
        let sent = if let Some(data) = data {
            group.create_message(&state, &signer, data).expect("sent")
        } else if let Some(package) = package {
            let package = KeyPackageIn::tls_deserialize_exact(package).expect("package");
            let (rand, crypto, skip) = (state.rand(), state.crypto(), LeafNodeLifetimePolicy::Skip);
            let package =
                package.validate_with_lifetime_policy(crypto, ProtocolVersion::Mls10, skip);
            let commit = group.commit_builder().leaf_node_lifetime_policy(skip);
            let commit = commit.propose_adds([package.expect("valid")]);
            let commit = commit.load_psks(&state).expect("no keys");
            let commit = commit.build(rand, crypto, &signer, |_| true);
            let commit = commit.expect("commit").stage_commit(&state).expect("sent");
            commit.into_commit()
        } else {
            let leaf = LeafNodeParameters::default();
            let bundle = group.self_update(&state, &signer, leaf).expect("sent");
            group.merge_pending_commit(&state).expect("merge");
            bundle.into_commit()
        };
        self.0[0].disk.write(&state.changes());
        serialize(&sent)
    }
}

/// A group that the first phone starts with the accounts of the others, the
/// last `out` phones left out.
fn group_of<const N: usize>(accounts: [u8; N], out: usize) -> World {
    let mut world = World::new(accounts);
    let packages: Vec<_> = (1..N - out).map(|n| world.package(n, false, NOW)).collect();
    let mut with = accounts[1..N - out].to_vec();
    with.retain(|n| *n != accounts[0]);
    with.dedup();
    let welcome = world.start_with(&with, true, &packages);
    for n in 1..N - out {
        assert_eq!(world.get(n, &welcome), Outcome::Joined(None));
    }
    world
}

/// What the receiver of message `id` gets.
fn hello(id: u8) -> Outcome {
    let (text, reply_to) = ("hello".into(), None);
    let (id, content) = (
        MessageId::from_bytes([id; 16]),
        MessageContent::Text { text, reply_to },
    );
    Outcome::Message(Message { id, content }, None)
}

#[test]
fn every_device_of_two_accounts_reads_what_the_others_send() {
    let mut world = World::new([1, 1, 2]);
    let welcome = world.start(&[1, 2].map(|n| world.package(n, false, NOW)));
    assert_eq!(world.get(1, &welcome), Outcome::Joined(Some(account(2))));
    assert_eq!(world.get(2, &welcome), Outcome::Joined(Some(account(1))));
    for (message, from) in [(1, 0), (2, 1), (1, 2), (3, 0), (2, 2)] {
        let sent = world.send(from, message).expect("encrypt");
        for to in (0..3).filter(|to| *to != from) {
            assert_eq!(world.get(to, &sent), hello(message), "{from} to {to}");
        }
    }
}

#[test]
fn a_crash_loses_no_message_and_shows_none_twice() {
    let mut world = World::pair();
    // The write of a sent message fails: nothing else runs.
    world.run(0, |messenger, basis| {
        let id = MessageId::from_bytes([1; 16]);
        let sent = messenger.encrypt(&world.1, id, "hello", None, basis);
        assert!(sent.is_ok());
        let next = messenger.request(&world.1).err();
        assert_eq!(next, Some(MessengerError::Unsaved));
    });
    // The hub took the message, and its answer was lost.
    let [first, second] = [1, 1].map(|id| world.send(0, id).expect("encrypt"));
    // The receiver's process ends before the write.
    world.run(1, |messenger, basis| {
        let read = messenger
            .process(2, NOW, &world.1, &first, basis)
            .expect("read");
        assert!(matches!(read.outcome(), Outcome::Message(..)));
    });
    assert_eq!(world.get(1, &first), hello(1));
    // The acknowledgement was lost, so the hub serves the entry again.
    world.0[1].last -= 1;
    assert_eq!(world.get(1, &first), Outcome::Repeated);
    assert_eq!(world.get(1, &second), Outcome::Repeated);
}

#[test]
fn a_failure_of_the_store_is_not_blamed_on_the_entry() {
    let mut world = World::new([1, 2]);
    let welcome = world.start(&[world.package(1, false, NOW)]);
    let (disk, joined) = (world.0[1].disk.clone(), Outcome::Joined(Some(account(1))));
    let records = disk.0.borrow().clone();
    let right = [Ok(true), Err(MessengerError::State(StateError::Refused))];
    let mut failures = 0;
    for name in records.keys() {
        world.run(1, |messenger, basis| {
            disk.0.borrow_mut().insert(*name, vec![0; 64]);
            let read = messenger.process(1, NOW, &world.1, &welcome, basis);
            let read = read.map(|read| *read.outcome() == joined);
            failures += usize::from(read.is_err());
            assert!(right.contains(&read));
        });
        disk.0.borrow_mut().clone_from(&records);
    }
    assert!(failures > 0);
    assert_eq!(world.get(1, &welcome), joined);
}

#[test]
fn a_bad_message_is_refused_and_the_next_one_is_read() {
    let mut world = World::pair();
    let Ok(Content::Message(alice, sent)) = world.send(0, 1) else {
        panic!("not a message");
    };
    let key = SymmetricKey::from_random_bytes(&[1; 32]);
    let (commitment, newer) = frank(b"\x02", &key);
    let mismatch = MessengerError::Message(Invalid::CommitmentMismatch);
    let (bob, garbage) = (world.0[1].me, vec![1; 100]);
    let mismatched = world.forge(&[0; 32], Some(&newer), None);
    let newer = world.forge(&commitment, Some(&newer), None);
    for (sender, bytes, outcome) in [
        (
            bob,
            sent.clone(),
            Outcome::Refused(MessengerError::WrongSender),
        ),
        // The key went with the refusal: a hub cannot deliver it once more.
        (alice, sent, Outcome::Refused(MessengerError::Mls)),
        (alice, mismatched, Outcome::Refused(mismatch)),
        (alice, newer, Outcome::Unsupported),
        (alice, garbage, Outcome::Refused(MessengerError::Mls)),
    ] {
        assert_eq!(world.get(1, &Content::Message(sender, bytes)), outcome);
    }
    let sent = world.send(0, 2).expect("encrypt");
    assert_eq!(world.get(1, &sent), hello(2));
}

#[test]
fn a_welcome_leads_only_into_the_conversation_it_should() {
    let mut world = World::new([1, 2]);
    let packages = [world.package(1, true, NOW)];
    let (other, other_id) = (world.start(&packages), world.1);
    let (welcome, id) = (world.start(&packages), world.1);
    let (Content::Welcome(bytes, ..), Content::Welcome(_, tree, ..)) = (&welcome, &other) else {
        panic!("not a welcome");
    };
    let other_tree = Content::Welcome(bytes.clone(), tree.clone(), false, None);
    let mismatch = Outcome::Refused(MessengerError::TreeHashMismatch);
    assert_eq!(world.get(1, &other_tree), mismatch);

    // Nobody asked the directory yet: the entry waits.
    world.0[0].listed = None;
    let asked = world.run(1, |m, basis| {
        m.process(2, NOW, &world.1, &welcome, basis).err()
    });
    assert_eq!(asked, Some(MessengerError::AskDirectory(account(1))));
    world.0[0].listed = Some(KeyStatus::Active);
    assert_eq!(world.get(1, &welcome), Outcome::Joined(Some(account(1))));

    // The last-resort package opens each welcome, but the same one again must
    // not start the keys of the messages again.
    world.1 = other_id;
    assert_eq!(world.get(1, &other), Outcome::Joined(Some(account(1))));
    world.1 = id;
    let replayed = world.get(1, &welcome);
    assert_eq!(replayed, Outcome::Refused(MessengerError::Mls));
    let sent = world.send(1, 1).expect("encrypt");
    assert_eq!(world.get(0, &sent), hello(1));
}

#[test]
fn a_conversation_holds_the_valid_devices_of_two_accounts() {
    let mut world = World::new([1, 2, 3]);
    let [bob, carol] = [1, 2].map(|n| world.package(n, false, NOW));
    // Each with other MLS keys than the device has or had.
    let [own_again, bob_again] = [0, 1].map(|n| {
        let disk = take(&mut world.0[n].disk);
        let package = world.package(n, false, NOW);
        world.0[n].disk = disk;
        package
    });
    let create = |world: &World, packages: &[Vec<u8>]| {
        let created = world.save(0, |m, basis| {
            m.create(&[account(2)], false, packages, basis)
        });
        created.expect_err("refused")
    };
    let wrong = MessengerError::WrongDevices;
    assert_eq!(create(&world, &[bob.clone(), carol.clone()]), wrong);
    assert_eq!(create(&world, &[carol]), wrong);
    for again in [own_again, bob_again] {
        let twice = MessengerError::Group(Error::DeviceTwice);
        assert_eq!(create(&world, &[bob.clone(), again]), twice);
    }
    let revoked = MessengerError::Group(Error::CertificateInvalid(0, Invalid::WrongSigner));
    world.0[1].listed = Some(KeyStatus::RevokedAt(NOW));
    assert_eq!(create(&world, &[bob]), revoked);
}

#[test]
fn a_revoked_device_reads_nothing_that_is_sent_after() {
    let mut world = World::of([1, 2, 2], 0);
    let [early, late] = [1, 2].map(|id| world.send(2, id).expect("encrypt"));
    let revoked = world.0[2].me;
    world.revoke(2, at(10));
    assert_eq!(world.send(0, 3).err(), Some(MessengerError::DevicesChange));

    // What the hub had before the revocation counts, in any order.
    world.3 = at(10);
    world.deliver(&Content::DeviceRevoked(revoked.key_id), |_| true);
    world.3 = at(9);
    world.deliver(&early, |to| *to != revoked);
    world.3 = at(10);
    world.deliver(&late, |to| *to != revoked);
    let refused = Outcome::Refused(MessengerError::SenderGone);
    let read = [Outcome::DevicesGo, hello(1), refused];
    assert_eq!(world.read(0), read);

    // Nothing is sent before the queue brings the commit.
    world.change(0, &[]).expect("change");
    assert_eq!(world.exchange(0), None);
    assert_eq!(world.send(0, 3).err(), Some(MessengerError::DevicesChange));
    let changed = world.changed(&[], &[2]);
    assert_eq!(world.read(0), from_ref(&changed));
    world.say(0, 3);
    assert_eq!(world.read(1)[3..], [changed, hello(3)]);

    // The removed device keeps the state it had, and gets the message.
    let old = world.0[2].disk.0.borrow().clone();
    let (_, sent) = world.0[2].queue.pop_back().expect("the message");
    let unread = Outcome::Stuck(MessengerError::DevicesChange);
    assert_eq!(world.get(2, &sent), unread);
    world.0[2].disk.0.borrow_mut().clone_from(&old);
    assert_eq!(world.read(2), [Outcome::DevicesGo, Outcome::Ended]);
    let ended = Outcome::Refused(MessengerError::UnknownConversation);
    assert_eq!(world.get(2, &sent), ended);
}

#[test]
fn the_word_of_the_hub_alone_revokes_nobody() {
    let mut world = World::pair();
    let notice = Content::DeviceRevoked(world.0[1].me.key_id);
    let refused = Outcome::Refused(MessengerError::NotRevoked);
    assert_eq!(world.get(0, &notice), refused);
    assert!(world.send(0, 1).is_ok());
    world.0[1].listed = None;
    let asked = world.save(0, |m, basis| m.process(9, NOW, &world.1, &notice, basis));
    assert_eq!(asked, Err(MessengerError::AskDirectory(account(2))));
}

#[test]
fn a_deleted_account_goes_after_its_last_messages() {
    let mut world = World::of([1, 2, 2], 1);
    world.say(1, 1);
    world.0[1].unlisted = true;
    world.deliver(&Content::AccountDeleted(account(2)), |_| true);
    assert_eq!(world.read(0), [hello(1), Outcome::DevicesGo]);
    let package = world.package(2, false, NOW);
    let back = world.change(0, &[package]).err();
    assert_eq!(back, Some(MessengerError::WrongDevices));
    world.change(0, &[]).expect("change");
    assert_eq!(world.exchange(0), None);
    assert_eq!(world.read(0), [world.moved(&[], &[1], [&[], &[2]])]);
    assert_eq!(world.send(0, 2).err(), Some(MessengerError::Ended));
}

#[test]
fn a_device_that_nobody_certified_gets_no_message() {
    let mut world = World::of([1, 2, 2], 1);
    // The hub and the first phone bring it in.
    let package = world.package(2, false, NOW);
    world.change(0, from_ref(&package)).expect("change");
    world.post(0).expect("commit");
    world.0[2].unlisted = true;
    assert_eq!(world.read(1), [world.changed(&[2], &[])]);
    assert_eq!(world.send(1, 1).err(), Some(MessengerError::DevicesChange));
    let refused = Error::CertificateInvalid(0, Invalid::WrongSigner);
    let again = world.change(1, &[package]).err();
    assert_eq!(again, Some(MessengerError::Group(refused)));
    world.change(1, &[]).expect("change");
    assert_eq!(world.exchange(1), None);
    assert_eq!(world.read(1), [world.changed(&[], &[2])]);
    assert!(world.send(1, 1).is_ok());
}

#[test]
fn a_commit_that_no_member_may_make_stops_the_conversation() {
    for n in 0..4 {
        let mut world = World::of([1, 2, 2, 3], 2);
        let (sent, me) = (world.send(0, 1).expect("encrypt"), world.0[0].me);
        // It adds a device of a third account, or a revoked one, or comes from
        // a revoked one, or the phone did not see it.
        let package = [3, 2].map(|n| world.package(n, false, NOW));
        let mut forged = world.forge(&[], None, package.get(n).map(Vec::as_slice));
        let mut stuck = MessengerError::SenderGone;
        match n {
            0 => stuck = MessengerError::WrongDevices,
            1 => world.revoke(2, NOW),
            2 => world.revoke(0, NOW),
            _ => stuck = MessengerError::DevicesChange,
        }
        let content = if n == 3 {
            forged = world.forge(&[0; 32], Some(b""), None);
            Content::Message(me, forged)
        } else {
            Content::Commit(forged)
        };
        world.3 = at(1);
        // A request of its own would be sent for ever.
        world.change(1, &[]).expect("change");
        assert_eq!(world.get(1, &content), Outcome::Stuck(stuck), "{n}");
        assert!(world.request(1).is_none());
        let refused = Outcome::Refused(MessengerError::Stuck);
        assert_eq!(world.get(1, &sent), refused);
        assert_eq!(world.send(1, 2).err(), Some(MessengerError::Stuck));
    }
}

#[test]
fn a_device_names_whose_commit_it_refused_unless_the_hub_can_be_the_cause() {
    let mls = MessengerError::Mls;
    let forbidden = MessengerError::Group(Error::ForbiddenProposal);
    let twice = MessengerError::Group(Error::DeviceTwice);
    for (case, error, named) in [
        ("wrong secrets", MessengerError::BadCommit, true),
        ("forbidden proposal", forbidden, true),
        ("a device twice", twice, true),
        ("another confirmation tag", mls.clone(), false),
        ("a proposal held back", mls, false),
        ("a revoked device", MessengerError::SenderGone, false),
    ] {
        let mut world = group_of([1, 2, 3, 1], 0);
        let (state, signer, mut group) = world.hostile();
        let commit = match case {
            "wrong secrets" => world.broken(),
            "forbidden proposal" => {
                let none = Extensions::empty();
                let sent = group.update_group_context_extensions(&state, none, &signer);
                serialize(&sent.expect("sent").0)
            }
            "a device twice" => {
                // It lost its disk, and the commit leaves its old leaf in.
                world.0[2].disk = Disk::default();
                let package = world.package(2, false, NOW);
                world.forge(&[], None, Some(&package))
            }
            "another confirmation tag" => {
                // It stands before the membership tag, which is as long.
                let tag = group.confirmation_tag().tls_serialize_detached();
                let mut commit = world.forge(&[], None, None);
                let last = commit.len() - tag.expect("tag").len() - 1;
                commit[last] ^= 1;
                commit
            }
            "a proposal held back" => {
                let third = LeafNodeIndex::new(2);
                let proposed = group.propose_remove_member(&state, &signer, third);
                proposed.expect("propose");
                let sent = group.commit_to_pending_proposals(&state, &signer);
                serialize(&sent.expect("sent").0)
            }
            _ => {
                let commit = world.forge(&[], None, None);
                world.revoke(0, NOW);
                world.3 = at(1);
                commit
            }
        };
        let blamed = |world: &World, n| world.run(n, |m, _| m.blamed(&world.1));
        assert_eq!(blamed(&world, 1), Ok(None), "{case}");
        let (commit, stuck) = (Content::Commit(commit), Outcome::Stuck(error));
        assert_eq!(world.get(1, &commit), stuck, "{case}");
        assert_eq!(blamed(&world, 1), Ok(named.then(|| account(1))), "{case}");
        // Who was there can still be read, to start again with them.
        let there = world.run(1, |m, _| m.accounts(&world.1));
        assert_eq!(there, Ok([1, 3].map(account).into()), "{case}");
        // Nobody is told that it was their own account.
        assert_eq!(world.get(3, &commit), stuck, "{case}");
        assert_eq!(blamed(&world, 3), Ok(None), "{case}");
    }
}

#[test]
fn of_two_commits_at_once_one_counts_and_both_go_on() {
    let mut world = World::of([1, 2, 2, 1], 1);
    // The message comes to the hub after the commit, which a hub could hide.
    let old = world.send(1, 1).expect("encrypt");
    let package = world.package(3, false, NOW);
    world.change(0, from_ref(&package)).expect("change");
    world.revoke(2, NOW);
    world.change(1, &[]).expect("change");
    // The answer to the winner is lost, and it sends the request again.
    assert_eq!(world.post(1), Ok(()));
    assert_eq!(world.exchange(1), Some("epoch_conflict"));
    assert_eq!(world.exchange(0), Some("epoch_conflict"));
    let removed = world.changed(&[], &[2]);
    assert_eq!(world.read(0), from_ref(&removed));
    assert_eq!(world.read(1), [removed]);
    let refused = Outcome::Refused(MessengerError::Mls);
    assert_eq!(world.get(0, &old), refused);

    // The loser makes its change again.
    assert!(world.request(0).is_none() && world.request(1).is_none());
    world.change(0, &[package]).expect("change");
    assert_eq!(world.exchange(0), None);
    for n in [0, 1] {
        assert_eq!(world.read(n), [world.changed(&[3], &[])], "{n}");
    }
    assert_eq!(world.read(3), [Outcome::Joined(Some(account(2)))]);
    world.say(1, 1);
    world.say(3, 2);
    assert_eq!(world.read(0), [hello(1), hello(2)]);
}

#[test]
fn a_commit_that_the_hub_refuses_is_dropped() {
    let mut world = World::of([1, 2, 2], 1);
    let package = world.package(2, false, NOW);
    // The process ends before the write: there is nothing to send.
    world.run(0, |messenger, basis| {
        let change = messenger.change(&world.1, from_ref(&package), basis);
        assert!(change.is_ok());
    });
    assert!(world.request(0).is_none());
    world.change(0, &[package]).expect("change");
    world.revoke(2, NOW);
    assert_eq!(world.exchange(0), Some("wrong_signer"));
    assert!(world.request(0).is_none());
    world.say(0, 1);
    assert_eq!(world.read(1), [hello(1)]);

    // A suspended account may still remove a device.
    let waits = |world: &World, code| {
        let answered = world.save(0, |m, basis| m.answered(&world.1, Some(code), basis.now));
        answered.expect("answered");
        world.request(0).is_some()
    };
    world.revoke(1, NOW);
    world.change(0, &[]).expect("change");
    assert!(!waits(&world, "account_suspended"));
    // The hub may have taken a creation before.
    let mut world = World::new([1, 2]);
    let packages = [world.package(1, false, NOW)];
    let id = world.save(0, |m, basis| {
        m.create(&[account(2)], false, &packages, basis)
    });
    world.1 = id.expect("create");
    assert!(waits(&world, "account_suspended"));
    // It looks for the group first, so whoever may not create it did not.
    assert!(!waits(&world, "not_a_member"));
}

#[test]
fn in_the_second_of_a_revocation_the_queue_decides() {
    for told in [false, true] {
        let mut world = World::of([1, 2, 1], 0);
        let sent = world.send(0, 1).expect("encrypt");
        let commit = Content::Commit(world.forge(&[], None, None));
        world.revoke(0, NOW);
        if told {
            let notice = Content::DeviceRevoked(world.0[0].me.key_id);
            assert_eq!(world.get(1, &notice), Outcome::DevicesGo);
        }
        let gone = MessengerError::SenderGone;
        let (message, change) = match told {
            false => (hello(1), world.changed(&[], &[])),
            true => (Outcome::Refused(gone.clone()), Outcome::Stuck(gone)),
        };
        assert_eq!(world.get(1, &sent), message);
        assert_eq!(world.get(1, &commit), change);
        assert!(world.send(1, 2).is_err());
    }
    // An earlier commit after the notice does not undo what the notice said.
    let mut world = World::pair();
    world.revoke(0, at(1));
    let notice = Content::DeviceRevoked(world.0[0].me.key_id);
    assert_eq!(world.get(1, &notice), Outcome::DevicesGo);
    let commit = Content::Commit(world.forge(&[], None, None));
    assert_eq!(world.get(1, &commit), world.changed(&[], &[]));
    world.3 = at(1);
    let sent = world.forge(&[0; 32], Some(b""), None);
    let sent = Content::Message(world.0[0].me, sent);
    let refused = Outcome::Refused(MessengerError::SenderGone);
    assert_eq!(world.get(1, &sent), refused);
}

#[test]
fn an_account_that_left_and_is_then_revoked_stays_away() {
    let mut world = World::of([1, 2, 2], 1);
    let leave = world.save(1, |m, basis| m.leave(&world.1, basis));
    leave.expect("leave");
    assert_eq!(world.exchange(1), None);
    world.revoke(1, NOW);
    let notice = Content::DeviceRevoked(world.0[1].me.key_id);
    world.deliver(&notice, |_| true);
    assert_eq!(world.read(0), [Outcome::DevicesGo, Outcome::DevicesGo]);
    world.change(0, &[]).expect("change");
    assert_eq!(world.exchange(0), None);
    assert_eq!(world.read(0), [world.moved(&[], &[1], [&[], &[2]])]);
    let package = world.package(2, false, NOW);
    let back = world.change(0, &[package]).err();
    assert_eq!(back, Some(MessengerError::WrongDevices));
}

#[test]
fn nobody_leaves_for_another_account() {
    let mut world = World::pair();
    let (state, signer, mut group) = world.hostile();
    let bob = LeafNodeIndex::new(1);
    let proposal = group.propose_remove_member(&state, &signer, bob);
    let leave = Content::Leave(serialize(&proposal.expect("propose").0));
    let refused = Outcome::Refused(MessengerError::WrongSender);
    assert_eq!(world.get(1, &leave), refused);
    assert!(world.send(1, 1).is_ok());
}

#[test]
fn an_old_copy_of_the_state_ends_until_a_new_welcome() {
    let mut world = World::of([1, 2, 1], 0);
    let old = world.0[1].disk.0.borrow().clone();
    world.revoke(2, NOW);
    world.change(1, &[]).expect("change");
    assert_eq!(world.exchange(1), None);
    world.0[1].disk.0.borrow_mut().clone_from(&old);
    let stuck = Outcome::Stuck(MessengerError::Mls);
    assert_eq!(world.read(1), [stuck]);
    assert_eq!(world.read(0), [world.changed(&[], &[2])]);
    let package = world.package(1, false, NOW);
    world.change(0, &[package]).expect("change");
    assert_eq!(world.exchange(0), None);
    assert_eq!(world.read(0), [world.changed(&[1], &[1])]);
    assert_eq!(world.read(1), [Outcome::Joined(Some(account(1)))]);
    world.say(1, 1);
    assert_eq!(world.read(0), [hello(1)]);
}

#[test]
fn an_account_leaves_with_every_device() {
    let mut world = World::of([1, 2, 1, 2, 1], 2);
    // Another commit comes first, so the leave is made again.
    let package = world.package(3, false, NOW);
    world.change(1, &[package]).expect("change");
    world
        .save(0, |m, basis| m.leave(&world.1, basis))
        .expect("leave");
    assert_eq!(world.send(0, 1).err(), Some(MessengerError::Ended));
    assert_eq!(world.exchange(1), None);
    assert_eq!(world.exchange(0), Some("epoch_conflict"));
    let added = world.changed(&[3], &[]);
    for n in 0..3 {
        assert_eq!(world.read(n), from_ref(&added));
    }
    world.read(3);
    world.change(0, &[]).expect("change");

    // It overtakes a commit, which the hub then refuses.
    world.revoke(3, NOW);
    world.change(1, &[]).expect("change");
    assert_eq!(world.exchange(0), None);
    assert_eq!(world.exchange(1), Some("epoch_conflict"));
    let go = [Outcome::DevicesGo, Outcome::DevicesGo];
    assert_eq!(world.read(1), go);
    assert_eq!(world.read(2), [Outcome::Ended, Outcome::Ended]);
    assert_eq!(world.send(1, 1).err(), Some(MessengerError::DevicesChange));
    world.change(1, &[]).expect("change");
    assert_eq!(world.exchange(1), None);
    assert_eq!(world.read(1), [world.moved(&[], &[0, 2, 3], [&[], &[1]])]);
    for n in [0, 2] {
        assert_eq!(world.read(n), [Outcome::Ended]);
    }
    let back = world.package(4, false, NOW);
    let back = world.change(1, &[back]).err();
    assert_eq!(back, Some(MessengerError::WrongDevices));
}

#[test]
fn a_leave_that_nobody_commits_ends_after_30_days() {
    let mut world = World::pair();
    world
        .save(0, |m, basis| m.leave(&world.1, basis))
        .expect("leave");
    assert_eq!(world.exchange(0), None);
    for (day, error) in [
        (29, MessengerError::Ended),
        (30, MessengerError::UnknownConversation),
    ] {
        world.3 = at(day * 86_400);
        world.change(0, &[]).expect("change");
        assert_eq!(world.send(0, 1).err(), Some(error), "day {day}");
    }
}

#[test]
fn a_new_device_comes_in_also_after_the_last_one_was_revoked() {
    let mut world = World::of([1, 2, 1, 2], 2);
    let package = world.package(2, false, NOW);
    world.change(0, &[package]).expect("change");
    assert_eq!(world.exchange(0), None);
    world.read(0);
    world.read(1);
    let late = world.send(1, 9).expect("encrypt");
    world.revoke(1, NOW);
    // It meets a tree with a device that has to go.
    assert_eq!(world.read(2), [Outcome::Joined(Some(account(2)))]);
    world.3 = at(1);
    let refused = Outcome::Refused(MessengerError::SenderGone);
    assert_eq!(world.get(2, &late), refused);
    assert_eq!(world.send(2, 1).err(), Some(MessengerError::DevicesChange));
    world.change(2, &[]).expect("change");
    assert_eq!(world.exchange(2), None);
    for n in [0, 2] {
        assert_eq!(world.read(n), [world.changed(&[], &[1])]);
    }
    assert_eq!(world.send(0, 1).err(), Some(MessengerError::Ended));

    let package = world.package(3, false, NOW);
    world.change(0, &[package]).expect("change");
    assert_eq!(world.exchange(0), None);
    let here = world.run(0, |m, _| m.devices(&world.1)).expect("devices");
    assert!(!here.contains(&world.0[3].me));
    assert_eq!(world.read(0), [world.changed(&[3], &[])]);
    assert_eq!(world.read(3), [Outcome::Joined(Some(account(1)))]);
    world.say(3, 1);
    assert_eq!(world.read(0), [hello(1)]);
}

#[test]
fn a_key_package_opens_a_welcome_until_its_time_is_over() {
    let day = |n: u64| UnixTime::from_secs(NOW.as_secs() + n * 86_400);
    // A regular one: 7 days and 31. One of last resort: 31 after the next.
    for (last_resort, last_day) in [(false, 37), (true, 35)] {
        for (now, opens) in [(last_day, true), (last_day + 1, false)] {
            let mut world = World::new([1, 2]);
            let published = |world: &World, now| {
                let done = world.save(1, |m, _| m.last_resort_published(now));
                assert_eq!(done, Ok(()));
            };
            let welcome = world.start(&[world.package(1, last_resort, NOW)]);
            published(&world, NOW);
            // The hub has the next one a day after it was made.
            world.package(1, last_resort, day(4));
            published(&world, day(5));
            world.package(1, false, day(now));
            let joined = world.get(1, &welcome) == Outcome::Joined(Some(account(1)));
            assert_eq!(joined, opens, "last resort: {last_resort}, day {now}");
        }
    }
}

#[test]
fn a_device_keeps_the_keys_of_so_many_packages_and_has_room_for_the_last_resort() {
    let world = World::new([1, 2]);
    let make = |last, now| world.save(1, |m, _| m.key_package(last, now)).err();
    let made = (0..MOST_PACKAGES).take_while(|_| make(false, NOW).is_none());
    assert_eq!(made.count(), MOST_PACKAGES - 10);
    assert_eq!(make(false, NOW), Some(MessengerError::TooManyPackages));
    assert_eq!(make(true, NOW), None);
    assert_eq!(
        make(false, UnixTime::from_secs(NOW.as_secs() + 38 * 86_400)),
        None
    );
}

#[test]
fn who_comes_into_a_group_reads_from_then_on_and_who_goes_reads_until_then() {
    let mut world = group_of([1, 2, 3, 4], 1);
    let id = world.1;
    let invite = |world: &World| {
        let package = world.package(3, false, NOW);
        world.save(0, |m, basis| {
            m.invite(&id, &[account(4)], &[package], basis)
        })
    };
    world.say(1, 1);
    let before = world.0[2].queue[0].1.clone();
    invite(&world).expect("invite");
    // One at a time.
    assert_eq!(invite(&world).err(), Some(MessengerError::RequestWaits));
    assert_eq!(world.exchange(0), None);
    let came = world.moved(&[3], &[], [&[4], &[]]);
    assert_eq!(world.read(2), [hello(1), came]);
    // What was sent before stays closed to it, if the hub gave it out too.
    let outside = || Outcome::Refused(MessengerError::UnknownConversation);
    assert_eq!(world.read(3), [outside(), Outcome::Joined(None)]);
    let unread = Outcome::Refused(MessengerError::Mls);
    assert_eq!(world.get(3, &before), unread);

    // Everybody reads everybody, and the name.
    world.read(0);
    world.read(1);
    world.say(3, 2);
    let name = world.save(0, |m, basis| {
        m.encrypt_name(&id, MessageId::from_bytes([3; 16]), "Choir", basis)
    });
    let me = world.0[0].me;
    world.deliver(&Content::Message(me, name.expect("encrypt")), |to| {
        *to != me
    });
    for n in [1, 2] {
        let read = world.read(n);
        assert_eq!(read[0], hello(2), "{n}");
        let Outcome::Message(Message { content, .. }, _) = &read[1] else {
            panic!("no message");
        };
        assert_eq!(*content, MessageContent::GroupName("Choir".into()));
    }

    let expelled = world.save(0, |m, basis| m.expel(&id, account(2), basis));
    expelled.expect("expel");
    assert_eq!(world.exchange(0), None);
    world.read(0);
    world.say(0, 4);
    assert_eq!(
        world.read(2),
        [world.moved(&[], &[1], [&[], &[2]]), hello(4)]
    );
    assert_eq!(world.read(1), [Outcome::Ended, outside()]);
}

#[test]
fn a_group_stays_one_with_two_accounts_and_after_its_founder_left() {
    let mut world = group_of([1, 2, 3, 3, 2, 3], 3);
    let id = world.1;
    let left = world.save(0, |m, basis| m.leave(&id, basis));
    left.expect("leave");
    assert_eq!(world.exchange(0), None);
    let there = |world: &World| world.run(1, |m, _| m.accounts(&id)).expect("accounts");
    assert_eq!(there(&world), [1, 3].map(account).into());
    world.read(1);
    world.read(2);
    assert_eq!(there(&world), [account(3)].into());

    // Another member takes the founder out, and brings in a device of its own.
    let own = world.package(4, false, NOW);
    world.change(1, &[own]).expect("change");
    assert_eq!(world.exchange(1), None);
    let changed = world.moved(&[4], &[0], [&[], &[1]]);
    assert_eq!(world.read(2), from_ref(&changed));
    assert_eq!(world.read(1), [changed]);
    assert_eq!(world.read(4), [Outcome::Joined(None)]);

    // The only device of a member is lost, and its next one comes back.
    world.revoke(2, NOW);
    world.change(1, &[]).expect("change");
    assert_eq!(world.exchange(1), None);
    world.read(1);
    assert_eq!(world.send(1, 1).err(), Some(MessengerError::Ended));
    // It waits for the next one.
    assert_eq!(there(&world), [account(3)].into());
    let next = world.package(3, false, NOW);
    world.change(1, &[next]).expect("change");
    assert_eq!(world.exchange(1), None);
    assert_eq!(world.read(3), [Outcome::Joined(None)]);
    world.read(1);
    world.say(3, 2);
    assert_eq!(world.read(1), [hello(2)]);
}

#[test]
fn a_group_takes_only_the_devices_of_the_accounts_that_it_is_asked_for() {
    let mut world = group_of([1, 2, 3, 4], 1);
    let id = world.1;
    let package = world.package(3, false, NOW);
    let invite = |world: &World, n| {
        let packages = from_ref(&package);
        let invited = world.save(0, |m, basis| m.invite(&id, &[account(n)], packages, basis));
        invited.err()
    };
    let wrong = Some(MessengerError::WrongDevices);
    // Its device is another account's.
    assert_eq!(invite(&world, 5), wrong);
    assert_eq!(world.change(0, from_ref(&package)).err(), wrong);
    for n in [1, 4] {
        let expelled = world.save(0, |m, basis| m.expel(&id, account(n), basis));
        assert_eq!(expelled.err(), wrong, "{n}");
    }
    // Who lost the last device comes back with the next, so nobody takes them
    // out until then.
    world.revoke(2, NOW);
    let expel = |world: &World| world.save(0, |m, basis| m.expel(&id, account(3), basis));
    assert_eq!(expel(&world).err(), Some(MessengerError::NoDevice));
    world.change(0, &[]).expect("change");
    assert_eq!(world.exchange(0), None);
    world.read(0);
    assert_eq!(expel(&world).err(), Some(MessengerError::NoDevice));
    // Nobody joins a chat of two.
    world.start(&[world.package(1, false, NOW)]);
    let (chat, packages) = (world.1, [package]);
    let third = world.save(0, |m, basis| {
        m.invite(&chat, &[account(4)], &packages, basis)
    });
    assert_eq!(third.err(), wrong);
}

#[test]
fn a_welcome_brings_nobody_back_who_left() {
    let mut world = group_of([1, 2, 3], 0);
    let id = world.1;
    let left = world.save(1, |m, basis| m.leave(&id, basis));
    left.expect("leave");
    assert_eq!(world.exchange(1), None);
    world.read(0);
    world.change(0, &[]).expect("change");
    assert_eq!(world.exchange(0), None);
    world.read(0);
    assert_eq!(world.read(1), [Outcome::Ended]);

    // The hub of this test lets the founder do it, as a hostile one would.
    let package = world.package(1, false, NOW);
    let invited = world.save(0, |m, basis| {
        m.invite(&id, &[account(2)], &[package], basis)
    });
    invited.expect("invite");
    assert_eq!(world.exchange(0), None);
    assert_eq!(world.read(1), [Outcome::Refused(MessengerError::Mls)]);
}

#[test]
fn a_thread_of_two_takes_a_third_and_is_over_for_whom_the_hub_takes_out() {
    let mut world = World::new([1, 2, 3]);
    let welcome = world.start_with(&[2], true, &[world.package(1, false, NOW)]);
    assert_eq!(world.get(1, &welcome), Outcome::Joined(None));
    let id = world.1;
    let invite = |world: &World, by, n: u8| {
        let package = world.package(usize::from(n) - 1, false, NOW);
        let invited = world.save(by, |m, basis| {
            m.invite(&id, &[account(n)], &[package], basis)
        });
        invited.expect("invite");
    };
    invite(&world, 1, 3);
    assert_eq!(world.exchange(1), None);
    let came = world.moved(&[2], &[], [&[3], &[]]);
    assert_eq!(world.read(0), [came]);
    world.read(1);

    world.deliver(&Content::AccountDeleted(account(2)), |_| true);
    assert_eq!(world.read(1), [Outcome::Ended]);
    assert_eq!(world.read(0), [Outcome::DevicesGo]);
    world.change(0, &[]).expect("change");
    assert_eq!(world.exchange(0), None);
    world.read(0);

    // Back on the list, it is brought in again.
    invite(&world, 0, 2);
    assert_eq!(world.exchange(0), None);
    world.read(0);
    assert_eq!(world.read(1).last(), Some(&Outcome::Joined(None)));
    world.say(0, 1);
    assert_eq!(world.read(1), [hello(1)]);
}

#[test]
fn who_is_left_out_hears_it_and_can_still_write_to_the_old_group() {
    let mut world = group_of([1, 2, 3], 0);
    let left_out = |n| Content::Replaced(account(n));
    // Not that of somebody else, or the app would say it of this account.
    let refused = Outcome::Refused(MessengerError::WrongDevices);
    assert_eq!(world.get(1, &left_out(3)), refused);
    assert_eq!(world.get(1, &left_out(2)), Outcome::LeftOut);
    world.say(1, 1);
    assert_eq!(world.read(2), [hello(1)]);

    // Also on a device that cannot go on there.
    let forged = Content::Commit(world.forge(&[], None, None));
    world.revoke(0, NOW);
    world.3 = at(1);
    let stuck = Outcome::Stuck(MessengerError::SenderGone);
    assert_eq!(world.get(2, &forged), stuck);
    assert_eq!(world.get(2, &left_out(3)), Outcome::LeftOut);

    world.1 = [9; 32];
    let refused = Outcome::Refused(MessengerError::UnknownConversation);
    assert_eq!(world.get(1, &left_out(2)), refused);
}

#[test]
fn a_member_starts_again_without_whose_commit_it_refused() {
    let mut world = group_of([1, 2, 3, 4], 0);
    let old = world.1;
    let broken = Content::Commit(world.broken());
    let stuck = Outcome::Stuck(MessengerError::BadCommit);
    assert_eq!(world.get(1, &broken), stuck);
    let third = [world.package(2, false, NOW)];
    let wrong = Err(MessengerError::WrongDevices);
    for (without, with, packages) in [
        // Whose commit was right.
        (Some(4), &[3][..], &third[..]),
        (Some(1), &[1, 3, 4], &third),
        // The own account, or a device of an account that is not named.
        (Some(1), &[2, 3, 4], &third),
        (Some(1), &[4], &third),
        // Nobody is reached.
        (Some(1), &[3, 4], &[]),
    ] {
        let made = world.replace(1, (old, without), (with, true), packages);
        assert_eq!(made, wrong, "{without:?} {with:?}");
    }
    // A group does not become a direct chat.
    let two = world.replace(1, (old, None), (&[3], false), &third);
    assert_eq!(two, wrong);

    let replaced = world.replace(1, (old, Some(1)), (&[3, 4], true), &third);
    assert_eq!(replaced, Ok(()));
    let (confirmed, welcome) = world.found(1);
    assert_eq!(confirmed, Outcome::Joined(None));
    assert_eq!(world.get(2, &welcome), Outcome::Joined(None));
    let there = world.run(1, |m, _| m.accounts(&world.1));
    assert_eq!(there, Ok([3, 4].map(account).into()));
    // Whom it did not reach it brings in later, and not the one left out.
    let first = world.package(0, false, NOW);
    assert_eq!(world.change(1, &[first]), wrong);
    let fourth = world.package(3, false, NOW);
    world.change(1, &[fourth]).expect("change");
    assert_eq!(world.exchange(1), None);
    assert_eq!(world.read(1), [world.changed(&[3], &[])]);
    assert_eq!(world.read(3), [Outcome::Joined(None)]);
    world.say(3, 1);
    assert_eq!(world.read(1), [hello(1)]);

    // Another member was faster.
    let again = [world.package(2, false, NOW)];
    let replaced = world.replace(1, (old, Some(1)), (&[3, 4], true), &again);
    assert_eq!(replaced, Ok(()));
    let code = Some("already_replaced");
    let answered = world.save(1, |m, basis| m.answered(&world.1, code, basis.now));
    answered.expect("answered");
    assert!(world.request(1).is_none());
    let gone = Some(MessengerError::UnknownConversation);
    assert_eq!(world.send(1, 2).err(), gone);
}

#[test]
fn who_joins_a_replacement_knows_who_is_missing_whatever_the_hub_says() {
    let mut world = group_of([1, 2, 3, 4], 0);
    let old = world.1;
    let broken = Content::Commit(world.broken());
    let stuck = Outcome::Stuck(MessengerError::BadCommit);
    assert_eq!(world.get(1, &broken), stuck);
    let third = [world.package(2, false, NOW)];
    let replaced = world.replace(1, (old, Some(1)), (&[3, 4], true), &third);
    assert_eq!(replaced, Ok(()));
    let Content::Welcome(welcome, tree, ..) = world.found(1).1 else {
        panic!("no welcome");
    };
    let id = world.1;
    let meant = |without| {
        let without = Some(without);
        Some(Replaces {
            group: old,
            without,
        })
    };
    let known = |world: &World, n| {
        let replaces = world.run(n, |m, _| m.replaces(&id)).expect("read");
        let missing = world.run(n, |m, _| m.missing(&id)).expect("read");
        (replaces, missing.into_iter().collect::<Vec<_>>())
    };
    let by = |world: &World, n| world.run(n, |m, _| m.added_by(&id)).expect("read");
    let truth = (meant(account(1)), vec![account(4)]);
    assert_eq!((known(&world, 1), by(&world, 1)), (truth.clone(), None));
    let (disk, last) = (world.0[2].disk.0.borrow().clone(), world.0[2].last);
    let another = Replaces {
        group: [9; 32],
        without: Some(account(1)),
    };
    let nobody = Replaces {
        group: old,
        without: None,
    };
    // The right one comes last.
    for (says, knows) in [
        (None, (None, vec![])),
        (Some(another), (None, vec![])),
        (Some(nobody), truth.clone()),
        (meant(account(4)), truth.clone()),
        (meant(account(1)), truth.clone()),
    ] {
        world.0[2].disk.0.borrow_mut().clone_from(&disk);
        world.0[2].last = last;
        let welcome = Content::Welcome(welcome.clone(), tree.clone(), true, says);
        assert_eq!(world.get(2, &welcome), Outcome::Joined(None));
        assert_eq!(known(&world, 2), knows, "{says:?}");
        assert_eq!(by(&world, 2), Some(account(2)));
    }

    // Any of them brings in who is missing. If the hub refuses that, a device
    // does not try again.
    let bring = |world: &World, n| {
        let fourth = world.package(3, false, NOW);
        world.change(n, &[fourth])
    };
    bring(&world, 1).expect("change");
    let left = world.save(1, |m, basis| {
        m.answered(&id, Some("account_left"), basis.now)
    });
    left.expect("answered");
    assert_eq!(known(&world, 1), (truth.0, vec![]));
    assert_eq!(bring(&world, 1), Err(MessengerError::WrongDevices));
    bring(&world, 2).expect("change");
    assert_eq!(world.exchange(2), None);
    assert_eq!(world.read(2), [world.changed(&[3], &[])]);
    assert_eq!(known(&world, 2), (truth.0, vec![]));
    assert_eq!(world.read(3), [Outcome::Joined(None)]);
    assert_eq!(known(&world, 3), (truth.0, vec![]));
    assert_eq!(by(&world, 3), Some(account(3)));
}

#[test]
fn a_group_that_nobody_meant_as_a_replacement_brings_nobody_in() {
    let mut world = group_of([1, 2, 3], 0);
    let old = world.1;
    // The founder starts another one with fewer people, and the hub says that it
    // goes on for the first.
    let second = [world.package(1, false, NOW)];
    let Content::Welcome(welcome, tree, ..) = world.start_with(&[2], true, &second) else {
        panic!("no welcome");
    };
    let claim = Replaces {
        group: old,
        without: None,
    };
    let welcome = Content::Welcome(welcome, tree, true, Some(claim));
    assert_eq!(world.get(1, &welcome), Outcome::Joined(None));
    let replaces = world.run(1, |m, _| m.replaces(&world.1));
    assert_eq!(replaces, Ok(None));
    let third = world.package(2, false, NOW);
    assert_eq!(world.change(1, &[third]), Err(MessengerError::WrongDevices));
}

#[test]
fn who_comes_into_a_replacement_later_brings_nobody_in() {
    let mut world = group_of([1, 2, 3, 4], 0);
    let old = world.1;
    let second = [world.package(1, false, NOW)];
    let replaced = world.replace(0, (old, None), (&[2, 3, 4], true), &second);
    assert_eq!(replaced, Ok(()));
    world.found(0);
    let meant = world.5;
    world.5 = meant.map(|old| Replaces {
        without: Some(account(4)),
        ..old
    });
    let third = world.package(2, false, NOW);
    world.change(0, &[third]).expect("change");
    assert_eq!(world.exchange(0), None);
    // The founder can have taken out the fourth before.
    assert_eq!(world.read(2), [Outcome::Joined(None)]);
    let replaces = world.run(2, |m, _| m.replaces(&world.1));
    assert_eq!(replaces, Ok(meant));
    let missing = world.run(2, |m, _| m.missing(&world.1));
    assert_eq!(missing, Ok([].into()));
}

#[test]
fn a_direct_chat_starts_again_with_the_same_account() {
    let mut world = World::of([1, 2, 3], 1);
    let old = world.1;
    let broken = Content::Commit(world.broken());
    let stuck = Outcome::Stuck(MessengerError::BadCommit);
    assert_eq!(world.get(1, &broken), stuck);
    let [first, third] = [0, 2].map(|n| [world.package(n, false, NOW)]);
    let wrong = Err(MessengerError::WrongDevices);
    for (without, with, package) in [
        (Some(1), (&[1][..], false), &first),
        (Some(1), (&[3], false), &third),
        (None, (&[3], false), &third),
        (None, (&[1], true), &first),
    ] {
        let made = world.replace(1, (old, without), with, package);
        assert_eq!(made, wrong, "{without:?} {with:?}");
    }
    // After a restore the device does not know the old one.
    for old in [old, [9; 32]] {
        let replaced = world.replace(1, (old, None), (&[1], false), &first);
        assert_eq!(replaced, Ok(()));
        let joined = Outcome::Joined(Some(account(1)));
        assert_eq!(world.found(1).0, joined);
    }
}

#[test]
fn a_full_group_says_so_before_anything_is_sent() {
    let mut world = World::new([1, 2, 3]);
    let package = |world: &World, n| world.package(n, false, NOW);
    let first = [package(&world, 1), package(&world, 2)];
    world.start_with(&[2, 3], true, &first);
    let id = world.1;
    // The packages of `count` new phones of account `n`.
    let packages = |world: &mut World, n: u8, count: usize| -> Vec<Vec<u8>> {
        let from = world.0.len();
        let new = (0..count).map(|_| World::new([n]).0.remove(0));
        world.0.extend(new);
        (from..from + count).map(|n| package(world, n)).collect()
    };
    let invite = |world: &World, n: u8, packages: &[Vec<u8>]| {
        let invited = world.save(0, |m, basis| m.invite(&id, &[account(n)], packages, basis));
        invited.err()
    };
    let over = packages(&mut world, 4, 33);
    let too_many = Some(MessengerError::TooManyAdded);
    assert_eq!(invite(&world, 4, &over), too_many);
    let mut there = 3;
    for n in 4..=6 {
        let added = if n == 4 {
            over[..32].to_vec()
        } else {
            packages(&mut world, n, 32)
        };
        assert_eq!(invite(&world, n, &added), None, "{n}");
        // The phone merges its own commit, without the hub's checks of it.
        let Some(Request::Commit { commit, .. }) = world.request(0) else {
            panic!("no commit");
        };
        world.get(0, &Content::Commit(commit));
        there += added.len();
    }
    let more = packages(&mut world, 7, 2);
    assert_eq!(invite(&world, 7, &more), Some(MessengerError::GroupFull));
    assert_eq!(there, 99);
}
