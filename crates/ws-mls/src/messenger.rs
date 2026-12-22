//! The conversations of one device: messaging sections 6.3, 7.3, 8.2 to 8.4,
//! 9 and 12.2, from the side of a device.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use openmls::group::LeafNodeLifetimePolicy;
use openmls::prelude::{
    ContentType, CreationFromExternalError, GroupId, KeyPackage, KeyPackageRef, LeafNode, Lifetime,
    MlsGroup, MlsGroupJoinConfig, MlsMessageBodyIn, MlsMessageIn, MlsMessageOut,
    PURE_PLAINTEXT_WIRE_FORMAT_POLICY, ProcessedMessageContent, ProtocolMessage, RatchetTreeIn,
    Sender, StagedWelcome, WelcomeError,
    tls_codec::{Deserialize as _, Serialize as _, VLBytes},
};
use openmls_traits::{OpenMlsProvider as _, signatures::Signer as _};
use serde::{Deserialize, Serialize};
use ws_crypto::{SigningKey, SymmetricKey, random_bytes};
use ws_protocol::message::{Message, MessageId, MessageRef, encode_text, frank, open};
use ws_protocol::post::PublishCode;
use ws_protocol::{AccountId, KeyId, UnixTime};

use crate::key_package::read_key_package;
use crate::state::Kind;
use crate::verify::{claims, verify_parents};
use crate::{
    CIPHERSUITE, Changes, DeviceKeyAnswer, DeviceState, Error, KeyPackageCheckError, MlsIdentity,
    Records, StateError, capabilities, ensure_post_quantum, leaves, new_mls_identity, verify_leaf,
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
/// Decision: a change of the devices ends the conversation on this device
/// with [`Outcome::Stuck`], until a new welcome. Rejected: going on without
/// the change, which keeps a revoked device among the readers.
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
    /// It was asked for the account and lists no such key.
    NotListed,
    /// Nobody asked it yet, see [`MessengerError::AskDirectory`].
    Unasked,
}

/// What the checks of an operation rest on.
#[derive(Clone, Copy)]
pub struct Basis<'d, 'a> {
    /// The current time.
    pub now: UnixTime,
    /// The verified answers of the directory.
    pub directory: &'d dyn Fn(&KeyId) -> DirectoryAnswer<'a>,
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

/// What an entry of the device's queue holds, as the hub served it.
pub enum Content {
    /// An application message, and who sent it as the hub says.
    Message(Device, Vec<u8>),
    /// A commit, the own one too.
    Commit(Vec<u8>),
    /// A welcome, and the tree fetched for it.
    Welcome(Vec<u8>, Vec<u8>),
    /// A leave, or the notice of a revoked device or a deleted account.
    DevicesGo,
}

/// What an entry of the queue led to.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Outcome {
    /// A new message of the account the entry names.
    Message(Message),
    /// A message of a version this one cannot show. The app says so.
    Unsupported,
    /// The device is in a conversation with this account, also the creator.
    Joined(AccountId),
    /// It came before, so there is nothing to show.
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
    /// The devices of the conversation change, or changed unseen.
    DevicesChange,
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
    Message(#[from] ws_protocol::Error),
    /// The text cannot be sent.
    Text(PublishCode),
}

type Result<T, E = MessengerError> = std::result::Result<T, E>;

/// The stored part of a conversation that MLS does not keep.
#[derive(Serialize, Deserialize)]
struct Chat {
    with: [u8; 16],
    /// The epoch this device joined at, 0 for its creator until the hub
    /// confirms. No earlier welcome may start the ratchets again.
    epoch: u64,
    stuck: bool,
}

impl<R: Records> Messenger<R> {
    /// Opens the conversations of a device, and makes its MLS identity the
    /// first time.
    pub fn open(
        state: DeviceState<R>,
        account: AccountId,
        device_key: &SigningKey,
        now: UnixTime,
    ) -> Result<(Self, Unsaved<()>)> {
        let stored = state.identity()?;
        let new = stored.is_none();
        let identity = stored.map_or_else(|| new_mls_identity(device_key, account, now), Ok)?;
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
    /// (messaging section 6.3).
    pub fn key_package(&self, last_resort: bool, now: UnixTime) -> Result<Unsaved<Vec<u8>>> {
        let days = if last_resort { 365 } else { 7 };
        self.operate(|| {
            // Each with the time to forget it, and whether it is of last resort.
            let mut published: Vec<(KeyPackageRef, u64, bool)> =
                self.state.get(Kind::Published, &())?.unwrap_or_default();
            for (package, until, old) in &mut published {
                if *old && last_resort {
                    *until = after(now, 31).min(*until);
                }
                if *until <= now.as_secs() {
                    self.state.forget_key_package(package)?;
                }
            }
            published.retain(|(_, until, _)| *until > now.as_secs());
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

    /// Starts a conversation with the account `with`. `packages` are what the
    /// hub handed out: one for each device of `with` and for each other one of
    /// the own account. [`creation`](Self::creation) gives the request.
    pub fn create(
        &self,
        with: AccountId,
        packages: &[Vec<u8>],
        basis: Basis<'_, '_>,
    ) -> Result<Unsaved<ConversationId>> {
        self.operate(|| {
            let (mut accounts, mut added) = (BTreeSet::new(), Vec::new());
            for bytes in packages {
                let package = read_key_package(self.state.crypto(), bytes, basis.now)?;
                accounts.insert(checked(package.leaf_node(), 0, basis)?);
                added.push(package);
            }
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
            let bundle = group
                .commit_builder()
                .propose_adds(added)
                .leaf_node_lifetime_policy(LeafNodeLifetimePolicy::Skip)
                .load_psks(state)
                .map_err(mls)?
                .build(state.rand(), state.crypto(), &own.signer, |_| true)
                .map_err(mls)?
                .stage_commit(state)
                .map_err(mls)?;
            let creation = Creation {
                group_info,
                tree: tree.tls_serialize_detached().map_err(mls)?,
                commit: serialize(bundle.commit())?,
                welcome: serialize(&bundle.to_welcome_msg().ok_or(MessengerError::Mls)?)?,
            };
            state.put(Kind::Creation, &id, &creation)?;
            self.store(&id, with, 0)?;
            Ok(id)
        })
    }

    /// The request for a conversation that the hub has not confirmed yet.
    pub fn creation(&self, id: &ConversationId) -> Result<Option<Creation>> {
        // Not before the pending commit is on disk.
        self.operate(|| Ok(self.state.get(Kind::Creation, id)?))
            .map(|creation| creation.value)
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
    pub fn process(
        &self,
        number: u64,
        id: &ConversationId,
        content: &Content,
        basis: Basis<'_, '_>,
    ) -> Result<Unsaved<Outcome>> {
        self.operate(|| {
            let last: Option<u64> = self.state.get(Kind::QueuePosition, &())?;
            if last.is_some_and(|last| number <= last) {
                return Ok(Outcome::Repeated);
            }
            let result = match content {
                Content::Welcome(welcome, tree) => self.join(id, welcome, tree, basis),
                Content::Message(sender, bytes) => self.receive(id, *sender, bytes),
                Content::Commit(bytes) => self.confirm(id, bytes),
                Content::DevicesGo => self.chat(id).and(Err(MessengerError::DevicesChange)),
            };
            // OpenMLS can blame the entry for a failure of the store.
            if let Some(failure) = self.state.take_failure() {
                return Err(failure.into());
            }
            let outcome = match result {
                Err(MessengerError::State(_) | MessengerError::AskDirectory(_)) => return result,
                Err(error) => {
                    self.state.discard();
                    if error == MessengerError::DevicesChange {
                        let (mut chat, _) = self.chat(id)?;
                        chat.stuck = true;
                        self.state.put(Kind::Conversation, id, &chat)?;
                        Outcome::Stuck(error)
                    } else {
                        Outcome::Refused(error)
                    }
                }
                Ok(outcome) => outcome,
            };
            self.state.put(Kind::QueuePosition, &(), &number)?;
            Ok(outcome)
        })
    }

    /// Applies the own first commit. Only the queue says that the hub took it.
    fn confirm(&self, id: &ConversationId, bytes: &[u8]) -> Result<Outcome> {
        let (chat, mut group) = self.chat(id)?;
        if current(&group, bytes)?.content_type() != ContentType::Commit {
            return Err(MessengerError::Mls);
        }
        let creation: Option<Creation> = self.state.get(Kind::Creation, id)?;
        if creation.is_none_or(|creation| creation.commit != bytes) {
            return Err(MessengerError::DevicesChange);
        }
        let merged = group.merge_pending_commit(&self.state);
        merged.map_err(|_| MessengerError::DevicesChange)?;
        ensure_post_quantum(&group)?;
        self.state.remove(Kind::Creation, id)?;
        let with = AccountId::from_bytes(chat.with);
        self.store(id, with, group.epoch().as_u64())?;
        Ok(Outcome::Joined(with))
    }

    fn receive(&self, id: &ConversationId, sender: Device, bytes: &[u8]) -> Result<Outcome> {
        let (_, mut group) = self.chat(id)?;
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
        let commitment = message.aad().to_vec();
        let ProcessedMessageContent::ApplicationMessage(message) = message.into_content() else {
            return refused(MessengerError::Mls);
        };
        let message = match open(&message.into_bytes(), &commitment) {
            Err(ws_protocol::Error::UnknownVersion) => return Ok(Outcome::Unsupported),
            Err(error) => return refused(error.into()),
            Ok(message) => message,
        };
        // A sender that got no answer sends a message again.
        let name = (id, sender.account.as_bytes(), message.id.as_bytes());
        if self.state.get::<bool>(Kind::Seen, &name)?.is_some() {
            return Ok(Outcome::Repeated);
        }
        self.state.put(Kind::Seen, &name, &true)?;
        Ok(Outcome::Message(message))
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
        let with = self.other(check(&group, basis)?)?;
        let epoch = group.epoch().as_u64();
        let old: Option<Chat> = self.state.get(Kind::Conversation, id)?;
        let later = old.is_none_or(|old| old.epoch < epoch && old.with == *with.as_bytes());
        let extended = group.extensions().iter().next().is_some();
        if *group.group_id() != name || epoch == 0 || extended || !later {
            return Err(MessengerError::Mls);
        }
        self.state.remove(Kind::Creation, id)?;
        self.store(id, with, epoch)?;
        Ok(Outcome::Joined(with))
    }

    /// Encrypts a text message for the hub. `message` is 16 fresh random
    /// bytes, and the same ones when the message is sent again, so that the
    /// receivers show it once. The app keeps the text.
    ///
    /// After no answer or `stale_epoch`, process the queue and call it again.
    /// After `fell_behind`, only a new welcome helps. Nothing is encrypted
    /// while a device in the conversation is revoked or no longer listed.
    pub fn encrypt(
        &self,
        id: &ConversationId,
        message: MessageId,
        text: &str,
        reply_to: Option<MessageRef>,
        basis: Basis<'_, '_>,
    ) -> Result<Unsaved<Vec<u8>>> {
        self.operate(|| {
            let (chat, mut group) = self.chat(id)?;
            if chat.epoch == 0 {
                return Err(MessengerError::UnknownConversation);
            }
            check(&group, basis)?;
            let plaintext = encode_text(message, text, reply_to).map_err(MessengerError::Text)?;
            let key = SymmetricKey::generate().map_err(|_| StateError::Random)?;
            let (commitment, data) = frank(&plaintext, &key);
            group.set_aad(commitment.to_vec());
            let sent = group.create_message(&self.state, &self.identity.signer, &data);
            serialize(&sent.map_err(mls)?)
        })
    }

    fn store(&self, id: &ConversationId, with: AccountId, epoch: u64) -> Result<()> {
        let (with, stuck) = (*with.as_bytes(), false);
        let chat = Chat { with, epoch, stuck };
        Ok(self.state.put(Kind::Conversation, id, &chat)?)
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

/// The account of a leaf that passes messaging section 5.3.
fn checked(leaf: &LeafNode, index: u32, basis: Basis<'_, '_>) -> Result<AccountId> {
    let device = named(leaf, index)?;
    let answer = match (basis.directory)(&device.key_id) {
        DirectoryAnswer::Listed(answer) => Some(answer),
        DirectoryAnswer::NotListed => None,
        DirectoryAnswer::Unasked => return Err(MessengerError::AskDirectory(device.account)),
    };
    verify_leaf(leaf, index, &|_| answer, basis.now)?;
    Ok(device.account)
}

/// The accounts in a group that passes every check.
fn check(group: &MlsGroup, basis: Basis<'_, '_>) -> Result<BTreeSet<AccountId>> {
    ensure_post_quantum(group)?;
    verify_parents(group.public_group())?;
    leaves(group)
        .map(|(index, leaf)| checked(leaf, index, basis))
        .collect()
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
