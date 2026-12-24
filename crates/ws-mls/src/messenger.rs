//! The conversations of one device: messaging sections 5.3, 5.5, 6.3, 7.3, 7.7,
//! 7.8, 8.2 to 8.4, 9 and 12.2, from the side of a device.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use openmls::group::LeafNodeLifetimePolicy;
use openmls::prelude::{
    ContentType, CreationFromExternalError, GroupId, KeyPackage, KeyPackageRef, LeafNode,
    LeafNodeIndex, Lifetime, MlsGroup, MlsGroupJoinConfig, MlsMessageBodyIn, MlsMessageIn,
    MlsMessageOut, PURE_PLAINTEXT_WIRE_FORMAT_POLICY, ProcessedMessageContent, Proposal,
    ProtocolMessage, RatchetTreeIn, Sender, StagedCommit, StagedWelcome, WelcomeError,
    tls_codec::{Deserialize as _, Serialize as _, VLBytes},
};
use openmls_traits::{OpenMlsProvider as _, signatures::Signer as _};
use serde::{Deserialize, Serialize};
use ws_crypto::{SymmetricKey, random_bytes};
use ws_protocol::message::{
    Evidence, Message, MessageId, ReplyTo, encode_text, evidence, frank, open,
};
use ws_protocol::post::PublishCode;
use ws_protocol::{AccountId, Error as Invalid, KeyId, UnixTime};

use crate::key_package::read_key_package;
use crate::state::Kind;
use crate::verify::{Mark, claims, inspect_leaf, verify_parents, verify_staged_commit};
use crate::{
    CIPHERSUITE, Changes, DeviceKeyAnswer, DeviceState, Error, KeyPackageCheckError, MlsIdentity,
    Records, StateError, capabilities, ensure_post_quantum, leaves,
};

/// Names a conversation: its MLS group id.
pub type ConversationId = [u8; 32];

/// The conversations of one device, each with one other account.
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
    /// A welcome, and the tree fetched for it.
    Welcome(Vec<u8>, Vec<u8>),
    /// A proposal by which an account leaves.
    Leave(Vec<u8>),
    /// The notice of a revoked device. It proves nothing: the app forgets
    /// first what the directory said of the key, so that the messenger asks
    /// for a new answer.
    DeviceRevoked(KeyId),
    /// The notice of a deleted account.
    AccountDeleted(AccountId),
}

/// What an entry of the queue led to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// A new message of the account the entry names, and what a report of it
    /// needs from this device, which the app stores with it.
    Message(Message, Option<Evidence>),
    /// A message of a version this one cannot show. The app says so.
    Unsupported,
    /// The device is in a conversation with this account, also the creator.
    Joined(AccountId),
    /// A commit changed the devices. The app shows who came.
    Changed {
        /// The devices that came.
        added: Vec<Device>,
        /// The devices that went.
        removed: Vec<Device>,
    },
    /// Devices have to go: see [`Messenger::change`].
    DevicesGo,
    /// The own account left, or a commit removed this device.
    Ended,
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
const FINAL: [&str; 11] = [
    "malformed",
    "over_limit",
    "unsupported_algorithm",
    "wrong_signer",
    "bad_signature",
    "wrong_account",
    "not_yet_valid",
    "not_reachable",
    "forbidden_proposal",
    "group_full",
    "post_quantum_guard",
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
    /// The own account left, or the other one has no device there any more.
    Ended,
    /// The directory does not confirm the revocation of the notice.
    NotRevoked,
    /// The sender's device was revoked before, or has to go.
    SenderGone,
    /// They are not the devices of the two accounts, or not this account's.
    WrongDevices,
    /// The hub names another sender than the one who signed the message.
    WrongSender,
    /// The tree is not the one the welcome names.
    TreeHashMismatch,
    /// MLS refuses it: it is old, does not decrypt or has a wrong signature.
    Mls,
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

type Result<T, E = MessengerError> = std::result::Result<T, E>;

/// The stored part of a conversation that MLS does not keep.
#[derive(Default, Serialize, Deserialize)]
struct Chat {
    with: [u8; 16],
    /// The epoch this device joined at, 0 for its creator until the hub
    /// confirms. No earlier welcome may start the ratchets again.
    epoch: u64,
    stuck: bool,
    /// The devices that have to go, by the id of the key.
    marks: Vec<([u8; 32], Mark)>,
    /// `with` lost its last device to a revocation, so a new one may come
    /// (messaging section 7.7).
    lost: bool,
    leave: Leave,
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
    fn is_with(&self, device: &Device) -> bool {
        self.with == *device.account.as_bytes()
    }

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

    /// Starts a conversation with the account `with`. `packages` are what the
    /// hub handed out: one for each device of `with` and for each other one of
    /// the own account. [`request`](Self::request) gives what to send.
    pub fn create(
        &self,
        with: AccountId,
        packages: &[Vec<u8>],
        basis: Basis<'_, '_>,
    ) -> Result<Unsaved<ConversationId>> {
        self.operate(|| {
            let (added, devices) = self.packages(packages, basis)?;
            let accounts = devices.iter().map(|device| device.account).collect();
            let expected = self.other(accounts)? == with;
            expected.then_some(()).ok_or(MessengerError::WrongDevices)?;
            let id: ConversationId = random_bytes().map_err(|_| StateError::Random)?;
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
            };
            state.put(Kind::Request, &id, &Request::Create(creation))?;
            let with = *with.as_bytes();
            let chat = Chat {
                with,
                ..Chat::default()
            };
            state.put(Kind::Conversation, &id, &chat)?;
            Ok(id)
        })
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
    /// is dropped, and a leave that it knows is done.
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
                Some(Request::Create(_)) if refused => return self.end(id, chat, group),
                Some(Request::Commit { .. }) if refused || suspended => {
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

    /// The devices in a conversation. One that the directory lists for either
    /// account and that is missing here waits to be added.
    pub fn devices(&self, id: &ConversationId) -> Result<Vec<Device>> {
        let (_, group) = self.chat(id)?;
        leaves(&group).map(|(i, leaf)| named(leaf, i)).collect()
    }

    /// Makes the [`request`](Self::request) that a conversation needs: a commit
    /// that removes each device that has to go and adds those of `packages`, or
    /// the leave that [`leave`](Self::leave) asked for. Nothing happens if
    /// nothing is needed, or while an earlier request waits.
    ///
    /// `packages` are key packages of devices of the two accounts that are not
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
            self.advance(id, chat, group, packages, basis)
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
            self.advance(id, chat, group, &[], basis)
        })
    }

    fn advance(
        &self,
        id: &ConversationId,
        chat: Chat,
        mut group: MlsGroup,
        packages: &[Vec<u8>],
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
            let (added, new) = self.packages(packages, basis)?;
            let (go, stay): (Vec<_>, Vec<_>) = there
                .iter()
                .partition(|(_, device, mark)| mark.is_some() || new.contains(device));
            // The hub's word does not bring back an account that left.
            let mut with = there.iter().filter(|(_, device, _)| chat.is_with(device));
            let open = chat.lost || with.any(|(.., mark)| *mark != Some(Mark::Gone));
            let comes = |new: &Device| new.account == self.account || open && chat.is_with(new);
            let mut after = stay.iter().map(|(_, device, _)| device).chain(&new);
            let go: Vec<_> = go.iter().map(|(leaf, ..)| *leaf).collect();
            if go.contains(&group.own_leaf_index())
                || !new.iter().all(comes)
                || !new.is_empty() && !after.any(|device| chat.is_with(device))
            {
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
                Content::Welcome(welcome, tree) => self.join(id, welcome, tree, basis),
                Content::Message(sender, bytes) => self.receive(id, *sender, bytes, received_at),
                Content::Commit(bytes) => self.commit(id, bytes, received_at, basis),
                Content::Leave(bytes) => self.take_leave(id, bytes, received_at),
                Content::DeviceRevoked(_) | Content::AccountDeleted(_) => {
                    self.notice(id, content, basis)
                }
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
            if let Outcome::Stuck(_) = outcome {
                self.state.discard();
                let (mut chat, _) = self.chat(id)?;
                chat.stuck = true;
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
        let (added, removed);
        if let Some(message) = message {
            let skip = LeafNodeLifetimePolicy::Skip;
            let message = group.process_message_with_lifetime_policy(&self.state, message, skip);
            let message = message.map_err(mls)?;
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
            (added, removed) = self.moves(&mut chat, &group, &staged, basis)?;
            for (key, mark) in marked {
                chat.mark(&key, mark);
            }
            let merged = group.merge_staged_commit(&self.state, *staged);
            merged.map_err(mls)?;
        } else {
            let staged = group.pending_commit().ok_or(MessengerError::Mls)?;
            (added, removed) = self.moves(&mut chat, &group, staged, basis)?;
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
            true => Outcome::Joined(AccountId::from_bytes(chat.with)),
            false => Outcome::Changed { added, removed },
        })
    }

    /// The devices that `commit` adds and removes. Moves the marks along, and
    /// what is known of the other account when its last device goes.
    fn moves(
        &self,
        chat: &mut Chat,
        group: &MlsGroup,
        commit: &StagedCommit,
        basis: Basis<'_, '_>,
    ) -> Result<(Vec<Device>, Vec<Device>)> {
        let added = commit.add_proposals().map(|add| {
            let device = named(add.add_proposal().key_package().leaf_node(), 0)?;
            let of_two = device.account == self.account || chat.is_with(&device);
            of_two.then_some(device).ok_or(MessengerError::WrongDevices)
        });
        let added = added.collect::<Result<Vec<_>>>()?;
        let gone = commit.remove_proposals();
        let gone: Vec<_> = gone.map(|r| r.remove_proposal().removed().u32()).collect();
        let mut stays = added.iter().any(|device| chat.is_with(device));
        let (mut removed, mut lost) = (Vec::new(), None);
        for (index, leaf) in leaves(group) {
            let device = named(leaf, index)?;
            if !gone.contains(&index) {
                stays |= chat.is_with(&device);
                continue;
            }
            if chat.is_with(&device) {
                let mark = chat.standing(&device, leaf, index, basis)?;
                lost = Some(lost != Some(false) && matches!(mark, Some(Mark::Revoked { .. })));
            }
            chat.unmark(&device.key_id);
            removed.push(device);
        }
        chat.lost = !stays && lost.unwrap_or(chat.lost);
        Ok((added, removed))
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
    /// only if the directory calls the key revoked or does not list it.
    fn notice(
        &self,
        id: &ConversationId,
        notice: &Content,
        basis: Basis<'_, '_>,
    ) -> Result<Outcome> {
        let (mut chat, group) = self.chat(id)?;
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
        welcome: &[u8],
        tree: &[u8],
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
        let group = StagedWelcome::build_from_welcome(&self.state, &config, welcome)
            .map_err(mls)?
            .with_ratchet_tree(tree)
            .skip_lifetime_validation()
            .build()
            .map_err(|error| match error {
                WelcomeError::PublicGroupError(CreationFromExternalError::TreeHashMismatch) => {
                    MessengerError::TreeHashMismatch
                }
                _ => MessengerError::Mls,
            })?
            .into_group(&self.state)
            .map_err(mls)?;
        let there = check(&group, &Chat::default(), basis)?;
        let with = self.other(there.iter().map(|(_, device, _)| device.account).collect())?;
        let epoch = group.epoch().as_u64();
        let old: Option<Chat> = self.state.get(Kind::Conversation, id)?;
        let later = old.is_none_or(|old| old.epoch < epoch && old.with == *with.as_bytes());
        let extended = group.extensions().iter().next().is_some();
        if *group.group_id() != name || epoch == 0 || extended || !later {
            return Err(MessengerError::Mls);
        }
        let mut chat = Chat::default();
        (chat.with, chat.epoch) = (*with.as_bytes(), epoch);
        for (_, device, mark) in there {
            mark.into_iter()
                .for_each(|mark| chat.mark(&device.key_id, mark));
        }
        self.state.remove(Kind::Request, id)?;
        self.state.put(Kind::Conversation, id, &chat)?;
        Ok(Outcome::Joined(with))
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
            if !there.iter().any(|(_, device, _)| chat.is_with(device)) {
                return Err(MessengerError::Ended);
            }
            let plaintext = encode_text(message, text, reply_to).map_err(MessengerError::Text)?;
            let key = SymmetricKey::generate().map_err(|_| StateError::Random)?;
            let (commitment, data) = frank(&plaintext, &key);
            group.set_aad(commitment.to_vec());
            let sent = group.create_message(&self.state, &self.identity.signer, &data);
            serialize(&sent.map_err(mls)?)
        })
    }

    /// A conversation this device can go on in.
    fn chat(&self, id: &ConversationId) -> Result<(Chat, MlsGroup)> {
        let chat: Option<Chat> = self.state.get(Kind::Conversation, id)?;
        let group = MlsGroup::load(&self.state, &GroupId::from_slice(id))?;
        match chat.zip(group) {
            None => Err(MessengerError::UnknownConversation),
            Some((chat, _)) if chat.stuck => Err(MessengerError::Stuck),
            Some(both) => Ok(both),
        }
    }

    /// The one account in `accounts` beside the own one.
    fn other(&self, mut accounts: BTreeSet<AccountId>) -> Result<AccountId> {
        accounts.remove(&self.account);
        match accounts.pop_first() {
            Some(with) if accounts.is_empty() => Ok(with),
            _ => Err(MessengerError::WrongDevices),
        }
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

/// The leaves of a group that passes every check, with their marks.
fn check(group: &MlsGroup, chat: &Chat, basis: Basis<'_, '_>) -> Result<Vec<Leaf>> {
    ensure_post_quantum(group)?;
    verify_parents(group.public_group())?;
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

/// Hides an error of OpenMLS, whose text can quote a message.
fn mls<E>(_: E) -> MessengerError {
    MessengerError::Mls
}
