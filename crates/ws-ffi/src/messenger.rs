//! The conversations of a device, for `packages/crypto/src/messages.ts`.

// Bytes from strangers reach this file: see HOSTILE_LINTS in scripts/rules.mjs.
#![cfg_attr(
    not(test),
    warn(
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::cast_possible_truncation,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::disallowed_methods
    )
)]

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
use wasm_bindgen::prelude::wasm_bindgen;
use ws_crypto::{
    SignatureAlgorithm, SigningKey, SymmetricKey, VerifyingKey, derive_key, keyed_hash,
};
use ws_mls::{
    Basis, Changes, Content, ConversationId, Device, DeviceKeyAnswer, DeviceState, DirectoryAnswer,
    MessengerError, MlsIdentity, Outcome, RecordName, Records, Replaces, Request, StateError,
    Unsaved,
};
use ws_protocol::message::{
    ATTACHMENT_SEAL_BYTES, Attachment, Evidence, MessageContent, MessageId, MessageRef, ReplyTo,
    encode_group_name, encode_text, seal_attachment,
};
use ws_protocol::post::KeyStatus;
use ws_protocol::{AccountId, ContentId, KeyId, MediaType, ProviderId, UnixTime};

use crate::Session;
use crate::encoding::{self, base64url, hex};
use crate::error::{ClientError, ErrorCode, Result};
use crate::media::{HUB_IMAGE_MAX_BYTES, hub_accepts_media_type, media_type_code, media_type_mime};

mod backup;
#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
mod wasm;

/// The context string of the key that hides the names of rows.
const NAME_KEY: &str = "whitespace/messaging/v1/device-row-name";

/// The records of the state, as the platform's store holds them.
#[derive(Clone, Default)]
struct Rows(Arc<Mutex<BTreeMap<RecordName, Vec<u8>>>>);

impl Rows {
    fn lock(&self) -> MutexGuard<'_, BTreeMap<RecordName, Vec<u8>>> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Records for Rows {
    fn read(&self, name: &RecordName) -> std::result::Result<Option<Vec<u8>>, StateError> {
        Ok(self.lock().get(name).cloned())
    }
}

/// The verified answers of the directory.
#[derive(Default)]
struct Directory {
    /// The accounts it was asked for since the last page of the queue came.
    asked: BTreeSet<AccountId>,
    keys: BTreeMap<KeyId, (VerifyingKey, AccountId, KeyStatus)>,
}

impl Directory {
    /// What it says of `device`. About the key of a `notice` only an answer
    /// counts that was asked for after the notice came.
    fn answer(&self, device: &Device, notice: Option<&KeyId>) -> DirectoryAnswer<'_> {
        let asked = self.asked.contains(&device.account);
        match self.keys.get(&device.key_id) {
            Some((key, account, status)) if asked || notice != Some(&device.key_id) => {
                DirectoryAnswer::Listed(DeviceKeyAnswer {
                    key,
                    account: *account,
                    status: *status,
                })
            }
            None if asked => DirectoryAnswer::NotListed,
            _ => DirectoryAnswer::Unasked,
        }
    }
}

type Engine = ws_mls::Messenger<Rows>;

/// An operation that is not saved, with its outcome.
type Done<T> = std::result::Result<(Unsaved<T>, Option<Value>), MessengerError>;

/// What an operation changed, and how to end it once that is on disk.
struct Pending {
    changes: Changes,
    finish: Box<dyn FnOnce(&Engine) -> Value + Send>,
}

struct Inner {
    engine: Engine,
    rows: Rows,
    directory: Directory,
    pending: Option<Pending>,
}

/// The conversations of the device of one [`Session`], over
/// `ws_mls::Messenger`, whose documentation says when to call what.
///
/// Ids are lowercase hex, and MLS messages, key packages and standings
/// base64url, as the hub writes them. An operation answers in JSON:
///
/// - `{"ask": account}`: ask the directory for the account, hand what
///   [`ViewerState::key_standings`](crate::ViewerState::key_standings) makes of
///   the answer to [`learn`](Self::learn) and repeat the operation.
/// - `null`: the messenger refused, and nothing changed. `{"refused": why}` is
///   the same for a group that would hold too many devices, `group_full`, or
///   get too many at once, `too_many_added`, and for an account that nobody can
///   take out before it is back with a device, `no_device`.
/// - `{"outcome": what}`: it worked. Write each row of [`changes`](Self::changes) with the
///   [`change`](Self::change) of it, all or none, and call
///   [`saved`](Self::saved), which gives the result. `outcome` is what the
///   app stores in the same write. If the write fails, drop the messenger and
///   open it from what the store holds.
#[cfg_attr(feature = "uniffi", derive(uniffi::Object))]
#[cfg_attr(all(target_arch = "wasm32", target_os = "unknown"), wasm_bindgen)]
pub struct Messenger {
    inner: Mutex<Inner>,
    row_key: SymmetricKey,
    name_key: SymmetricKey,
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
impl Messenger {
    /// Opens the conversations of the device of `session` from the rows of its
    /// store. Without rows it makes the device's MLS identity, so there are
    /// [`changes`](Self::changes) to write.
    ///
    /// The keys that seal the rows come from the device key.
    ///
    /// # Errors
    ///
    /// [`SignedOut`](ErrorCode::SignedOut), [`InvalidInput`](ErrorCode::InvalidInput)
    /// for a name that is no name of a row, and
    /// [`StateCorrupt`](ErrorCode::StateCorrupt) for rows that do not open.
    #[cfg_attr(feature = "uniffi", uniffi::constructor)]
    pub fn open(
        session: &Session,
        names: Vec<String>,
        values: Vec<Vec<u8>>,
        now: u64,
    ) -> Result<Self> {
        let keys = session.messenger_keys(names.is_empty(), now)?;
        Self::with_keys(&session.account(), &keys, &names, values)
    }
}

#[cfg_attr(feature = "uniffi", uniffi::export)]
#[cfg_attr(all(target_arch = "wasm32", target_os = "unknown"), wasm_bindgen)]
impl Messenger {
    /// The names of the rows to write, 64 hex digits each.
    pub fn changes(&self) -> Vec<String> {
        let inner = self.lock();
        let changes = inner.pending.iter().flat_map(|p| p.changes.iter());
        changes.map(|(name, _)| hex(name)).collect()
    }

    /// The new bytes of a row of [`changes`](Self::changes), or `None` to
    /// delete it.
    pub fn change(&self, name: &str) -> Option<Vec<u8>> {
        let inner = self.lock();
        let mut changes = inner.pending.iter().flat_map(|p| p.changes.iter());
        let (_, value) = changes.find(|(changed, _)| hex(*changed) == name)?;
        value.map(<[u8]>::to_vec)
    }

    /// Says that the changes are on disk, and gives the result of the operation
    /// in JSON.
    pub fn saved(&self) -> Result<String> {
        let mut inner = self.lock();
        let Pending { changes, finish } = inner.pending.take().ok_or(ErrorCode::InvalidInput)?;
        {
            let mut rows = inner.rows.lock();
            for (name, value) in changes.iter() {
                match value {
                    Some(value) => rows.insert(*name, value.to_vec()),
                    None => rows.remove(name),
                };
            }
        }
        Ok(finish(&inner.engine).to_string())
    }

    /// Takes what the directory says of `account`, as
    /// [`ViewerState::key_standings`](crate::ViewerState::key_standings)
    /// verified it: this does not check it again.
    pub fn learn(&self, account: &str, standings: &str) -> Result<()> {
        let account = AccountId::from_bytes(id(account)?);
        let standings: Vec<(String, Option<u64>)> =
            serde_json::from_str(standings).map_err(|_| ErrorCode::Malformed)?;
        let mut keys = BTreeMap::new();
        for (key, revoked_at) in standings {
            let key = VerifyingKey::from_bytes(&decode(&key)?).map_err(|_| ErrorCode::Malformed)?;
            let status =
                revoked_at.map_or(KeyStatus::Active, |time| KeyStatus::RevokedAt(at(time)));
            keys.insert(KeyId::of(&key), (key, account, status));
        }
        let directory = &mut self.lock().directory;
        directory.keys.retain(|_, (_, of, _)| *of != account);
        directory.keys.extend(keys);
        directory.asked.insert(account);
        Ok(())
    }

    /// Before the first entry of a page of the queue: from now on only a new
    /// answer of the directory says that it does not list a device. With
    /// `all`, no earlier answer counts any more.
    pub fn forget(&self, all: bool) {
        let directory = &mut self.lock().directory;
        directory.asked.clear();
        if all {
            directory.keys.clear();
        }
    }

    /// The device keys of `account` that the directory lists as active, or
    /// `None` if it was not asked since [`forget`](Self::forget).
    pub fn listed(&self, account: &str) -> Result<Option<Vec<String>>> {
        let account = AccountId::from_bytes(id(account)?);
        let directory = &self.lock().directory;
        let keys = directory.keys.iter();
        let active = keys
            .filter(|(_, (_, of, status))| *of == account && matches!(status, KeyStatus::Active));
        let active = active.map(|(key, _)| hex(key.as_bytes())).collect();
        Ok(directory.asked.contains(&account).then_some(active))
    }

    /// Makes a key package. Result: the package. It refuses for a device that
    /// holds the keys of `ws_mls::MOST_PACKAGES`.
    pub fn prepare(&self, last_resort: bool, now: u64) -> Result<String> {
        self.operate(
            None,
            now,
            |engine, basis| Ok((engine.key_package(last_resort, basis.now)?, None)),
            |package| base64url(&package).into(),
        )
    }

    /// Says that the hub took the last package of last resort, so the keys of
    /// those before it go in 31 days.
    pub fn replaced(&self, now: u64) -> Result<String> {
        self.operate(
            None,
            now,
            |engine, basis| Ok((engine.last_resort_published(basis.now)?, None)),
            |()| Value::Null,
        )
    }

    /// Starts a direct chat with the one of `accounts`, or a `group` with
    /// them. Outcome: its id.
    pub fn create(
        &self,
        accounts: Vec<String>,
        group: bool,
        packages: Vec<String>,
        now: u64,
    ) -> Result<String> {
        self.start(None, &accounts, group, &packages, now)
    }

    /// Starts a conversation in place of `old`, as [`create`](Self::create)
    /// does, with everybody who belongs to it. `packages` can lack some of them.
    /// `without` is the account that it leaves out, which only
    /// [`blamed`](Self::blamed) names.
    pub fn replace(
        &self,
        old: &str,
        without: Option<String>,
        accounts: Vec<String>,
        group: bool,
        packages: Vec<String>,
        now: u64,
    ) -> Result<String> {
        let group_id = old.to_owned();
        let replaces = Replacement { group_id, without }.read()?;
        self.start(Some(replaces), &accounts, group, &packages, now)
    }

    /// The request that waits for the hub, `{"create": body}`,
    /// `{"commit": body}` or `{"leave": body}` with the body of the route, or
    /// `null`.
    pub fn request(&self, conversation: &str) -> Result<String> {
        let request = self.lock().engine.request(&id(conversation)?);
        let request = request.map_err(|_| ErrorCode::StateCorrupt)?;
        let body = match request {
            None => Value::Null,
            Some(Request::Create(new)) => {
                json!({ "create": {
                    "group_info": base64url(&new.group_info),
                    "tree": base64url(&new.tree),
                    "commit": base64url(&new.commit),
                    "welcome": base64url(&new.welcome),
                    "replaces": new.replaces.map(replacement),
                } })
            }
            Some(Request::Commit { commit, welcome }) => json!({ "commit": {
                "commit": base64url(&commit),
                "welcome": welcome.as_deref().map(base64url),
            } }),
            Some(Request::Leave(proposals)) => {
                let proposals: Vec<_> = proposals.iter().map(|one| base64url(one)).collect();
                json!({ "leave": { "proposals": proposals } })
            }
        };
        Ok(body.to_string())
    }

    /// Takes the hub's answer to the [`request`](Self::request): the code of
    /// its refusal, or `None`.
    pub fn answered(
        &self,
        conversation: &str,
        refusal: Option<String>,
        now: u64,
    ) -> Result<String> {
        let id = id(conversation)?;
        self.operate(
            None,
            now,
            |engine, basis| Ok((engine.answered(&id, refusal.as_deref(), basis.now)?, None)),
            |()| Value::Null,
        )
    }

    /// The ids of the device keys in a conversation.
    pub fn devices(&self, conversation: &str) -> Result<Vec<String>> {
        let devices = self.lock().engine.devices(&id(conversation)?);
        let devices = devices.map_err(|_| ErrorCode::InvalidInput)?;
        Ok(devices
            .iter()
            .map(|device| hex(device.key_id.as_bytes()))
            .collect())
    }

    /// The other accounts in a conversation, as `ws_mls::Messenger::accounts`
    /// says it.
    pub fn accounts(&self, conversation: &str) -> Result<Vec<String>> {
        let accounts = self.lock().engine.accounts(&id(conversation)?);
        let accounts = accounts.map_err(|_| ErrorCode::InvalidInput)?;
        Ok(accounts.iter().map(|one| hex(one.as_bytes())).collect())
    }

    /// The accounts of a conversation without a device in it, as
    /// `ws_mls::Messenger::missing` says it.
    pub fn missing(&self, conversation: &str) -> Result<Vec<String>> {
        let missing = self.lock().engine.missing(&id(conversation)?);
        let missing = missing.map_err(|_| ErrorCode::InvalidInput)?;
        Ok(missing.iter().map(|one| hex(one.as_bytes())).collect())
    }

    /// What a conversation takes the place of, as `ws_mls::Messenger::replaces`
    /// says it: `{"group_id": id, "without": account or null}`, or `null`.
    pub fn replaces(&self, conversation: &str) -> Result<String> {
        let replaces = self.lock().engine.replaces(&id(conversation)?);
        let replaces = replaces.map_err(|_| ErrorCode::InvalidInput)?;
        Ok(replaces.map_or(Value::Null, replacement).to_string())
    }

    /// The account whose device added this one, as
    /// `ws_mls::Messenger::added_by` says it.
    #[cfg_attr(
        all(target_arch = "wasm32", target_os = "unknown"),
        wasm_bindgen(js_name = "addedBy")
    )]
    pub fn added_by(&self, conversation: &str) -> Result<Option<String>> {
        let by = self.lock().engine.added_by(&id(conversation)?);
        let by = by.map_err(|_| ErrorCode::InvalidInput)?;
        Ok(by.map(|account| hex(account.as_bytes())))
    }

    /// The account whose commit this device refused, as
    /// `ws_mls::Messenger::blamed` says it.
    pub fn blamed(&self, conversation: &str) -> Result<Option<String>> {
        let blamed = self.lock().engine.blamed(&id(conversation)?);
        let blamed = blamed.map_err(|_| ErrorCode::InvalidInput)?;
        Ok(blamed.map(|account| hex(account.as_bytes())))
    }

    /// Makes the request that brings `accounts` into a group, with `packages` of
    /// their devices.
    pub fn invite(
        &self,
        conversation: &str,
        accounts: Vec<String>,
        packages: Vec<String>,
        now: u64,
    ) -> Result<String> {
        let id = id(conversation)?;
        let (accounts, packages) = (all_accounts(&accounts)?, decode_all(&packages)?);
        self.operate(
            None,
            now,
            |engine, basis| Ok((engine.invite(&id, &accounts, &packages, basis)?, None)),
            |()| Value::Null,
        )
    }

    /// Makes the request that takes `account` out of a group.
    pub fn expel(&self, conversation: &str, account: &str, now: u64) -> Result<String> {
        let (id, account) = (id(conversation)?, AccountId::from_bytes(id(account)?));
        self.operate(
            None,
            now,
            |engine, basis| Ok((engine.expel(&id, account, basis)?, None)),
            |()| Value::Null,
        )
    }

    /// Leaves a conversation with every device of the account. If another
    /// commit comes first, [`refresh`](Self::refresh) makes the request again.
    pub fn leave(&self, conversation: &str, now: u64) -> Result<String> {
        let id = id(conversation)?;
        self.operate(
            None,
            now,
            |engine, basis| Ok((engine.leave(&id, basis)?, None)),
            |()| Value::Null,
        )
    }

    /// Makes the request that removes the devices that have to go and adds
    /// those of `packages`, if there are any, or the leave that waits.
    pub fn refresh(&self, conversation: &str, packages: Vec<String>, now: u64) -> Result<String> {
        let id = id(conversation)?;
        let packages = decode_all(&packages)?;
        self.operate(
            None,
            now,
            |engine, basis| Ok((engine.change(&id, &packages, basis)?, None)),
            |()| Value::Null,
        )
    }

    /// Processes an entry of the queue as the hub served it, with the tree of
    /// a welcome. Outcome: an object whose `kind` is `message`, `joined`,
    /// `name`, `changed`, `devices_go`, `ended`, `left_out`, `repeated`,
    /// `refused` or `stuck`. The `evidence` of a message is what a report of it needs beside
    /// the text, the group, the sender and the time, or `null` for one that
    /// nobody can report: one that this version cannot show, or that came
    /// without a tag.
    /// An entry that this version cannot read is refused.
    pub fn process(&self, entry: &str, tree: Option<String>, now: u64) -> Result<String> {
        let Some((entry, conversation, content)) = read_entry(entry, tree.as_deref()) else {
            return Ok(Value::Null.to_string());
        };
        let notice = match &content {
            Content::DeviceRevoked(key) => Some(*key),
            _ => None,
        };
        self.operate(
            notice,
            now,
            |engine, basis| {
                let (number, received_at) = (entry.number, at(entry.received_at));
                let unsaved =
                    engine.process(number, received_at, &conversation, &content, basis)?;
                let outcome = show(unsaved.outcome(), &entry);
                Ok((unsaved, Some(outcome)))
            },
            |_| Value::Null,
        )
    }

    /// Encrypts a text under the id `message` of 32 hex digits. `reply_to`
    /// names what it answers: a message that `reply_account` sent, or without
    /// an account a story by its content id. Result: the message for the hub.
    pub fn encrypt(
        &self,
        conversation: &str,
        message: &str,
        text: &str,
        reply_to: Option<String>,
        reply_account: Option<String>,
        now: u64,
    ) -> Result<String> {
        let (chat, message) = (id(conversation)?, MessageId::from_bytes(id(message)?));
        let reply_to = reference(reply_to, reply_account)?;
        self.operate(
            None,
            now,
            |engine, basis| Ok((engine.encrypt(&chat, message, text, reply_to, basis)?, None)),
            |sent| base64url(&sent).into(),
        )
    }

    /// Seals a photo for one conversation: the key, 32 bytes, and then what to
    /// upload. The photo was prepared as one of a post is.
    ///
    /// # Errors
    ///
    /// [`MediaTypeNotSupported`](ErrorCode::MediaTypeNotSupported) for another
    /// type than those of a post and for an AVIF that [`reveal`](Self::reveal)
    /// refuses, and [`OverLimit`](ErrorCode::OverLimit) by the limit of a post,
    /// so that every receiver loads and shows it.
    pub fn enclose(&self, media_type: &str, photo: &[u8]) -> Result<Vec<u8>> {
        let code = media_type_code(media_type).filter(|code| hub_accepts_media_type(*code));
        if !code.is_some_and(|code| is_checked(code, photo)) {
            return Err(ErrorCode::MediaTypeNotSupported.into());
        }
        if photo.is_empty() {
            return Err(ErrorCode::InvalidInput.into());
        }
        let size = u64::try_from(photo.len()).unwrap_or(u64::MAX);
        if size > HUB_IMAGE_MAX_BYTES - ATTACHMENT_SEAL_BYTES {
            return Err(ErrorCode::OverLimit.into());
        }
        let (key, sealed) = seal_attachment(photo)?;
        Ok([key.export_bytes(), &sealed[..]].concat())
    }

    /// The photo in `sealed`, as a provider served it for the reference `photo`
    /// of a message. No hub has seen it, so this asks of an AVIF what the hub
    /// asks of that of a post before any decoder reads it: one still picture in
    /// the form that our apps write, and nothing else in the file.
    ///
    /// # Errors
    ///
    /// [`HashMismatch`](ErrorCode::HashMismatch) for other bytes than the
    /// message names. [`Malformed`](ErrorCode::Malformed) and
    /// [`SizeMismatch`](ErrorCode::SizeMismatch) if the sender named a wrong
    /// key or size. `Malformed` also for an AVIF in another form.
    pub fn reveal(&self, photo: &str, sealed: &[u8]) -> Result<Vec<u8>> {
        let attachment = Photo::parse(photo)?.attachment()?;
        let bytes = attachment.open(sealed)?;
        if !is_checked(attachment.media_type().code(), &bytes) {
            return Err(ErrorCode::Malformed.into());
        }
        Ok(bytes)
    }

    /// Encrypts the reference to a photo that is at a provider, as
    /// [`encrypt`](Self::encrypt) does a text. The caption may be empty.
    pub fn attach(
        &self,
        conversation: &str,
        message: &str,
        photo: &str,
        caption: &str,
        now: u64,
    ) -> Result<String> {
        let (chat, message) = (id(conversation)?, MessageId::from_bytes(id(message)?));
        let photo = Photo::parse(photo)?.attachment()?;
        self.operate(
            None,
            now,
            |engine, basis| {
                let sent = engine.encrypt_attachment(&chat, message, &photo, caption, basis)?;
                Ok((sent, None))
            },
            |sent| base64url(&sent).into(),
        )
    }

    /// The plaintext, in base64url, of a text message whose `evidence` came
    /// from [`process`](Self::process) with `plaintext` `null`: what a report of
    /// it shows the hub.
    ///
    /// # Errors
    ///
    /// The code of the first rule that the text breaks, which no such message does.
    pub fn plaintext(
        &self,
        message: &str,
        text: &str,
        reply_to: Option<String>,
        reply_account: Option<String>,
    ) -> Result<String> {
        let reply_to = reference(reply_to, reply_account)?;
        let plaintext = encode_text(MessageId::from_bytes(id(message)?), text, reply_to)?;
        Ok(base64url(&plaintext))
    }

    /// Encrypts the name of a group under the id `message`, as
    /// [`encrypt`](Self::encrypt) does a text.
    #[cfg_attr(
        all(target_arch = "wasm32", target_os = "unknown"),
        wasm_bindgen(js_name = "encryptName")
    )]
    pub fn encrypt_name(
        &self,
        conversation: &str,
        message: &str,
        name: &str,
        now: u64,
    ) -> Result<String> {
        let (chat, message) = (id(conversation)?, MessageId::from_bytes(id(message)?));
        self.operate(
            None,
            now,
            |engine, basis| Ok((engine.encrypt_name(&chat, message, name, basis)?, None)),
            |sent| base64url(&sent).into(),
        )
    }

    /// Whether a group can have this name.
    ///
    /// # Errors
    ///
    /// The code of the first rule that it breaks.
    #[cfg_attr(
        all(target_arch = "wasm32", target_os = "unknown"),
        wasm_bindgen(js_name = "checkName")
    )]
    pub fn check_name(&self, name: &str) -> Result<()> {
        encode_group_name(MessageId::from_bytes([0; 16]), name)?;
        Ok(())
    }

    /// Whether a text can be sent.
    ///
    /// # Errors
    ///
    /// The code of the first rule that it breaks.
    pub fn check(&self, text: &str) -> Result<()> {
        encode_text(MessageId::from_bytes([0; 16]), text, None)?;
        Ok(())
    }

    /// A name for a row in the place of one that would tell the store something.
    pub fn hide(&self, name: &str) -> String {
        hex(&keyed_hash(&self.name_key, name.as_bytes()))
    }

    /// Seals a row of the app's own for the store, bound to its name.
    pub fn seal(&self, name: &str, text: &str) -> Result<Vec<u8>> {
        Ok(self.row_key.seal(text.as_bytes(), name.as_bytes())?)
    }

    /// Opens what [`seal`](Self::seal) made under this name.
    ///
    /// # Errors
    ///
    /// [`StateCorrupt`](ErrorCode::StateCorrupt).
    pub fn unseal(&self, name: &str, sealed: &[u8]) -> Result<String> {
        let opened = self.row_key.open(sealed, name.as_bytes());
        let text = opened.ok().and_then(|text| String::from_utf8(text).ok());
        text.ok_or_else(|| ErrorCode::StateCorrupt.into())
    }
}

impl Messenger {
    /// [`open`](Self::open) with what `Session::messenger_keys` made.
    fn with_keys(
        account: &[u8],
        keys: &[u8],
        names: &[String],
        values: Vec<Vec<u8>>,
    ) -> Result<Self> {
        let account = encoding::account(account)?;
        let (state_key, keys) = keys.split_first_chunk().ok_or(ErrorCode::InvalidInput)?;
        let (row_key, new) = keys.split_first_chunk().ok_or(ErrorCode::InvalidInput)?;
        let rows = Rows::default();
        for (name, value) in names.iter().zip(values) {
            rows.lock().insert(id(name)?, value);
        }
        let identity = || {
            let (seed, certificate) = new.split_first_chunk().ok_or(ws_mls::Error::Provider)?;
            let key = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa87, seed);
            MlsIdentity::from_parts(key, account.as_bytes().to_vec(), certificate.to_vec())
        };
        let state = DeviceState::open(&SymmetricKey::from_random_bytes(state_key), rows.clone());
        let opened = Engine::open(state.map_err(state_error)?, account, identity);
        let (engine, unsaved) = opened.map_err(|error| match error {
            MessengerError::State(error) => state_error(error),
            _ => ErrorCode::StateCorrupt.into(),
        })?;
        let mut inner = Inner {
            engine,
            rows,
            directory: Directory::default(),
            pending: None,
        };
        inner.wait(unsaved, |()| Value::Null);
        Ok(Self {
            inner: Mutex::new(inner),
            name_key: derive_key(NAME_KEY, &[row_key]),
            row_key: SymmetricKey::from_random_bytes(row_key),
        })
    }

    /// Starts a conversation, in place of another one or not. Outcome: its id.
    fn start(
        &self,
        replaces: Option<Replaces>,
        accounts: &[String],
        group: bool,
        packages: &[String],
        now: u64,
    ) -> Result<String> {
        let with = all_accounts(accounts)?;
        let packages = decode_all(packages)?;
        self.operate(
            None,
            now,
            |engine, basis| {
                let unsaved = match replaces {
                    None => engine.create(&with, group, &packages, basis),
                    Some(old) => engine.replace(old, &with, group, &packages, basis),
                }?;
                let id = hex(unsaved.id());
                Ok((unsaved, Some(id.into())))
            },
            |_| Value::Null,
        )
    }

    fn lock(&self) -> MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// Runs one operation: `run` gives it with its outcome, and `result` what
    /// [`saved`](Self::saved) answers.
    fn operate<T: Send + 'static>(
        &self,
        notice: Option<KeyId>,
        now: u64,
        run: impl FnOnce(&Engine, Basis<'_, '_>) -> Done<T>,
        result: fn(T) -> Value,
    ) -> Result<String> {
        let mut inner = self.lock();
        let done = {
            let Inner {
                engine, directory, ..
            } = &*inner;
            let directory = &|device: &Device| directory.answer(device, notice.as_ref());
            run(
                engine,
                Basis {
                    now: at(now),
                    directory,
                },
            )
        };
        let answer = match done {
            Ok((unsaved, outcome)) => {
                inner.wait(unsaved, result);
                json!({ "outcome": outcome })
            }
            Err(MessengerError::AskDirectory(account)) => json!({ "ask": hex(account.as_bytes()) }),
            Err(MessengerError::State(error)) => return Err(state_error(error)),
            Err(MessengerError::Unsaved) => return Err(ErrorCode::InvalidInput.into()),
            Err(MessengerError::Text(code)) => return Err(code.into()),
            Err(MessengerError::GroupFull) => json!({ "refused": "group_full" }),
            Err(MessengerError::TooManyAdded) => json!({ "refused": "too_many_added" }),
            Err(MessengerError::NoDevice) => json!({ "refused": "no_device" }),
            Err(_) => Value::Null,
        };
        Ok(answer.to_string())
    }
}

impl Inner {
    fn wait<T: Send + 'static>(&mut self, unsaved: Unsaved<T>, result: fn(T) -> Value) {
        self.pending = Some(Pending {
            changes: unsaved.changes().clone(),
            finish: Box::new(move |engine| result(engine.saved(unsaved))),
        });
    }
}

fn state_error(error: StateError) -> ClientError {
    match error {
        StateError::Random => ErrorCode::Randomness.into(),
        _ => ErrorCode::StateCorrupt.into(),
    }
}

/// An entry of `GET /messaging/queue`.
#[derive(Deserialize)]
struct Entry {
    number: u64,
    kind: String,
    group_id: String,
    received_at: u64,
    data: String,
    sender: Option<Sender>,
    tag: Option<String>,
    group: Option<serde::de::IgnoredAny>,
    replaces: Option<Replacement>,
}

#[derive(Deserialize)]
struct Replacement {
    group_id: String,
    without: Option<String>,
}

impl Replacement {
    fn read(&self) -> Result<Replaces> {
        let without = self.without.as_deref().map(id).transpose()?;
        Ok(Replaces {
            group: id(&self.group_id)?,
            without: without.map(AccountId::from_bytes),
        })
    }
}

/// The JSON of a [`Replacement`].
fn replacement(replaces: Replaces) -> Value {
    json!({
        "group_id": hex(&replaces.group),
        "without": replaces.without.map(|one| hex(one.as_bytes())),
    })
}

#[derive(Deserialize)]
struct Sender {
    account: String,
    device_key_id: String,
}

fn read_entry(entry: &str, tree: Option<&str>) -> Option<(Entry, ConversationId, Content)> {
    let entry: Entry = serde_json::from_str(entry).ok()?;
    let data = decode(&entry.data).ok()?;
    let content = match entry.kind.as_str() {
        "message" => {
            let sender = entry.sender.as_ref()?;
            let device = Device {
                account: AccountId::from_bytes(id(&sender.account).ok()?),
                key_id: KeyId::from_bytes(id(&sender.device_key_id).ok()?),
            };
            Content::Message(device, data)
        }
        "commit" => Content::Commit(data),
        "welcome" => {
            let replaces = entry.replaces.as_ref().map(Replacement::read);
            let (tree, replaces) = (decode(tree?).ok()?, replaces.transpose().ok()?);
            Content::Welcome(data, tree, entry.group.is_some(), replaces)
        }
        "leave" => Content::Leave(data),
        "device_revoked" => Content::DeviceRevoked(encoding::key_id(&data).ok()?),
        "account_deleted" => Content::AccountDeleted(encoding::account(&data).ok()?),
        "replaced" => Content::Replaced(encoding::account(&data).ok()?),
        _ => return None,
    };
    let conversation = id(&entry.group_id).ok()?;
    Some((entry, conversation, content))
}

/// The reference to a photo as a line holds it. Whoever has it can open the
/// photo.
#[derive(Deserialize, Serialize)]
struct Photo {
    content_id: String,
    key: String,
    size: u64,
    media_type: Option<String>,
    locations: Vec<String>,
}

impl Photo {
    fn of(attachment: &Attachment) -> Self {
        let hex_of = |provider: &ProviderId| hex(provider.as_bytes());
        Self {
            content_id: attachment.object().to_text(),
            key: hex(attachment.key().export_bytes()),
            size: attachment.size(),
            media_type: media_type_mime(attachment.media_type().code()),
            locations: attachment.locations().iter().map(hex_of).collect(),
        }
    }

    fn parse(photo: &str) -> Result<Self> {
        serde_json::from_str(photo).map_err(|_| ErrorCode::InvalidInput.into())
    }

    fn attachment(&self) -> Result<Attachment> {
        let code = self.media_type.as_deref().and_then(media_type_code);
        let provider = |text: &String| Ok(ProviderId::from_bytes(id(text)?));
        let locations: Result<_> = self.locations.iter().map(provider).collect();
        Ok(Attachment::new(
            ContentId::from_text(&self.content_id).map_err(|_| ErrorCode::InvalidInput)?,
            SymmetricKey::from_random_bytes(&id(&self.key)?),
            self.size,
            MediaType::from_code(code.ok_or(ErrorCode::UnknownMediaType)?)?,
            locations?,
        )?)
    }
}

/// What a text answers, as a line holds it.
#[derive(Deserialize, Serialize)]
#[serde(untagged)]
enum Reply {
    Message { id: String, account: String },
    Story { story: String },
}

impl Reply {
    fn of(reply_to: &ReplyTo) -> Self {
        match reply_to {
            ReplyTo::Message(to) => Self::Message {
                id: hex(to.id.as_bytes()),
                account: hex(to.sender.as_bytes()),
            },
            ReplyTo::Story(story) => Self::Story {
                story: story.to_text(),
            },
        }
    }

    fn read(&self) -> Result<ReplyTo> {
        Ok(match self {
            Self::Message {
                id: message,
                account,
            } => ReplyTo::Message(MessageRef {
                id: MessageId::from_bytes(id(message)?),
                sender: AccountId::from_bytes(id(account)?),
            }),
            Self::Story { story } => {
                ReplyTo::Story(ContentId::from_text(story).map_err(|_| ErrorCode::InvalidInput)?)
            }
        })
    }
}

/// What a report of a message needs beside its line. The `plaintext` is `None`
/// if it can be made again from the line.
#[derive(Deserialize, Serialize)]
struct Proof {
    device: String,
    epoch: u64,
    tag: String,
    opening_key: String,
    plaintext: Option<String>,
}

impl Proof {
    fn of(evidence: &Evidence, device: &KeyId, tag: &[u8; 32]) -> Self {
        Self {
            device: hex(device.as_bytes()),
            epoch: evidence.epoch,
            tag: hex(tag),
            opening_key: hex(&evidence.opening_key),
            plaintext: evidence.plaintext.as_deref().map(base64url),
        }
    }
}

/// The evidence of a message that `entry` brought, if the hub tagged it.
fn proof(evidence: &Evidence, entry: &Entry) -> Option<Proof> {
    let device = id(&entry.sender.as_ref()?.device_key_id).ok()?;
    let tag = id(entry.tag.as_ref()?).ok()?;
    Some(Proof::of(evidence, &KeyId::from_bytes(device), &tag))
}

/// Whether the decoder of a receiver may get `photo`, whose type is `code`.
fn is_checked(code: u16, photo: &[u8]) -> bool {
    code != MediaType::Avif.code() || ws_avif::is_photo(photo)
}

/// What a line shows of a message: its text or caption, its photo and what it
/// answers. `None` if this version cannot show it.
fn said(content: &MessageContent) -> Option<(&str, Option<Photo>, Option<Reply>)> {
    match content {
        MessageContent::Text { text, reply_to } => {
            Some((text, None, reply_to.as_ref().map(Reply::of)))
        }
        MessageContent::Attachment {
            attachment,
            caption,
        } if hub_accepts_media_type(attachment.media_type().code()) => {
            Some((caption, Some(Photo::of(attachment)), None))
        }
        MessageContent::Attachment { .. }
        | MessageContent::GroupName(_)
        | MessageContent::Unsupported(_) => None,
    }
}

fn show(outcome: &Outcome, entry: &Entry) -> Value {
    let devices = |devices: &[Device]| -> Vec<Value> {
        let one = |d: &Device| json!({ "account": hex(d.account.as_bytes()), "device": hex(d.key_id.as_bytes()) });
        devices.iter().map(one).collect()
    };
    let accounts = |accounts: &[AccountId]| -> Vec<String> {
        accounts.iter().map(|one| hex(one.as_bytes())).collect()
    };
    match outcome {
        Outcome::Message(message, evidence) => {
            if let MessageContent::GroupName(name) = &message.content {
                return json!({ "kind": "name", "name": name });
            }
            let id = hex(message.id.as_bytes());
            let Some((text, photo, reply_to)) = said(&message.content) else {
                return json!({ "kind": "message", "id": id, "text": null, "reply_to": null, "evidence": null });
            };
            let evidence = evidence.as_ref().and_then(|kept| proof(kept, entry));
            let mut line = json!({
                "kind": "message", "id": id, "text": text, "reply_to": reply_to,
                "evidence": evidence,
            });
            if let (Some(photo), Some(line)) = (photo, line.as_object_mut()) {
                line.insert("photo".into(), json!(photo));
            }
            line
        }
        Outcome::Unsupported => {
            json!({ "kind": "message", "id": null, "text": null, "reply_to": null, "evidence": null })
        }
        Outcome::Joined(with) => {
            json!({ "kind": "joined", "with": with.map(|with| hex(with.as_bytes())) })
        }
        Outcome::Changed {
            added,
            removed,
            came,
            went,
        } => json!({
            "kind": "changed", "added": devices(added), "removed": devices(removed),
            "came": accounts(came), "went": accounts(went),
        }),
        Outcome::DevicesGo => json!({ "kind": "devices_go" }),
        Outcome::Ended => json!({ "kind": "ended" }),
        Outcome::LeftOut => json!({ "kind": "left_out" }),
        Outcome::Repeated => json!({ "kind": "repeated" }),
        Outcome::Refused(_) => json!({ "kind": "refused" }),
        Outcome::Stuck(_) => json!({ "kind": "stuck" }),
    }
}

fn at(seconds: u64) -> UnixTime {
    UnixTime::from_secs(seconds)
}

/// What a text answers, as [`Messenger::encrypt`] and
/// [`Messenger::plaintext`] take it.
fn reference(reply_to: Option<String>, account: Option<String>) -> Result<Option<ReplyTo>> {
    Ok(match (reply_to, account) {
        (None, _) => None,
        (Some(message), Some(account)) => Some(ReplyTo::Message(MessageRef {
            id: MessageId::from_bytes(id(&message)?),
            sender: AccountId::from_bytes(id(&account)?),
        })),
        (Some(story), None) => Some(ReplyTo::Story(
            ContentId::from_text(&story).map_err(|_| ErrorCode::InvalidInput)?,
        )),
    })
}

fn all_accounts(texts: &[String]) -> Result<Vec<AccountId>> {
    let one = |text: &String| Ok(AccountId::from_bytes(id(text)?));
    texts.iter().map(one).collect()
}

/// The `N` bytes that `text` names in lowercase hex.
fn id<const N: usize>(text: &str) -> Result<[u8; N]> {
    let digit = |byte: &u8| match byte {
        b'0'..=b'9' => byte.checked_sub(b'0'),
        b'a'..=b'f' => byte.checked_sub(b'a' - 10),
        _ => None,
    };
    let (pairs, rest) = text.as_bytes().as_chunks::<2>();
    let bytes = pairs
        .iter()
        .map(|[high, low]| Some(digit(high)? << 4 | digit(low)?));
    let bytes: Option<Vec<u8>> = bytes.collect();
    match bytes {
        Some(bytes) if rest.is_empty() => encoding::array(&bytes),
        _ => Err(ErrorCode::InvalidInput.into()),
    }
}

fn decode(text: &str) -> Result<Vec<u8>> {
    URL_SAFE_NO_PAD
        .decode(text)
        .map_err(|_| ErrorCode::Malformed.into())
}

fn decode_all(texts: &[String]) -> Result<Vec<Vec<u8>>> {
    texts.iter().map(|text| decode(text)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_shows_a_photo_of_the_types_of_a_post() {
        for (code, shows) in [(1, true), (2, true), (3, true), (4, true), (5, false)] {
            let attachment = Attachment::new(
                ContentId::of(b"photo"),
                SymmetricKey::from_random_bytes(&[2; 32]),
                10,
                MediaType::from_code(code).unwrap(),
                vec![ProviderId::from_bytes([3; 32])],
            )
            .unwrap();
            let caption = "The garden.".into();
            let content = MessageContent::Attachment {
                attachment,
                caption,
            };
            assert_eq!(said(&content).is_some(), shows, "{code}");
        }
    }
}
