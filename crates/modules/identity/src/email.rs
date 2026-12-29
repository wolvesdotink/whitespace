//! The routes for the email address of an account: section 7 of
//! `docs/decisions/0016-sign-in.md`.
//!
//! A hub without the key for addresses answers all of them with 503
//! `email_unavailable`. No hub has it yet: the API server reads no setting for
//! it until a change of the address is signed by the root key.

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;
use ws_core::{AppState, Problem, SignedRequest};

use crate::email_key::{Address, EmailKey, Language};
use crate::env::Env;
use crate::error::{Code, Failure, Place};
use crate::routes::{Shared, json, refused};
use crate::store::emails::{self, DAY};

const REFUSED: &str = "The request is not signed, or the signature was refused.";
const CLOSED: &str = "`email_unavailable`: this hub keeps no email addresses.";
const NAMES: &str = "`device_too_new`, `device_paused`: the device signed in less than 14 days \
                     ago, or somebody blocked it.";

/// The email address of the caller's account.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct EmailView {
    /// Null without one.
    pub email: Option<EmailAddress>,
}

/// An address that the account confirmed.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct EmailAddress {
    /// As the person typed it.
    pub address: String,
    /// The language of the mails.
    pub language: Language,
    /// The day it was confirmed, in days since 1 January 1970, UTC.
    pub confirmed_on: u64,
}

/// Where a code goes.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewEmailCode {
    /// The address, at most 254 bytes.
    pub address: String,
    /// The language of the mails.
    pub language: Language,
}

/// The code from the last mail.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct EmailConfirmation {
    /// 8 digits.
    pub code: String,
}

fn key(env: &Env) -> Result<&EmailKey, Failure> {
    env.email_key().ok_or_else(|| {
        Failure::refuse(
            Code::EmailUnavailable,
            Place::Content,
            "This hub keeps no email addresses.",
        )
    })
}

fn address(body: &[u8]) -> Result<Address, Failure> {
    let new: NewEmailCode = json(body)?;
    Address::read(&new.address, new.language).ok_or_else(|| {
        Failure::refuse(
            Code::EmailInvalid,
            Place::Content,
            "No mail can go to this address.",
        )
    })
}

/// Read the email address of your account.
///
/// Not for a paused device: whoever paused it may have lost it to somebody, and
/// the address names the mailbox to break into next.
#[utoipa::path(
    get, path = "/email", tag = "identity",
    security(("whitespace_signature" = [])),
    responses(
        (status = 200, description = "The address, or null.", body = EmailView),
        (status = 401, description = REFUSED, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`device_paused`: somebody blocked the device.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = CLOSED, body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(crate) async fn get_email(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    signed: SignedRequest,
) -> Result<Json<EmailView>, Problem> {
    let key = key(&shared.env)?;
    let mut conn = state.pool().acquire().await.map_err(Failure::from)?;
    let account = signed.caller().account();
    let held = emails::address(&mut conn, &account, Some(key)).await?;
    Ok(Json(EmailView {
        email: held.map(|(address, confirmed_at)| EmailAddress {
            address: address.typed().to_owned(),
            language: address.language(),
            confirmed_on: confirmed_at / DAY,
        }),
    }))
}

/// Ask for a code to an address that your account shall have.
///
/// The hub sends 8 digits that hold for 10 minutes and 5 tries. They end the
/// ones before.
#[utoipa::path(
    post, path = "/email/codes", tag = "identity",
    request_body = NewEmailCode,
    security(("whitespace_signature" = [])),
    responses(
        (status = 202, description = "The mail is on its way."),
        (status = 400, description = "`malformed`, or `email_invalid`: no mail can go to this address.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = REFUSED, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = NAMES, body = Problem, content_type = "application/problem+json"),
        (status = 429, description = "`rate_limited`: the account got 3 codes in this hour or 5 in this day.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = CLOSED, body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(crate) async fn ask_code(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    signed: SignedRequest,
) -> Result<StatusCode, Response> {
    let asked = async {
        let key = key(&shared.env)?;
        let address = address(signed.body())?;
        emails::ask(state.pool(), &signed.caller(), &address, key, &shared.env).await
    };
    asked.await.map_err(refused)?;
    Ok(StatusCode::ACCEPTED)
}

/// Give your account the address to which the last code went.
///
/// The address before gets a notice. A repeat succeeds and changes nothing.
#[utoipa::path(
    put, path = "/email", tag = "identity",
    request_body = EmailConfirmation,
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The account has the address."),
        (status = 400, description = "`malformed`.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = REFUSED, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`email_code_wrong`: this is not the code that went out last. `device_too_new`, `device_paused`: as for asking for one.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`email_code_over`: the account waits for no code. The last one was used, is older than 10 minutes, or was wrong 5 times.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = CLOSED, body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(crate) async fn put_email(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    signed: SignedRequest,
) -> Result<StatusCode, Response> {
    let confirmed = async {
        let key = key(&shared.env)?;
        let new: EmailConfirmation = json(signed.body())?;
        emails::confirm(state.pool(), &signed.caller(), &new.code, key, &shared.env).await
    };
    confirmed.await.map_err(refused)?;
    Ok(StatusCode::NO_CONTENT)
}

/// Say that you cannot get into your account.
///
/// The answer is the same whether or not an account has the address, and
/// whether or not a mail goes out. Only the mailbox learns more. An address
/// gets 3 mails in an hour and 10 in a day this way.
#[utoipa::path(
    post, path = "/email-requests", tag = "identity",
    request_body = NewEmailCode,
    responses(
        (status = 202, description = "If the address got no more than its share, a mail is on its way."),
        (status = 400, description = "`malformed`, or `email_invalid`: no mail can go to this address.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = CLOSED, body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(crate) async fn ask_way_back(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    body: Bytes,
) -> Result<StatusCode, Problem> {
    let key = key(&shared.env)?;
    let address = address(&body)?;
    emails::ask_unsigned(state.pool(), &address, key, &shared.env).await?;
    Ok(StatusCode::ACCEPTED)
}
