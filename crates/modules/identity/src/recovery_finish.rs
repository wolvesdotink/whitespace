//! The routes for the last step of the way back by mail: section 23.4 of
//! `docs/protocol/identity.md`.

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use ws_core::{AppState, Problem, SignableRequest};
use ws_protocol::directory::RootKeyStep;

use crate::backup_key;
use crate::email::{key, read_consent};
use crate::error::{Code, Failure, Place};
use crate::openers::NewOpeners;
use crate::recovery::{CLOSED, REFUSED, Signer, signer};
use crate::routes::{
    RootKeyChangeReceipt, Shared, account_id, created_or_ok, envelope, json, refused,
    verify_certificate,
};
use crate::store::NewDevice;
use crate::store::recoveries::over;
use crate::store::recovery_finish::{self, LastStep};
use crate::verifier::IdentityVerifier;

const MALFORMED: &str = "`malformed`: the account id or the signature header does not parse.";
const NOT_BEGUN: &str = "Of a device that did not begin it. `wrong_account`: it is of another \
                         account. `device_paused`: somebody blocked it. `account_suspended`, \
                         `account_closed`: of its account.";

/// What the device that began a way back sends to take the account.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct RecoveryFinish {
    /// The code for the last step, 8 digits.
    pub code: String,
    /// The recovery, an envelope of structure type 29 signed by the new root
    /// key, in base64url without padding. It holds the last consent of the root
    /// key before, and ends every device that the hub named.
    pub recovery: String,
    /// The certificate of the device key that signs the request, by the new
    /// root key, in base64url without padding.
    pub certificate: String,
    /// The first consent that the new root key signs: for the same address,
    /// with the way back and with the number 1.
    pub email_consent: String,
    /// The salt of the hash in that consent, 32 bytes in base64url without
    /// padding.
    pub email_salt: String,
    /// The first backup key statement of the new root key, in base64url without
    /// padding.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_key: Option<String>,
    /// The first list of openers of the new root key, with a copy of that key
    /// for each. The openers before are gone in any case.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub openers: Option<NewOpeners>,
}

/// Ask for the code of the last step of a way back by mail.
///
/// Signed by the device key that began it, from the day on which it can finish.
/// The code goes to the address of the account and holds 10 minutes. An attempt
/// gets 3 an hour and 5 a day. Nobody else can use these up.
#[utoipa::path(
    post, path = "/accounts/{account}/recovery/codes", tag = "identity",
    params(("account" = String, Path, description = "The account id, 32 lowercase hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 202, description = "A mail is on its way."),
        (status = 400, description = MALFORMED, body = Problem, content_type = "application/problem+json"),
        (status = 401, description = REFUSED, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = NOT_BEGUN, body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`recovery_over`: none runs that this device began.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`recovery_not_ready`: the 14 days are not over.", body = Problem, content_type = "application/problem+json"),
        (status = 429, description = "The attempt had its codes. `Retry-After` says when the next can go out.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = CLOSED, body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(crate) async fn ask_recovery_code(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    Path(account): Path<String>,
    signable: SignableRequest,
) -> Result<StatusCode, Response> {
    let key = key(&shared.env).map_err(refused)?;
    let account = account_id(&account).map_err(refused)?;
    let Signer::Began(request) = signer(&state, &account, &signable).await? else {
        return Err(refused(over()));
    };
    let asked = recovery_finish::ask_code(state.pool(), &account, &request, key, &shared.env);
    asked.await.map_err(refused)?;
    Ok(StatusCode::ACCEPTED)
}

/// Take the account back: the last step of a way back by mail.
///
/// In one step the hub records the new root key, ends every device and every
/// opener that the account had, and takes the device that began the way back.
/// Private messages do not come back: the backup keys of the root key before go,
/// and so do the backups. What the account published, its followers and what it
/// paid or is owed stay.
///
/// Signed by the device key that began it. After a lost answer the device sends
/// the same recovery again and gets the same answer.
#[utoipa::path(
    post, path = "/accounts/{account}/recovery/finish", tag = "identity",
    params(("account" = String, Path, description = "The account id, 32 lowercase hex digits.")),
    request_body = RecoveryFinish,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The hub took this recovery before.", body = RootKeyChangeReceipt),
        (status = 201, description = "The account is back.", body = RootKeyChangeReceipt),
        (status = 400, description = "The body or a statement in it does not parse: `malformed`, `over_limit`, `unknown_version`, `unknown_critical_extension`, `unsupported_algorithm`, `wrong_structure_type`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = REFUSED, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`email_code_wrong`: this is not the code that went out last. `wrong_signer`: the account has another root key than the recovery says. `bad_signature`, `wrong_account`, `wrong_audience`: of a statement in the body. `opener_mismatch`: an opener was made for another root key than the new one. `wrong_account` and `device_paused` also for the device that signed the request.", body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`recovery_over`: none runs that this device began. `unknown_account`.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`recovery_not_ready`: the 14 days are not over. `email_code_over`: the attempt waits for no code. `devices_changed`: the recovery does not end the devices that the account has now. `broken_chain`: it does not name the last change, or the number of the new consent or of the list of openers is not 1. `email_consent_wrong`: a consent is not the last one, or not for this address and the way back. `root_key_in_use`, `key_in_use`, `opener_in_use`: another account has it. `revoked`: the hub ended this device key before. `root_key_changes_over`: the account has 32 changes.", body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`: the hub deleted the account.", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`expired`: the recovery was signed more than a day ago. `not_yet_valid`: a statement is dated ahead.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = CLOSED, body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(crate) async fn finish_recovery(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    Path(account): Path<String>,
    signable: SignableRequest,
) -> Result<(StatusCode, Json<RootKeyChangeReceipt>), Response> {
    let account = account_id(&account).map_err(refused)?;
    let signer = signer(&state, &account, &signable).await?;
    let finished = async {
        let key = key(&shared.env)?;
        let body: &Bytes = signable.body();
        let step: RecoveryFinish = json(body)?;
        let recovery = envelope(&step.recovery, "recovery")?;
        let pool = state.pool();
        let request = match &signer {
            Signer::Began(request) => request,
            // It is a device of the account since the first copy arrived.
            Signer::Device => {
                let at = recovery_finish::finished(pool, &account, &recovery).await?;
                return Ok((at.ok_or_else(over)?, false));
            }
        };
        let verifier = IdentityVerifier::of(&state)?;
        let (audience, now) = (verifier.audience(), shared.env.now());
        let recovery = RootKeyStep::verify(&recovery, &account, &audience, now)
            .map_err(|err| Failure::protocol(err, Place::Content, "recovery"))?;
        if !recovery.is_recovery() {
            return Err(Failure::refuse(
                Code::WrongStructureType,
                Place::Content,
                "The statement is another root key change than a recovery.",
            ));
        }
        let new_root_key = recovery.new_root_key();
        let certificate = envelope(&step.certificate, "certificate")?;
        let verified = verify_certificate(&certificate, new_root_key, &account, &shared.env)?;
        let device = verified.contents();
        if device.device_key_id() != request.key_id() {
            return Err(Failure::refuse(
                Code::WrongSigner,
                Place::Content,
                "The certificate is not for the device that signed the request.",
            ));
        }
        let consent = read_consent(&step.email_consent, Some(&step.email_salt))?;
        let openers = step.openers.as_ref().map(NewOpeners::read).transpose()?;
        let backup_key = step.backup_key.as_deref();
        let backup_key = backup_key.map(backup_key::read).transpose()?;
        let step = LastStep {
            request,
            code: &step.code,
            recovery: &recovery,
            device: NewDevice {
                key_id: device.device_key_id(),
                device_key: device.device_key().as_bytes(),
                certificate: &certificate,
                issued_at: device.issued_at(),
            },
            consent: &consent,
            openers: openers.as_ref(),
            backup_key: backup_key.as_ref(),
        };
        recovery_finish::finish(pool, &account, &step, (&audience, key), &shared.env).await
    };
    let (recorded_at, created) = finished.await.map_err(refused)?;
    let receipt = RootKeyChangeReceipt { recorded_at };
    Ok((created_or_ok(created), Json(receipt)))
}
