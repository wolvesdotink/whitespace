//! The routes that verify an organisation.

use std::sync::Arc;

use axum::extract::State;
use axum::response::{IntoResponse, Response};
use axum::{Extension, Json};
use ws_core::{AppState, LegalNotice, PathId, Problem, SignedRequest, no_query};
use ws_fetch::Egress;

use super::bodies::{OrganisationView, WebsiteCode, WebsiteInput};
use super::{malformed, org_id, standing, view};
use crate::error::{Code, Failure};
use crate::text;
use crate::verification::{self, Checked, VERIFICATION, WebsiteReader};

/// Set the legal notice.
///
/// An owner says who answers for the organisation. An organisation needs a
/// legal notice before it can be verified. A verified one stays verified,
/// and its page shows the new notice at once.
#[utoipa::path(
    put, path = "/{id}/legal-notice", tag = "organisations",
    params(("id" = String, Path, description = "The organisation, 32 hex digits.")),
    request_body = LegalNotice,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The organisation after the change.", body = OrganisationView),
        (status = 400, description = "`malformed`, `invalid_legal_entity`, \
            `invalid_legal_address`, `invalid_legal_contact`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn set_legal_notice(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<OrganisationView>, Failure> {
    let org = org_id(path)?;
    no_query::<Code>(&signed)?;
    let input: LegalNotice = serde_json::from_slice(signed.body()).map_err(|_| {
        malformed("The body is not a valid JSON object with entity, address and contact.")
    })?;
    let notice = text::legal_notice(&input)?;
    let caller = signed.caller().account();
    let changed =
        verification::set_legal_notice(state.pool(), standing(&state)?, &caller, &org, &notice)
            .await?;
    Ok(Json(view(&state, changed).await?))
}

/// Name the website.
///
/// An owner names the organisation's website and gets the code that proves
/// it, with the address of the file and the name of the TXT record either of
/// which can hold it. The code counts for this
/// organisation and this website only. Another website than before gets a
/// new code and ends the verification. The same one changes nothing and
/// returns its code.
#[utoipa::path(
    put, path = "/{id}/website", tag = "organisations",
    params(("id" = String, Path, description = "The organisation, 32 hex digits.")),
    request_body = WebsiteInput,
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The code and where to put it.", body = WebsiteCode),
        (status = 400, description = "`malformed`, `invalid_website`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The body is too large.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn set_website(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<WebsiteCode>, Failure> {
    let org = org_id(path)?;
    no_query::<Code>(&signed)?;
    let input: WebsiteInput = serde_json::from_slice(signed.body())
        .map_err(|_| malformed("The body is not a valid JSON object with website."))?;
    let website = verification::origin(&input.website)?;
    let caller = signed.caller().account();
    let code =
        verification::set_website(state.pool(), standing(&state)?, &caller, &org, &website).await?;
    Ok(Json(WebsiteCode {
        file: format!("{website}{}", VERIFICATION.file),
        record: format!(
            "{}.{}",
            VERIFICATION.record,
            website.trim_start_matches("https://")
        ),
        website,
        code,
    }))
}

/// Check the website now.
///
/// The hub fetches the file from the website of the organisation and asks its
/// DNS for the TXT record. If one of them holds the code, the organisation is
/// verified and its page is public, unless a moderator removed it. A refusal
/// speaks of the file alone. An organisation that is verified already is not checked again.
#[utoipa::path(
    post, path = "/{id}/website/check", tag = "organisations",
    params(("id" = String, Path, description = "The organisation, 32 hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The organisation is verified.", body = OrganisationView),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`legal_notice_missing`, `website_missing`, \
            `website_changed`: it changed during the check, or `website_held`: the website is \
            the caller's, and the hub verifies no organisation with it now.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.",
            body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "What the owner has to correct: `website_unreachable`, \
            `website_redirects`, `website_file_missing`, `website_file_too_large`, \
            `website_file_wrong`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 429, description = "`rate_limited`: the last check of this organisation \
            started less than a minute ago.",
            body = Problem, content_type = "application/problem+json"),
        (status = 503, description = "`website_check_busy`: the hub checks too many websites.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn check_website(
    State(state): State<AppState>,
    Extension(reader): Extension<Arc<dyn WebsiteReader>>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Response, Failure> {
    let org = org_id(path)?;
    no_query::<Code>(&signed)?;
    let caller = signed.caller().account();
    // The hub sets one in every case. Another binary has nothing to confine.
    let egress = state.extension::<Egress>().cloned().unwrap_or_default();
    let standing = standing(&state)?;
    let checked =
        verification::check(state.pool(), standing, &*reader, &egress, &caller, &org).await?;
    Ok(match checked {
        Checked::Verified(org) => Json(view(&state, *org).await?).into_response(),
        Checked::TooSoon(refusal) => refusal.into_response(),
    })
}

/// Take the page off the public.
///
/// An owner ends the verification. The page is its members' alone from then on,
/// as after a verification that ended because the code was gone. The website and
/// its code stay, so a check of the website brings the page back. Changes nothing
/// if the organisation is not verified.
#[utoipa::path(
    delete, path = "/{id}/website/verification", tag = "organisations",
    params(("id" = String, Path, description = "The organisation, 32 hex digits.")),
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The organisation after the change.", body = OrganisationView),
        (status = 400, description = "`malformed`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 401, description = "The signature is missing or was refused.",
            body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`forbidden`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 404, description = "`not_found`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 410, description = "`account_deleted`.",
            body = Problem, content_type = "application/problem+json"),
        (status = 413, description = "The request has a body.",
            body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(super) async fn end_verification(
    State(state): State<AppState>,
    path: PathId,
    signed: SignedRequest,
) -> Result<Json<OrganisationView>, Failure> {
    let org = org_id(path)?;
    no_query::<Code>(&signed)?;
    let caller = signed.caller().account();
    let changed = verification::end(state.pool(), standing(&state)?, &caller, &org).await?;
    Ok(Json(view(&state, changed).await?))
}
