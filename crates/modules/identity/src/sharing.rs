//! The routes that tell the members of an organisation to which devices they
//! can pass on its keys, and which voice key is current: section 20 of
//! `docs/protocol/identity.md`.

use axum::extract::State;
use axum::http::StatusCode;
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use utoipa::{IntoResponses, ToSchema};
use ws_core::{ActingRole, AppState, Problem, SignedRequest, VoicesOpen, acting_account};
use ws_protocol::{AccountId, KeyId};

use crate::error::{Code, Failure, Place};
use crate::routes::{Shared, envelope, malformed};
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

/// A device to which a key of the organisation can be sealed.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReceivingDevice {
    /// The account of the member, 32 lowercase hex digits.
    pub account: String,
    /// The key id of the device, 64 lowercase hex digits.
    pub key_id: String,
    /// When the hub recorded the device key, in seconds since the Unix epoch.
    pub recorded_at: u64,
    /// Its receiving key envelope in base64url without padding. Verify it, and
    /// the device's certificate, against the root key of the member.
    pub receiving_key: String,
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
/// It takes the place of the one before.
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
) -> Result<StatusCode, Problem> {
    open(&state)?;
    let new: NewReceivingKey = signed.json()?;
    let bytes = envelope(&new.receiving_key, "receiving key")?;
    sharing::put_receiving_key(state.pool(), &signed.caller(), &bytes, &shared.env).await?;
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
    let page = sharing::recipients(&mut tx, &members, after.as_ref(), &shared.env).await?;
    let full = i64::try_from(page.len()).is_ok_and(|len| len == sharing::RECIPIENT_PAGE);
    let devices: Vec<ReceivingDevice> = page
        .iter()
        .map(|device| ReceivingDevice {
            account: text::hex(&device.account),
            key_id: text::hex(&device.key_id),
            recorded_at: device.recorded_at,
            receiving_key: text::base64(&device.envelope),
        })
        .collect();
    let last = devices.last().filter(|_| full);
    Ok(Json(ReceivingDevices {
        next_cursor: last.map(|last| last.key_id.clone()),
        devices,
    }))
}

/// Read which voice key is the current one of an organisation.
///
/// For its owners, who name it when they approve the next one.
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
    let current = sharing::voice_key(&mut tx, &organisation).await?;
    Ok(Json(CurrentVoiceKey {
        key_id: text::hex(current.as_bytes()),
    }))
}
