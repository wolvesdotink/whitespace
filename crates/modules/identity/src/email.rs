//! The routes for the email address of an account: section 7 of
//! `docs/decisions/0016-sign-in.md`.
//!
//! A hub without the key for addresses answers all of them with 503
//! `email_unavailable`.

use axum::body::Bytes;
use axum::extract::State;
use axum::http::StatusCode;
use axum::response::Response;
use axum::{Extension, Json};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use utoipa::ToSchema;
use ws_core::{AppState, Problem, SignedRequest};
use ws_protocol::AccountId;
use ws_protocol::identity::SignedRecoveryConsent;

use crate::email_key::{Address, EmailKey, Language};
use crate::env::Env;
use crate::error::{Code, Failure, Place};
use crate::routes::{Shared, envelope, json, malformed, refused};
use crate::store::emails::{self, DAY, NewConsent};
use crate::text;
use crate::verifier::IdentityVerifier;

const REFUSED: &str = "The request is not signed, or the signature was refused.";
const CLOSED: &str = "`email_unavailable`: this hub keeps no email addresses.";
const NAMES: &str = "`device_too_new`, `device_paused`: the device signed in less than 14 days \
                     ago, or somebody blocked it.";

/// The email address of the caller's account.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct EmailView {
    /// Null without one.
    pub email: Option<EmailAddress>,
    /// What the account's root key said last of the address and of the way back,
    /// a signed envelope of structure type 28 in base64url without padding. Null
    /// if the current root key said nothing yet.
    pub consent: Option<String>,
    /// The day the hub took that consent, in days since 1 January 1970, UTC. Null
    /// without one, and for one from before the hub kept the day.
    pub consented_on: Option<u64>,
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
    /// The salt of the hash in the consent, 32 bytes in base64url without
    /// padding. Whoever has both can try addresses, so it goes nowhere else.
    pub salt: String,
}

impl EmailView {
    /// What the hub holds of `account`.
    pub(crate) async fn read(
        conn: &mut PgConnection,
        account: &AccountId,
        key: Option<&EmailKey>,
    ) -> Result<Self, Failure> {
        let (held, consent) = emails::read(conn, account, key).await?;
        let taken_at = consent.as_ref().and_then(|(_, taken_at)| *taken_at);
        Ok(Self {
            email: held.map(|held| EmailAddress {
                address: held.address.typed().to_owned(),
                language: held.address.language(),
                confirmed_on: held.confirmed_at / DAY,
                salt: text::base64(&held.salt),
            }),
            consent: consent.map(|(envelope, _)| text::base64(&envelope)),
            consented_on: taken_at.map(|at| at / DAY),
        })
    }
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

/// What the root key says of the address of the account.
#[derive(Clone, Serialize, Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NewEmail {
    /// The consent, a signed envelope of structure type 28 in base64url without
    /// padding: no address, an address for notices only, or one that opens the
    /// way back.
    pub consent: String,
    /// The salt of the hash in the consent, 32 bytes in base64url without
    /// padding. Not with a consent for no address.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub salt: Option<String>,
    /// The 8 digits from the last mail, for a new address. Without them the
    /// account keeps the address it has, and only the choice changes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

/// The parsed consent with its salt.
pub(crate) fn read_consent(consent: &str, salt: Option<&str>) -> Result<NewConsent, Failure> {
    let salt = salt.map(|salt| {
        text::parse_base64(salt)
            .and_then(|salt| salt.try_into().ok())
            .ok_or_else(|| malformed("A salt is 32 bytes in base64url without padding."))
    });
    let consent = SignedRecoveryConsent::from_bytes(&envelope(consent, "consent")?)
        .map_err(|err| Failure::protocol(err, Place::Content, "consent"))?;
    Ok(NewConsent {
        consent,
        salt: salt.transpose()?,
    })
}

pub(crate) fn key(env: &Env) -> Result<&EmailKey, Failure> {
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
    readable(&new.address, new.language)
}

/// The address `typed`, to find an account by. No mail goes there because of
/// it, so its language says nothing.
pub(crate) fn address_of(typed: &str) -> Result<Address, Failure> {
    readable(typed, Language::English)
}

fn readable(typed: &str, language: Language) -> Result<Address, Failure> {
    Address::read(typed, language).ok_or_else(|| {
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
        (status = 200, description = "The address, the consent and the day on which the hub took it, each of them or null.", body = EmailView),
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
    let view = EmailView::read(&mut conn, &account, Some(key)).await?;
    Ok(Json(view))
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

/// Set, change or remove the email address of your account.
///
/// The account's root key signs which address it has and whether that address
/// opens the way back (section 23.1 of the identity protocol). The hub takes
/// nothing else, so it cannot give the account an address by itself.
///
/// With the code from the last mail the account gets the address to which it
/// went. Without a code it keeps its address, and the consent says anew what for,
/// or that it has none. The address that the account had gets a notice if it goes,
/// and if it opens the way back from now on or no longer. The other devices of the
/// account are woken. After a lost answer, send the same consent again: it
/// succeeds and changes nothing.
#[utoipa::path(
    put, path = "/email", tag = "identity",
    request_body = NewEmail,
    security(("whitespace_signature" = [])),
    responses(
        (status = 204, description = "The hub goes by this consent now."),
        (status = 400, description = "`malformed`, also for a consent for an address without a salt or one for none with a salt or a code. Every code for an envelope that does not parse.", body = Problem, content_type = "application/problem+json"),
        (status = 401, description = REFUSED, body = Problem, content_type = "application/problem+json"),
        (status = 403, description = "`email_code_wrong`: this is not the code that went out last. `wrong_signer`, `bad_signature`, `wrong_account`, `wrong_audience`: the consent is not one of this account's root key for this hub. `device_too_new`, `device_paused`: as for asking for a code.", body = Problem, content_type = "application/problem+json"),
        (status = 409, description = "`email_code_over`: the account waits for no code. The last one was used, is older than 10 minutes, or was wrong 5 times. `email_consent_wrong`: the hash in the consent is not that of the address. `broken_chain`: the hub holds a consent with this number or a higher one. Read them again.", body = Problem, content_type = "application/problem+json"),
        (status = 422, description = "`not_yet_valid`: the consent is dated more than 300 seconds ahead.", body = Problem, content_type = "application/problem+json"),
        (status = 503, description = CLOSED, body = Problem, content_type = "application/problem+json"),
    ),
)]
pub(crate) async fn put_email(
    State(state): State<AppState>,
    Extension(shared): Extension<Shared>,
    signed: SignedRequest,
) -> Result<StatusCode, Response> {
    let taken = async {
        let key = key(&shared.env)?;
        let new: NewEmail = json(signed.body())?;
        let consent = read_consent(&new.consent, new.salt.as_deref())?;
        let audience = IdentityVerifier::of(&state)?.audience();
        let (new, hub) = ((&consent, new.code.as_deref()), (&audience, key));
        emails::put(state.pool(), &signed.caller(), new, hub, &shared.env).await
    };
    taken.await.map_err(refused)?;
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
