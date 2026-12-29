//! The routes with which an owner decides about the organisation's keys.

use std::sync::Arc;

use axum::extract::State;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use ws_core::{AppState, PathId, Problem, SignedRequest, VoicesOpen, no_query, parse_hex};
use ws_fetch::Egress;
use ws_protocol::KeyId;

use super::bodies::{
    RootKeyChangeInput, RootKeyRecorded, VoiceKeyApproval, VoiceKeyInput, VoiceKeyRevocation,
    VoiceKeyRevoked,
};
use super::{accounts, malformed, org_id, standing};
use crate::error::{Code, Failure};
use crate::verification::WebsiteReader;
use crate::voice::{self, Approval};

/// Refuses everybody while no organisation of the hub has a voice.
pub(super) fn open(state: &AppState) -> Result<(), Failure> {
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
            ML-DSA-87. `over_limit`: the organisation has 1024 voice keys that no root key \
            change ended.",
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

/// Change the root key of an organisation.
///
/// An owner gives the organisation another root key (section 20.6 of the
/// identity protocol). The old root key signs a planned change too. A
/// replacement, for one that is lost or stolen, has the signature of the new
/// root key alone, so the hub first looks for the code of the new one at the
/// organisation's website: the six groups of five digits of section 20.5,
/// with single spaces between them, as the only content of the file
/// `/.well-known/whitespace-root-key.txt` or as a TXT record of the name
/// `_whitespace-root-key` under that of the website. It holds at once, and
/// every owner and admin gets a notification. A repeat answers with the time
/// of the first. One account has the hub look at a website once a minute for
/// this, and gets `rate_limited` before.
#[utoipa::path(
    post, path = "/{id}/root-key-changes", tag = "organisations",
    params(("id" = String, Path, description = "The organisation, 32 hex digits.")),
    request_body = RootKeyChangeInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 201, description = "The organisation has the new root key.",
            body = RootKeyRecorded),
        (status = 200, description = "The hub recorded this change before.",
            body = RootKeyRecorded),
        (status = 400, description = "`malformed`, or a format error of the envelope.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`voices_closed`, `forbidden`, `device_too_new`, \
            `account_suspended`. `device_paused`: a revocation of the device that asks waits. \
            `wrong_signer`: the change does not replace the current root key. \
            `bad_signature`: a signature of it does not verify. `wrong_account`: it names \
            another organisation, or a key id that is not a voice key of this one. \
            `wrong_audience`: it names another hub.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`. `unknown_account`: the organisation has no \
            root key.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`broken_chain`: the change does not name the last one. \
            `root_key_in_use`: the new root key has an account, or had one. \
            `voice_key_replaced`: the change does not keep the current voice key alone, or \
            leaves another one out. `root_key_changes_over`: the organisation has 24 changes, \
            for a planned one, or 32. For a replacement: `website_unproven`: no website \
            verifies the organisation. `website_too_new`: the hub has known the website as the \
            organisation's for less than 14 days. `website_changed`: it changed during the \
            check.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.",
            body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`not_yet_valid`: the change is dated in the future. \
            `expired`: it was signed more than a day ago. What the website has to correct for \
            a replacement: `website_unreachable`, `website_redirects`, \
            `website_file_missing`, `website_file_too_large`, `website_file_wrong`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 429, description = "`rate_limited`: the hub looked at a website for this \
            account less than a minute ago.",
            body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`website_check_busy`: the hub checks too many websites.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn change_organisation_root_key(
    State(state): State<AppState>,
    Extension(reader): Extension<Arc<dyn WebsiteReader>>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    open(&state)?;
    let org = org_id(path)?;
    no_query::<Code>(&signed)?;
    let input: RootKeyChangeInput = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body is not a valid JSON object with change."))?;
    let envelope = base64(&input.change)?;
    let egress = state.extension::<Egress>().cloned().unwrap_or_default();
    let holders = (standing(&state)?, accounts(&state)?);
    let websites = (&*reader, &egress);
    let caller = signed.caller();
    let changed =
        voice::change_root_key(&state, holders, websites, &caller, &org, &envelope).await?;
    let changed = match changed {
        Ok(changed) => changed,
        Err(too_soon) => return Ok(too_soon.into_response()),
    };
    let status = if changed.new {
        StatusCode::CREATED
    } else {
        StatusCode::OK
    };
    let recorded_at = changed.recorded_at.as_secs();
    Ok((status, Json(RootKeyRecorded { recorded_at })).into_response())
}
