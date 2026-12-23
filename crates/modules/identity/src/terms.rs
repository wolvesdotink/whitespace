//! The operator's terms: which texts the hub serves now, and what the
//! person who creates an account accepted.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use utoipa::ToSchema;
use ws_core::{AppState, SignableRequest};
use ws_protocol::AccountId;
use ws_protocol::identity::SIGNATURE_HEADER;

use crate::error::{Code, Failure, Place};
use crate::store;
use crate::text;

/// How old a person must be to have an account, as the app's sentence says.
const MINIMUM_AGE: u8 = 16;

/// The largest creation request the hub keeps. A certificate with eight
/// full extensions takes about 20 KiB in it.
const MAX_REQUEST_BODY: usize = 32 * 1024;

/// The texts of the terms the hub serves now, by their version. With this
/// extension in its [`AppState`] the hub creates an account only for a
/// person who accepted one of them.
#[derive(Debug, Clone)]
pub struct CurrentTerms(BTreeMap<String, String>);

impl CurrentTerms {
    /// `bodies` are those of the answers to `GET /legal/terms/{language}`.
    pub fn new(bodies: impl IntoIterator<Item = String>) -> Self {
        let versioned = |body: String| (text::hex(&Sha256::digest(&body)), body);
        Self(bodies.into_iter().map(versioned).collect())
    }
}

/// What the person who creates an account agreed to.
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct TermsAcceptance {
    /// The SHA-256 of the whole body of the hub's answer to
    /// `GET /legal/terms/{language}` that the person was shown, 64 lowercase
    /// hex digits. The app computes it from that answer.
    pub version: String,
    /// The age, in years, that the person confirmed to have reached.
    #[schema(example = 16)]
    pub minimum_age: u8,
}

/// Refuses a creation request that the hub cannot keep as the proof of what
/// it accepts: it stores the body and the signature, so nothing else that
/// the signature covers may vary.
pub(crate) fn check_keepable(request: &SignableRequest) -> Result<(), Failure> {
    let refuse = |code, detail: String| Err(Failure::refuse(code, Place::Content, detail));
    if !request.unverified().query.is_empty() {
        return refuse(Code::Malformed, "This route takes no query.".to_owned());
    }
    if request.body().len() > MAX_REQUEST_BODY {
        let detail = format!("The body is longer than {MAX_REQUEST_BODY} bytes.");
        return refuse(Code::OverLimit, detail);
    }
    Ok(())
}

/// The versions of the terms the hub serves now, unless `account` accepted one
/// of them: then, and on a hub without terms, none.
pub(crate) async fn changed(state: &AppState, account: &AccountId) -> Result<Vec<String>, Failure> {
    let Some(CurrentTerms(current)) = state.extension::<CurrentTerms>() else {
        return Ok(Vec::new());
    };
    let accepted = store::accepted_terms(state.pool(), account).await?;
    if accepted.is_some_and(|version| current.contains_key(&text::hex(&version))) {
        return Ok(Vec::new());
    }
    Ok(current.keys().cloned().collect())
}

/// An accepted text, with the request that said so.
pub(crate) struct Accepted<'a> {
    pub(crate) text: &'a str,
    pub(crate) minimum_age: u8,
    pub(crate) request_body: &'a [u8],
    pub(crate) request_signature: &'a [u8],
}

/// Checks `acceptance`, which `request` carried, against the terms the hub
/// serves now. `None` if there are none on either side.
pub(crate) fn check<'a>(
    state: &'a AppState,
    acceptance: Option<&TermsAcceptance>,
    request: &'a SignableRequest,
) -> Result<Option<Accepted<'a>>, Failure> {
    let current = state.extension::<CurrentTerms>();
    if current.is_none() && acceptance.is_none() {
        return Ok(None);
    }
    let text = acceptance
        .filter(|acceptance| acceptance.minimum_age == MINIMUM_AGE)
        .and_then(|acceptance| current?.0.get(&acceptance.version))
        .ok_or_else(|| {
            let needed = "An account takes the terms this hub serves now and the age of";
            let detail = format!("{needed} {MINIMUM_AGE}.");
            Failure::refuse(Code::TermsNotCurrent, Place::Content, detail)
        })?;
    let signature = request.headers().get(SIGNATURE_HEADER);
    Ok(Some(Accepted {
        text,
        minimum_age: MINIMUM_AGE,
        request_body: request.body(),
        request_signature: signature
            .ok_or(Failure::Internal("a verified request has no signature"))?
            .as_bytes(),
    }))
}
