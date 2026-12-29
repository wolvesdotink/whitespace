//! The HTTP routes of the identity module, mounted under `/identity`.

use axum::Json;
use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::{Extension, response::IntoResponse};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use utoipa_axum::router::OpenApiRouter;
use utoipa_axum::routes;
use ws_core::{
    AppState, LimitClass, Problem, SignableRequest, SignedRequest, limited, open_to_closed,
    open_to_paused, signature_rejection,
};
use ws_crypto::{ContentHash, VerifyingKey};
use ws_protocol::directory::RootKeyStep;
use ws_protocol::identity::{
    ROOT_KEY_ALGORITHM, SignedAccountDeletion, SignedDeviceCertificate, SignedDeviceRevocation,
    SignedRootKeyChange, SignedSignOut, VerifiedDeviceCertificate, VerifiedRequest,
};
use ws_protocol::{AccountId, KeyId, StructureType};

use crate::approval;
use crate::backup_key;
use crate::email;
use crate::env::Env;
use crate::error::{Code, Failure, Place};
use crate::invitations::{self, SignUp};
use crate::openers::{self, NewOpeners, opener_id};
use crate::readers;
use crate::sharing;
use crate::store::{self, Creation, Device, NewDevice, NewRevocationRecord, RevocationKind};
use crate::store::{emails, organisations};
use crate::terms::{self, TermsAcceptance};
use crate::text;
use crate::verifier::{IdentityVerifier, parse_signature};
use crate::{recovery, recovery_finish};

/// What every handler needs besides the app state.
#[derive(Clone)]
pub(crate) struct Shared {
    pub(crate) env: Env,
}

/// The routes, with the clock the handlers read.
pub(crate) fn router(env: Env) -> OpenApiRouter<AppState> {
    OpenApiRouter::default()
        // Rate limit classes, see the README.
        .routes(limited(LimitClass::LegalRead, routes!(sign_up)))
        .routes(limited(LimitClass::AccountCreation, routes!(reserve)))
        .routes(limited(LimitClass::KeyDirectory, routes!(find_account)))
        .routes(limited(
            LimitClass::AccountCreation,
            routes!(create_account),
        ))
        .routes(open_to_closed(open_to_paused(limited(
            LimitClass::OwnKeys,
            routes!(account_keys),
        ))))
        .routes(open_to_closed(open_to_paused(limited(
            LimitClass::OwnKeys,
            routes!(change_root_key),
        ))))
        .routes(limited(LimitClass::DeviceKeys, routes!(add_certificate)))
        .routes(open_to_closed(limited(
            LimitClass::OwnKeys,
            routes!(revoke),
        )))
        .routes(limited(LimitClass::DeviceKeys, routes!(sign_out)))
        .routes(open_to_closed(limited(
            LimitClass::OwnKeys,
            routes!(delete_account),
        )))
        .routes(limited(
            LimitClass::AccountDeletion,
            routes!(deletion_status),
        ))
        .routes(open_to_closed(limited(
            LimitClass::AccountExport,
            routes!(crate::export_route::export),
        )))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(readers::get_readers),
        ))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(readers::reading_pass),
        ))
        .routes(limited(LimitClass::Block, routes!(readers::put_readers)))
        .routes(limited(
            LimitClass::OwnKeys,
            routes!(sharing::put_receiving_key),
        ))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(sharing::receiving_keys),
        ))
        .routes(limited(
            LimitClass::OwnKeys,
            routes!(sharing::put_key_share),
        ))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(sharing::key_shares),
        ))
        .routes(limited(
            LimitClass::OwnKeys,
            routes!(sharing::drop_key_share),
        ))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(sharing::voice_key),
        ))
        .routes(limited(
            LimitClass::AccountRead,
            routes!(sharing::root_key_changes),
        ))
        .routes(limited(
            LimitClass::OwnKeys,
            routes!(backup_key::get_backup_key, backup_key::put_backup_key),
        ))
        // Whoever may replace the root key may see what to take along.
        .routes(open_to_closed(open_to_paused(limited(
            LimitClass::OwnKeys,
            routes!(openers::get_openers),
        ))))
        .routes(limited(LimitClass::OwnKeys, routes!(openers::put_openers)))
        .routes(limited(LimitClass::OwnKeys, routes!(openers::opened)))
        .routes(limited(LimitClass::OwnKeys, routes!(openers::ask)))
        .routes(limited(LimitClass::OwnKeys, routes!(openers::drop_request)))
        .routes(limited(
            LimitClass::OwnKeys,
            routes!(backup_key::drop_earlier_backups),
        ))
        .routes(limited(
            LimitClass::KeyDirectory,
            routes!(openers::find_opener),
        ))
        .routes(limited(
            LimitClass::ApprovalRead,
            routes!(approval::read_approval_box),
        ))
        .routes(limited(
            LimitClass::ApprovalBox,
            routes!(approval::empty_approval_box),
        ))
        .routes(limited(
            LimitClass::ApprovalBox,
            routes!(approval::put_approval_message),
        ))
        // A closed account still has what it stored, and may change where the
        // hub writes to. A new root key signs for the address, so no other
        // device may use up what its owner needs to read it.
        .routes(open_to_closed(limited(
            LimitClass::OwnKeys,
            routes!(email::get_email),
        )))
        .routes(open_to_closed(limited(
            LimitClass::OwnKeys,
            routes!(email::ask_code),
        )))
        .routes(open_to_closed(limited(
            LimitClass::OwnKeys,
            routes!(email::put_email),
        )))
        .routes(limited(
            LimitClass::AccountCreation,
            routes!(email::ask_way_back),
        ))
        .routes(limited(
            LimitClass::AccountCreation,
            routes!(recovery::recovery_accounts),
        ))
        .routes(limited(
            LimitClass::AccountCreation,
            routes!(recovery::start_recovery),
        ))
        .routes(open_to_closed(limited(
            LimitClass::OwnKeys,
            routes!(recovery::get_recovery, recovery::stop_recovery),
        )))
        .routes(limited(
            LimitClass::AccountCreation,
            routes!(recovery_finish::ask_recovery_code),
        ))
        // The device that got no answer is one of the account by then.
        .routes(open_to_closed(limited(
            LimitClass::AccountCreation,
            routes!(recovery_finish::finish_recovery),
        )))
        .routes(limited(
            LimitClass::AccountCreation,
            routes!(recovery::read_link),
        ))
        .routes(limited(
            LimitClass::AccountCreation,
            routes!(recovery::stop_by_link),
        ))
        .layer(Extension(Shared { env }))
}

// Request and response bodies.

/// Who can create an account at this hub now.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct SignUpView {
    /// Who can create an account.
    pub sign_up: SignUp,
    /// Whether this hub keeps email addresses of accounts.
    pub email_addresses: bool,
}

/// The root key that a new account will have.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReservationRequest {
    /// The root key's encoded ML-DSA-87 verifying key, tag byte `0x41`
    /// included, in base64url without padding.
    pub root_key: String,
    /// The invitation code, as the person typed it. Required while
    /// `GET /identity/sign-up` says `invited`, and ignored otherwise.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub invitation: Option<String>,
}

/// An account id the hub handed out for a root key.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct Reservation {
    /// The account id, 32 lowercase hex digits. The root key signs the
    /// first device certificate over it.
    #[schema(example = "8f14e45fceea167a5a36dedd4bea2543")]
    pub account: String,
    /// The last hub clock reading, in seconds since the Unix epoch, at
    /// which the account can still be created.
    pub expires_at: u64,
}

/// The root key to find the account of.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AccountLookup {
    /// The root key's encoded ML-DSA-87 verifying key, tag byte `0x41`
    /// included, in base64url without padding.
    pub root_key: String,
}

/// The account of a root key.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct FoundAccount {
    /// The account id, 32 lowercase hex digits. The hub's word alone: a
    /// device checks it with the account's root key statement, from
    /// `GET /directory/accounts/{account}/root-key`.
    pub account: String,
}

/// A reserved account id and the first device certificate for it.
///
/// The request is signed by the device key the certificate certifies, with
/// this account id in the signature.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct NewAccount {
    /// The reserved account id, 32 lowercase hex digits.
    pub account: String,
    /// The device certificate envelope, signed by the root key given in
    /// the reservation, in base64url without padding.
    pub certificate: String,
    /// What the person agreed to. Required by a hub that publishes terms,
    /// and left out for one that publishes none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub terms: Option<TermsAcceptance>,
}

/// A device certificate for an existing account.
///
/// The request is signed by the device key the certificate certifies, with
/// this account id in the signature.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct NewCertificate {
    /// The device certificate envelope, signed by the account's root key,
    /// in base64url without padding.
    pub certificate: String,
}

/// A device revocation.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct NewRevocation {
    /// The device revocation envelope, signed by the account's root key,
    /// in base64url without padding.
    pub revocation: String,
}

/// A sign-out.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct NewSignOut {
    /// The sign-out envelope, signed by the device key it revokes, in
    /// base64url without padding.
    pub sign_out: String,
}

/// A root key change.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct NewRootKeyChange {
    /// The root key change envelope, structure type 20, signed by the
    /// account's root key and accepted by the new one, in base64url without
    /// padding.
    pub change: String,
    /// The first list of openers that the new root key signs, with a copy of
    /// that key for each opener in it. Required if the account has a list,
    /// also if none of its openers stays.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub openers: Option<NewOpeners>,
    /// The hash of the public key of an opener in that list, 64 lowercase hex
    /// digits, which opened its copy of the new root key on the device before
    /// this request. The hub notes the day, as for one that a device names
    /// later.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub opened: Option<String>,
    /// The first backup key statement that the new root key signs, a signed
    /// envelope in base64url without padding. Without it the account's devices
    /// make no backup until one of them brings it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_key: Option<String>,
    /// The backup keys of the earlier root keys, sealed for the new one, in
    /// base64url without padding (section 21.8 of the identity protocol). An
    /// account whose hub keeps some has to bring them with each change.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub earlier_backups: Option<String>,
    /// The first consent that the new root key signs, for the email address the
    /// account has and the choice it made, an envelope of structure type 28 in
    /// base64url without padding. Required if the account has an address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email_consent: Option<String>,
    /// The salt of the hash in that consent, 32 bytes in base64url without
    /// padding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email_salt: Option<String>,
}

/// The answer to a root key change.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RootKeyChangeReceipt {
    /// C: when the hub recorded this change, by the hub clock, in seconds
    /// since the Unix epoch.
    pub recorded_at: u64,
}

/// An account deletion.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct NewAccountDeletion {
    /// The account deletion envelope, structure type 21, signed by the
    /// account's root key and naming this hub, in base64url without
    /// padding.
    pub deletion: String,
}

/// Where the deletion of an account stands.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DeletionView {
    /// The account id, 32 lowercase hex digits.
    pub account: String,
    /// When the hub recorded the deletion, by the hub clock, in seconds
    /// since the Unix epoch. From then on the hub refuses new requests by
    /// the account and withholds its data from new origin reads.
    pub deleted_at: u64,
    /// Whether the erasure finished: every module's handler of the
    /// account's deletion event has run to its end, and the outbox has
    /// removed every event that names the account, with its deliveries.
    /// Each handler removes its module's data about the account, except
    /// what the hub keeps on purpose: the account id, the time of the
    /// deletion, the ids of its device keys and of its upload grants
    /// without the account, and a handle held for nobody. The hub's
    /// storage provider also keeps the account id on its list of ended
    /// accounts, so that it refuses a lease the hub signed before the
    /// deletion and that arrives after it. Its sweep removes the entry
    /// 4200 seconds after the reading of the first sweep that finds it,
    /// 70 to 80 minutes with the default sweep interval, or longer while
    /// the provider does not run its sweep. A handler that stopped after
    /// its last retry keeps this false until an operator restarts it.
    /// Until then the hub refuses the account's requests and withholds its
    /// data from new reads, but some of the data may still be stored, and
    /// the hub's storage provider serves the account's objects to anyone
    /// who knows their content ids until the media module's handler has
    /// run. A storage provider the hub does not run is not covered: it
    /// keeps the account's objects until their leases end.
    pub complete: bool,
}

/// The answer to an account creation: which account was created, with
/// which root key and which first device key.
///
/// It names only what the request itself carried. `GET
/// /identity/accounts/{account}/keys`, which is signed, lists the account's
/// device keys.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AccountCreated {
    /// The account id, 32 lowercase hex digits.
    pub account: String,
    /// The key id of the account's root key, 64 lowercase hex digits.
    pub root_key_id: String,
    /// The key id of the device key the creation certificate certifies, 64
    /// lowercase hex digits.
    pub device_key_id: String,
    /// When the hub recorded the account, by the hub clock, in seconds
    /// since the Unix epoch.
    pub recorded_at: u64,
}

/// The answer to a revocation or a sign-out: which key is revoked, by which
/// kind of statement, and since when.
///
/// If the key was revoked before, these are the kind and R of the first
/// revocation the hub recorded, which stands.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RevocationReceipt {
    /// The key id of the revoked device key, 64 lowercase hex digits.
    pub key_id: String,
    /// Which statement revoked it.
    pub kind: RevocationKindView,
    /// R: when the hub recorded the revocation, by the hub clock, in
    /// seconds since the Unix epoch.
    pub recorded_at: u64,
}

/// A revocation that waits, because the device that asked for it is new.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct WaitingRevocation {
    /// The key id of the paused device key, 64 lowercase hex digits.
    pub key_id: String,
    /// When the revocation is due, by the hub clock, in seconds since the Unix
    /// epoch. From then on the key counts as revoked.
    pub due_at: u64,
}

/// Which statement revoked a device key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum RevocationKindView {
    /// A device revocation, structure type 17, signed by the root key.
    DeviceRevocation,
    /// A sign-out, structure type 18, signed by the device key itself.
    SignOut,
    /// A root key change, structure type 20, that did not keep the key.
    RootKeyChange,
}

/// A device key that the hub recorded for an account.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct DeviceView {
    /// The key id of the device key, 64 lowercase hex digits.
    pub key_id: String,
    /// The device certificate envelope exactly as the hub received it, in
    /// base64url without padding. It holds the device key itself.
    pub certificate: String,
    /// When the hub recorded the certificate, by the hub clock, in seconds
    /// since the Unix epoch.
    pub recorded_at: u64,
}

/// A device key in the list of an account's keys. All times are by the hub
/// clock, in seconds since the Unix epoch.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ListedDevice {
    /// The key id of the device key, 64 lowercase hex digits.
    pub key_id: String,
    /// When the hub recorded its certificate.
    pub recorded_at: u64,
    /// Until when the key is new, 14 days after the hub recorded it, or null
    /// if it is not new any more or created the account.
    pub new_until: Option<u64>,
    /// R, when the hub recorded its revocation or sign-out, or null if it
    /// still acts.
    pub revoked_at: Option<u64>,
    /// While a revocation of the key waits, when it is due. Until then the key
    /// is paused, and from then on it no longer acts, also while `revoked_at`
    /// is still null.
    pub revocation_due_at: Option<u64>,
}

/// One page of the device keys of an account that no root key change ended.
///
/// The hub does not sign it. Whoever needs a certificate or a revocation
/// reads the key standing answer of that one key from the directory.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct AccountKeysView {
    /// At most 1024 device keys, in the order the hub recorded them, then of
    /// key id.
    pub devices: Vec<ListedDevice>,
    /// The `cursor` of the next page, the last key id of this one, or null on
    /// the last page.
    pub next_cursor: Option<String>,
    /// The versions of the terms the hub serves now, one for each language,
    /// if the account accepted none of them, and else empty.
    pub changed_terms: Vec<String>,
    /// Another one with each consent for the email address of the account, in
    /// base64url without padding. A device that knows it needs no `GET
    /// /identity/email` to see that nothing changed. Null without a consent of
    /// the current root key, on a hub that keeps no addresses, and for a paused
    /// device.
    pub email_mark: Option<String>,
}

fn receipt(device: &Device) -> Result<RevocationReceipt, Failure> {
    let revocation = device
        .revocation
        .as_ref()
        .ok_or(Failure::Internal("a revoked device has no revocation"))?;
    Ok(RevocationReceipt {
        key_id: text::hex(device.key_id.as_bytes()),
        kind: match revocation.kind {
            RevocationKind::DeviceRevocation => RevocationKindView::DeviceRevocation,
            RevocationKind::SignOut => RevocationKindView::SignOut,
            RevocationKind::RootKeyChange => RevocationKindView::RootKeyChange,
        },
        recorded_at: revocation.recorded_at,
    })
}

fn device_view(device: &Device) -> DeviceView {
    DeviceView {
        key_id: text::hex(device.key_id.as_bytes()),
        certificate: text::base64(&device.certificate),
        recorded_at: device.recorded_at,
    }
}

// Parsing input.

pub(crate) fn malformed(detail: impl Into<String>) -> Failure {
    Failure::refuse(Code::Malformed, Place::Content, detail)
}

/// Parses a JSON body. The `Content-Type` header is not consulted: every
/// route reads its body as JSON and nothing else.
pub(crate) fn json<T: DeserializeOwned>(body: &[u8]) -> Result<T, Failure> {
    serde_json::from_slice(body)
        .map_err(|_| malformed("The body is not JSON of the shape this endpoint accepts."))
}

pub(crate) fn account_id(text: &str) -> Result<AccountId, Failure> {
    text::parse_account(text).ok_or_else(|| malformed("An account id is 32 lowercase hex digits."))
}

/// The account a route names, for a request that one of its own device keys
/// signed. `wrong_account` for every other id, whether or not an account has
/// it.
pub(crate) fn own_account(text: &str, signed: &SignedRequest) -> Result<AccountId, Failure> {
    let account = account_id(text)?;
    if signed.caller().account() != account {
        return Err(Failure::refuse(
            Code::WrongAccount,
            Place::Content,
            "Only a device of the account can ask for this.",
        ));
    }
    Ok(account)
}

pub(crate) fn envelope(text: &str, what: &str) -> Result<Vec<u8>, Failure> {
    text::parse_base64(text)
        .ok_or_else(|| malformed(format!("The {what} is not base64url without padding.")))
}

/// The bytes of an encoded root key.
fn root_key_bytes(text: &str) -> Result<Vec<u8>, Failure> {
    let bytes = text::parse_base64(text)
        .ok_or_else(|| malformed("The root key is not base64url without padding."))?;
    check_root_key(&bytes)?;
    Ok(bytes)
}

/// Refuses bytes that are not an encoded root key.
pub(crate) fn check_root_key(bytes: &[u8]) -> Result<(), Failure> {
    let root_key = VerifyingKey::from_bytes(bytes)
        .map_err(|_| malformed("The root key is not an encoded verifying key."))?;
    if root_key.algorithm() != ROOT_KEY_ALGORITHM {
        return Err(Failure::refuse(
            Code::UnsupportedAlgorithm,
            Place::Content,
            "A root key is ML-DSA-87.",
        ));
    }
    Ok(())
}

/// [`store::missing_account`], on a connection of its own.
pub(crate) async fn missing_account(state: &AppState, account: &AccountId) -> Failure {
    let mut conn = match state.pool().acquire().await {
        Ok(conn) => conn,
        Err(err) => return Failure::Database(err),
    };
    match store::missing_account(&mut conn, account).await {
        Ok(refusal) | Err(refusal) => refusal,
    }
}

/// Whether the erasure of `account` is still running.
async fn erasure_pending(state: &AppState, account: &AccountId) -> Result<bool, Failure> {
    let mut conn = state.pool().acquire().await?;
    ws_core::erasure_pending(&mut conn, account)
        .await
        .map_err(|err| match err {
            ws_core::Error::Database(e) => Failure::Database(e),
            _ => Failure::Internal("the outbox failed"),
        })
}

fn stored_key(bytes: &[u8]) -> Result<VerifyingKey, Failure> {
    VerifyingKey::from_bytes(bytes).map_err(|_| Failure::Internal("a stored key does not parse"))
}

/// The current root key of `account`, or `account_deleted` or
/// `unknown_account`.
pub(crate) async fn root_key_of(
    state: &AppState,
    account: &AccountId,
) -> Result<VerifyingKey, Failure> {
    match store::root_key(state.pool(), account).await? {
        Some(bytes) => stored_key(&bytes),
        None => Err(missing_account(state, account).await),
    }
}

/// The response to a refused request: the problem, with a
/// `WWW-Authenticate` header if the request signature was refused.
pub(crate) fn refused(failure: Failure) -> Response {
    match failure {
        // The problem alone would lose `Retry-After`.
        Failure::RateLimited(limited) => limited.into_response(),
        failure => signature_rejection(failure.into()),
    }
}

/// Parses a device certificate and verifies it for `account` with
/// `root_key` (section 8).
pub(crate) fn verify_certificate(
    certificate: &[u8],
    root_key: &VerifyingKey,
    account: &AccountId,
    env: &Env,
) -> Result<VerifiedDeviceCertificate, Failure> {
    SignedDeviceCertificate::from_bytes(certificate)
        .and_then(|signed| signed.verify(root_key, account, env.now()))
        .map_err(|err| Failure::protocol(err, Place::Content, "certificate"))
}

/// Steps 1 to 7 of section 10.6 for an enrolment request (section 10.8):
/// the signer's key is the device key that `certificate` certifies, not a
/// key the hub has recorded, and the request must act for `account`.
fn verify_enrolment(
    verifier: &IdentityVerifier,
    signable: &SignableRequest,
    signature: &ws_protocol::identity::RequestSignature,
    certificate: &VerifiedDeviceCertificate,
    account: &AccountId,
) -> Result<VerifiedRequest, Failure> {
    verifier.verify_with_key(
        signature,
        certificate.contents().device_key(),
        account,
        &signable.unverified(),
    )
}

/// 201 if this request recorded something, 200 if it was recorded before.
pub(crate) fn created_or_ok(created: bool) -> StatusCode {
    if created {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    }
}

// Handlers.

/// Read who can create an account, and whether the hub keeps email addresses.
///
/// The same for every caller, without a signature. Signing in to an account
/// that exists works whatever this says.
#[utoipa::path(
    get,
    path = "/sign-up",
    tag = "identity",
    responses((status = 200, description = "Who can create an account now.", body = SignUpView)),
)]
async fn sign_up(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
) -> Json<SignUpView> {
    Json(SignUpView {
        sign_up: SignUp::of(&state),
        email_addresses: shared.env.email_key().is_some(),
    })
}

/// Reserve an account id for a root key.
///
/// The first of two steps to create an account. The hub draws a random
/// account id, which it never hands out again, and keeps it for this root
/// key for 600 seconds. The app then signs the first device certificate
/// over that id with the root key and sends it to `POST /identity/accounts`.
///
/// Not signed: there is no device key yet. A reservation binds nothing to
/// anyone: only the holder of this root key can complete it, and the id is
/// random, so no one can pick or squat a particular id.
///
/// This is where the hub decides whether it is open to one more account. An
/// invitation keeps its use until the account is created, so of two people
/// who reserve with the last one, the first to create an account gets it.
///
/// It asks for no email address. An account can confirm one later, see
/// `POST /identity/email/codes`.
#[utoipa::path(
    post,
    path = "/reservations",
    tag = "identity",
    request_body = ReservationRequest,
    responses(
        (status = 201, description = "The account id is reserved.", body = Reservation),
        (
            status = 400,
            description = "`malformed`: the body or key does not parse. \
                           `unsupported_algorithm`: the key is not ML-DSA-87.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 403,
            description = "`sign_up_closed`: the hub creates no accounts now. \
                           `invitation_unknown`: a new account needs an invitation, and the \
                           request has no code or one the hub does not know. \
                           `invitation_over`: the invitation is used up or has ended.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn reserve(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    body: Bytes,
) -> Result<impl IntoResponse, Problem> {
    let request: ReservationRequest = json(&body)?;
    let bytes = root_key_bytes(&request.root_key)?;
    let typed = request.invitation.as_deref();
    let invitation = invitations::admit(&state, typed, &shared.env).await?;
    let (account, expires_at) =
        store::reserve(state.pool(), &bytes, invitation, &shared.env).await?;
    Ok((
        StatusCode::CREATED,
        Json(Reservation {
            account: text::hex(account.as_bytes()),
            expires_at: expires_at.as_secs(),
        }),
    ))
}

/// Find the account of a root key.
///
/// For a device that signs in with the recovery phrase, which gives the
/// root key and nothing else (section 6.3 of the identity protocol). A
/// root key has at most one account. One that a root key change replaced
/// still finds its account, and the changes that the key directory serves
/// for it say so.
///
/// Not signed: the device has no key yet, and a root key is public. A root
/// key that no account has and that of a deleted account get the same
/// answer.
#[utoipa::path(
    post,
    path = "/account-lookups",
    tag = "identity",
    request_body = AccountLookup,
    responses(
        (status = 200, description = "The account whose root key it is, or was.", body = FoundAccount),
        (
            status = 400,
            description = "`malformed`: the body or key does not parse. \
                           `unsupported_algorithm`: the key is not ML-DSA-87.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`unknown_account`: no account of a person has this root key.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn find_account(
    State(state): State<AppState>,
    body: Bytes,
) -> Result<Json<FoundAccount>, Problem> {
    let request: AccountLookup = json(&body)?;
    let root_key = root_key_bytes(&request.root_key)?;
    let (account, _) = store::account_of_root_key(state.pool(), &root_key)
        .await?
        .filter(|(_, person)| *person)
        .ok_or_else(|| {
            Failure::refuse(
                Code::UnknownAccount,
                Place::Content,
                "No account has this root key.",
            )
        })?;
    Ok(Json(FoundAccount {
        account: text::hex(account.as_bytes()),
    }))
}

/// Create an account with its first device certificate.
///
/// The second step after `POST /identity/reservations`. The hub verifies
/// the certificate with the reserved root key, as section 8 of the identity
/// protocol says, and refuses it if the device key is certified for another
/// account or revoked. Then it records the account, its root key and the
/// certificate in one transaction, and closes the reservation.
///
/// A hub that publishes terms creates an account only for a person who
/// accepted a text of them that it serves now, and records that text, the
/// age and this signed request with the account. Its refusal is final: it
/// closes the reservation, so no copy of the request creates the account.
/// The same holds for an invitation that others used up since the
/// reservation. The account spends one use of it, and a retry spends none.
///
/// Signed by the device key that the certificate certifies, with the
/// reserved account id in the signature, as section 10.8 of the identity
/// protocol says. The certificate proves that the caller holds the root
/// key, and the request signature that it holds the device key. So no one
/// can certify a device key they saw in flight for their own account.
///
/// A retry signs again with a new nonce and sends the same certificate. If
/// the account was created with exactly that certificate, the hub accepts
/// the request like any other request of the device key and answers 200,
/// also when the terms changed since. Both answers acknowledge the creation
/// and name nothing the request did not carry. The account's keys come from
/// the key directory.
#[utoipa::path(
    post,
    path = "/accounts",
    tag = "identity",
    request_body = NewAccount,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The account was created.", body = AccountCreated),
        (
            status = 200,
            description = "The account was created before with this certificate. This request \
                           was accepted as a retry.",
            body = AccountCreated,
        ),
        (
            status = 400,
            description = "The body, the certificate or the signature header does not parse: \
                           `malformed`, `over_limit`, `unknown_version`, \
                           `unknown_critical_extension`, `unsupported_algorithm`, \
                           `wrong_structure_type`.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request signature was refused: `missing_signature`, \
                           `wrong_signer` (not signed by the certified device key), \
                           `wrong_account`, `bad_signature`, `not_yet_valid`, `expired` or \
                           `replayed`.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 403,
            description = "The certificate is not signed by the reserved root key (`wrong_signer`, \
                           `bad_signature`) or names another account (`wrong_account`). \
                           `invitation_over`: the invitation was used up since the reservation, \
                           which is closed.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`unknown_account`: no open reservation and no account has this id.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 409,
            description = "`key_in_use`: the device key is certified for another account. \
                           `revoked`: the device key was revoked. `account_exists`: the account \
                           was created with another certificate, or the root key has another \
                           account or had one. `terms_not_current`: the request accepts no text of the \
                           terms that the hub serves now, and the reservation is closed.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 422,
            description = "`not_yet_valid`: the certificate is dated more than 300 seconds ahead.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn create_account(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    signable: SignableRequest,
) -> Result<(StatusCode, Json<AccountCreated>), Response> {
    create(&state, &shared, &signable).await.map_err(refused)
}

async fn create(
    state: &AppState,
    shared: &Shared,
    signable: &SignableRequest,
) -> Result<(StatusCode, Json<AccountCreated>), Failure> {
    let verifier = IdentityVerifier::of(state)?;
    let signature = parse_signature(&signable.unverified())?;
    terms::check_keepable(signable)?;
    let request: NewAccount = json(signable.body())?;
    let account = account_id(&request.account)?;
    let certificate = envelope(&request.certificate, "certificate")?;
    SignedDeviceCertificate::from_bytes(&certificate)
        .map_err(|err| Failure::protocol(err, Place::Content, "certificate"))?;

    // An open reservation, or, for a retry, the account it became.
    let reserved = store::reservation_root_key(state.pool(), &account).await?;
    let root_bytes = match &reserved {
        Some(root) => root.clone(),
        None => store::root_key(state.pool(), &account)
            .await?
            .ok_or_else(no_reservation)?,
    };
    let verified = verify_certificate(
        &certificate,
        &stored_key(&root_bytes)?,
        &account,
        &shared.env,
    )?;
    let enrolment = verify_enrolment(verifier, signable, &signature, &verified, &account)?;
    let device = NewDevice {
        key_id: verified.contents().device_key_id(),
        device_key: verified.contents().device_key().as_bytes(),
        certificate: &certificate,
        issued_at: verified.contents().issued_at(),
    };

    if reserved.is_some() {
        let creation = store::create_account(
            state.pool(),
            &account,
            &root_bytes,
            &device,
            terms::check(state, request.terms.as_ref(), signable),
            &enrolment,
            verifier.env(),
        )
        .await?;
        if let Creation::Created = creation {
            return acknowledge(state, &account, StatusCode::CREATED).await;
        }
    }

    // No open reservation. A retry of a creation that succeeded carries the
    // certificate that created the account, and nothing else will do.
    match store::account_creation(state.pool(), &account).await? {
        None => Err(no_reservation()),
        Some(creation) if creation.certificate != certificate => Err(Failure::refuse(
            Code::AccountExists,
            Place::Content,
            "The account was already created with another certificate.",
        )),
        Some(_) => {
            store::add_device(
                state.pool(),
                &account,
                &root_bytes,
                &device,
                &enrolment,
                verifier.env(),
            )
            .await?;
            acknowledge(state, &account, StatusCode::OK).await
        }
    }
}

fn no_reservation() -> Failure {
    Failure::refuse(
        Code::UnknownAccount,
        Place::Content,
        "No open reservation and no account has this id. Reservations expire after 600 seconds.",
    )
}

async fn acknowledge(
    state: &AppState,
    account: &AccountId,
    status: StatusCode,
) -> Result<(StatusCode, Json<AccountCreated>), Failure> {
    let creation = store::account_creation(state.pool(), account)
        .await?
        .ok_or(Failure::Internal("a created account is missing"))?;
    let root_key = stored_key(&creation.root_key)?;
    Ok((
        status,
        Json(AccountCreated {
            account: text::hex(account.as_bytes()),
            root_key_id: text::hex(KeyId::of(&root_key).as_bytes()),
            device_key_id: text::hex(creation.key_id.as_bytes()),
            recorded_at: creation.recorded_at,
        }),
    ))
}

/// List the device keys of an account.
///
/// Every device key that no root key change ended, revoked ones too, with the
/// times of section 9.7 of the identity protocol. The app shows them, and a
/// device that replaces the recovery phrase reads them all from the first
/// page. A key that is recorded in the second in which a page ends can be
/// missing from that read, and shows in the next.
///
/// Only for the account's own devices.
#[utoipa::path(
    get,
    path = "/accounts/{account}/keys",
    tag = "identity",
    params(
        ("account" = String, Path, description = "The account id, 32 lowercase hex digits."),
        ("cursor" = Option<String>, Query, description = "The `next_cursor` of the page before. Without it, the first page."),
    ),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "One page of the account's device keys.", body = AccountKeysView),
        (
            status = 400,
            description = "`malformed`: the account id or the signature header does not parse, or \
                           the cursor is no device key of the account. \
                           Also `over_limit`, `unknown_version` and `unsupported_algorithm` for \
                           the signature header.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request signature was refused: `missing_signature`, \
                           `wrong_signer`, `wrong_account`, `bad_signature`, `not_yet_valid`, \
                           `expired` or `replayed`.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 403,
            description = "`wrong_account`: the request is signed for another account.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn account_keys(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    Path(account): Path<String>,
    signed: SignedRequest,
) -> Result<Json<AccountKeysView>, Problem> {
    let account = own_account(&account, &signed)?;
    let no_cursor = || malformed("The cursor is not the id of a device key of this account.");
    let cursors: Vec<&[u8]> = signed.query_values(b"cursor").collect();
    let after = match cursors.as_slice() {
        [] => None,
        [one] => Some(
            std::str::from_utf8(one)
                .ok()
                .and_then(text::parse_key_id)
                .ok_or_else(no_cursor)?,
        ),
        _ => return Err(no_cursor().into()),
    };
    let (keys, more) = store::listed_keys(state.pool(), &account, after.as_ref(), &shared.env)
        .await?
        .ok_or_else(no_cursor)?;
    let devices: Vec<ListedDevice> = keys
        .iter()
        .map(|key| ListedDevice {
            key_id: text::hex(key.key_id.as_bytes()),
            recorded_at: key.recorded_at,
            new_until: key.new_until,
            revoked_at: key.revoked_at,
            revocation_due_at: key.due_at,
        })
        .collect();
    let last = devices.last().filter(|_| more);
    Ok(Json(AccountKeysView {
        next_cursor: last.map(|last| last.key_id.clone()),
        devices,
        changed_terms: terms::changed(&state, &account).await?,
        email_mark: emails::mark(state.pool(), &signed.caller(), &shared.env)
            .await?
            .map(|mark| text::base64(&mark)),
    }))
}

/// Add a device key to an account.
///
/// The hub verifies the certificate with the account's root key, as
/// section 8 of the identity protocol says, and refuses it if the device
/// key is certified for another account or revoked.
///
/// Signed by the device key that the certificate certifies, with this
/// account in the signature, as section 10.8 of the identity protocol
/// says: the new device signs its own enrolment. The root key never signs
/// requests. If the key already acts for this account, the request is a
/// retry: the hub accepts it like any other request of the key, keeps the
/// certificate it has, and answers 200 with it.
///
/// For the account of an organisation the device key is a voice key, which an
/// owner approved before (section 20.2). The first one creates the account.
#[utoipa::path(
    post,
    path = "/accounts/{account}/certificates",
    tag = "identity",
    params(("account" = String, Path, description = "The account id, 32 lowercase hex digits.")),
    request_body = NewCertificate,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The device key was recorded.", body = DeviceView),
        (
            status = 200,
            description = "The device key already acts for this account. This request was \
                           accepted as a retry.",
            body = DeviceView,
        ),
        (
            status = 400,
            description = "The account id, the body, the certificate or the signature header \
                           does not parse: `malformed`, `over_limit`, `unknown_version`, \
                           `unknown_critical_extension`, `unsupported_algorithm`, \
                           `wrong_structure_type`.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request signature was refused: `missing_signature`, \
                           `wrong_signer` (not signed by the certified device key), \
                           `wrong_account`, `bad_signature`, `not_yet_valid`, `expired` or \
                           `replayed`.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 403,
            description = "The certificate is not signed by the account's root key \
                           (`wrong_signer`, `bad_signature`) or names another account \
                           (`wrong_account`). `not_approved`: no owner of the organisation \
                           approved the voice key, or the approval ended.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`unknown_account`: no account has this id.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted the account.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 409,
            description = "`key_in_use`: the device key is certified for another account. \
                           `revoked`: the device key was revoked. `account_exists`: the root \
                           key of an organisation's first voice key has another account.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 422,
            description = "`not_yet_valid`: the certificate is dated more than 300 seconds ahead.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn add_certificate(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    Path(account): Path<String>,
    signable: SignableRequest,
) -> Result<(StatusCode, Json<DeviceView>), Response> {
    enrol(&state, &shared, &account, &signable)
        .await
        .map_err(refused)
}

async fn enrol(
    state: &AppState,
    shared: &Shared,
    account: &str,
    signable: &SignableRequest,
) -> Result<(StatusCode, Json<DeviceView>), Failure> {
    let verifier = IdentityVerifier::of(state)?;
    let account = account_id(account)?;
    let signature = parse_signature(&signable.unverified())?;
    let (root_key, organisation) = match organisations::enrolling(state.pool(), &account).await? {
        Some((bytes, organisation)) => (stored_key(&bytes)?, organisation),
        None => return Err(missing_account(state, &account).await),
    };
    let request: NewCertificate = json(signable.body())?;
    let certificate = envelope(&request.certificate, "certificate")?;
    let verified = verify_certificate(&certificate, &root_key, &account, &shared.env)?;
    let enrolment = verify_enrolment(verifier, signable, &signature, &verified, &account)?;
    let key_id = verified.contents().device_key_id();
    // The request proved it acts for the account, so it may spend the
    // account's rate limit budget, but only for a device the account does
    // not have yet. Enrolment has no replay check before `add_device`, so
    // a captured enrolment replayed within its signature's time window
    // would otherwise spend the budget again each time. A replay of a
    // recorded device costs nothing and gets `replayed` from `add_device`.
    if !organisations::is_recorded(state.pool(), &account, &key_id).await? {
        signable
            .admit_account(account, key_id)
            .map_err(Failure::RateLimited)?;
    }
    let device = NewDevice {
        key_id,
        device_key: verified.contents().device_key().as_bytes(),
        certificate: &certificate,
        issued_at: verified.contents().issued_at(),
    };
    let (pool, root_key, env) = (state.pool(), root_key.as_bytes(), verifier.env());
    let (recorded, created) = if organisation {
        let acts_for = state.acts_for();
        organisations::enrol(pool, acts_for, &account, root_key, &device, &enrolment, env).await?
    } else {
        store::add_device(pool, &account, root_key, &device, &enrolment, env).await?
    };
    Ok((created_or_ok(created), Json(device_view(&recorded))))
}

/// Revoke a device key of the account.
///
/// The hub verifies the revocation with the account's root key, as section
/// 9.1 of the identity protocol says, and records it only if the revoked
/// key id is a device key of this account. It takes effect at R, the time
/// the hub records it. From then on the hub refuses every request signed
/// by the key, and never certifies the key again.
///
/// Signed by another device key of the account. If that one is new (section
/// 9.7), the revocation waits until it no longer is. Until then the hub
/// refuses every request of the revoked key with `device_paused`, except a
/// root key change and the read of the account's keys, and only a root key
/// change lifts that.
///
/// If the key was revoked before, the first revocation stands and the hub
/// answers 200 with its kind and R. The answer names nothing else: the
/// certificate and the revocation come from the key directory.
#[utoipa::path(
    post,
    path = "/accounts/{account}/revocations",
    tag = "identity",
    params(("account" = String, Path, description = "The account id, 32 lowercase hex digits.")),
    request_body = NewRevocation,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The revocation was recorded.", body = RevocationReceipt),
        (status = 200, description = "The key was revoked before.", body = RevocationReceipt),
        (
            status = 202,
            description = "The revocation waits, or one waited for this key before, and the key \
                           is paused.",
            body = WaitingRevocation,
        ),
        (
            status = 400,
            description = "The account id, the body, the revocation or the signature header does \
                           not parse: `malformed`, `over_limit`, `unknown_version`, \
                           `unknown_critical_extension`, `unsupported_algorithm`, \
                           `wrong_structure_type`.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request signature was refused: `missing_signature`, \
                           `wrong_signer`, `wrong_account`, `bad_signature`, `not_yet_valid`, \
                           `expired` or `replayed`.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 403,
            description = "`wrong_signer`: the revocation is not signed by the account's root \
                           key, or revokes the device key that signed the request, which signs \
                           out instead. `bad_signature`: it does not verify. `wrong_account`: \
                           the request acts for another account, or the revocation names another \
                           account or a key id that is not a device key of this one. \
                           `device_too_new`: the device that asks is new, and the other one is \
                           new too and signed in before it. `device_paused`: a revocation of \
                           the device that asks waits.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted the account.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 422,
            description = "`not_yet_valid`: the revocation is dated more than 300 seconds ahead.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn revoke(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    Path(account): Path<String>,
    signed: SignedRequest,
) -> Result<Response, Response> {
    revoke_device(&state, &shared, &account, &signed)
        .await
        .map_err(refused)
}

async fn revoke_device(
    state: &AppState,
    shared: &Shared,
    account: &str,
    signed: &SignedRequest,
) -> Result<Response, Failure> {
    let account = own_account(account, signed)?;
    let root_key = root_key_of(state, &account).await?;
    let request: NewRevocation = json(signed.body())?;
    let bytes = envelope(&request.revocation, "revocation")?;
    let verified = SignedDeviceRevocation::from_bytes(&bytes)
        .and_then(|signed| signed.verify(&root_key, &account, shared.env.now()))
        .map_err(|err| Failure::protocol(err, Place::Content, "revocation"))?;
    let (key, signer) = (verified.contents().device_key(), signed.caller().key_id());
    if key == signer {
        return Err(Failure::refuse(
            Code::WrongSigner,
            Place::Content,
            "A device does not revoke its own key. It signs out.",
        ));
    }
    let record = NewRevocationRecord {
        asked: Some((root_key.as_bytes(), signer)),
        envelope: &bytes,
        signed_at: verified.contents().signed_at(),
    };
    let (device, created) =
        store::record_revocation(state.pool(), &account, &key, &record, &shared.env).await?;
    Ok(match (&device.revocation, &device.waiting) {
        (None, Some((_, due_at))) => {
            let key_id = text::hex(key.as_bytes());
            let due_at = *due_at;
            (
                StatusCode::ACCEPTED,
                Json(WaitingRevocation { key_id, due_at }),
            )
                .into_response()
        }
        _ => (created_or_ok(created), Json(receipt(&device)?)).into_response(),
    })
}

/// Sign a device out with its own key.
///
/// The hub looks up the signing key among the account's device keys and
/// verifies the sign-out with it, as section 9.2 of the identity protocol
/// says. It takes effect at R, the time the hub records it.
///
/// Not signed: the sign-out is signed by the same device key a request
/// signature would use, so a request signature would add nothing. If the
/// key was revoked before, the first revocation stands and the hub answers
/// 200 with its kind and R, as for a revocation.
#[utoipa::path(
    post,
    path = "/accounts/{account}/sign-outs",
    tag = "identity",
    params(("account" = String, Path, description = "The account id, 32 lowercase hex digits.")),
    request_body = NewSignOut,
    responses(
        (status = 201, description = "The sign-out was recorded.", body = RevocationReceipt),
        (status = 200, description = "The key was revoked before.", body = RevocationReceipt),
        (
            status = 400,
            description = "The account id, the body or the sign-out does not parse: \
                           `malformed`, `over_limit`, `unknown_version`, \
                           `unknown_critical_extension`, `unsupported_algorithm`, \
                           `wrong_structure_type`.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 403,
            description = "The signer is not a device key of this account (`wrong_signer`), the \
                           signature does not verify (`bad_signature`), or the sign-out names \
                           another account (`wrong_account`).",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`unknown_account`: no account has this id.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted the account.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 422,
            description = "`not_yet_valid`: the sign-out is dated more than 300 seconds ahead.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn sign_out(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    Path(account): Path<String>,
    body: Bytes,
) -> Result<(StatusCode, Json<RevocationReceipt>), Problem> {
    let account = account_id(&account)?;
    root_key_of(&state, &account).await?;
    let request: NewSignOut = json(&body)?;
    let bytes = envelope(&request.sign_out, "sign-out")?;
    let signed = SignedSignOut::from_bytes(&bytes)
        .map_err(|err| Failure::protocol(err, Place::Content, "sign-out"))?;
    // The key lookup needs the signer key id, but the type check comes
    // first in envelope verification, so check it before the lookup too.
    if signed.structure_type_code() != StructureType::SignOut.code() {
        return Err(Failure::protocol(
            ws_protocol::Error::WrongStructureType,
            Place::Content,
            "sign-out",
        )
        .into());
    }
    let signer = signed.signer_key_id();
    let Some((key_bytes, _revoked)) = store::device_key(state.pool(), &account, &signer).await?
    else {
        return Err(Failure::refuse(
            Code::WrongSigner,
            Place::Content,
            "The sign-out is not signed by a device key of this account.",
        )
        .into());
    };
    let verified = signed
        .verify(&stored_key(&key_bytes)?, &account, shared.env.now())
        .map_err(|err| Failure::protocol(err, Place::Content, "sign-out"))?;
    let record = NewRevocationRecord {
        asked: None,
        envelope: &bytes,
        signed_at: verified.contents().signed_at(),
    };
    let (device, created) =
        store::record_revocation(state.pool(), &account, &signer, &record, &shared.env).await?;
    Ok((created_or_ok(created), Json(receipt(&device)?)))
}

/// Replace the root key of an account.
///
/// The hub verifies the change with the account's root key, as section 9.6 of
/// the identity protocol says, and records it in one step: from then on only
/// the new root key counts, and every device key that the change does not keep
/// is revoked. The answer names only the time. The app reads the new root key
/// with its changes from the key directory, signed, whatever this route
/// answered.
///
/// An account with openers brings them along: the first list that the new root
/// key signs, and that key sealed to every opener in it (section 21 of the
/// identity protocol). An entry that stays keeps what the hub noted of it.
///
/// An account with an email address brings the first consent of the new root key
/// for it (section 23.1), with the same choice: `GET /identity/email` says both.
/// A paused device may not read them, so its change may come without. The
/// address then gets notices alone until a device signs a new consent.
///
/// Signed by a device key of the account that the change keeps and that is
/// not new. After a lost answer the app sends the same change in a new
/// request. If the hub recorded it, it answers 200 with the time it did, also
/// if a later change was recorded since.
///
/// A device key that a change ended gets `wrong_signer` with 401 for every
/// request, also for one it signed before the change. A change that the
/// account's root key did not sign any more, because another one was recorded
/// first, gets `wrong_signer` with 403.
#[utoipa::path(
    post,
    path = "/accounts/{account}/root-key-changes",
    tag = "identity",
    params(("account" = String, Path, description = "The account id, 32 lowercase hex digits.")),
    request_body = NewRootKeyChange,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The change was recorded.", body = RootKeyChangeReceipt),
        (
            status = 200,
            description = "The hub recorded this change before.",
            body = RootKeyChangeReceipt,
        ),
        (
            status = 400,
            description = "The account id, the body, the change or the signature header does not \
                           parse, or `opened` names no opener of the list: `malformed`, `over_limit`, `unknown_version`, \
                           `unknown_critical_extension`, `unsupported_algorithm`, \
                           `wrong_structure_type`.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request signature was refused: `missing_signature`, \
                           `wrong_signer` (also for a device key that was revoked), \
                           `wrong_account`, `bad_signature`, `not_yet_valid`, `expired` or \
                           `replayed`.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 403,
            description = "`wrong_signer`: the change is not signed by the account's root key, or \
                           does not keep the device key that signed the request. \
                           `bad_signature`: a signature of the change does not verify. \
                           `wrong_account`: the request acts for another account, or the change \
                           names another account or a key id that is not a device key of this \
                           one. `wrong_audience`: the change names another hub. \
                           `device_too_new`: the device key that signed the request is new. \
                           `opener_mismatch`: an opener that is new in the list of the new root \
                           key was made for another one.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 409,
            description = "`broken_chain`: the change does not name the account's last change. \
                           `root_key_in_use`: the new root key is the root key of another account \
                           or one that a change replaced. `revoked`: a device key that the change \
                           keeps was revoked. `openers_missing`: the account has openers, and the \
                           request brings no list of the new root key. `earlier_backups_missing`: \
                           the hub keeps backup keys of earlier root keys, and the request brings \
                           none. `email_consent_missing`: the account has an email address, the \
                           signer is not paused, and the request brings no consent of the new \
                           root key. \
                           `email_consent_wrong`: that consent is for another address or \
                           another choice. `root_key_changes_over`: the account has 24 changes, \
                           and the other 8 are for the way back by mail. `opener_in_use`: an opener \
                           of that list is one of another account. `broken_chain` also if the \
                           number of that list or of that consent is not 1.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 410,
            description = "`account_deleted`: the hub deleted the account.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 422,
            description = "`not_yet_valid`: the change is dated more than 300 seconds ahead. \
                           `expired`: it was signed more than a day and 300 seconds ago.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn change_root_key(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    Path(account): Path<String>,
    signed: SignedRequest,
) -> Result<(StatusCode, Json<RootKeyChangeReceipt>), Response> {
    replace_root_key(&state, &shared, &account, &signed)
        .await
        .map_err(refused)
}

async fn replace_root_key(
    state: &AppState,
    shared: &Shared,
    account: &str,
    signed: &SignedRequest,
) -> Result<(StatusCode, Json<RootKeyChangeReceipt>), Failure> {
    let account = own_account(account, signed)?;
    let request: NewRootKeyChange = json(signed.body())?;
    let bytes = envelope(&request.change, "root key change")?;
    // The root key first: a copy of this change that is recorded between the
    // two reads is then found by the second.
    let root_key = root_key_of(state, &account).await?;
    let hash = ContentHash::of(&bytes);
    let (recorded_at, created) = match store::recorded_change(state.pool(), &account, &hash).await?
    {
        Some(at) => (at, false),
        None => {
            let signer = signed.caller().key_id();
            store::refuse_new_signer(&mut *state.pool().acquire().await?, &signer, &shared.env)
                .await?;
            let audience = IdentityVerifier::of(state)?.audience();
            let change = SignedRootKeyChange::from_bytes(&bytes)
                .and_then(|c| c.verify(&root_key, &account, &audience, shared.env.now()))
                .map_err(|err| Failure::protocol(err, Place::Content, "root key change"))?;
            let change = RootKeyStep::Change(change);
            let along = store::TakenAlong {
                openers: request.openers.as_ref().map(NewOpeners::read).transpose()?,
                opened: request.opened.as_deref().map(opener_id).transpose()?,
                backup_key: (request.backup_key.as_deref())
                    .map(backup_key::read)
                    .transpose()?,
                earlier_backups: (request.earlier_backups.as_deref())
                    .map(backup_key::read_earlier)
                    .transpose()?,
                email: (request.email_consent.as_deref())
                    .map(|consent| email::read_consent(consent, request.email_salt.as_deref()))
                    .transpose()?,
            };
            let with = (&audience, &along);
            store::record_root_key_change(
                state.pool(),
                &account,
                &change,
                with,
                &signer,
                &shared.env,
            )
            .await?
        }
    };
    Ok((
        created_or_ok(created),
        Json(RootKeyChangeReceipt { recorded_at }),
    ))
}

/// Delete an account with its root key.
///
/// The hub verifies the deletion with the account's root key, as section
/// 9.5 of the identity protocol says: it must name this account and this
/// hub. The hub accepts a correctly signed deletion when its clock is
/// within 300 seconds of the signing time. The hub then records it at
/// once. There is no delay and no way to cancel it. From that moment the
/// hub refuses new requests by the account.
///
/// The export reflects the snapshot of its successful export transaction.
/// Once deletion commits, new origin reads of the account's profile, posts
/// and follows withhold them. Reads already using an earlier snapshot and
/// bytes already generated by an export can still finish delivery. Cached
/// profiles from before the revalidation rule can remain fresh for their
/// original lifetime. The worker resumes pending cleanup after restart.
///
/// Each module then removes its data in the background. Deletion status
/// becomes `complete` once all deliveries for events naming the account
/// are done and the dispatcher removes those events and their deliveries.
/// If an export still holds the account lock after five seconds of waiting
/// for that lock, the hub returns 409 `account_busy` and records no
/// deletion.
///
/// Signed by a device key of the account that is not new (section 9.7). A
/// device key alone cannot delete an account: only the root key signs the
/// deletion in the body.
///
/// Once the hub deleted the account it knows none of its keys and refuses
/// the repeated request with 401 `wrong_signer`. A device that got this
/// answer or none reads the deletion status instead.
#[utoipa::path(
    post,
    path = "/accounts/{account}/deletion",
    tag = "identity",
    params(("account" = String, Path, description = "The account id, 32 lowercase hex digits.")),
    request_body = NewAccountDeletion,
    security(("whitespace_signature" = [])),
    responses(
        (status = 202, description = "The deletion was recorded. Modules now remove the account's data.", body = DeletionView),
        (
            status = 400,
            description = "The account id, the body, the deletion or the signature header does \
                           not parse: `malformed`, `over_limit`, `unknown_version`, \
                           `unknown_critical_extension`, `unsupported_algorithm`, \
                           `wrong_structure_type`.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 401,
            description = "The request signature was refused: `missing_signature`, \
                           `wrong_signer` (also for a device key that was revoked and for every \
                           key of a deleted account), `wrong_account`, `bad_signature`, \
                           `not_yet_valid`, `expired` or `replayed`.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 403,
            description = "The deletion is not signed by the account's root key \
                           (`wrong_signer`, `bad_signature`), names another account \
                           (`wrong_account`, also if the request acts for another account), or \
                           names another hub (`wrong_audience`). `device_too_new`: the device \
                           key that signed the request is new. `device_paused`: a revocation of \
                           it waits.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 409,
            description = "`account_busy` means the deletion could not acquire a required lock \
                           within the lock timeout; retry with a newly signed deletion if the \
                           original has expired.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 410,
            description = "`account_deleted`: another deletion came first.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 422,
            description = "`not_yet_valid`: the deletion is dated more than 300 seconds ahead. \
                           `expired`: it is dated more than 300 seconds back.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn delete_account(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    Path(account): Path<String>,
    signed: SignedRequest,
) -> Result<(StatusCode, Json<DeletionView>), Response> {
    record_deletion(&state, &shared, &account, &signed)
        .await
        .map_err(refused)
}

async fn record_deletion(
    state: &AppState,
    shared: &Shared,
    account: &str,
    signed: &SignedRequest,
) -> Result<(StatusCode, Json<DeletionView>), Failure> {
    let account = own_account(account, signed)?;
    let request: NewAccountDeletion = json(signed.body())?;
    let bytes = envelope(&request.deletion, "account deletion")?;
    let deletion = SignedAccountDeletion::from_bytes(&bytes)
        .map_err(|err| Failure::protocol(err, Place::Content, "account deletion"))?;
    let signer = signed.caller().key_id();
    store::refuse_new_signer(&mut *state.pool().acquire().await?, &signer, &shared.env).await?;
    let audience = IdentityVerifier::of(state)?.audience();
    let deleted_at = store::delete_account(
        state.pool(),
        &account,
        &deletion,
        &audience,
        &signer,
        &shared.env,
    )
    .await?;
    Ok((
        StatusCode::ACCEPTED,
        Json(DeletionView {
            account: text::hex(account.as_bytes()),
            deleted_at,
            // The event of the deletion waits for the worker.
            complete: false,
        }),
    ))
}

/// Read where the deletion of an account stands.
///
/// Not signed: it says only whether and when the hub deleted the account,
/// and whether every module has removed its data. The keys of the account
/// are gone, so no request of the account could be signed anyway.
#[utoipa::path(
    get,
    path = "/accounts/{account}/deletion",
    tag = "identity",
    params(("account" = String, Path, description = "The account id, 32 lowercase hex digits.")),
    responses(
        (status = 200, description = "The hub deleted the account, or closed the organisation with this id.", body = DeletionView),
        (
            status = 400,
            description = "`malformed`: the account id does not parse.",
            body = Problem,
            content_type = "application/problem+json",
        ),
        (
            status = 404,
            description = "`not_deleted`: the hub has not deleted an account with this id.",
            body = Problem,
            content_type = "application/problem+json",
        ),
    ),
)]
async fn deletion_status(
    State(state): State<AppState>,
    Path(account): Path<String>,
) -> Result<Json<DeletionView>, Problem> {
    let account = account_id(&account)?;
    let mut conn = state.pool().acquire().await.map_err(Failure::from)?;
    let Some(deleted_at) = store::deleted_at(&mut conn, &account).await? else {
        return Err(Failure::refuse(
            Code::NotDeleted,
            Place::Content,
            "The hub has not deleted an account with this id.",
        )
        .into());
    };
    drop(conn);
    let complete = !erasure_pending(&state, &account).await?;
    Ok(Json(DeletionView {
        account: text::hex(account.as_bytes()),
        deleted_at,
        complete,
    }))
}
