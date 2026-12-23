//! The routes with which an owner decides about the voice key.

use axum::Json;
use axum::extract::State;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ws_core::{AppState, PathId, Problem, SignedRequest, VoicesOpen, no_query, parse_hex};
use ws_protocol::KeyId;

use super::bodies::{VoiceKeyApproval, VoiceKeyInput, VoiceKeyRevocation, VoiceKeyRevoked};
use super::{accounts, malformed, org_id, standing};
use crate::error::{Code, Failure};
use crate::voice::{self, Approval};

/// Refuses everybody while no organisation of the hub has a voice.
fn open(state: &AppState) -> Result<(), Failure> {
    match state.extension::<VoicesOpen>() {
        Some(VoicesOpen) => Ok(()),
        None => Err(Failure::refuse(
            Code::VoicesClosed,
            "Organisations have no voice of their own on this hub yet.",
        )),
    }
}

fn key_id(text: &str) -> Result<KeyId, Failure> {
    parse_hex(text.as_bytes())
        .map(KeyId::from_bytes)
        .ok_or_else(|| malformed("A key id is 64 lowercase hex digits."))
}

fn base64(text: &str) -> Result<Vec<u8>, Failure> {
    URL_SAFE_NO_PAD
        .decode(text)
        .map_err(|_| malformed("A key or an envelope is base64url without padding."))
}

/// Approve a voice key.
///
/// An owner says which key speaks for the organisation next (section 20.2 of
/// the identity protocol). That key then enrols at `POST
/// /identity/accounts/{account}/certificates` with the organisation's id as the
/// account. The first voice key names the root key, a later one the voice key
/// it replaces. Another approval takes the place of this one.
#[utoipa::path(
    put, path = "/{id}/voice-key/approval", tag = "organisations",
    params(("id" = String, Path, description = "The organisation, 32 hex digits.")),
    request_body = VoiceKeyInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The voice key can enrol.", body = VoiceKeyApproval),
        (status = 400, description = "`malformed`, `unsupported_algorithm`: the root key is not \
            ML-DSA-87.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`voices_closed`: organisations have no voice on this hub \
            yet. `forbidden`. `device_too_new`: the owner signed in on this device less than \
            14 days ago.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`. `unknown_account`: the organisation has no \
            voice key to replace.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`account_exists`: the organisation has a root key. \
            `voice_key_replaced`: `replaces` is not the current voice key.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn approve_voice_key(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<VoiceKeyApproval>, Failure> {
    open(&state)?;
    let org = org_id(path)?;
    no_query::<Code>(&signed)?;
    let input: VoiceKeyInput = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body is not a valid JSON object with key_id."))?;
    let key = key_id(&input.key_id)?;
    let approval = match (&input.root_key, &input.replaces) {
        (Some(root), None) => Approval::First(base64(root)?),
        (None, Some(old)) => Approval::Replaces(key_id(old)?),
        _ => return Err(malformed("The body names either root_key or replaces.")),
    };
    let (standing, accounts) = (standing(&state)?, accounts(&state)?);
    let caller = signed.caller();
    let ends = voice::approve(
        state.pool(),
        standing,
        accounts,
        &caller,
        &org,
        key,
        &approval,
    )
    .await?;
    Ok(Json(VoiceKeyApproval {
        expires_at: ends.as_secs(),
    }))
}

/// Revoke a voice key.
///
/// An owner ends a voice key that another one replaced, with a device
/// revocation that the organisation's root key signed (section 9.1 of the
/// identity protocol). A repeat answers with the time of the first.
#[utoipa::path(
    post, path = "/{id}/voice-key/revocations", tag = "organisations",
    params(("id" = String, Path, description = "The organisation, 32 hex digits.")),
    request_body = VoiceKeyRevocation,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The voice key is revoked.", body = VoiceKeyRevoked),
        (status = 400, description = "`malformed`, or a format error of the envelope.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`voices_closed`, `forbidden`, `device_too_new`. The \
            envelope is not signed by the organisation's root key (`wrong_signer`, \
            `bad_signature`) or names no voice key of it (`wrong_account`).",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`. `unknown_account`: the organisation has no \
            voice key.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`last_voice_key`: this is the current voice key.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.",
            body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`not_yet_valid`: the revocation is dated in the future.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn revoke_voice_key(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<VoiceKeyRevoked>, Failure> {
    open(&state)?;
    let org = org_id(path)?;
    no_query::<Code>(&signed)?;
    let input: VoiceKeyRevocation = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body is not a valid JSON object with revocation."))?;
    let envelope = base64(&input.revocation)?;
    let (standing, accounts) = (standing(&state)?, accounts(&state)?);
    let caller = signed.caller();
    let at = voice::revoke(state.pool(), standing, accounts, &caller, &org, &envelope).await?;
    Ok(Json(VoiceKeyRevoked {
        recorded_at: at.as_secs(),
    }))
}
