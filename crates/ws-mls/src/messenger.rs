//! The conversations of one device: messaging sections 5.3, 5.5, 6.3, 7.3 to
//! 7.8, 8.2 to 8.4, 9 and 12.2, from the side of a device.

use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use openmls::group::{LeafNodeLifetimePolicy, ProcessMessageError, StageCommitError};
use openmls::prelude::{
    ContentType, CreationFromExternalError, GroupId, KeyPackage, KeyPackageRef, LeafNode,
    LeafNodeIndex, Lifetime, MlsGroup, MlsGroupJoinConfig, MlsMessageBodyIn, MlsMessageIn,
    MlsMessageOut, PURE_PLAINTEXT_WIRE_FORMAT_POLICY, ProcessedMessageContent, Proposal,
    ProtocolMessage, RatchetTreeIn, Sender, StagedCommit, StagedWelcome, WelcomeError,
    tls_codec::{Deserialize as _, Serialize as _, VLBytes},
};
use openmls::treesync::errors::ApplyUpdatePathError;
use openmls_traits::{OpenMlsProvider as _, signatures::Signer as _};
use serde::{Deserialize, Serialize};
use ws_crypto::{ContentHasher, SymmetricKey, random_bytes};
use ws_protocol::message::{
    Attachment, Evidence, Message, MessageId, ReplyTo, encode_attachment, encode_group_name,
    encode_text, evidence, frank, open,
};
use ws_protocol::post::PublishCode;
use ws_protocol::{AccountId, Error as Invalid, KeyId, UnixTime};

use crate::hub_group::{MAX_ADDS, MAX_LEAVES};
use crate::key_package::read_key_package;
use crate::state::Kind;
use crate::verify::{
    Mark, claims, inspect_leaf, verify_devices, verify_staged_commit, verify_tree,
};
use crate::{
    CIPHERSUITE, Changes, DeviceKeyAnswer, DeviceState, Error, KeyPackageCheckError, MlsIdentity,
    Records, StateError, capabilities, ensure_post_quantum, leaves,
};

/// Names a conversation: its MLS group id.
pub type ConversationId = [u8; 32];

/// The conversations of one device, each with one other account or a group of
/// several. Which of the two it is stands for good (messaging section 7.1).
///
/// An operation gives an [`Unsaved`]: write its changes, call
/// [`saved`](Self::saved), and only then send, acknowledge or show. An error
/// changes nothing. To give up on a write, open the messenger anew.
///
/// The messenger checks every leaf, sender and message itself. The caller
/// verifies the directory's answers it hands in.
///
/// # When the devices change
///
/// After a start, and whenever it read the whole queue, the app calls
/// [`change`](Self::change) for each conversation. If a device has to go or
/// the account leaves, there is then a [`request`](Self::request) to send,
/// and [`answered`](Self::answered) takes what the hub said. Without an
/// answer the app reads the queue and sends the same request again. Nothing
/// is encrypted before the queue brought the commit that removes the device.
///
/// Decision: a message that the hub took before a revocation still counts,
/// and the notice carries the change. So what has to go stands with the
/// conversation, beside the directory's answers. Rejected: the answers alone,
/// with which the last messages of a deleted account are lost to whoever was
/// offline.
pub struct Messenger<R> {
    state: DeviceState<R>,
    account: AccountId,
    identity: MlsIdentity,
}

/// A device of an account.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Device {
    /// The account.
    pub account: AccountId,
    /// The id of the device key.
    pub key_id: KeyId,
}

/// What the directory says about a device key.
#[derive(Clone, Copy)]
pub enum DirectoryAnswer<'a> {
    /// It lists the key.
    Listed(DeviceKeyAnswer<'a>),
    /// It was asked for the account and lists no such key. For
    /// [`Messenger::process`] it was asked after the entry came: an older
    /// answer lacks a device that is new since, and the members would remove
    /// that device.
    NotListed,
    /// Nobody asked it yet, see [`MessengerError::AskDirectory`].
    Unasked,
}

/// What the checks of an operation rest on.
#[derive(Clone, Copy)]
pub struct Basis<'d, 'a> {
    /// The current time.
    pub now: UnixTime,
    /// The verified answers of the directory about a device that a leaf names.
    pub directory: &'d dyn Fn(&Device) -> DirectoryAnswer<'a>,
}

/// The result of an operation whose changes are not on disk yet.
#[must_use = "write the changes, then call Messenger::saved"]
pub struct Unsaved<T> {
    changes: Changes,
    value: T,
}

impl<T> Unsaved<T> {
    /// What to write, all of it or nothing.
    pub fn changes(&self) -> &Changes {
        &self.changes
    }
}

impl Unsaved<Outcome> {
    /// The outcome, for the app to store in the same write.
    pub fn outcome(&self) -> &Outcome {
        &self.value
    }
}

impl Unsaved<ConversationId> {
    /// The id of the new conversation, for the app to store in the same write.
    pub fn id(&self) -> &ConversationId {
        &self.value
    }
}

/// What an entry of the device's queue holds, as the hub served it.
#[derive(Clone)]
pub enum Content {
    /// An application message, and who sent it as the hub says.
    Message(Device, Vec<u8>),
    /// A commit, the own one too.
    Commit(Vec<u8>),
    /// A welcome, the tree fetched for it, and whether the hub says that it is
    /// for a group, and not for a direct chat.
    ///
    /// Decision: the hub's word. A group that shrank to two accounts looks like
    /// a direct chat in the tree. A hub that lies here needs a member who
    /// brings a third account in, whom the app shows. Rejected: a mark in the
    /// group context, which may hold no extension (messaging section 8.7).
    ///
    /// The last value is what it replaces as the hub says. It counts only if the
    /// id of the conversation says so too, see [`Messenger::replaces`].
    Welcome(Vec<u8>, Vec<u8>, bool, Option<Replaces>),
    /// A proposal by which an account leaves.
    Leave(Vec<u8>),
    /// The notice of a revoked device. It proves nothing: the app forgets
    /// first what the directory said of the key, so that the messenger asks
    /// for a new answer.
    DeviceRevoked(KeyId),
    /// The notice of a deleted account.
    AccountDeleted(AccountId),
    /// The notice that a group was started in place of this one without this
    /// account, which is its own (messaging section 8.10).
    Replaced(AccountId),
}

/// What an entry of the queue led to.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// A new message of the account the entry names, and what a report of it
    /// needs from this device, which the app stores with it.
    Message(Message, Option<Evidence>),
    /// A message of a version this one cannot show. The app says so.
    Unsupported,
    /// The device is in a conversation, also the creator: with this account, or
    /// in a group.
    Joined(Option<AccountId>),
    /// A commit changed the devices. The app shows who came.
    Changed {
        /// The devices that came.
        added: Vec<Device>,
        /// The devices that went.
        removed: Vec<Device>,
        /// The accounts that had no device before.
        came: Vec<AccountId>,
        /// The accounts that have none any more, and did not lose the last one
        /// to a revocation.
        went: Vec<AccountId>,
    },
    /// Devices have to go: see [`Messenger::change`].
    DevicesGo,
    /// The own account left, or a commit removed this device.
    Ended,
    /// The hub says that others go on in a group without this account. Nothing
    /// changes here: who did not go there still reads what is sent.
    LeftOut,
    /// It came before, or changes nothing, so there is nothing to show.
    Repeated,
    /// The entry is lost, and the conversation goes on.
    Refused(MessengerError),
    /// This device cannot go on in the conversation. The app says so.
    Stuck(MessengerError),
}

/// The request that creates a conversation (messaging section 8.6).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Creation {
    /// The `GroupInfo` of epoch 0.
    pub group_info: Vec<u8>,
    /// The tree of epoch 0.
    pub tree: Vec<u8>,
    /// The first commit.
    pub commit: Vec<u8>,
    /// Its welcome.
    pub welcome: Vec<u8>,
    /// The conversation that it takes the place of.
    pub replaces: Option<Replaces>,
}

/// What a replacement takes the place of (messaging section 8.10).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "StoredReplaces", into = "StoredReplaces")]
pub struct Replaces {
    /// The conversation that is over.
    pub group: ConversationId,
    /// The account that is left out.
    pub without: Option<AccountId>,
}

/// What the hash that names a replacement begins with.
const REPLACEMENT_CONTEXT: &[u8] = b"whitespace/messaging/v1/replacement";

impl Replaces {
    /// The id of a replacement: `random`, and the rest a hash of that and of
    /// what it replaces. So nobody can say later of another conversation that it
    /// is one.
    fn id(&self, random: [u8; 8]) -> ConversationId {
        let mut hasher = ContentHasher::new();
        let without = self.without.as_ref().map(|one| &one.as_bytes()[..]);
        for part in [REPLACEMENT_CONTEXT, &random, &self.group] {
            hasher.update(part);
        }
        hasher.update(without.unwrap_or_default());
        let mut id = *hasher.finalize().as_bytes();
        for (byte, random) in id.iter_mut().zip(random) {
            *byte = random;
        }
        id
    }

    /// Whether whoever chose `id` meant this.
    fn is_meant(&self, id: &ConversationId) -> bool {
        let random = id.first_chunk();
        random.is_some_and(|random| self.id(*random) == *id)
    }
}

type StoredReplaces = (ConversationId, Option<[u8; 16]>);

impl From<StoredReplaces> for Replaces {
    fn from((group, without): StoredReplaces) -> Self {
        let without = without.map(AccountId::from_bytes);
        Self { group, without }
    }
}

impl From<Replaces> for StoredReplaces {
    fn from(replaces: Replaces) -> Self {
        let without = replaces.without.map(|account| *account.as_bytes());
        (replaces.group, without)
    }
}

/// What the app sends to the hub for a conversation.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Request {
    /// Creates it.
    Create(Creation),
    /// Changes its devices.
    Commit {
        /// The commit.
        commit: Vec<u8>,
        /// Its welcome, if it adds a device.
        welcome: Option<Vec<u8>>,
    },
    /// Leaves it: a proposal for each device of the account.
    Leave(Vec<Vec<u8>>),
}

/// The codes with which the hub refuses a creation or a commit for good. It
/// answers `epoch_conflict` before it looks for any of them if it knows the
/// group of a creation or has left the epoch of a commit. So a request with
/// such an answer was not taken before either.
const FINAL: [&str; 17] = [
    "malformed",
    "over_limit",
    "unsupported_algorithm",
    "wrong_signer",
    "bad_signature",
    "wrong_account",
    "not_yet_valid",
    "not_reachable",
    "not_founder",
    "account_left",
    "direct_chat_full",
    "forbidden_proposal",
    "group_full",
    "post_quantum_guard",
    "thread_exists",
    "thread_closed",
    "already_replaced",
];

/// How many key packages a device keeps the private keys of. Each is about
/// 75 KB in the store, for up to 38 days.
pub const MOST_PACKAGES: usize = 100;

/// How long a device that left waits for the commit that removes it
/// (messaging section 7.8).
const LEAVE_DAYS: u64 = 30;

/// Why the messenger did not do something.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[error("the messenger did not do it: {self:?}")]
#[non_exhaustive]
pub enum MessengerError {
    /// The store or the random source failed. Try again.
    State(#[from] StateError),
    /// The changes of the last operation are not [`Messenger::saved`].
    Unsaved,
    /// Ask the directory for this account and repeat the operation.
    AskDirectory(AccountId),
    /// The device knows no such conversation, or the hub has not confirmed it.
    UnknownConversation,
    /// The device cannot go on in the conversation.
    Stuck,
    /// A device has to go first, see [`Messenger::change`], or the devices
    /// changed unseen.
    DevicesChange,
    /// The own account left, or no other one has a device there any more.
    Ended,
    /// An earlier request waits for the hub.
    RequestWaits,
    /// The group would hold more devices than it can.
    GroupFull,
    /// They are more devices than one commit adds.
    TooManyAdded,
    /// The account to take out lost its last device, and can be taken out once
    /// it is back with another.
    NoDevice,
    /// The directory does not confirm the revocation of the notice.
    NotRevoked,
    /// The sender's device was revoked before, or has to go.
    SenderGone,
    /// They are not the devices of the accounts named, or not this account's.
    WrongDevices,
    /// The hub names another sender than the one who signed the message.
    WrongSender,
    /// The tree is not the one the welcome names.
    TreeHashMismatch,
    /// MLS refuses it: it is old, does not decrypt or has a wrong signature.
    Mls,
    /// A commit whose membership tag and signature are right, and whose secrets
    /// or confirmation tag are not. The hub cannot see that.
    BadCommit,
    /// A key package fails its checks.
    Package(#[from] KeyPackageCheckError),
    /// A leaf or the group fails its checks.
    Group(#[from] Error),
    /// The plaintext fails the checks of messaging section 9.2.
    Message(#[from] Invalid),
    /// The text cannot be sent.
    Text(PublishCode),
    /// The device holds the keys of [`MOST_PACKAGES`].
    TooManyPackages,
}

impl MessengerError {
    /// Whether nobody but its committer can have caused that a commit is refused
    /// for this. A certificate also rests on the time and on what the directory
    /// said.
    fn blames(&self) -> bool {
        match self {
            Self::BadCommit => true,
            Self::Group(error) => !matches!(error, Error::CertificateInvalid(..) | Error::Provider),
            _ => false,
        }
    }
}

type Result<T, E = MessengerError> = std::result::Result<T, E>;

/// The stored part of a conversation that MLS does not keep.
#[derive(Default, Serialize, Deserialize)]
struct Chat {
    /// The other account of a direct chat, `None` for a group.
    with: Option<[u8; 16]>,
    /// The epoch this device joined at, 0 for its creator until the hub
    /// confirms. No earlier welcome may start the ratchets again.
    epoch: u64,
    stuck: bool,
    /// The other account whose commit this device refused, if it is known to be
    /// at fault.
    refused: Option<[u8; 16]>,
    /// The devices that have to go, by the id of the key.
    marks: Vec<([u8; 32], Mark)>,
    /// The accounts that may come back without a device here: those that lost
    /// the last one to a revocation (messaging section 7.7), and those that a
    /// replacement did not reach yet (section 8.10).
    lost: BTreeSet<[u8; 16]>,
    leave: Leave,
    /// What it takes the place of, as its id says.
    replaces: Option<Replaces>,
    /// The account of the device whose welcome this one took last.
    by: Option<[u8; 16]>,
}

/// What [`Messenger::advance`] is to do beside removing who has to go.
enum Wish<'a> {
    /// Bring in devices of the accounts that are there.
    Devices(&'a [Vec<u8>]),
    /// Bring these accounts in.
    Invite(&'a [AccountId], &'a [Vec<u8>]),
    /// Remove this account.
    Expel(AccountId),
}

/// Whether the own account leaves.
#[derive(Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
enum Leave {
    #[default]
    No,
    /// The person wants to, and the hub has not said that it knows.
    Asked,
    /// The hub knows since this second.
    Taken(u64),
}

/// A leaf, its device, and whether it has to go.
type Leaf = (LeafNodeIndex, Device, Option<Mark>);

impl Chat {
    fn mark_of(&self, key: &KeyId) -> Option<Mark> {
        let mut marks = self.marks.iter();
        let mark = marks.find(|(marked, _)| marked == key.as_bytes());
        mark.map(|(_, mark)| *mark)
    }

    /// The mark of a device of the group, also if only the directory gives it.
    fn standing(
        &self,
        device: &Device,
        leaf: &LeafNode,
        index: u32,
        basis: Basis<'_, '_>,
    ) -> Result<Option<Mark>> {
        match self.mark_of(&device.key_id) {
            None => Ok(checked(leaf, index, basis)?.1),
            mark => Ok(mark),
        }
    }

    /// An account that left or was deleted does not come back, so `Gone`
    /// stays. So does what a notice said.
    fn mark(&mut self, key: &KeyId, mark: Mark) {
        let known = self.mark_of(key);
        let told = matches!(known, Some(Mark::Revoked { told: true, .. }));
        if known != Some(Mark::Gone) && (!told || mark == Mark::Gone) {
            self.unmark(key);
            self.marks.push((*key.as_bytes(), mark));
        }
    }

    fn unmark(&mut self, key: &KeyId) {
        self.marks.retain(|(marked, _)| marked != key.as_bytes());
    }
}

impl<R: Records> Messenger<R> {
    /// Opens the conversations of a device. `identity` gives a new MLS identity
    /// the first time, such as [`new_mls_identity`](crate::new_mls_identity).
    pub fn open(
        state: DeviceState<R>,
        account: AccountId,
        identity: impl FnOnce() -> std::result::Result<MlsIdentity, Error>,
    ) -> Result<(Self, Unsaved<()>)> {
        let stored = state.identity()?;
        let new = stored.is_none();
        let identity = stored.map_or_else(identity, Ok)?;
        if new {
            state.set_identity(&identity)?;
        }
        if identity.credential.credential.serialized_content() != account.as_bytes() {
            return Err(MessengerError::WrongDevices);
        }
        let (changes, value) = (state.changes(), ());
        let messenger = Self {
            state,
            account,
            identity,
        };
        Ok((messenger, Unsaved { changes, value }))
    }

    /// Says that the changes of an operation are on disk, and gives its result.
    pub fn saved<T>(&self, unsaved: Unsaved<T>) -> T {
        self.state.saved(&unsaved.changes);
        unsaved.value
    }

    /// Runs one operation: all its changes, or an error and none.
    fn operate<T>(&self, run: impl FnOnce() -> Result<T>) -> Result<Unsaved<T>> {
        if self.state.changes().iter().next().is_some() {
            return Err(MessengerError::Unsaved);
        }
        let result = run();
        let failure = self.state.take_failure();
        let result = failure.map_or(result, |failure| Err(failure.into()));
        let changes = self.state.changes();
        if result.is_err() {
            self.state.discard();
        }
        result.map(|value| Unsaved { changes, value })
    }

    /// Makes a key package to publish, a regular one or that of last resort,
    /// and forgets the private keys of those whose welcome can no longer come
    /// (messaging section 6.3). Of a device that holds the keys of
    /// [`MOST_PACKAGES`] it asks to wait until some of them expired.
    pub fn key_package(&self, last_resort: bool, now: UnixTime) -> Result<Unsaved<Vec<u8>>> {
        let days = if last_resort { 365 } else { 7 };
        self.operate(|| {
            // Each with the time to forget it, and whether it is of last resort.
            let mut published: Vec<(KeyPackageRef, u64, bool)> =
                self.state.get(Kind::Published, &())?.unwrap_or_default();
            for (package, until, _) in &published {
                if *until <= now.as_secs() {
                    self.state.forget_key_package(package)?;
                }
            }
            published.retain(|(_, until, _)| *until > now.as_secs());
            // The last places are for packages of last resort.
            let places = if last_resort { 0 } else { 10 };
            if published.len().saturating_add(places) >= MOST_PACKAGES {
                return Err(MessengerError::TooManyPackages);
            }
            let (state, own) = (&self.state, &self.identity);
            let bundle = KeyPackage::builder()
                .key_package_lifetime(lifetime(now, days))
                .leaf_node_capabilities(capabilities())
                .leaf_node_extensions(own.leaf_extensions.clone())
                .build(CIPHERSUITE, state, &own.signer, own.credential.clone())
                .map_err(mls)?;
            let package = bundle.key_package();
            let name = package.hash_ref(state.crypto()).map_err(mls)?;
            if last_resort {
                state.keep_key_package(&name)?;
            }
            published.push((name, after(now, days.saturating_add(31)), last_resort));
            state.put(Kind::Published, &(), &published)?;
            package.tls_serialize_detached().map_err(mls)
        })
    }

    /// Says that the hub has the newest package of last resort in the place of
    /// those before it, whose keys are of use for 31 more days.
    pub fn last_resort_published(&self, now: UnixTime) -> Result<Unsaved<()>> {
        self.operate(|| {
            let mut published: Vec<(KeyPackageRef, u64, bool)> =
                self.state.get(Kind::Published, &())?.unwrap_or_default();
            let replaced = published.iter_mut().rev().filter(|(_, _, last)| *last);
            for (_, until, _) in replaced.skip(1) {
                *until = after(now, 31).min(*until);
            }
            Ok(self.state.put(Kind::Published, &(), &published)?)
        })
    }

    /// Starts a conversation: a direct chat `with` one account, or a `group` with
    /// one or several. Of two accounts it is one only for the thread of a
    /// collaboration, since the hub calls every other a direct chat. `packages`
    /// are what the hub handed out: one for each device of these accounts and
    /// for each other one of the own account. [`request`](Self::request) gives
    /// what to send.
    pub fn create(
        &self,
        with: &[AccountId],
        group: bool,
        packages: &[Vec<u8>],
        basis: Basis<'_, '_>,
    ) -> Result<Unsaved<ConversationId>> {
        self.start(None, with, group, packages, basis)
    }

    /// Starts a conversation in place of one that is over, as
    /// [`create`](Self::create) does, with everybody who belongs to it. One of
    /// them has to have a device among `packages`. Any member brings in the
    /// others later, with [`change`](Self::change).
    ///
    /// It leaves out nobody or the account that [`blamed`](Self::blamed) names,
    /// and nobody of a direct chat. This device need not know the old
    /// conversation, as after a restore. The caller knows what the hub has to
    /// say: that the old one is over, and who is on the list of a thread, of
    /// which nobody is left out either.
    pub fn replace(
        &self,
        replaces: Replaces,
        with: &[AccountId],
        group: bool,
        packages: &[Vec<u8>],
        basis: Basis<'_, '_>,
    ) -> Result<Unsaved<ConversationId>> {
        self.start(Some(replaces), with, group, packages, basis)
    }

    fn start(
        &self,
        replaces: Option<Replaces>,
        with: &[AccountId],
        group: bool,
        packages: &[Vec<u8>],
        basis: Basis<'_, '_>,
    ) -> Result<Unsaved<ConversationId>> {
        self.operate(|| {
            let (added, devices) = self.packages(packages, basis)?;
            let expected: BTreeSet<_> = with.iter().copied().collect();
            let with = direct(&expected).filter(|_| !group);
            let there = self.others(&devices);
            let missing: BTreeSet<_> = expected.difference(&there).copied().collect();
            let fits = match &replaces {
                None => missing.is_empty(),
                Some(replaces) => self.may_replace(replaces, &expected, with)?,
            };
            if there.is_empty() || !there.is_subset(&expected) || !fits {
                return Err(MessengerError::WrongDevices);
            }
            let id = match &replaces {
                None => random_bytes(),
                Some(replaces) => random_bytes().map(|random| replaces.id(random)),
            };
            let id: ConversationId = id.map_err(|_| StateError::Random)?;
            let (state, own) = (&self.state, &self.identity);
            let mut group = MlsGroup::builder()
                .with_group_id(GroupId::from_slice(&id))
                .ciphersuite(CIPHERSUITE)
                .with_capabilities(capabilities())
                .lifetime(lifetime(basis.now, 365))
                .with_leaf_node_extensions(own.leaf_extensions.clone())
                .map_err(mls)?
                .with_wire_format_policy(PURE_PLAINTEXT_WIRE_FORMAT_POLICY)
                .build(state, &own.signer, own.credential.clone())
                .map_err(mls)?;
            let group_info = self.group_info(&group)?;
            let tree = group.export_ratchet_tree();
            let (commit, welcome) = self.stage(&mut group, added, Vec::new())?;
            let creation = Creation {
                group_info,
                tree: tree.tls_serialize_detached().map_err(mls)?,
                commit,
                welcome: welcome.ok_or(MessengerError::Mls)?,
                replaces,
            };
            state.put(Kind::Request, &id, &Request::Create(creation))?;
            let chat = Chat {
                with,
                lost: missing.iter().map(|one| *one.as_bytes()).collect(),
                replaces,
                ..Chat::default()
            };
            state.put(Kind::Conversation, &id, &chat)?;
            Ok(id)
        })
    }

    /// Whether a conversation with `accounts`, a direct chat `with` one or a
    /// group, can take the place of the old one by what this device knows of it.
    fn may_replace(
        &self,
        replaces: &Replaces,
        accounts: &BTreeSet<AccountId>,
        with: Option<[u8; 16]>,
    ) -> Result<bool> {
        let old: Option<Chat> = self.state.get(Kind::Conversation, &replaces.group)?;
        let refused = old.as_ref().and_then(|old| old.refused);
        let out = replaces
            .without
            .is_none_or(|out| refused == Some(*out.as_bytes()) && !accounts.contains(&out));
        let same = old.is_none_or(|old| old.with == with);
        Ok(out && same && !accounts.contains(&self.account))
    }

    /// Key packages that this device may add, and their devices. No exception
    /// of messaging section 5.3 counts for them.
    fn packages(
        &self,
        packages: &[Vec<u8>],
        basis: Basis<'_, '_>,
    ) -> Result<(Vec<KeyPackage>, BTreeSet<Device>)> {
        let read = |bytes: &Vec<u8>| {
            let package = read_key_package(self.state.crypto(), bytes, basis.now)?;
            match checked(package.leaf_node(), 0, basis)? {
                (device, None) => Ok((package, device)),
                _ => Err(Error::CertificateInvalid(0, Invalid::WrongSigner).into()),
            }
        };
        packages.iter().map(read).collect()
    }

    /// Makes a commit, which waits in the group until the queue brings it, and
    /// its welcome.
    ///
    /// Decision: it names each removal itself. Rejected: a reference to the
    /// proposal of a leave, which fails for a member that lacks it.
    fn stage(
        &self,
        group: &mut MlsGroup,
        added: Vec<KeyPackage>,
        removed: Vec<LeafNodeIndex>,
    ) -> Result<(Vec<u8>, Option<Vec<u8>>)> {
        let there = leaves(group).count().saturating_sub(removed.len());
        if there.saturating_add(added.len()) > MAX_LEAVES {
            return Err(MessengerError::GroupFull);
        }
        if added.len() > MAX_ADDS {
            return Err(MessengerError::TooManyAdded);
        }
        // The hub chose the packages. If two were for one device, the others
        // would refuse the commit and blame this account.
        let stay = leaves(group).filter(|(leaf, _)| !removed.contains(&LeafNodeIndex::new(*leaf)));
        let new = added.iter().map(KeyPackage::leaf_node);
        verify_devices(stay.map(|(_, leaf)| leaf).chain(new))?;
        let (state, own) = (&self.state, &self.identity);
        let bundle = group
            .commit_builder()
            .consume_proposal_store(false)
            .propose_adds(added)
            .propose_removals(removed)
            .leaf_node_lifetime_policy(LeafNodeLifetimePolicy::Skip)
            .load_psks(state)
            .map_err(mls)?
            .build(state.rand(), state.crypto(), &own.signer, |_| true)
            .map_err(mls)?
            .stage_commit(state)
            .map_err(mls)?;
        let welcome = bundle
            .to_welcome_msg()
            .as_ref()
            .map(serialize)
            .transpose()?;
        Ok((serialize(bundle.commit())?, welcome))
    }

    /// What the hub has not confirmed yet. Read the queue to its end first: it
    /// may hold the commit of an earlier try. Then send it, also again after a
    /// start or without an answer, and hand in the answer with
    /// [`answered`](Self::answered).
    pub fn request(&self, id: &ConversationId) -> Result<Option<Request>> {
        // Not before the pending commit is on disk.
        self.operate(|| Ok(self.state.get(Kind::Request, id)?))
            .map(|request| request.value)
    }

    /// Takes the hub's answer to the [`request`](Self::request): `None` if it
    /// took it, or the code of its refusal. A commit that it refused for good
    /// is dropped, and a leave that it knows is done. Whom the dropped commit
    /// brings in stops to be [`missing`](Self::missing) if they left or were
    /// taken out meanwhile. The hub names one of them alone, so bring them in
    /// with a commit for each.
    ///
    /// Any other refusal changes nothing. After `epoch_conflict` the queue
    /// tells which commit counted, and it can be this one.
    pub fn answered(
        &self,
        id: &ConversationId,
        refusal: Option<&str>,
        now: UnixTime,
    ) -> Result<Unsaved<()>> {
        self.operate(|| {
            let (mut chat, mut group) = self.chat(id)?;
            let known = refusal.is_none_or(|code| code == "not_a_member");
            let refused = refusal.is_some_and(|code| FINAL.contains(&code));
            // The hub looks at the epoch of a commit before this, but at
            // nothing of a creation, which it may have taken.
            let suspended = refusal == Some("account_suspended");
            match self.state.get(Kind::Request, id)? {
                Some(Request::Create(_)) if refused || refusal == Some("not_a_member") => {
                    return self.end(id, chat, group);
                }
                Some(Request::Commit { .. }) if refused || suspended => {
                    if matches!(refusal, Some("account_left" | "not_founder")) {
                        let adds = group.pending_commit().into_iter();
                        for add in adds.flat_map(StagedCommit::add_proposals) {
                            let leaf = add.add_proposal().key_package().leaf_node();
                            chat.lost.remove(named(leaf, 0)?.account.as_bytes());
                        }
                        self.state.put(Kind::Conversation, id, &chat)?;
                    }
                    group.clear_pending_commit(&self.state)?;
                }
                Some(Request::Leave(_)) if known => {
                    chat.leave = Leave::Taken(now.as_secs());
                    self.state.put(Kind::Conversation, id, &chat)?;
                }
                _ => return Ok(()),
            }
            Ok(self.state.remove(Kind::Request, id)?)
        })
    }

    /// The devices in a conversation, by which the app also knows who is in it.
    /// One that the directory lists for one of these accounts and that is
    /// missing here waits to be added.
    pub fn devices(&self, id: &ConversationId) -> Result<Vec<Device>> {
        let (_, group) = self.chat(id)?;
        leaves(&group).map(|(i, leaf)| named(leaf, i)).collect()
    }

    /// The other accounts in a conversation: those with a device in it that does
    /// not leave, and those that lost the last one to a revocation and come back
    /// with the next. Where this device cannot go on, those of its last good
    /// state.
    pub fn accounts(&self, id: &ConversationId) -> Result<BTreeSet<AccountId>> {
        let (chat, group) = self.last(id)?;
        let there = leaves(&group).map(|(i, leaf)| named(leaf, i));
        let there = there.collect::<Result<Vec<_>>>()?;
        let stay = there
            .iter()
            .filter(|device| chat.mark_of(&device.key_id) != Some(Mark::Gone));
        let mut accounts = self.others(stay);
        accounts.extend(chat.lost.iter().copied().map(AccountId::from_bytes));
        accounts.remove(&self.account);
        Ok(accounts)
    }

    /// The accounts among them that have no device here and that any member may
    /// bring in with [`change`](Self::change).
    pub fn missing(&self, id: &ConversationId) -> Result<BTreeSet<AccountId>> {
        let lost = self.last(id)?.0.lost.into_iter();
        Ok(lost.map(AccountId::from_bytes).collect())
    }

    /// What a conversation takes the place of, and whom it leaves out, as whoever
    /// started it meant it (messaging section 8.10).
    pub fn replaces(&self, id: &ConversationId) -> Result<Option<Replaces>> {
        Ok(self.last(id)?.0.replaces)
    }

    /// The account whose device added this one, by the signature in the welcome.
    /// It can be the own one. `None` where this device started the conversation.
    pub fn added_by(&self, id: &ConversationId) -> Result<Option<AccountId>> {
        Ok(self.last(id)?.0.by.map(AccountId::from_bytes))
    }

    /// The other account whose commit this device refused (messaging section
    /// 8.9). `None` also if the hub can be the cause: it changed the commit, held
    /// back a proposal, or its word about a device decided.
    pub fn blamed(&self, id: &ConversationId) -> Result<Option<AccountId>> {
        Ok(self.last(id)?.0.refused.map(AccountId::from_bytes))
    }

    /// Makes the [`request`](Self::request) that a conversation needs: a commit
    /// that removes each device that has to go and adds those of `packages`, or
    /// the leave that [`leave`](Self::leave) asked for. Nothing happens if
    /// nothing is needed, or while an earlier request waits.
    ///
    /// `packages` are key packages of devices of the accounts there that are not
    /// in the conversation, or that fell behind in it and come back (messaging
    /// section 7.7). After another member's commit won, compare them with
    /// [`devices`](Self::devices) again. An account that left, or that a member
    /// removed, does not come back this way.
    pub fn change(
        &self,
        id: &ConversationId,
        packages: &[Vec<u8>],
        basis: Basis<'_, '_>,
    ) -> Result<Unsaved<()>> {
        self.operate(|| {
            let (chat, group) = self.chat(id)?;
            self.advance(id, chat, group, &Wish::Devices(packages), basis)
        })
    }

    /// Makes the [`request`](Self::request) that brings `accounts` into a
    /// group, with `packages` of their devices. They read what is sent from
    /// then on. The hub takes it from the group's founder alone, and refuses an
    /// account that left by itself (messaging section 7.4).
    ///
    /// If another member's commit wins, the request is void: ask
    /// [`devices`](Self::devices) and call this again.
    pub fn invite(
        &self,
        id: &ConversationId,
        accounts: &[AccountId],
        packages: &[Vec<u8>],
        basis: Basis<'_, '_>,
    ) -> Result<Unsaved<()>> {
        self.wish(id, &Wish::Invite(accounts, packages), basis)
    }

    /// Makes the [`request`](Self::request) that removes `account` with every
    /// device from a group. The hub takes it from the founder alone. It is void
    /// as [`invite`](Self::invite) says. An account whose devices are all
    /// revoked gives [`MessengerError::NoDevice`]: the hub does not tell this
    /// from a removal of the devices alone, after which the account comes back
    /// with the next one (messaging section 7.7).
    pub fn expel(
        &self,
        id: &ConversationId,
        account: AccountId,
        basis: Basis<'_, '_>,
    ) -> Result<Unsaved<()>> {
        self.wish(id, &Wish::Expel(account), basis)
    }

    fn wish(
        &self,
        id: &ConversationId,
        wish: &Wish<'_>,
        basis: Basis<'_, '_>,
    ) -> Result<Unsaved<()>> {
        self.operate(|| {
            let (chat, group) = self.chat(id)?;
            if chat.leave != Leave::No {
                return Err(MessengerError::Ended);
            }
            if chat.with.is_some() {
                return Err(MessengerError::WrongDevices);
            }
            if self.state.get::<Request>(Kind::Request, id)?.is_some() {
                return Err(MessengerError::RequestWaits);
            }
            self.advance(id, chat, group, wish, basis)
        })
    }

    /// Leaves a conversation with every device of the account. From now on
    /// nothing is encrypted there. The app keeps [`change`](Self::change)
    /// going until the queue says [`Outcome::Ended`]: another member's commit
    /// can come first, and the leave is then made again.
    pub fn leave(&self, id: &ConversationId, basis: Basis<'_, '_>) -> Result<Unsaved<()>> {
        self.operate(|| {
            let (mut chat, group) = self.chat(id)?;
            if chat.leave == Leave::No {
                chat.leave = Leave::Asked;
                self.state.put(Kind::Conversation, id, &chat)?;
            }
            self.advance(id, chat, group, &Wish::Devices(&[]), basis)
        })
    }

    fn advance(
        &self,
        id: &ConversationId,
        chat: Chat,
        mut group: MlsGroup,
        wish: &Wish<'_>,
        basis: Basis<'_, '_>,
    ) -> Result<()> {
        if chat.epoch == 0 {
            return Err(MessengerError::UnknownConversation);
        }
        if let Leave::Taken(at) = chat.leave {
            if after(UnixTime::from_secs(at), LEAVE_DAYS) <= basis.now.as_secs() {
                self.end(id, chat, group)?;
            }
            return Ok(());
        }
        if self.state.get::<Request>(Kind::Request, id)?.is_some() {
            return Ok(());
        }
        let there = check(&group, &chat, basis)?;
        let request = if chat.leave == Leave::Asked {
            let mut proposals = Vec::new();
            for (leaf, ..) in there.iter().filter(|leaf| leaf.1.account == self.account) {
                let own = &self.identity.signer;
                let proposed = group.propose_remove_member(&self.state, own, *leaf);
                proposals.push(serialize(&proposed.map_err(mls)?.0)?);
            }
            Request::Leave(proposals)
        } else {
            let (packages, out) = match wish {
                Wish::Devices(packages) | Wish::Invite(_, packages) => (*packages, None),
                Wish::Expel(account) => (&[][..], Some(*account)),
            };
            let (added, new) = self.packages(packages, basis)?;
            let (go, stay): (Vec<_>, Vec<_>) = there.iter().partition(|(_, device, mark)| {
                mark.is_some() || new.contains(device) || out == Some(device.account)
            });
            let comes = |new: &Device| {
                let account = new.account;
                // The hub's word does not bring back an account that left.
                let mut has = there
                    .iter()
                    .filter(|(_, there, _)| there.account == account);
                account == self.account
                    || chat.lost.contains(account.as_bytes())
                    || has.any(|(.., mark)| *mark != Some(Mark::Gone))
            };
            let fits = match wish {
                Wish::Devices(_) => {
                    let mut after = stay.iter().map(|(_, device, _)| device).chain(&new);
                    let others = after.any(|device| device.account != self.account);
                    new.iter().all(comes) && (new.is_empty() || others)
                }
                Wish::Invite(accounts, _) => {
                    let named: BTreeSet<_> = accounts.iter().copied().collect();
                    !named.is_empty() && self.others(&new) == named
                }
                Wish::Expel(out) => {
                    let has = there.iter().filter(|leaf| leaf.1.account == *out);
                    let marks: Vec<_> = has.map(|(.., mark)| *mark).collect();
                    let revoked = |mark: &Option<Mark>| matches!(mark, Some(Mark::Revoked { .. }));
                    let is_there = !marks.is_empty();
                    if chat.lost.contains(out.as_bytes()) || (is_there && marks.iter().all(revoked))
                    {
                        return Err(MessengerError::NoDevice);
                    }
                    is_there
                }
            };
            let go: Vec<_> = go.iter().map(|(leaf, ..)| *leaf).collect();
            if go.contains(&group.own_leaf_index()) || !fits {
                return Err(MessengerError::WrongDevices);
            }
            if go.is_empty() && added.is_empty() {
                return Ok(());
            }
            let (commit, welcome) = self.stage(&mut group, added, go)?;
            Request::Commit { commit, welcome }
        };
        Ok(self.state.put(Kind::Request, id, &request)?)
    }

    /// The signed `GroupInfo` of epoch 0 without the `external_pub` extension
    /// (messaging section 8.6), which OpenMLS always adds.
    fn group_info(&self, group: &MlsGroup) -> Result<Vec<u8>> {
        let end = (group.confirmation_tag(), group.own_leaf_index().u32());
        let content = (group.public_group().group_context(), 0_u8, end);
        let content = content.tls_serialize_detached().map_err(mls)?;
        let label = VLBytes::new(b"MLS 1.0 GroupInfoTBS".to_vec());
        let signed = (label, VLBytes::new(content.clone())).tls_serialize_detached();
        let signature = self.identity.signer.sign(&signed.map_err(mls)?);
        let signature = VLBytes::new(signature.map_err(mls)?).tls_serialize_detached();
        // The version and the wire format of an `MLSMessage` come first.
        Ok([vec![0, 1, 0, 4], content, signature.map_err(mls)?].concat())
    }

    /// Processes the entry `number` of the queue. Hand in each one, in order,
    /// and acknowledge it, also a refused one. After an error it waits: ask
    /// the directory or try again.
    ///
    /// `received_at` is when the hub received it, as the entry says.
    pub fn process(
        &self,
        number: u64,
        received_at: UnixTime,
        id: &ConversationId,
        content: &Content,
        basis: Basis<'_, '_>,
    ) -> Result<Unsaved<Outcome>> {
        // It is not earlier now, also if this device's clock is behind. The hub
        // took a new certificate that would else seem to come from the future.
        let now = basis.now.max(received_at);
        let basis = Basis { now, ..basis };
        self.operate(|| {
            let last: Option<u64> = self.state.get(Kind::QueuePosition, &())?;
            if last.is_some_and(|last| number <= last) {
                return Ok(Outcome::Repeated);
            }
            let result = match content {
                Content::Welcome(welcome, tree, group, replaces) => {
                    self.join(id, (welcome, tree), *group, *replaces, basis)
                }
                Content::Message(sender, bytes) => self.receive(id, *sender, bytes, received_at),
                Content::Commit(bytes) => self.commit(id, bytes, received_at, basis),
                Content::Leave(bytes) => self.take_leave(id, bytes, received_at),
                Content::DeviceRevoked(_) | Content::AccountDeleted(_) => {
                    self.notice(id, content, basis)
                }
                Content::Replaced(account) => self.left_out(id, *account),
            };
            // OpenMLS can blame the entry for a failure of the store.
            if let Some(failure) = self.state.take_failure() {
                return Err(failure.into());
            }
            let outcome = match result {
                Err(MessengerError::State(_) | MessengerError::AskDirectory(_)) => return result,
                Err(MessengerError::DevicesChange) => Outcome::Stuck(MessengerError::DevicesChange),
                Err(error) => {
                    self.state.discard();
                    Outcome::Refused(error)
                }
                Ok(outcome) => outcome,
            };
            if let Outcome::Stuck(error) = &outcome {
                self.state.discard();
                let (mut chat, group) = self.chat(id)?;
                chat.stuck = true;
                if let Content::Commit(bytes) = content
                    && error.blames()
                {
                    let committer = committer(&group, bytes);
                    let other = committer.filter(|account| *account != self.account);
                    chat.refused = other.map(|account| *account.as_bytes());
                }
                self.state.remove(Kind::Request, id)?;
                self.state.put(Kind::Conversation, id, &chat)?;
            }
            self.state.put(Kind::QueuePosition, &(), &number)?;
            Ok(outcome)
        })
    }

    /// Applies the commit that the hub took for the current epoch. The hub is
    /// in the next one, so a device that refuses the commit cannot go on
    /// (messaging section 8.9).
    fn commit(
        &self,
        id: &ConversationId,
        bytes: &[u8],
        received_at: UnixTime,
        basis: Basis<'_, '_>,
    ) -> Result<Outcome> {
        let (chat, group) = self.chat(id)?;
        let message = current(&group, bytes)?;
        if message.content_type() != ContentType::Commit {
            return Err(MessengerError::Mls);
        }
        let own = match self.state.get(Kind::Request, id)? {
            Some(Request::Create(Creation { commit, .. }) | Request::Commit { commit, .. }) => {
                commit == bytes
            }
            Some(Request::Leave(_)) | None => false,
        };
        let message = (!own).then_some(message);
        match self.apply(id, chat, group, message, received_at, basis) {
            Err(error @ (MessengerError::State(_) | MessengerError::AskDirectory(_))) => Err(error),
            Err(error) => Ok(Outcome::Stuck(error)),
            Ok(outcome) => Ok(outcome),
        }
    }

    /// Applies the commit in `message`, or without one the own pending commit.
    fn apply(
        &self,
        id: &ConversationId,
        mut chat: Chat,
        mut group: MlsGroup,
        message: Option<ProtocolMessage>,
        received_at: UnixTime,
        basis: Basis<'_, '_>,
    ) -> Result<Outcome> {
        let changed;
        if let Some(message) = message {
            let skip = LeafNodeLifetimePolicy::Skip;
            let message = group.process_message_with_lifetime_policy(&self.state, message, skip);
            let message = message.map_err(refusal)?;
            let committer = message.sender().clone();
            let ProcessedMessageContent::StagedCommitMessage(staged) = message.into_content()
            else {
                return Err(MessengerError::Mls);
            };
            if staged.self_removed() {
                self.end(id, chat, group)?;
                return Ok(Outcome::Ended);
            }
            let mut marked = Vec::new();
            // A revoked device neither commits nor comes in after its time.
            let mut inspect = |leaf: &LeafNode, index| {
                let (device, mark) = checked(leaf, index, basis)?;
                let revoked = |mark: &Mark| matches!(mark, Mark::Revoked { .. });
                let known = chat.mark_of(&device.key_id).filter(revoked).or(mark);
                if known.is_some_and(|mark| revoked(&mark) && !mark.permits(received_at)) {
                    return Err(MessengerError::SenderGone);
                }
                marked.extend(mark.map(|mark| (device.key_id, mark)));
                Ok(())
            };
            if let Sender::Member(index) = committer
                && let Some(leaf) = group.public_group().leaf(index)
            {
                inspect(leaf, index.u32())?;
            }
            let crypto = self.state.crypto();
            verify_staged_commit(&group, &committer, &staged, crypto, &mut inspect)?;
            changed = self.moves(&mut chat, &group, &staged, basis)?;
            for (key, mark) in marked {
                chat.mark(&key, mark);
            }
            let merged = group.merge_staged_commit(&self.state, *staged);
            merged.map_err(mls)?;
        } else {
            let staged = group.pending_commit().ok_or(MessengerError::Mls)?;
            changed = self.moves(&mut chat, &group, staged, basis)?;
            group.merge_pending_commit(&self.state).map_err(mls)?;
        }
        ensure_post_quantum(&group)?;
        // A request of the epoch before is void: the commit that lost, or a
        // leave that `advance` makes again.
        self.state.remove(Kind::Request, id)?;
        let first = chat.epoch == 0;
        if first {
            chat.epoch = group.epoch().as_u64();
        }
        self.state.put(Kind::Conversation, id, &chat)?;
        Ok(match first {
            true => Outcome::Joined(chat.with.map(AccountId::from_bytes)),
            false => changed,
        })
    }

    /// What `commit` changes. Moves the marks along, and
    /// what is known of an account when its last device goes.
    fn moves(
        &self,
        chat: &mut Chat,
        group: &MlsGroup,
        commit: &StagedCommit,
        basis: Basis<'_, '_>,
    ) -> Result<Outcome> {
        let added = commit.add_proposals().map(|add| {
            let device = named(add.add_proposal().key_package().leaf_node(), 0)?;
            let account = device.account;
            let third = |with: [u8; 16]| account != self.account && *account.as_bytes() != with;
            match chat.with.is_some_and(third) {
                true => Err(MessengerError::WrongDevices),
                false => Ok(device),
            }
        });
        let added = added.collect::<Result<Vec<_>>>()?;
        let gone = commit.remove_proposals();
        let gone: Vec<_> = gone.map(|r| r.remove_proposal().removed().u32()).collect();
        let mut stay: BTreeSet<_> = added.iter().map(|device| device.account).collect();
        // Of each account that loses a device, whether each was revoked.
        let (mut removed, mut lost) = (Vec::new(), BTreeMap::new());
        let mut came = self.others(&added);
        came.retain(|account| !chat.lost.contains(account.as_bytes()));
        for (index, leaf) in leaves(group) {
            let device = named(leaf, index)?;
            came.remove(&device.account);
            if !gone.contains(&index) {
                stay.insert(device.account);
                continue;
            }
            let mark = chat.standing(&device, leaf, index, basis)?;
            *lost.entry(device.account).or_insert(true) &=
                matches!(mark, Some(Mark::Revoked { .. }));
            chat.unmark(&device.key_id);
            removed.push(device);
        }
        for account in &stay {
            chat.lost.remove(account.as_bytes());
        }
        lost.retain(|account, _| !stay.contains(account));
        let revoked = lost.iter().filter(|(_, revoked)| **revoked);
        let revoked = revoked.map(|(account, _)| *account.as_bytes());
        chat.lost.extend(revoked);
        lost.retain(|_, revoked| !*revoked);
        Ok(Outcome::Changed {
            added,
            removed,
            came: came.into_iter().collect(),
            went: lost.into_keys().collect(),
        })
    }

    /// Keeps a proposal by which an account leaves: the commit that removes it
    /// can name the proposal by its hash.
    fn take_leave(
        &self,
        id: &ConversationId,
        bytes: &[u8],
        received_at: UnixTime,
    ) -> Result<Outcome> {
        let (mut chat, mut group) = self.chat(id)?;
        let message = current(&group, bytes)?;
        let message = group.process_message(&self.state, message).map_err(mls)?;
        let ProcessedMessageContent::ProposalMessage(proposal) = message.into_content() else {
            return Err(MessengerError::Mls);
        };
        let (Sender::Member(sender), Proposal::Remove(remove)) =
            (proposal.sender(), proposal.proposal())
        else {
            return Err(MessengerError::Mls);
        };
        let device = |index| {
            let leaf = group.public_group().leaf(index);
            named(leaf.ok_or(MessengerError::Mls)?, 0)
        };
        let gone = device(remove.removed())?;
        if device(*sender)?.account != gone.account {
            return Err(MessengerError::WrongSender);
        }
        // The hub had this before any commit of the epoch, and takes none that
        // leaves the device in (messaging section 7.8).
        let removes = |commit: &StagedCommit| {
            let mut removals = commit.remove_proposals();
            removals.any(|removal| removal.remove_proposal().removed() == remove.removed())
        };
        if group
            .pending_commit()
            .is_some_and(|commit| !removes(commit))
        {
            group.clear_pending_commit(&self.state)?;
            self.state.remove(Kind::Request, id)?;
        }
        group.store_pending_proposal(&self.state, *proposal)?;
        chat.mark(&gone.key_id, Mark::Gone);
        let mut outcome = Outcome::DevicesGo;
        if gone.account == self.account {
            chat.leave = Leave::Taken(received_at.as_secs());
            self.state.remove(Kind::Request, id)?;
            outcome = Outcome::Ended;
        }
        self.state.put(Kind::Conversation, id, &chat)?;
        Ok(outcome)
    }

    /// Marks the devices that a notice is about. That of a revocation counts
    /// only if the directory calls the key revoked or does not list it. With
    /// that of the own account the hub took it out of a thread (messaging
    /// section 7.9), which is over here until a new welcome.
    fn notice(
        &self,
        id: &ConversationId,
        notice: &Content,
        basis: Basis<'_, '_>,
    ) -> Result<Outcome> {
        let (mut chat, group) = self.chat(id)?;
        if matches!(notice, Content::AccountDeleted(account) if *account == self.account) {
            self.end(id, chat, group)?;
            return Ok(Outcome::Ended);
        }
        let mut outcome = Outcome::Repeated;
        for (index, leaf) in leaves(&group) {
            let device = named(leaf, index)?;
            let mark = match notice {
                Content::DeviceRevoked(key) if *key == device.key_id => {
                    match checked(leaf, index, basis)?.1 {
                        None => return Err(MessengerError::NotRevoked),
                        Some(Mark::Revoked { at, .. }) => Mark::Revoked { at, told: true },
                        Some(Mark::Gone) => Mark::Gone,
                    }
                }
                Content::AccountDeleted(account) if *account == device.account => Mark::Gone,
                _ => continue,
            };
            chat.mark(&device.key_id, mark);
            outcome = Outcome::DevicesGo;
        }
        self.state.put(Kind::Conversation, id, &chat)?;
        Ok(outcome)
    }

    /// The notice counts also where this device is stuck, as that is when others
    /// start again.
    fn left_out(&self, id: &ConversationId, account: AccountId) -> Result<Outcome> {
        let chat: Option<Chat> = self.state.get(Kind::Conversation, id)?;
        match chat {
            None => Err(MessengerError::UnknownConversation),
            Some(_) if account != self.account => Err(MessengerError::WrongDevices),
            Some(_) => Ok(Outcome::LeftOut),
        }
    }

    /// Deletes the group with its keys. What stays says from which epoch on a
    /// welcome counts.
    fn end(&self, id: &ConversationId, mut chat: Chat, mut group: MlsGroup) -> Result<()> {
        chat.epoch = group.epoch().as_u64();
        group.delete(&self.state)?;
        self.state.remove(Kind::Request, id)?;
        Ok(self.state.put(Kind::Conversation, id, &chat)?)
    }

    fn receive(
        &self,
        id: &ConversationId,
        sender: Device,
        bytes: &[u8],
        received_at: UnixTime,
    ) -> Result<Outcome> {
        let (chat, mut group) = self.chat(id)?;
        let message = current(&group, bytes)?;
        let message = group.process_message(&self.state, message).map_err(mls)?;
        // The key of the message is used from here on. A refusal is an outcome
        // and no error, so that the removal of the key is kept.
        let refused = |error| Ok(Outcome::Refused(error));
        let leaf = match message.sender() {
            Sender::Member(index) => group.public_group().leaf(*index),
            _ => None,
        };
        if leaf.and_then(|leaf| named(leaf, 0).ok()) != Some(sender) {
            return refused(MessengerError::WrongSender);
        }
        let mark = chat.mark_of(&sender.key_id);
        if mark.is_some_and(|mark| !mark.permits(received_at)) {
            return refused(MessengerError::SenderGone);
        }
        let commitment = message.aad().to_vec();
        let epoch = message.epoch().as_u64();
        let ProcessedMessageContent::ApplicationMessage(message) = message.into_content() else {
            return refused(MessengerError::Mls);
        };
        let data = message.into_bytes();
        let message = match open(&data, &commitment) {
            Err(Invalid::UnknownVersion) => return Ok(Outcome::Unsupported),
            Err(error) => return refused(error.into()),
            Ok(message) => message,
        };
        // A sender that got no answer sends a message again.
        let name = (id, sender.account.as_bytes(), message.id.as_bytes());
        if self.state.get::<bool>(Kind::Seen, &name)?.is_some() {
            return Ok(Outcome::Repeated);
        }
        self.state.put(Kind::Seen, &name, &true)?;
        let evidence = evidence(epoch, &data, &message);
        Ok(Outcome::Message(message, evidence))
    }

    fn join(
        &self,
        id: &ConversationId,
        (welcome, tree): (&[u8], &[u8]),
        of_group: bool,
        replaces: Option<Replaces>,
        basis: Basis<'_, '_>,
    ) -> Result<Outcome> {
        let MlsMessageBodyIn::Welcome(welcome) = message(welcome)?.extract() else {
            return Err(MessengerError::Mls);
        };
        let tree = RatchetTreeIn::tls_deserialize_exact(tree).map_err(mls)?;
        let name = GroupId::from_slice(id);
        if let Some(mut old) = MlsGroup::load(&self.state, &name)? {
            old.delete(&self.state)?;
        }
        let config = MlsGroupJoinConfig::builder()
            .wire_format_policy(PURE_PLAINTEXT_WIRE_FORMAT_POLICY)
            .build();
        let staged = StagedWelcome::build_from_welcome(&self.state, &config, welcome)
            .map_err(mls)?
            .with_ratchet_tree(tree)
            .skip_lifetime_validation()
            .build()
            .map_err(|error| match error {
                WelcomeError::PublicGroupError(CreationFromExternalError::TreeHashMismatch) => {
                    MessengerError::TreeHashMismatch
                }
                _ => MessengerError::Mls,
            })?;
        let sender = staged.welcome_sender_index();
        let group = staged.into_group(&self.state).map_err(mls)?;
        let there = check(&group, &Chat::default(), basis)?;
        let by = there.iter().find(|(index, ..)| *index == sender);
        let by = by.map(|(_, device, _)| *device.account.as_bytes());
        let others = self.others(there.iter().map(|(_, device, _)| device));
        let with = direct(&others).filter(|_| !of_group);
        if with.is_none() && !of_group {
            return Err(MessengerError::WrongDevices);
        }
        let epoch = group.epoch().as_u64();
        let old: Option<Chat> = self.state.get(Kind::Conversation, id)?;
        // Nobody brings back an account that left (messaging section 7.4).
        let later = old.is_none_or(|old| {
            old.epoch < epoch && old.with == with && !matches!(old.leave, Leave::Taken(_))
        });
        let extended = group.extensions().iter().next().is_some();
        if *group.group_id() != name || epoch == 0 || extended || !later {
            return Err(MessengerError::Mls);
        }
        let (replaces, mut lost) = match replaces {
            Some(claim) => self.meant(id, claim)?,
            None => (None, BTreeSet::new()),
        };
        // Who comes in later cannot tell who is missing from whom the founder
        // took out before.
        if with.is_some() || epoch != 1 {
            lost.clear();
        }
        lost.retain(|account| !others.contains(account));
        let mut chat = Chat {
            with,
            epoch,
            lost: lost.iter().map(|one| *one.as_bytes()).collect(),
            replaces,
            by,
            ..Chat::default()
        };
        for (_, device, mark) in there {
            mark.into_iter()
                .for_each(|mark| chat.mark(&device.key_id, mark));
        }
        self.state.remove(Kind::Request, id)?;
        self.state.put(Kind::Conversation, id, &chat)?;
        Ok(Outcome::Joined(with.map(AccountId::from_bytes)))
    }

    /// What the replacement `id` replaces, if the hub's `claim` about the old
    /// conversation is true, and who belongs to it by the last good state of that.
    /// Whom it leaves out this device finds by itself among them.
    fn meant(
        &self,
        id: &ConversationId,
        claim: Replaces,
    ) -> Result<(Option<Replaces>, BTreeSet<AccountId>)> {
        let mut accounts = match self.accounts(&claim.group) {
            Err(MessengerError::UnknownConversation) => BTreeSet::new(),
            accounts => accounts?,
        };
        let meant = [claim.without, None]
            .into_iter()
            .chain(accounts.iter().copied().map(Some))
            .map(|without| Replaces { without, ..claim })
            .find(|replaces| replaces.is_meant(id));
        match meant {
            None => accounts.clear(),
            Some(Replaces { without, .. }) => accounts.retain(|one| Some(*one) != without),
        }
        Ok((meant, accounts))
    }

    /// Encrypts a text message for the hub. `message` is 16 fresh random
    /// bytes, and the same ones when the message is sent again, so that the
    /// receivers show it once. The app keeps the text.
    ///
    /// After no answer or `stale_epoch`, process the queue and call it again.
    /// After `fell_behind`, only a new welcome helps. Nothing is encrypted
    /// while a device in the conversation has to go, which gives
    /// [`MessengerError::DevicesChange`].
    pub fn encrypt(
        &self,
        id: &ConversationId,
        message: MessageId,
        text: &str,
        reply_to: Option<ReplyTo>,
        basis: Basis<'_, '_>,
    ) -> Result<Unsaved<Vec<u8>>> {
        self.seal(id, || encode_text(message, text, reply_to), basis)
    }

    /// Encrypts the `name` of a group for the hub, as [`encrypt`](Self::encrypt)
    /// does a text. The members take it from the founder alone. Who comes later
    /// learns it only when the founder sends it again.
    pub fn encrypt_name(
        &self,
        id: &ConversationId,
        message: MessageId,
        name: &str,
        basis: Basis<'_, '_>,
    ) -> Result<Unsaved<Vec<u8>>> {
        self.seal(id, || encode_group_name(message, name), basis)
    }

    /// Encrypts the reference to a file that is at a provider, as
    /// [`encrypt`](Self::encrypt) does a text.
    pub fn encrypt_attachment(
        &self,
        id: &ConversationId,
        message: MessageId,
        attachment: &Attachment,
        caption: &str,
        basis: Basis<'_, '_>,
    ) -> Result<Unsaved<Vec<u8>>> {
        self.seal(
            id,
            || encode_attachment(message, attachment, caption),
            basis,
        )
    }

    /// What [`encrypt`](Self::encrypt) says, for the message `plaintext` gives.
    fn seal(
        &self,
        id: &ConversationId,
        plaintext: impl FnOnce() -> std::result::Result<Vec<u8>, PublishCode>,
        basis: Basis<'_, '_>,
    ) -> Result<Unsaved<Vec<u8>>> {
        self.operate(|| {
            let (chat, mut group) = self.chat(id)?;
            if chat.epoch == 0 {
                return Err(MessengerError::UnknownConversation);
            }
            let there = check(&group, &chat, basis)?;
            if chat.leave != Leave::No {
                return Err(MessengerError::Ended);
            }
            if there.iter().any(|(.., mark)| mark.is_some()) {
                return Err(MessengerError::DevicesChange);
            }
            if self
                .others(there.iter().map(|(_, device, _)| device))
                .is_empty()
            {
                return Err(MessengerError::Ended);
            }
            let plaintext = plaintext().map_err(MessengerError::Text)?;
            let key = SymmetricKey::generate().map_err(|_| StateError::Random)?;
            let (commitment, data) = frank(&plaintext, &key);
            group.set_aad(commitment.to_vec());
            let sent = group.create_message(&self.state, &self.identity.signer, &data);
            serialize(&sent.map_err(mls)?)
        })
    }

    /// A conversation this device can go on in.
    fn chat(&self, id: &ConversationId) -> Result<(Chat, MlsGroup)> {
        let last = self.last(id)?;
        if last.0.stuck {
            return Err(MessengerError::Stuck);
        }
        Ok(last)
    }

    /// The last good state of a conversation, also of one that is stuck.
    fn last(&self, id: &ConversationId) -> Result<(Chat, MlsGroup)> {
        let chat: Option<Chat> = self.state.get(Kind::Conversation, id)?;
        let group = MlsGroup::load(&self.state, &GroupId::from_slice(id))?;
        chat.zip(group).ok_or(MessengerError::UnknownConversation)
    }

    /// The accounts of `devices` beside the own one.
    fn others<'d>(&self, devices: impl IntoIterator<Item = &'d Device>) -> BTreeSet<AccountId> {
        let accounts = devices.into_iter().map(|device| device.account);
        accounts
            .filter(|account| *account != self.account)
            .collect()
    }
}

/// The one account in `others`, if it is one.
fn direct(others: &BTreeSet<AccountId>) -> Option<[u8; 16]> {
    match others.len() {
        1 => others.first().map(|account| *account.as_bytes()),
        _ => None,
    }
}

/// The device a leaf names. Only [`checked`] says that it is true.
fn named(leaf: &LeafNode, index: u32) -> Result<Device> {
    let (account, certificate) = claims(leaf, index)?;
    let key_id = certificate.signer_key_id();
    Ok(Device { account, key_id })
}

/// The device of a leaf that passes messaging section 5.3, and whether the
/// directory says that it has to go.
fn checked(leaf: &LeafNode, index: u32, basis: Basis<'_, '_>) -> Result<(Device, Option<Mark>)> {
    let device = named(leaf, index)?;
    let answer = match (basis.directory)(&device) {
        DirectoryAnswer::Listed(answer) => Some(answer),
        DirectoryAnswer::NotListed => None,
        DirectoryAnswer::Unasked => return Err(MessengerError::AskDirectory(device.account)),
    };
    let mark = inspect_leaf(leaf, index, &|_| answer, basis.now)?;
    Ok((device, mark))
}

/// The account that a commit for the epoch of `group` names as its sender. It
/// is true only once the tag and the signature held.
fn committer(group: &MlsGroup, commit: &[u8]) -> Option<AccountId> {
    let ProtocolMessage::PublicMessage(commit) = current(group, commit).ok()? else {
        return None;
    };
    let Sender::Member(index) = commit.sender() else {
        return None;
    };
    let leaf = group.public_group().leaf(*index)?;
    Some(named(leaf, index.u32()).ok()?.account)
}

/// The leaves of a group that passes every check, with their marks.
fn check(group: &MlsGroup, chat: &Chat, basis: Basis<'_, '_>) -> Result<Vec<Leaf>> {
    ensure_post_quantum(group)?;
    verify_tree(group.public_group())?;
    let leaf = |(index, leaf): (u32, &LeafNode)| {
        let device = named(leaf, index)?;
        let mark = chat.standing(&device, leaf, index, basis)?;
        Ok((LeafNodeIndex::new(index), device, mark))
    };
    leaves(group).map(leaf).collect()
}

fn after(now: UnixTime, days: u64) -> u64 {
    now.as_secs().saturating_add(days.saturating_mul(86_400))
}

/// Valid from an hour ago, for clocks that are behind.
fn lifetime(now: UnixTime, days: u64) -> Lifetime {
    Lifetime::init(now.as_secs().saturating_sub(3600), after(now, days))
}

/// Reads a message of this group and of its epoch.
fn current(group: &MlsGroup, bytes: &[u8]) -> Result<ProtocolMessage> {
    let message: ProtocolMessage = message(bytes)?.try_into_protocol_message().map_err(mls)?;
    if message.group_id() != group.group_id() {
        return Err(MessengerError::Mls);
    }
    match message.epoch().cmp(&group.epoch()) {
        Ordering::Less => Err(MessengerError::Mls),
        Ordering::Equal => Ok(message),
        Ordering::Greater => Err(MessengerError::DevicesChange),
    }
}

fn message(bytes: &[u8]) -> Result<MlsMessageIn> {
    MlsMessageIn::tls_deserialize_exact(bytes).map_err(mls)
}

fn serialize(message: &MlsMessageOut) -> Result<Vec<u8>> {
    message.tls_serialize_detached().map_err(mls)
}

/// Why OpenMLS refuses a commit. It checks the tag and the signature before any
/// of what counts as [`MessengerError::BadCommit`] here, which is what only a
/// member can see: the hub checks the rest (messaging section 8.7).
fn refusal<E>(error: ProcessMessageError<E>) -> MessengerError {
    match error {
        ProcessMessageError::InvalidCommit(
            StageCommitError::ConfirmationTagMismatch
            | StageCommitError::UpdatePathError(
                ApplyUpdatePathError::MissingCiphertext
                | ApplyUpdatePathError::UnableToDecrypt
                | ApplyUpdatePathError::PathMismatch,
            ),
        ) => MessengerError::BadCommit,
        _ => MessengerError::Mls,
    }
}

/// Hides an error of OpenMLS, whose text can quote a message.
fn mls<E>(_: E) -> MessengerError {
    MessengerError::Mls
}
