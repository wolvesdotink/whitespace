//! The routes that tell the members of an organisation to which devices they
//! can pass on its keys, and which voice key is current: section 20 of
//! `docs/protocol/identity.md`.

use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use utoipa::{IntoResponses, ToSchema};
use ws_core::{ActingRole, AppState, Problem, SignedRequest, VoicesOpen, acting_account};
use ws_protocol::identity::KeyShare;
use ws_protocol::{AccountId, KeyId};

use crate::error::{Code, Failure, Place};
use crate::routes::{Shared, envelope, json, malformed, refused};
use crate::store::organisations::{NO_ROLES, lookup_failure};
use crate::store::{self, sharing};
use crate::text;

/// The refusals of every route that acts for an organisation.
#[derive(IntoResponses)]
#[expect(dead_code, reason = "utoipa reads the variants, nobody builds one")]
pub(crate) enum Refused {
    /// `malformed`.
    #[response(status = 400, content_type = "application/problem+json")]
    Malformed(Problem),
    /// The request is not signed, or the signature was refused.
    #[response(status = 401, content_type = "application/problem+json")]
    Unsigned(Problem),
    /// `account_suspended`.
    #[response(status = 403, content_type = "application/problem+json")]
    Suspended(Problem),
    /// `organisation_not_found`: the caller does not have the role, the organisation has no
    /// account of its own or does not exist, or organisations have no voice on this hub yet.
    #[response(status = 404, content_type = "application/problem+json")]
    NotActing(Problem),
}

/// The key to which others encrypt an organisation's keys for a device.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct NewReceivingKey {
    /// The receiving key envelope (section 20.3 of the identity protocol),
    /// signed by the device that asks, in base64url without padding.
    pub receiving_key: String,
}

/// A key of an organisation, sealed to one device.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct NewKeyShare {
    /// The key share (section 20.4 of the identity protocol), in base64url
    /// without padding.
    pub share: String,
}

/// The keys of an organisation that were sealed to the caller's device.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct KeyShares {
    /// The key shares in base64url without padding, the one of the current
    /// voice key first. Empty until somebody shares a key.
    pub shares: Vec<String>,
}

/// Which key of an organisation a share carries.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum SharedKeyKind {
    /// The current voice key.
    Voice,
    /// The root key.
    Root,
}

impl SharedKeyKind {
    /// The kind with this number in a share.
    pub(crate) const fn numbered(number: i16) -> Self {
        match number {
            1 => Self::Voice,
            _ => Self::Root,
        }
    }
}

/// A device to which a key of the organisation can be sealed.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReceivingDevice {
    /// The account of the member, 32 lowercase hex digits.
    pub account: String,
    /// Whether the member is an owner, whose devices can also get the root key.
    /// The hub says so, and a person confirms it before a device seals that key.
    pub owner: bool,
    /// The key id of the device, 64 lowercase hex digits.
    pub key_id: String,
    /// When the hub recorded the device key, in seconds since the Unix epoch.
    pub recorded_at: u64,
    /// Its receiving key envelope in base64url without padding. Verify it, and
    /// the device's certificate, against the root key of the member.
    pub receiving_key: String,
    /// The keys the hub keeps a share of for this device. Only an owner reads
    /// here whether it has one of the root key.
    pub shares: Vec<SharedKeyKind>,
}

/// One page of the devices to which a key of the organisation can be sealed.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReceivingDevices {
    /// The devices, in the order of their key ids.
    pub devices: Vec<ReceivingDevice>,
    /// Name it as `cursor` for the next page. Null on the last one.
    pub next_cursor: Option<String>,
}

/// The current voice key of an organisation.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct CurrentVoiceKey {
    /// Its key id, 64 lowercase hex digits.
    pub key_id: String,
    /// The key ids of every voice key that no root key change ended, this one and
    /// the revoked ones included. A root key change names each of them.
    pub open_keys: Vec<String>,
    /// Since which day it should be replaced, as the start of that day in UTC,
    /// in seconds since the Unix epoch. The hub knows of a device to which this
    /// key was shared, and that was blocked since, or whose person left, may no
    /// longer publish in the voice, or has no account any more. Null says only
    /// that the hub knows of none. It does not count a person suspended until a
    /// date, a device that signed out before its person left, or one that has
    /// the key without a share, such as the device that made it.
    pub replace_since: Option<u64>,
}

/// One change of the root key of an organisation.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OrganisationRootKeyChange {
    /// When the hub recorded it, in seconds since the Unix epoch.
    pub recorded_at: u64,
    /// Whether the new root key took the place of a lost one without its
    /// signature.
    pub replacement: bool,
    /// The owner in whose request it came, 32 lowercase hex digits. Null once
    /// their account is gone.
    pub changed_by: Option<String>,
}

/// The changes of the root key of an organisation.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OrganisationRootKeyChanges {
    /// The newest first, at most 32.
    pub changes: Vec<OrganisationRootKeyChange>,
}

/// Refuses everybody while no organisation of the hub has a voice.
fn open(state: &AppState) -> Result<(), Failure> {
    match state.extension::<VoicesOpen>() {
        Some(VoicesOpen) => Ok(()),
        None => Err(Failure::refuse(
            Code::OrganisationNotFound,
            Place::Content,
            "Organisations have no voice of their own on this hub yet.",
        )),
    }
}

/// The organisation that the query names, in which the caller holds `role`
/// until the transaction on `conn` ends.
async fn organisation(
    state: &AppState,
    conn: &mut PgConnection,
    signed: &SignedRequest,
    role: ActingRole,
) -> Result<AccountId, Problem> {
    open(state)?;
    let account = acting_account(state, conn, signed, role).await?;
    if account == signed.caller().account() {
        return Err(malformed("The query names no organisation.").into());
    }
    Ok(account)
}

fn key_id(text: &str) -> Result<KeyId, Failure> {
    text::parse_key_id(text).ok_or_else(|| malformed("A key id is 64 lowercase hex digits."))
}

/// Name the key to which others encrypt for this device.
///
/// It takes the place of the one before. If it is another key, the hub deletes
/// what was sealed to the old one, and somebody shares the keys again.
#[utoipa::path(
    put, path = "/receiving-key", tag = "identity",
    request_body = NewReceivingKey,
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The hub stored the receiving key."),
        (status = 400, description = "`malformed`, or a format error of the envelope.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The request is not signed, or the signature was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`wrong_signer`, `bad_signature`: the envelope is not signed \
            by the device that asks. `wrong_account`: it names another account.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`organisation_not_found`: organisations have no voice on \
            this hub yet.",
            body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`not_yet_valid`: the envelope is dated in the future.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(crate) async fn put_receiving_key(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    signed: SignedRequest,
) -> Result<StatusCode, Response> {
    let names = async || {
        open(&state)?;
        let new: NewReceivingKey = json(signed.body())?;
        let bytes = envelope(&new.receiving_key, "receiving key")?;
        sharing::put_receiving_key(state.pool(), &signed.caller(), &bytes, &shared.env).await
    };
    names().await.map_err(refused)?;
    Ok(StatusCode::NO_CONTENT)
}

/// List the devices that can receive a key of an organisation.
///
/// For its owners and admins: the devices of everybody who may publish in its
/// voice now and named a receiving key. The hub says who the members are, so a
/// person confirms each by name before a device seals a key to theirs.
#[utoipa::path(
    get, path = "/receiving-keys", tag = "identity",
    params(
        ("organisation" = String, Query, description = "The organisation, 32 hex digits."),
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page of devices.", body = ReceivingDevices),
        Refused,
    ),
)]
pub(crate) async fn receiving_keys(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    signed: SignedRequest,
) -> Result<Json<ReceivingDevices>, Problem> {
    let mut tx = store::begin(state.pool()).await?;
    let organisation = organisation(&state, &mut tx, &signed, ActingRole::Admin).await?;
    let cursors: Vec<&[u8]> = signed.query_values(b"cursor").collect();
    let after = match cursors.as_slice() {
        [] => None,
        [one] => Some(key_id(&String::from_utf8_lossy(one))?),
        _ => return Err(malformed("The query names one cursor.").into()),
    };
    let acts_for = state.acts_for().ok_or(Failure::Internal(NO_ROLES))?;
    let members = acts_for.holders(&mut tx, &organisation, ActingRole::Editor);
    let members = members.await.map_err(lookup_failure)?;
    let owners = acts_for.holders(&mut tx, &organisation, ActingRole::Owner);
    let owners = owners.await.map_err(lookup_failure)?;
    let owner = owners.contains(&signed.caller().account());
    let (after, env) = (after.as_ref(), &shared.env);
    let page = sharing::recipients(&mut tx, &organisation, &members, after, None, env).await?;
    let full = i64::try_from(page.len()).is_ok_and(|len| len == sharing::RECIPIENT_PAGE);
    let devices: Vec<ReceivingDevice> = page
        .iter()
        .map(|device| ReceivingDevice {
            account: text::hex(&device.account),
            owner: owners
                .iter()
                .any(|owner| owner.as_bytes()[..] == device.account[..]),
            key_id: text::hex(&device.key_id),
            recorded_at: device.recorded_at,
            receiving_key: text::base64(&device.envelope),
            shares: (device.shares.iter())
                .map(|kind| SharedKeyKind::numbered(*kind))
                .filter(|kind| owner || *kind == SharedKeyKind::Voice)
                .collect(),
        })
        .collect();
    let last = devices.last().filter(|_| full);
    Ok(Json(ReceivingDevices {
        next_cursor: last.map(|last| last.key_id.clone()),
        devices,
    }))
}

/// Give a device a key of an organisation.
///
/// The share names the organisation and the key. An owner or admin shares the
/// current voice key with a device of an owner, admin or editor, and an owner
/// the root key with a device of an owner. It takes the place of an earlier
/// one. The hub keeps it until the device, its receiving key, the role or the
/// account ends, and a share of the voice key also until that key is replaced.
#[utoipa::path(
    put, path = "/key-shares/{device}", tag = "identity",
    params(("device" = String, Path, description = "The key id of the device, 64 hex digits.")),
    request_body = NewKeyShare,
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The hub stored the share."),
        Refused,
        (status = 400, description = "`malformed`, `unknown_version`, `unsupported_algorithm`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`account_suspended`. `wrong_account`: the share names a \
            root key that is not the organisation's.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`voice_key_replaced`: the share does not name the current \
            voice key. `not_a_recipient`: the device may not receive this key now, or has another \
            receiving key. Read the devices again.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(crate) async fn put_key_share(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    Path(device): Path<String>,
    signed: SignedRequest,
) -> Result<StatusCode, Problem> {
    open(&state)?;
    let device = key_id(&device)?;
    let new: NewKeyShare = signed.json()?;
    let share = KeyShare::from_bytes(&envelope(&new.share, "share")?)
        .map_err(|err| Failure::protocol(err, Place::Content, "share"))?;
    sharing::put_share(&state, &signed.caller(), &device, &share, &shared.env).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Read the keys of an organisation that were shared with this device.
///
/// Only the device that signs the request gets its shares. It opens each with
/// its receiving key, and checks the key inside against the organisation's
/// root key.
#[utoipa::path(
    get, path = "/key-shares", tag = "identity",
    params(("organisation" = String, Query, description = "The organisation, 32 hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The shares for this device.", body = KeyShares),
        Refused,
    ),
)]
pub(crate) async fn key_shares(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<KeyShares>, Problem> {
    let mut tx = store::begin(state.pool()).await?;
    let organisation = organisation(&state, &mut tx, &signed, ActingRole::Editor).await?;
    let shares = sharing::shares(&mut tx, &signed.caller().key_id(), &organisation).await?;
    let shares = shares.iter().map(|share| text::base64(share)).collect();
    Ok(Json(KeyShares { shares }))
}

/// Say that a key of an organisation did not open on this device.
///
/// The hub deletes the share, so that the owners and admins see that the device
/// has none, and share the key again. A share of another key stays, such as
/// one of the next voice key that came meanwhile.
#[utoipa::path(
    delete, path = "/key-shares", tag = "identity",
    params(
        ("organisation" = String, Query, description = "The organisation, 32 hex digits."),
        ("key_id" = String, Query, description = "The key id in the share, 64 hex digits."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The hub has no share of this key for this device."),
        Refused,
    ),
)]
pub(crate) async fn drop_key_share(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<StatusCode, Problem> {
    let mut tx = store::begin(state.pool()).await?;
    let organisation = organisation(&state, &mut tx, &signed, ActingRole::Editor).await?;
    let key = match signed
        .query_values(b"key_id")
        .collect::<Vec<_>>()
        .as_slice()
    {
        [one] => key_id(&String::from_utf8_lossy(one))?,
        _ => return Err(malformed("The query names one key id.").into()),
    };
    sharing::drop_share(&mut tx, &signed.caller().key_id(), &organisation, &key).await?;
    tx.commit().await.map_err(Failure::from)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Read which voice key is the current one of an organisation.
///
/// For its owners, who name it when they approve the next one, and whom it
/// tells since when a next one is due.
#[utoipa::path(
    get, path = "/voice-key", tag = "identity",
    params(("organisation" = String, Query, description = "The organisation, 32 hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The current voice key.", body = CurrentVoiceKey),
        Refused,
    ),
)]
pub(crate) async fn voice_key(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<CurrentVoiceKey>, Problem> {
    let mut tx = store::begin(state.pool()).await?;
    let organisation = organisation(&state, &mut tx, &signed, ActingRole::Owner).await?;
    let (current, _) = sharing::current_keys(&mut tx, &organisation).await?;
    Ok(Json(CurrentVoiceKey {
        key_id: text::hex(current.as_bytes()),
        open_keys: sharing::open_voice_keys(&mut tx, &organisation).await?,
        replace_since: sharing::lost_since(&mut tx, &organisation).await?,
    }))
}

/// Read who changed the root key of an organisation, and when.
///
/// For its owners and admins. The envelopes are in `GET
/// /directory/accounts/{account}/root-key`, which names nobody.
#[utoipa::path(
    get, path = "/root-key-changes", tag = "identity",
    params(("organisation" = String, Query, description = "The organisation, 32 hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The changes.", body = OrganisationRootKeyChanges),
        Refused,
    ),
)]
pub(crate) async fn root_key_changes(
    State(state): State<AppState>,
    signed: SignedRequest,
) -> Result<Json<OrganisationRootKeyChanges>, Problem> {
    let mut tx = store::begin(state.pool()).await?;
    let organisation = organisation(&state, &mut tx, &signed, ActingRole::Admin).await?;
    Ok(Json(OrganisationRootKeyChanges {
        changes: store::organisations::changes(&mut tx, &organisation).await?,
    }))
}
