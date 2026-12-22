//! Devices that talk through the checks of the hub, each with its own disk.
//! After every write the process of the device ends and starts again.

mod support;

use openmls::prelude::{GroupId, LeafNodeParameters, MlsGroup};
use support::disk::Disk;
use support::{NOW, account, serialize};
use ws_crypto::{SignatureAlgorithm, SigningKey, SymmetricKey};
use ws_mls::{
    Basis, Content, Device, DeviceKeyAnswer, DeviceState, DirectoryAnswer, Error, HubGroup,
    Messenger, MessengerError, Outcome, StateError, Unsaved,
};
use ws_protocol::message::{Message, MessageContent, MessageId, frank};
use ws_protocol::{Error as Invalid, KeyId, UnixTime, post::KeyStatus};

fn state(disk: &Disk) -> DeviceState<Disk> {
    let key = SymmetricKey::from_random_bytes(&[7; 32]);
    DeviceState::open(&key, disk.clone()).expect("open")
}

struct Phone {
    me: Device,
    key: SigningKey,
    /// What the directory says of the key, `None` when it was not asked.
    listed: Option<KeyStatus>,
    disk: Disk,
    /// The number of the last entry of its queue.
    last: u64,
}

/// Phones and the last conversation that one of them started.
struct World(Vec<Phone>, [u8; 32]);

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
                disk: Disk::default(),
                last: 0,
            }
        };
        Self(accounts.map(phone).into(), [0; 32])
    }

    fn answer(&self, id: &KeyId) -> Option<DeviceKeyAnswer<'_>> {
        let phone = self.0.iter().find(|phone| phone.me.key_id == *id)?;
        Some(DeviceKeyAnswer {
            key: phone.key.verifying_key(),
            account: phone.me.account,
            status: phone.listed?,
        })
    }

    /// Starts the process of a phone and runs something in it.
    fn run<T>(&self, n: usize, run: impl FnOnce(&Messenger<Disk>, Basis<'_, '_>) -> T) -> T {
        let phone = &self.0[n];
        let opened = Messenger::open(state(&phone.disk), phone.me.account, &phone.key, NOW);
        let (messenger, unsaved) = opened.expect("open");
        phone.disk.write(unsaved.changes());
        messenger.saved(unsaved);
        let (now, unasked) = (NOW, DirectoryAnswer::Unasked);
        let directory = &|id: &KeyId| self.answer(id).map_or(unasked, DirectoryAnswer::Listed);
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
        let id = self.save(0, |m, basis| m.create(account(2), packages, basis));
        self.1 = id.expect("create");
        let early = self.send(0, 1).err();
        assert_eq!(early, Some(MessengerError::UnknownConversation));
        let creation = self.run(0, |m, _| m.creation(&self.1));
        let new = creation.expect("read").expect("a request");
        let lookup = |id: &KeyId| self.answer(id);
        let sender = lookup(&self.0[0].me.key_id).expect("listed");
        let group = HubGroup::create(&sender, &new.group_info, &new.tree, NOW).expect("epoch 0");
        let checked = group.check_commit(&sender, &new.commit, Some(&new.welcome), NOW);
        let next = checked.and_then(|commit| commit.certify(&lookup));
        let tree = next.expect("commit").next.tree().expect("tree");
        let confirmed = self.get(0, &Content::Commit(new.commit));
        assert_eq!(confirmed, Outcome::Joined(account(2)));
        Content::Welcome(new.welcome, tree)
    }

    /// Accounts 1 and 2 in a conversation.
    fn pair() -> Self {
        let mut world = Self::new([1, 2]);
        let welcome = world.start(&[world.package(1, true, NOW)]);
        assert_eq!(world.get(1, &welcome), Outcome::Joined(account(1)));
        world
    }

    /// A phone processes the next entry of its queue.
    fn get(&mut self, n: usize, content: &Content) -> Outcome {
        self.0[n].last += 1;
        let (id, last) = (&self.1, self.0[n].last);
        let outcome = self.save(n, |m, basis| m.process(last, id, content, basis));
        outcome.expect("process")
    }

    fn send(&self, n: usize, message: u8) -> Result<Content, MessengerError> {
        let message = MessageId::from_bytes([message; 16]);
        let sent = self.save(n, |m, basis| {
            m.encrypt(&self.1, message, "hello", None, basis)
        })?;
        HubGroup::check_application(&self.1, 1, &sent).expect("the hub takes it");
        Ok(Content::Message(self.0[n].me, sent))
    }

    /// What the first phone sends without checks: a message with `data`, or
    /// else a commit, which it merges.
    fn forge(&self, commitment: &[u8], data: Option<&[u8]>) -> Vec<u8> {
        let state = state(&self.0[0].disk);
        let signer = state.identity().expect("read").expect("identity").signer;
        let group = MlsGroup::load(&state, &GroupId::from_slice(&self.1)).expect("load");
        let mut group = group.expect("a group");
        group.set_aad(commitment.to_vec());
        let sent = if let Some(data) = data {
            group.create_message(&state, &signer, data).expect("sent")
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

/// What the receiver of message `id` gets.
fn hello(id: u8) -> Outcome {
    let (text, reply_to) = ("hello".into(), None);
    Outcome::Message(Message {
        id: MessageId::from_bytes([id; 16]),
        content: MessageContent::Text { text, reply_to },
    })
}

#[test]
fn every_device_of_two_accounts_reads_what_the_others_send() {
    let mut world = World::new([1, 1, 2]);
    let welcome = world.start(&[1, 2].map(|n| world.package(n, false, NOW)));
    assert_eq!(world.get(1, &welcome), Outcome::Joined(account(2)));
    assert_eq!(world.get(2, &welcome), Outcome::Joined(account(1)));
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
        let next = messenger.creation(&world.1).err();
        assert_eq!(next, Some(MessengerError::Unsaved));
    });
    // The hub took the message, and its answer was lost.
    let [first, second] = [1, 1].map(|id| world.send(0, id).expect("encrypt"));
    // The receiver's process ends before the write.
    world.run(1, |messenger, basis| {
        let read = messenger.process(2, &world.1, &first, basis).expect("read");
        assert_eq!(*read.outcome(), hello(1));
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
    let (disk, joined) = (world.0[1].disk.clone(), Outcome::Joined(account(1)));
    let records = disk.0.borrow().clone();
    let right = [Ok(true), Err(MessengerError::State(StateError::Refused))];
    let mut failures = 0;
    for name in records.keys() {
        world.run(1, |messenger, basis| {
            disk.0.borrow_mut().insert(*name, vec![0; 64]);
            let read = messenger.process(1, &world.1, &welcome, basis);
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
    let mismatched = world.forge(&[0; 32], Some(&newer));
    let newer = world.forge(&commitment, Some(&newer));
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
    let (Content::Welcome(bytes, _), Content::Welcome(_, tree)) = (&welcome, &other) else {
        panic!("not a welcome");
    };
    let other_tree = Content::Welcome(bytes.clone(), tree.clone());
    let mismatch = Outcome::Refused(MessengerError::TreeHashMismatch);
    assert_eq!(world.get(1, &other_tree), mismatch);

    // Nobody asked the directory yet: the entry waits.
    world.0[0].listed = None;
    let asked = world.run(1, |m, basis| m.process(2, &world.1, &welcome, basis).err());
    assert_eq!(asked, Some(MessengerError::AskDirectory(account(1))));
    world.0[0].listed = Some(KeyStatus::Active);
    assert_eq!(world.get(1, &welcome), Outcome::Joined(account(1)));

    // The last-resort package opens each welcome, but the same one again must
    // not start the keys of the messages again.
    world.1 = other_id;
    assert_eq!(world.get(1, &other), Outcome::Joined(account(1)));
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
    let create = |world: &World, packages: &[Vec<u8>]| {
        let created = world.save(0, |m, basis| m.create(account(2), packages, basis));
        created.expect_err("refused")
    };
    let wrong = MessengerError::WrongDevices;
    assert_eq!(create(&world, &[bob.clone(), carol.clone()]), wrong);
    assert_eq!(create(&world, &[carol]), wrong);
    let revoked = MessengerError::Group(Error::CertificateInvalid(0, Invalid::WrongSigner));
    world.0[1].listed = Some(KeyStatus::RevokedAt(NOW));
    assert_eq!(create(&world, &[bob]), revoked);
}

#[test]
fn a_change_of_the_devices_stops_the_conversation() {
    let stuck = Outcome::Stuck(MessengerError::DevicesChange);
    for n in 0..3 {
        let mut world = World::pair();
        let sent = world.send(0, 1).expect("encrypt");
        let commit = Content::Commit(world.forge(&[], None));
        let after_it = Content::Message(world.0[0].me, world.forge(&[0; 32], Some(b"")));
        let change = &[Content::DevicesGo, commit, after_it][n];
        assert_eq!(world.get(1, change), stuck, "change {n}");
        let refused = Outcome::Refused(MessengerError::Stuck);
        assert_eq!(world.get(1, &sent), refused);
        assert_eq!(world.send(1, 2).err(), Some(MessengerError::Stuck));
    }
}

#[test]
fn nothing_is_encrypted_for_a_device_the_directory_revoked() {
    let mut world = World::pair();
    world.0[1].listed = Some(KeyStatus::RevokedAt(NOW));
    let revoked = Error::CertificateInvalid(1, Invalid::WrongSigner);
    assert_eq!(world.send(0, 1).err(), Some(MessengerError::Group(revoked)));
}

#[test]
fn a_key_package_opens_a_welcome_until_its_time_is_over() {
    let day = |n: u64| UnixTime::from_secs(NOW.as_secs() + n * 86_400);
    // A regular one: 7 days and 31. One of last resort: 31 after the next.
    for (last_resort, last_day) in [(false, 37), (true, 35)] {
        for (now, opens) in [(last_day, true), (last_day + 1, false)] {
            let mut world = World::new([1, 2]);
            let welcome = world.start(&[world.package(1, last_resort, NOW)]);
            world.package(1, last_resort, day(5));
            world.package(1, false, day(now));
            let joined = world.get(1, &welcome) == Outcome::Joined(account(1));
            assert_eq!(joined, opens, "last resort: {last_resort}, day {now}");
        }
    }
}
