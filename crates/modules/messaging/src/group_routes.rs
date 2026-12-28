//! The routes of groups, of messages and of the queue, mounted under `/messaging`.
//!
//! Every MLS message travels in JSON as base64url without padding.

use std::sync::Arc;

use axum::Json;
use axum::extract::rejection::PathRejection;
use axum::extract::{DefaultBodyLimit, Extension, Path, State};
use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use tokio::sync::Semaphore;
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{AppState, LimitClass, Problem, SignedRequest, hex, limited, parse_hex};
use ws_protocol::{AccountId, UnixTime};

use crate::error::{Code, Failure};
use crate::groups::{self, Commit, GroupId, Purpose};
use crate::lost;
use crate::messages;
use crate::queues::{self, EntryKind};
use crate::replacements::{self, Replaces};
use crate::routes::{READ_BODY_LIMIT, malformed, no_query, now};

/// The largest body of a route that takes MLS messages: a commit and a
/// welcome at their limits (messaging section 13.2) in base64url, and 128
/// KiB for the rest, an epoch 0 or the JSON.
pub const GROUP_BODY_LIMIT: usize = (1024 + 256) * 1024 / 3 * 4 + 128 * 1024;

/// The largest body of a message: one at its limit in base64url, with room
/// for the JSON.
const MESSAGE_BODY_LIMIT: usize = 256 * 1024 / 3 * 4 + 1024;

/// The routes.
pub(crate) fn router() -> OpenApiRouter<AppState> {
    let writes = OpenApiRouter::default()
        .routes(limited(LimitClass::GroupCreate, routes!(create_group)))
        .routes(limited(LimitClass::GroupCommit, routes!(commit_to_group)))
        .routes(limited(LimitClass::GroupCommit, routes!(leave_group)))
        .layer(DefaultBodyLimit::max(GROUP_BODY_LIMIT));
    let messages = OpenApiRouter::default()
        .routes(limited(LimitClass::MessageSend, routes!(send_message)))
        .layer(Extension(Arc::new(Semaphore::new(messages::AT_ONCE))))
        .layer(DefaultBodyLimit::max(MESSAGE_BODY_LIMIT));
    let queue = OpenApiRouter::default()
        .routes(limited(LimitClass::MessageQueue, routes!(read_queue)))
        .routes(limited(LimitClass::MessageQueue, routes!(acknowledge)))
        .routes(limited(LimitClass::MessageQueue, routes!(welcome_tree)))
        .routes(limited(LimitClass::MessageQueue, routes!(lost_group)))
        .routes(limited(LimitClass::MessageQueue, routes!(followed_group)))
        .layer(DefaultBodyLimit::max(READ_BODY_LIMIT));
    writes.merge(messages).merge(queue)
}

type PathText = Result<Path<String>, PathRejection>;

fn group_id(path: PathText) -> Result<GroupId, Failure> {
    path.ok()
        .and_then(|Path(text)| parse_hex(text.as_bytes()))
        .ok_or_else(|| malformed("A group id is 64 lowercase hex digits."))
}

fn entry_number(path: PathText) -> Result<i64, Failure> {
    path.ok()
        .and_then(|Path(text)| text.parse().ok())
        .filter(|number| *number > 0)
        .ok_or_else(|| malformed("The number of an entry is a whole number above 0."))
}

fn body<T: DeserializeOwned>(signed: &SignedRequest) -> Result<T, Failure> {
    no_query(signed)?;
    serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body is not JSON of the shape this endpoint takes."))
}

fn decode(text: &str) -> Result<Vec<u8>, Failure> {
    URL_SAFE_NO_PAD
        .decode(text)
        .map_err(|_| malformed("A value is not base64url without padding."))
}

fn time() -> UnixTime {
    UnixTime::from_secs(u64::try_from(now()).unwrap_or(0))
}

/// A commit with its welcome.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CommitInput {
    /// The commit, an MLS `PublicMessage` in base64url without padding.
    pub commit: String,
    /// The welcome for every device the commit adds, without the ratchet
    /// tree. Absent if it adds none.
    pub welcome: Option<String>,
}

impl CommitInput {
    fn decode(&self) -> Result<Commit, Failure> {
        Ok(Commit {
            commit: decode(&self.commit)?,
            welcome: self.welcome.as_deref().map(decode).transpose()?,
        })
    }
}

/// The body of `POST /messaging/groups`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct CreateGroupInput {
    /// The signed `GroupInfo` of epoch 0 as an `MLSMessage`, without the
    /// `external_pub` extension, in base64url without padding.
    pub group_info: String,
    /// The ratchet tree of epoch 0, in base64url without padding.
    pub tree: String,
    /// The first commit and its welcome.
    #[serde(flatten)]
    pub first: CommitInput,
    /// The accepted request to work together whose thread the group carries,
    /// 32 hex digits. The hub then names its people (messaging section 7.9).
    pub thread: Option<String>,
    /// The group that this one takes the place of (messaging section 8.10). It
    /// is then of the same kind, with the same founder and thread. Not together
    /// with `thread`, which the hub reads from the old group.
    pub replaces: Option<Replacement>,
}

/// A group that takes the place of one that cannot go on (messaging section
/// 8.10).
#[derive(Debug, Clone, Deserialize, Serialize, ToSchema)]
pub struct Replacement {
    /// The id of the old group, 64 hex digits.
    pub group_id: String,
    /// The account that is left out, 32 hex digits, or null for nobody: the one
    /// whose commit the device refused. It is null too once that account is
    /// deleted.
    pub without: Option<String>,
}

impl Replacement {
    fn parse(&self) -> Result<Replaces, Failure> {
        let group = parse_hex(self.group_id.as_bytes())
            .ok_or_else(|| malformed("A group id is 64 lowercase hex digits."))?;
        let without = self.without.as_deref().map(|text| {
            parse_hex(text.as_bytes())
                .map(AccountId::from_bytes)
                .ok_or_else(|| malformed("An account id is 32 lowercase hex digits."))
        });
        let without = without.transpose()?;
        Ok(Replaces { group, without })
    }
}

/// The body of `POST /messaging/groups/{group}/leave`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct LeaveInput {
    /// A Remove proposal for each leaf of the caller's account, each an MLS
    /// `PublicMessage` in base64url without padding.
    pub proposals: Vec<String>,
    /// Whether the account stays in the other groups of the conversation:
    /// those that this one replaces, and every one that replaces it or one of
    /// those (messaging section 8.10). Without it the account leaves them all,
    /// and nobody brings it back into one.
    #[serde(default)]
    pub only_this_group: bool,
}

/// The body of `POST /messaging/groups/{group}/messages`.
#[derive(Debug, Clone, Deserialize, ToSchema)]
pub struct MessageInput {
    /// The application message, an MLS `PrivateMessage` with the 32 bytes of
    /// the franking commitment as its `authenticated_data`, in base64url
    /// without padding.
    pub message: String,
}

/// A group after a commit.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct GroupEpoch {
    /// The group id, 64 hex digits.
    pub group_id: String,
    /// The epoch the commit led to.
    pub epoch: i64,
}

/// Who sent a message, as the signature of the request showed it. The device
/// compares it with the leaf that the message was encrypted by (messaging
/// section 9.2).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct MessageSender {
    /// The account id, 32 hex digits.
    pub account: String,
    /// The id of the device key, 64 hex digits.
    pub device_key_id: String,
}

/// What the hub knows of a group that is no direct chat.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct GroupOrigin {
    /// The account that started it, 32 hex digits, which alone brings people
    /// in and takes them out. Absent once that account is deleted, and in a
    /// thread.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub founder: Option<String>,
    /// Whether the account of the device was not in the group before, and no
    /// device of it acknowledged its welcome yet. A device whose person blocks
    /// somebody in there then leaves (messaging section 7.2).
    pub invited: bool,
    /// The request to work together whose thread the group carries, 32 hex
    /// digits. `GET /collaborations/requests/{id}/thread` names its people, and
    /// every member adds them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub thread: Option<String>,
}

/// One entry of the calling device's queue.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct QueueEntry {
    /// The number of the entry. It rises along the queue.
    pub number: i64,
    /// What the entry holds.
    pub kind: EntryKind,
    /// The group it belongs to, 64 hex digits.
    pub group_id: String,
    /// When the hub received it, in seconds since the Unix epoch by the hub
    /// clock.
    pub received_at: i64,
    /// Who sent it, for a `message` only.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sender: Option<MessageSender>,
    /// The hub's tag, 64 hex digits, for a `message` only. It covers
    /// `sender`, `group_id` and `received_at` as they stand here, and the
    /// epoch and the commitment in `data` (messaging section 12.2). The
    /// device keeps all of them to be able to report the message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// For a `welcome` only, and absent for that of a direct chat (messaging
    /// section 7.1).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub group: Option<GroupOrigin>,
    /// For a `welcome` only: the group that this one replaces.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaces: Option<Replacement>,
    /// The MLS message in base64url without padding. For `device_revoked` the
    /// 32 bytes of the id of the device key, and for `account_deleted` the 16
    /// bytes of the account id, in the same encoding. In a thread the latter
    /// also names an account that belongs to it no more, and that account gets
    /// it too. For `replaced` the 16 bytes of the id of the account itself.
    pub data: String,
}

/// The response of `GET /messaging/queue`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct QueuePage {
    /// The oldest entries, in order. Empty when nothing waits.
    pub entries: Vec<QueueEntry>,
    /// The groups for which the hub dropped entries of this device, 64 hex
    /// digits each. The device has to be added to them again (messaging
    /// section 7.7), and says with `POST /messaging/groups/{group}/lost` that
    /// it waits.
    pub fell_behind: Vec<String>,
    /// Devices that wait to be added again to a group in which this device can
    /// commit, at most 100, in no order. The hub's word alone: a device adds
    /// one only to a group in which, by its own state, the account belongs.
    pub waiting: Vec<WaitingDevice>,
}

/// A device that cannot go on in a group and asks its members to add it again
/// (messaging section 7.7).
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct WaitingDevice {
    /// The group id, 64 hex digits.
    pub group_id: String,
    /// The account id, 32 hex digits.
    pub account: String,
    /// The id of the device key, 64 hex digits.
    pub device_key_id: String,
}

/// The response of `GET /messaging/queue/{number}/tree`.
#[derive(Debug, Clone, Serialize, ToSchema)]
pub struct WelcomeTree {
    /// The ratchet tree in the form of RFC 9420, section 12.4.3.3, in
    /// base64url without padding.
    pub tree: String,
}

/// Create a group.
///
/// Takes epoch 0 of a new MLS group with its first commit and welcome, all
/// or nothing (messaging section 7.3). A group created with two accounts is
/// a direct chat, unless it names a `thread` or `replaces` a group that was
/// none. The commit goes into the queue of the calling device, the welcome
/// into that of each added one. A creation sent twice is refused with
/// `epoch_conflict`, and the commit in the queue shows that the first one
/// counted.
#[utoipa::path(
    post, path = "/groups", tag = "messaging",
    request_body = CreateGroupInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "Created.", body = GroupEpoch),
        (status = 400, description = "`malformed` or `over_limit`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`not_reachable`, naming an account, or `not_a_member` for a revoked device, for a caller who does not belong to the thread, and for a replacement of a group that the hub does not have or that the caller may not replace, or `thread_closed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`epoch_conflict`: the hub knows the group id. `future_epoch`: the commit is not of epoch 0. `thread_exists`: another group carries the thread. `already_replaced`: another group replaces the same one and leaves out the same account, or nobody. `account_left`: the replacement brings in an account that left.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.",
            body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A leaf, a certificate or a proposal is refused; the code says why.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn create_group(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<(StatusCode, Json<GroupEpoch>), Failure> {
    let input: CreateGroupInput = body(&signed)?;
    let (info, tree) = (decode(&input.group_info)?, decode(&input.tree)?);
    let first = input.first.decode()?;
    let purpose = match (input.thread, input.replaces) {
        (None, None) => Purpose::Own,
        (Some(text), None) => parse_hex(text.as_bytes())
            .map(Purpose::Thread)
            .ok_or_else(|| malformed("The id of a request is 32 lowercase hex digits."))?,
        (None, Some(replaces)) => Purpose::Replacement(replaces.parse()?),
        (Some(_), Some(_)) => {
            return Err(malformed(
                "A replacement takes the thread from the old group.",
            ));
        }
    };
    let caller = signed.caller();
    let (group, epoch) = groups::create(&state, caller, info, tree, first, purpose, time()).await?;
    let group_id = hex(&group);
    Ok((StatusCode::CREATED, Json(GroupEpoch { group_id, epoch })))
}

/// Commit to a group.
///
/// Takes a commit with its welcome as the transition of the group to its
/// next epoch (messaging section 8.2). The hub takes one commit per epoch.
/// The commit goes into the queue of every member device, the calling one
/// included, and the welcome into that of each added one. After
/// `epoch_conflict`, or without an answer, the queue shows which commit
/// counted.
#[utoipa::path(
    post, path = "/groups/{group}/commits", tag = "messaging",
    params(("group" = String, Path, description = "The group id, 64 hex digits.")),
    request_body = CommitInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "Accepted.", body = GroupEpoch),
        (status = 400, description = "`malformed` or `over_limit`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`not_a_member`, also when there is no such group, or `not_reachable`, naming an account, or `not_founder`: only the account that started the group brings people in and takes them out, and nobody takes out who belongs to a thread.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`epoch_conflict`, `future_epoch`, `group_full`, `direct_chat_full` or `account_left`: nobody brings back an account that left.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.",
            body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "A leaf, a certificate or a proposal is refused; the code says why.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn commit_to_group(
    State(state): State<AppState>,
    path: PathText,
    signed: SignedRequest,
) -> Result<Json<GroupEpoch>, Failure> {
    let group = group_id(path)?;
    let commit = body::<CommitInput>(&signed)?.decode()?;
    let epoch = groups::commit(&state, signed.caller(), group, commit, time()).await?;
    let group_id = hex(&group);
    Ok(Json(GroupEpoch { group_id, epoch }))
}

/// Leave a group.
///
/// Takes one Remove proposal for each leaf of the caller's account (messaging
/// section 7.8). They go into the queue of every other device of the group.
/// From then on the hub takes nothing from the account for this group, a
/// second leave included, and the next commit has to remove its leaves. The
/// hub deletes a group in which nobody else is left. Unless the request says
/// that it is for this group alone, the account leaves the whole conversation
/// (section 8.10). In its other groups the hub tells nobody.
#[utoipa::path(
    post, path = "/groups/{group}/leave", tag = "messaging",
    params(("group" = String, Path, description = "The group id, 64 hex digits.")),
    request_body = LeaveInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The account left."),
        (status = 400, description = "`malformed`, also for fewer or more proposals than the account has leaves, or `over_limit`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`not_a_member`, also when the account left before or there is no such group.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`epoch_conflict` or `future_epoch`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.",
            body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`forbidden_proposal` or `bad_signature`.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn leave_group(
    State(state): State<AppState>,
    path: PathText,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let group = group_id(path)?;
    let input: LeaveInput = body(&signed)?;
    let proposals = input.proposals.iter().map(|text| decode(text));
    let proposals = proposals.collect::<Result<_, _>>()?;
    let only = input.only_this_group;
    groups::leave(&state, signed.caller(), group, proposals, only).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Send a message.
///
/// Puts an application message of the group's current epoch into the queue of
/// every other member device, the caller's own other devices included
/// (messaging section 8.3). After `stale_epoch` the device reads its queue,
/// encrypts the message again and sends it again. Without an answer it does
/// the same: the hub cannot tell the two apart and delivers both, and the
/// receivers drop the second by its message id. The answer does not say which
/// devices the message reached.
#[utoipa::path(
    post, path = "/groups/{group}/messages", tag = "messaging",
    params(("group" = String, Path, description = "The group id, 64 hex digits.")),
    request_body = MessageInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The hub took the message."),
        (status = 400, description = "`malformed`, also for a commitment that is not 32 bytes, or `over_limit`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`not_a_member`, also when the account left or there is no such group. In a direct chat `not_reachable`, when one of the two blocks the other, or the other account is closed. In a thread `thread_closed`, while its people cannot write to each other.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`stale_epoch` or `future_epoch`, or `fell_behind`, when the device missed entries of the group and has to be added again.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn send_message(
    State(state): State<AppState>,
    Extension(turns): Extension<Arc<Semaphore>>,
    path: PathText,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let group = group_id(path)?;
    let message = decode(&body::<MessageInput>(&signed)?.message)?;
    messages::send(&state, &turns, signed.caller(), group, &message).await?;
    Ok(StatusCode::NO_CONTENT)
}

fn waiting_device(waiting: &lost::Waiting) -> WaitingDevice {
    WaitingDevice {
        group_id: hex(&waiting.group_id),
        account: hex(&waiting.account),
        device_key_id: hex(&waiting.device_key_id),
    }
}

/// Ask to be added again.
///
/// The calling device cannot go on in the group: it refused a commit or a
/// welcome, or the hub dropped entries for it (messaging section 7.7). The hub
/// drops what waits for the device in this group and names it to the members
/// until a commit adds it again or removes it. Asking again meanwhile changes
/// nothing, and neither does asking while a welcome for the group lies in the
/// queue. A device can do this once a day in a group.
#[utoipa::path(
    post, path = "/groups/{group}/lost", tag = "messaging",
    params(("group" = String, Path, description = "The group id, 64 hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The device waits, or its welcome does."),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`not_a_member`, also when the account left or there is no such group.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.",
            body = Problem, content_type = "application/problem+json"),
        (status = 429, description = "`rate_limited`: the device was added again today already.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn lost_group(
    State(state): State<AppState>,
    path: PathText,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let group = group_id(path)?;
    no_query(&signed)?;
    lost::mark(&state, signed.caller(), &group).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Go on in the group that replaces this one.
///
/// The path names the old group. The calling device is in a group that was
/// started in place of it (messaging section 8.10), and its person has one
/// conversation there. From then on the hub delivers it nothing of the old
/// group, and deletes that once every device in it did so, left or is
/// revoked. Asking again changes nothing, also after that. A device that
/// starts a replacement goes on there without this request. One on which the
/// old conversation still works leaves it instead.
#[utoipa::path(
    post, path = "/groups/{group}/followed", tag = "messaging",
    params(("group" = String, Path, description = "The group id, 64 hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The device goes on in the replacement."),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`not_a_member`: the device is in no group that replaces this one.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn followed_group(
    State(state): State<AppState>,
    path: PathText,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let group = group_id(path)?;
    no_query(&signed)?;
    replacements::follow(&state, signed.caller(), &group).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Read your queue.
///
/// Returns the oldest entries of the calling device's queue, at most 100 and
/// about 2 MiB. They stay until the device acknowledges them or 30 days
/// passed. The hub does not record that the device asked.
#[utoipa::path(
    get, path = "/queue", tag = "messaging",
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The oldest entries, possibly none.", body = QueuePage),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn read_queue(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<QueuePage>, Failure> {
    no_query(&signed)?;
    let caller = signed.caller();
    let page = queues::read(&state, caller.account(), caller.key_id()).await?;
    let entries = page.entries.into_iter().map(|entry| QueueEntry {
        number: entry.number,
        kind: entry.kind,
        group_id: hex(&entry.group_id),
        received_at: entry.received_at,
        sender: entry.sender.map(|(account, device)| MessageSender {
            account: hex(&account),
            device_key_id: hex(&device),
        }),
        tag: entry.tag.as_deref().map(hex),
        group: entry.of_group.then(|| GroupOrigin {
            founder: entry.founder.as_deref().map(hex),
            invited: entry.invited,
            thread: entry.thread.as_deref().map(hex),
        }),
        replaces: entry.replaces.map(|(group, without)| Replacement {
            group_id: hex(&group),
            without: without.as_deref().map(hex),
        }),
        data: URL_SAFE_NO_PAD.encode(&entry.data),
    });
    Ok(Json(QueuePage {
        entries: entries.collect(),
        fell_behind: page.behind.iter().map(|group| hex(group)).collect(),
        waiting: page.waiting.iter().map(waiting_device).collect(),
    }))
}

/// Acknowledge entries.
///
/// Deletes the entries of the calling device's queue up to and including
/// `number`. The device stores what it made of them first, because a message
/// cannot be decrypted twice (messaging section 8.3). Asking again changes
/// nothing.
#[utoipa::path(
    delete, path = "/queue/{number}", tag = "messaging",
    params(("number" = i64, Path, description = "The number of the last entry the device processed.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "Deleted."),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn acknowledge(
    State(state): State<AppState>,
    path: PathText,
    signed: SignedRequest,
) -> Result<StatusCode, Failure> {
    let number = entry_number(path)?;
    no_query(&signed)?;
    let caller = signed.caller();
    queues::acknowledge(&state, caller.account(), caller.key_id(), number).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Read the tree for a welcome.
///
/// Returns the ratchet tree of the epoch that the welcome with this number in
/// the calling device's queue leads to. It is there as long as the welcome
/// waits. The device compares its hash with the one in the welcome before it
/// acknowledges the welcome (messaging section 8.6).
#[utoipa::path(
    get, path = "/queue/{number}/tree", tag = "messaging",
    params(("number" = i64, Path, description = "The number of the welcome.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The tree.", body = WelcomeTree),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`welcome_not_found`: the device acknowledged the welcome, a later commit overtook it, or the entry is none.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
async fn welcome_tree(
    State(state): State<AppState>,
    path: PathText,
    signed: SignedRequest,
) -> Result<Json<WelcomeTree>, Failure> {
    let number = entry_number(path)?;
    no_query(&signed)?;
    let caller = signed.caller();
    let tree = queues::tree(&state, caller.account(), caller.key_id(), number).await?;
    let tree = tree.ok_or_else(|| {
        let why = "No welcome with this number waits. Read the queue again.";
        Failure::refuse(Code::WelcomeNotFound, why)
    })?;
    let tree = URL_SAFE_NO_PAD.encode(tree);
    Ok(Json(WelcomeTree { tree }))
}
