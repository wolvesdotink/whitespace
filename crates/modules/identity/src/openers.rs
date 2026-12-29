//! The routes for the openers of a person's account, which keep its root key
//! sealed to passkeys and key files: section 21 of
//! `docs/protocol/identity.md`.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use ws_core::{AppState, Problem, SignedRequest};
use ws_protocol::KeyId;
use ws_protocol::identity::{OpenerShare, SignedOpenerRequest, SignedOpeners};
use ws_protocol::limits::MAX_OPENERS;

use crate::error::{Code, Failure, Place};
use crate::routes::{Shared, envelope, json, malformed, refused};
use crate::store::openers::{self, NewList};
use crate::store::{earlier_backups, opener_requests, peek_hub_clock};
use crate::text;
use crate::verifier::IdentityVerifier;

const REFUSED: &str = "The request is not signed, or the signature was refused.";
const DELETED: &str = "`account_deleted`: the hub deleted the caller's account.";

/// The next list of openers of an account.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewOpeners {
    /// The list, a signed envelope of structure type 27 in base64url without
    /// padding.
    pub openers: String,
    /// The root key sealed to openers of the list, each a share of kind 3 in
    /// base64url without padding, in any order.
    pub shares: Vec<String>,
}

impl NewOpeners {
    /// The parsed list and its shares.
    pub(crate) fn read(&self) -> Result<NewList, Failure> {
        if self.shares.len() > MAX_OPENERS {
            return Err(Failure::refuse(
                Code::OverLimit,
                Place::Content,
                "The body has more shares than a list has openers.",
            ));
        }
        let list = SignedOpeners::from_bytes(&envelope(&self.openers, "list of openers")?)
            .map_err(|err| Failure::protocol(err, Place::Content, "list of openers"))?;
        let shares = self.shares.iter().map(|share| {
            OpenerShare::from_bytes(&envelope(share, "share")?)
                .map_err(|err| Failure::protocol(err, Place::Content, "share"))
        });
        let shares = shares.collect::<Result<_, _>>()?;
        Ok(NewList { list, shares })
    }
}

/// What the hub itself saw of an opener. The name and the day in the list are
/// what the maker of the opener wrote.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OpenerNote {
    /// The hash of the opener's public key, 64 lowercase hex digits.
    pub opener: String,
    /// The day on which the hub took the entry, in days since 1 January 1970,
    /// UTC.
    pub taken_on: u64,
    /// The key id of the device that sent it, 64 lowercase hex digits.
    pub taken_by: String,
    /// The day on which a device first said that the opener opened its copy.
    /// Null for one that never did.
    pub first_opened_on: Option<u64>,
}

/// The openers of the caller's account.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OpenersView {
    /// The last list the hub took, a signed envelope in base64url without
    /// padding. Null if the account has none.
    pub openers: Option<String>,
    /// One note for each opener of the list, in its order.
    pub notes: Vec<OpenerNote>,
    /// What devices of the account ask, at most one for each.
    pub requests: Vec<OpenerRequestView>,
    /// The backup keys of the account's earlier root keys, sealed for the
    /// current one, in base64url without padding. Null if there are none. A
    /// device takes them along when it changes the root key.
    pub earlier_backups: Option<String>,
}

/// A device asks the others to take its opener into the list. The device that
/// answers verifies the request before it shows it.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct OpenerRequestView {
    /// The key id of the device that asks, 64 lowercase hex digits.
    pub device: String,
    /// The request, a signed envelope in base64url without padding.
    pub request: String,
}

/// What a device without an opener at hand asks.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewOpenerRequest {
    /// The request, a signed envelope of structure type 30 in base64url
    /// without padding.
    pub request: String,
}

/// The opener that a request is about.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct OpenerName {
    /// The hash of the opener's public key, 64 lowercase hex digits.
    pub opener: String,
}

/// What a device needs, beside the root key statement and its changes, to sign
/// in with an opener.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct FoundOpener {
    /// The account id, 32 lowercase hex digits, to read
    /// `GET /directory/accounts/{account}/root-key` with. It proves nothing.
    pub account: String,
    /// The root key sealed to this opener, in base64url without padding.
    pub share: String,
    /// The account's list of openers, a signed envelope in base64url without
    /// padding.
    pub openers: String,
}

pub(crate) fn opener_id(text: &str) -> Result<KeyId, Failure> {
    text::parse_key_id(text)
        .ok_or_else(|| malformed("An opener is named by 64 lowercase hex digits."))
}

/// Read the openers of your account.
///
/// Only for the account's own devices, also a paused one: it chooses what a new
/// root key takes along. A device verifies the list with the account's root key,
/// and takes none that is older than one it has seen.
#[utoipa::path(
    get, path = "/openers", tag = "identity",
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The list and what the hub noted.", body = OpenersView),
        (status = 401, description = REFUSED, body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(crate) async fn get_openers(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    signed: SignedRequest,
) -> Result<Json<OpenersView>, Problem> {
    // One snapshot, so that the notes fit the list.
    let mut tx = state.pool().begin().await.map_err(Failure::from)?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await
        .map_err(Failure::from)?;
    let account = signed.caller().account();
    let list = openers::list(&mut tx, &account).await?;
    let notes = openers::taken(&mut tx, &account).await?;
    let clock = peek_hub_clock(&mut tx, &shared.env).await?;
    let requests = opener_requests::of_account(&mut tx, &account, Some(clock)).await?;
    let earlier_backups = earlier_backups::sealed(&mut tx, &account).await?;
    Ok(Json(OpenersView {
        openers: list.as_deref().map(text::base64),
        notes: (notes.iter())
            .map(|note| OpenerNote {
                opener: text::hex(&note.opener),
                taken_on: note.taken_on,
                taken_by: text::hex(&note.taken_by),
                first_opened_on: note.first_opened_on,
            })
            .collect(),
        requests: (requests.iter())
            .map(|(device, request)| OpenerRequestView {
                device: text::hex(device),
                request: text::base64(request),
            })
            .collect(),
        earlier_backups: earlier_backups.as_deref().map(text::base64),
    }))
}

/// Change the openers of your account.
///
/// The body holds the list that follows the last one, signed by the root key,
/// and the root key sealed to each opener that is new in it. A device that is
/// not new may also send another copy for an opener that stays. A repeat of the
/// list the hub has succeeds and changes nothing.
#[utoipa::path(
    put, path = "/openers", tag = "identity",
    request_body = NewOpeners,
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The hub has the list and the copies."),
        (
            status = 400,
            description = "The body, the list, a share or the signature header does not parse: \
                           `malformed`, `over_limit`, `unknown_version`, \
                           `unknown_critical_extension`, `unsupported_algorithm`, \
                           `wrong_structure_type`. `malformed` also if a new opener has no share, \
                           or a share is for an opener that is not in the list, and `over_limit` \
                           if there are more than 16 shares.",
            body = Problem, content_type = "application/problem+json",
        ),
        (status = 401, description = REFUSED, body = Problem, content_type = "application/problem+json"),
        (
            status = 403,
            description = "`wrong_signer`, `bad_signature`: the list is not signed by the \
                           account's root key. `wrong_account`: the list or a share names another \
                           account, or a share another root key. `wrong_audience`: the list names \
                           another hub. `opener_mismatch`: an opener that is new in the list was \
                           made for another root key. `device_too_new`: the device is new, and the list removes \
                           or changes an opener, adds none, has more than 12, or comes with a \
                           share for one that stays.",
            body = Problem, content_type = "application/problem+json",
        ),
        (
            status = 409,
            description = "`broken_chain`: the number of the list is not the next one. The device \
                           reads the last list and shows it to the person again. `opener_in_use`: \
                           an opener of the list is one of another account.",
            body = Problem, content_type = "application/problem+json",
        ),
        (status = 410, description = DELETED, body = Problem, content_type = "application/problem+json"),
        (
            status = 422,
            description = "`not_yet_valid`: the list is dated more than 300 seconds ahead.",
            body = Problem, content_type = "application/problem+json",
        ),
    ),
)]
pub(crate) async fn put_openers(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    signed: SignedRequest,
) -> Result<StatusCode, Response> {
    take(&state, &shared, &signed).await.map_err(refused)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn take(state: &AppState, shared: &Shared, signed: &SignedRequest) -> Result<(), Failure> {
    let new: NewOpeners = json(signed.body())?;
    let new = new.read()?;
    let audience = IdentityVerifier::of(state)?.audience();
    openers::put(state.pool(), &signed.caller(), &audience, &new, &shared.env).await
}

/// Say that an opener of your account opened its copy.
///
/// A device says so once the passkey, used anew, opened the copy that the hub
/// gave out. The hash is in the body, as in the lookup. The hub keeps the first day, so that the list can show which
/// openers never opened anything. It is a device's word, and no proof.
#[utoipa::path(
    put, path = "/openers/opened", tag = "identity",
    request_body = OpenerName,
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The hub noted the day, or has an earlier one."),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = REFUSED, body = Problem, content_type = "application/problem+json"),
        (
            status = 404,
            description = "`opener_not_found`: the account has no such opener.",
            body = Problem, content_type = "application/problem+json",
        ),
    ),
)]
pub(crate) async fn opened(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    signed: SignedRequest,
) -> Result<StatusCode, Problem> {
    let request: OpenerName = signed.json()?;
    let (account, opener) = (signed.caller().account(), opener_id(&request.opener)?);
    openers::note_opened(state.pool(), &account, &opener, &shared.env).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Ask your other devices to take your opener into the list.
///
/// For a device that was let in without an opener: it made one, and somebody
/// has to agree on a device that has one at hand. It changes nothing until a
/// list with the opener comes. The hub keeps one request for each device, the
/// last, for 7 days. A repeat of it succeeds and changes nothing.
#[utoipa::path(
    put, path = "/opener-request", tag = "identity",
    request_body = NewOpenerRequest,
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The hub has the request."),
        (
            status = 400,
            description = "The body, the request or the signature header does not parse: \
                           `malformed`, `over_limit`, `unknown_version`, \
                           `unknown_critical_extension`, `unsupported_algorithm`, \
                           `wrong_structure_type`.",
            body = Problem, content_type = "application/problem+json",
        ),
        (status = 401, description = REFUSED, body = Problem, content_type = "application/problem+json"),
        (
            status = 403,
            description = "`wrong_signer`, `bad_signature`: another key than the caller's device \
                           signed it. `wrong_account`, `wrong_audience`. `opener_mismatch`: the \
                           entry names another root key than the account's, so the device makes a \
                           new one.",
            body = Problem, content_type = "application/problem+json",
        ),
        (
            status = 409,
            description = "`opener_in_use`: the opener is in a list already.",
            body = Problem, content_type = "application/problem+json",
        ),
        (status = 410, description = DELETED, body = Problem, content_type = "application/problem+json"),
        (
            status = 422,
            description = "`not_yet_valid`: the request is dated more than 300 seconds ahead. \
                           `expired`: it is older than 7 days.",
            body = Problem, content_type = "application/problem+json",
        ),
    ),
)]
pub(crate) async fn ask(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    signed: SignedRequest,
) -> Result<StatusCode, Response> {
    let asks = async || {
        let new: NewOpenerRequest = json(signed.body())?;
        let request = SignedOpenerRequest::from_bytes(&envelope(&new.request, "opener request")?)
            .map_err(|err| Failure::protocol(err, Place::Content, "opener request"))?;
        let audience = IdentityVerifier::of(&state)?.audience();
        let caller = signed.caller();
        opener_requests::put(state.pool(), &caller, &audience, &request, &shared.env).await
    };
    asks().await.map_err(refused)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Delete what a device asked.
///
/// Any device of the account can, once somebody said no. A device that is new
/// takes back its own only. Without a request the answer is the same.
#[utoipa::path(
    delete, path = "/opener-requests/{device}", tag = "identity",
    params(("device" = String, Path, description = "The key id of the device that asked, 64 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The hub has no request of this device for the account."),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = REFUSED, body = Problem, content_type = "application/problem+json"),
        (
            status = 403,
            description = "`device_too_new`: the caller's device is new, and another one asked.",
            body = Problem, content_type = "application/problem+json",
        ),
        (status = 410, description = DELETED, body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(crate) async fn drop_request(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    Path(device): Path<String>,
    signed: SignedRequest,
) -> Result<StatusCode, Response> {
    let drops = async || {
        let device = text::parse_key_id(&device)
            .ok_or_else(|| malformed("A device is named by 64 lowercase hex digits."))?;
        opener_requests::delete(state.pool(), &signed.caller(), &device, &shared.env).await
    };
    drops().await.map_err(refused)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Find the account of an opener.
///
/// For a device that signs in with a passkey or a key file (section 21.5 of the
/// identity protocol). It gets the copy of the root key that only this opener
/// opens, and the whole list, which is not sealed: whoever knows the hash reads
/// the names, days and credential ids of all openers of the account. The hash
/// is in the body, so that no log of addresses holds it.
///
/// Not signed: the device has no key yet. An opener that no account has and one
/// that somebody removed get the same answer.
#[utoipa::path(
    post, path = "/opener-lookups", tag = "identity",
    request_body = OpenerName,
    responses(
        (status = 200, description = "The account and its sealed root key.", body = FoundOpener),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (
            status = 404,
            description = "`opener_not_found`: no account has this opener.",
            body = Problem, content_type = "application/problem+json",
        ),
    ),
)]
pub(crate) async fn find_opener(
    State(state): State<AppState>,
    body: Bytes,
) -> Result<Json<FoundOpener>, Problem> {
    let request: OpenerName = json(&body)?;
    let opener = opener_id(&request.opener)?;
    let (account, share, list) = openers::find(state.pool(), &opener).await?;
    Ok(Json(FoundOpener {
        account: text::hex(&account),
        share: text::base64(&share),
        openers: text::base64(&list),
    }))
}
