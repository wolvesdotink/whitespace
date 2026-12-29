//! The routes for the way back by mail: section 4 of
//! `docs/decisions/0016-sign-in.md`.
//!
//! The device key that begins an attempt signs what it asks later, as at an
//! enrolment, and is no key of the account. The hub keeps no nonces for it:
//! nothing that it signs counts twice.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse as _, Response};
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use ws_core::{AppState, Problem, RequestVerifier as _, SignableRequest, SignedRequest};
use ws_crypto::{SignatureAlgorithm, VerifyingKey};

use crate::email::{address_of, key};
use crate::error::{Code, Failure, Place};
use crate::routes::{Shared, account_id, envelope, json, own_account, refused};
use crate::store::recoveries::{self, Attempt, Beginner};
use crate::text;
use crate::verifier::{IdentityVerifier, parse_signature};

const CLOSED: &str = "`email_unavailable`: this hub keeps no email addresses.";
const CODE: &str = "`email_code_wrong`: this is not the code that went out last, or it was used.";
const CODE_OVER: &str = "`email_code_over`: nobody asked for a code in the last 10 minutes, or \
                         somebody gave a wrong one 5 times.";
const REFUSED: &str = "The request is not signed, or the signature was refused.";

/// An address and the code that went there.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct EmailProof {
    /// The address, at most 254 bytes.
    pub address: String,
    /// 8 digits.
    pub code: String,
}

/// An account that has the address.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RecoveryAccount {
    /// The account id, 32 lowercase hex digits.
    pub account: String,
    /// Whether the person allows the way back by mail.
    pub way_back: bool,
    /// Whether one runs. Only one can at a time.
    pub running: bool,
}

/// The accounts that have an address.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RecoveryAccounts {
    /// At most 100, the one that confirmed the address last first.
    pub accounts: Vec<RecoveryAccount>,
}

/// What begins the way back into an account.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewRecovery {
    /// The address of the account.
    pub address: String,
    /// The code that went there, 8 digits.
    pub code: String,
    /// The encoded ML-DSA-65 verifying key that signs the request, in base64url
    /// without padding. A new one, which no account has.
    pub device_key: String,
}

/// A way back that runs. All times are by the hub clock, in seconds since the
/// Unix epoch.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RecoveryView {
    /// When it began.
    pub started_at: u64,
    /// From when the device that began it can take the account.
    pub opens_at: u64,
    /// When it ends by itself.
    pub ends_at: u64,
}

impl From<Attempt> for RecoveryView {
    fn from(attempt: Attempt) -> Self {
        Self {
            started_at: attempt.started_at,
            opens_at: attempt.opens_at(),
            ends_at: attempt.ends_at(),
        }
    }
}

/// What stands behind the `#` of the link in a mail.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RecoveryLink {
    /// The token of the link.
    pub token: String,
}

/// The way back that a link can stop.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RecoveryLinkView {
    /// The account id, 32 lowercase hex digits.
    pub account: String,
    /// The way back into it.
    pub recovery: RecoveryView,
}

/// Find the accounts of an address, for the code that went there.
///
/// The code goes on to hold, because the person chooses one of them with it. A
/// wrong one counts as everywhere else.
#[utoipa::path(
    post, path = "/recovery-accounts", tag = "identity",
    request_body = EmailProof,
    responses(
        (status = 200, description = "The accounts.", body = RecoveryAccounts),
        (status = 400, description = "`malformed`, or `email_invalid`: no mail can go to this address.", body = Problem, content_type = "application/problem+json"),
        (status = 403, description = CODE, body = Problem, content_type = "application/problem+json"),
        (status = 409, description = CODE_OVER, body = Problem, content_type = "application/problem+json"),
        (status = 503, description = CLOSED, body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(crate) async fn recovery_accounts(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    body: Bytes,
) -> Result<Json<RecoveryAccounts>, Problem> {
    let key = key(&shared.env)?;
    let proof: EmailProof = json(&body)?;
    let address = address_of(&proof.address)?;
    let proof = (&address, &*proof.code);
    let found = recoveries::accounts_of(state.pool(), proof, key, &shared.env).await?;
    let accounts = found.into_iter().map(|found| RecoveryAccount {
        account: text::hex(found.account.as_bytes()),
        way_back: found.way_back,
        running: found.running,
    });
    Ok(Json(RecoveryAccounts {
        accounts: accounts.collect(),
    }))
}

/// Begin the way back into an account whose owner lost every device.
///
/// The new device key in the body signs the request for the account, as at an
/// enrolment. The hub tells the address and every device of the account, and
/// each of them can stop it. After 14 days the same device can take the account,
/// for 30 days. A repeat by the same device changes nothing.
#[utoipa::path(
    put, path = "/accounts/{account}/recovery", tag = "identity",
    params(("account" = String, Path, description = "The account id, 32 lowercase hex digits.")),
    request_body = NewRecovery,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "This device began it before.", body = RecoveryView),
        (status = 201, description = "It runs.", body = RecoveryView),
        (status = 400, description = "`malformed`, `unsupported_algorithm`, `email_invalid`, or `over_limit`: the account has 32 root key changes and can have no more.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = REFUSED, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`email_code_wrong`: this is not the code that went out last, or it was used. `wrong_account`: the account has another address.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`unknown_account`: no account has this id.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`way_back_off`: the person switched it off. `recovery_running`: another device began one, and the address got its mail again. `email_code_over`: nobody asked for a code in the last 10 minutes, or somebody gave a wrong one 5 times. `key_in_use`: the hub knows the device key already.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted the account.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = CLOSED, body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(crate) async fn start_recovery(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    Path(account): Path<String>,
    signable: SignableRequest,
) -> Result<(StatusCode, Json<RecoveryView>), Response> {
    let started = async {
        let key = key(&shared.env)?;
        let account = account_id(&account)?;
        let signature = parse_signature(&signable.unverified())?;
        let new: NewRecovery = json(signable.body())?;
        let address = address_of(&new.address)?;
        let device_key = envelope(&new.device_key, "device key")?;
        let device = VerifyingKey::from_bytes(&device_key)
            .ok()
            .filter(|key| key.algorithm() == SignatureAlgorithm::MlDsa65)
            .ok_or_else(|| {
                Failure::refuse(
                    Code::UnsupportedAlgorithm,
                    Place::Content,
                    "The device key is not an ML-DSA-65 verifying key.",
                )
            })?;
        let verifier = IdentityVerifier::of(&state)?;
        let unverified = signable.unverified();
        let request = verifier.verify_with_key(&signature, &device, &account, &unverified)?;
        let beginner = Beginner {
            device_key: &device_key,
            request: &request,
        };
        let proof = (&address, &*new.code);
        recoveries::start(state.pool(), &account, &beginner, proof, key, &shared.env).await
    };
    let (attempt, new) = started.await.map_err(refused)?;
    let status = if new {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    Ok((status, Json(attempt.into())))
}

/// Read the way back into an account that runs.
///
/// Signed by a device key of the account that is not paused, or by the one that
/// began it.
#[utoipa::path(
    get, path = "/accounts/{account}/recovery", tag = "identity",
    params(("account" = String, Path, description = "The account id, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "It runs.", body = RecoveryView),
        (status = 401, description = REFUSED, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`wrong_account`: the device is of another account. `device_paused`: somebody blocked it.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`recovery_over`: none runs.", body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(crate) async fn get_recovery(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    Path(account): Path<String>,
    signable: SignableRequest,
) -> Result<Json<RecoveryView>, Response> {
    let verifier = IdentityVerifier::of(&state).map_err(refused)?;
    let unverified = signable.unverified();
    let named = account_id(&account).map_err(refused)?;
    let signature = parse_signature(&unverified).map_err(refused)?;
    let (signer, pool) = (signature.signer_key_id(), state.pool());
    let began = recoveries::device_key(pool, &named, &signer).await;
    if let Some(bytes) = began.map_err(refused)? {
        let device = VerifyingKey::from_bytes(&bytes)
            .map_err(|_| refused(Failure::Internal("a stored device key does not parse")))?;
        let verified = verifier.verify_with_key(&signature, &device, &named, &unverified);
        verified.map_err(refused)?;
    } else {
        let caller = verifier.verify(pool, unverified).await;
        let caller = caller.map_err(ws_core::signature_rejection)?;
        if caller.account() != named {
            return Err(refused(Failure::refuse(
                Code::WrongAccount,
                Place::Content,
                "Only a device of the account can ask for this.",
            )));
        }
        let admitted = signable.admit_account(named, caller.key_id());
        admitted.map_err(|limited| refused(Failure::RateLimited(limited)))?;
    }
    let read = recoveries::read(pool, &named, &shared.env).await;
    match read.map_err(refused)? {
        Some(attempt) => Ok(Json(attempt.into())),
        None => Err(none_runs().into_response()),
    }
}

fn none_runs() -> Problem {
    Problem::from(recoveries::over())
}

/// Stop the way back into your account.
///
/// Every device of the account can, also a new one, but for a paused one. The
/// address gets a notice. Succeeds as well if none runs.
#[utoipa::path(
    delete, path = "/accounts/{account}/recovery", tag = "identity",
    params(("account" = String, Path, description = "The account id, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "None runs."),
        (status = 401, description = REFUSED, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`wrong_account`: the device is of another account. `device_paused`: somebody blocked it.", body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(crate) async fn stop_recovery(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    Path(account): Path<String>,
    signed: SignedRequest,
) -> Result<StatusCode, Response> {
    let stopped = async {
        own_account(&account, &signed)?;
        recoveries::stop(state.pool(), &signed.caller(), &shared.env).await
    };
    stopped.await.map_err(refused)?;
    Ok(StatusCode::NO_CONTENT)
}

fn linked(shared: &Shared, body: &[u8]) -> Result<[u8; 16], Failure> {
    let link: RecoveryLink = json(body)?;
    key(&shared.env)?
        .stops(&link.token)
        .ok_or_else(recoveries::over)
}

/// Read what the link in a mail about a way back can stop. Stops nothing.
#[utoipa::path(
    post, path = "/recovery-links", tag = "identity",
    request_body = RecoveryLink,
    responses(
        (status = 200, description = "It runs.", body = RecoveryLinkView),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`recovery_over`: it ended, or the link is not one of this hub.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = CLOSED, body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(crate) async fn read_link(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    body: Bytes,
) -> Result<Json<RecoveryLinkView>, Problem> {
    let id = linked(&shared, &body)?;
    let found = recoveries::of_link(state.pool(), &id, &shared.env).await?;
    let (account, attempt) = found.ok_or_else(recoveries::over)?;
    Ok(Json(RecoveryLinkView {
        account: text::hex(account.as_bytes()),
        recovery: attempt.into(),
    }))
}

/// Stop the way back that a link in a mail names.
///
/// Whoever has the link can, without an account. It can do nothing else.
#[utoipa::path(
    post, path = "/recovery-links/stop", tag = "identity",
    request_body = RecoveryLink,
    responses(
        (status = 204, description = "It is stopped."),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`recovery_over`: it ended before, or the link is not one of this hub.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = CLOSED, body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(crate) async fn stop_by_link(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    body: Bytes,
) -> Result<StatusCode, Problem> {
    let id = linked(&shared, &body)?;
    if recoveries::stop_by_link(state.pool(), &id, &shared.env).await? {
        Ok(StatusCode::NO_CONTENT)
    } else {
        Err(recoveries::over().into())
    }
}
