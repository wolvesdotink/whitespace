//! The routes for the way back by mail: section 4 of
//! `docs/decisions/0016-sign-in.md`.
//!
//! The device key that begins an attempt signs what it asks later, as at an
//! enrolment, and is no key of the account. The hub keeps no nonces for it:
//! nothing that it signs counts twice.

use std::collections::HashMap;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use ws_core::{
    AppState, LookupError, Problem, RequestVerifier as _, SignableRequest, SignedRequest,
};
use ws_crypto::{SignatureAlgorithm, VerifyingKey};
use ws_protocol::AccountId;
use ws_protocol::identity::VerifiedRequest;

use crate::email::{address_of, key};
use crate::error::{Code, Failure, Place};
use crate::routes::{Shared, account_id, envelope, json, own_account, refused};
use crate::store::recoveries::{self, Attempt, Beginner};
use crate::store::recovery_finish::{self, ToSign};
use crate::text;
use crate::verifier::{IdentityVerifier, parse_signature};

pub(crate) const CLOSED: &str = "`email_unavailable`: this hub keeps no email addresses.";
const CODE: &str = "`email_code_wrong`: this is not the code that went out last, or it was used.";
const CODE_OVER: &str = "`email_code_over`: nobody asked for a code in the last 10 minutes, or \
                         somebody gave a wrong one 5 times.";
pub(crate) const REFUSED: &str = "The request is not signed, or the signature was refused.";

/// An address and the code that went there.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct EmailProof {
    /// The address, at most 254 bytes.
    pub address: String,
    /// 8 digits.
    pub code: String,
    /// Whether the address gets the link once more that stops each way back
    /// into one of its accounts. It begins none, and uses the code if one runs.
    #[serde(default)]
    pub send_links: bool,
}

/// An account that has the address.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct RecoveryAccount {
    /// The account id, 32 lowercase hex digits.
    pub account: String,
    /// Its handle, also where only signed-in people may read the profile.
    /// `null` where it has none or a decision removed it.
    pub handle: Option<String>,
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
    /// What the device that began it has to sign over. Only for that device, and
    /// only once it can take the account.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to_sign: Option<RecoveryToSign>,
}

/// What goes into the recovery, the last step of a way back.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
pub struct RecoveryToSign {
    /// The last consent of the root key that is lost, an envelope in base64url
    /// without padding. The recovery holds it unchanged.
    pub consent: String,
    /// The address as the person typed it, for the consent of the new root key.
    pub address: String,
    /// The hash of the last change of the account's root key, 64 lowercase hex
    /// digits. Absent if there is none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub previous_change: Option<String>,
    /// The key ids of the devices that the recovery lists as ended, 64
    /// lowercase hex digits each.
    pub devices: Vec<String>,
}

impl From<ToSign> for RecoveryToSign {
    fn from(signs: ToSign) -> Self {
        let devices = signs.devices.iter();
        Self {
            consent: text::base64(&signs.consent),
            address: signs.address,
            previous_change: signs.previous_change.map(|hash| text::hex(&hash)),
            devices: devices.map(|key| text::hex(key.as_bytes())).collect(),
        }
    }
}

impl From<Attempt> for RecoveryView {
    fn from(attempt: Attempt) -> Self {
        Self {
            started_at: attempt.started_at,
            opens_at: attempt.opens_at(),
            ends_at: attempt.ends_at(),
            to_sign: None,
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
    /// Its handle, as in `RecoveryAccount`.
    pub handle: Option<String>,
    /// The way back into it.
    pub recovery: RecoveryView,
}

/// Find the accounts of an address, for the code that went there.
///
/// The code goes on to hold, because the person chooses one of them with it. A
/// wrong one counts as everywhere else. `send_links` sends the link once more
/// that stops each way back that runs, and then the code is used.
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
    let (pool, sends) = (state.pool(), proof.send_links);
    let proof = (&address, &*proof.code);
    let found = recoveries::accounts_of(pool, proof, sends, key, &shared.env).await?;
    let ids: Vec<AccountId> = found.iter().map(|found| found.account).collect();
    let mut handles = handles_of(&state, &ids).await?;
    let accounts = found.into_iter().map(|found| RecoveryAccount {
        account: text::hex(found.account.as_bytes()),
        handle: handles.remove(&found.account),
        way_back: found.way_back,
        running: found.running,
    });
    Ok(Json(RecoveryAccounts {
        accounts: accounts.collect(),
    }))
}

/// The handles of `accounts`, for somebody who proved that they read the mail
/// of each. An app without profiles knows none.
async fn handles_of(
    state: &AppState,
    accounts: &[AccountId],
) -> Result<HashMap<AccountId, String>, Failure> {
    let Some(profiles) = state.published_profiles() else {
        return Ok(HashMap::new());
    };
    let mut conn = state.pool().acquire().await?;
    let found = profiles
        .handles_among(&mut conn, accounts)
        .await
        .map_err(|error| match error {
            LookupError::Database(err) => Failure::Database(err),
            _ => Failure::Internal("the profiles gave no handles"),
        })?;
    Ok(found.into_iter().collect())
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
        (status = 400, description = "`malformed`, `unsupported_algorithm` or `email_invalid`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = REFUSED, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`email_code_wrong`: this is not the code that went out last, or it was used. `wrong_account`: the account has another address.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`unknown_account`: no account has this id.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`way_back_off`: the person switched it off. `recovery_running`: another device began one, and the address got its mail again. `email_code_over`: nobody asked for a code in the last 10 minutes, or somebody gave a wrong one 5 times. `key_in_use`: the hub knows the device key already. `root_key_changes_over`: the account has 32 root key changes and can have no more.", body = Problem, content_type = "application/problem+json"),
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
/// began it. That one also reads what it has to sign for the last step, once the
/// 14 days are over.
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
    let named = account_id(&account).map_err(refused)?;
    let signer = signer(&state, &named, &signable).await?;
    let (pool, env) = (state.pool(), &shared.env);
    let read = async {
        let attempt = recoveries::read(pool, &named, env).await?;
        let mut view = RecoveryView::from(attempt.ok_or_else(recoveries::over)?);
        if let Signer::Began(request) = signer {
            let (began, key) = (request.key_id(), key(env)?);
            let signs = recovery_finish::to_sign(pool, &named, &began, key, env).await?;
            view.to_sign = signs.map(Into::into);
        }
        Ok(view)
    };
    read.await.map(Json).map_err(refused)
}

/// Who asks about the way back into an account.
pub(crate) enum Signer {
    /// The device that began it, with the request it signed.
    Began(VerifiedRequest),
    /// A device of the account.
    Device,
}

/// Verifies `signable`, which names `account`, with the key that began the way
/// back into it or with a device key of the account.
pub(crate) async fn signer(
    state: &AppState,
    account: &AccountId,
    signable: &SignableRequest,
) -> Result<Signer, Response> {
    let verifier = IdentityVerifier::of(state).map_err(refused)?;
    let unverified = signable.unverified();
    let signature = parse_signature(&unverified).map_err(refused)?;
    let (signer, pool) = (signature.signer_key_id(), state.pool());
    let began = recoveries::device_key(pool, account, &signer).await;
    if let Some(bytes) = began.map_err(refused)? {
        let device = VerifyingKey::from_bytes(&bytes)
            .map_err(|_| refused(Failure::Internal("a stored device key does not parse")))?;
        let verified = verifier.verify_with_key(&signature, &device, account, &unverified);
        return verified.map(Signer::Began).map_err(refused);
    }
    let caller = verifier.verify(pool, unverified).await;
    let caller = caller.map_err(ws_core::signature_rejection)?;
    if caller.account() != *account {
        return Err(refused(Failure::refuse(
            Code::WrongAccount,
            Place::Content,
            "Only a device of the account can ask for this.",
        )));
    }
    let admitted = signable.admit_account(*account, caller.key_id());
    admitted.map_err(|limited| refused(Failure::RateLimited(limited)))?;
    Ok(Signer::Device)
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
    let handle = handles_of(&state, &[account]).await?.remove(&account);
    Ok(Json(RecoveryLinkView {
        account: text::hex(account.as_bytes()),
        handle,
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
