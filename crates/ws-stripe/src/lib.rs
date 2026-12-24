//! [`Stripe`]: what the payments module asks of a payment provider, over
//! Stripe's HTTP interface, version 1, as [`API_VERSION`] documents it.
//!
//! # What leaves the hub
//!
//! Requests to the one base the client was built with, over TLS 1.3 against
//! the system's roots, with the [`SecretKey`] in the `Authorization` header.
//! No redirect is followed.
//!
//! # What counts as an answer
//!
//! The answer is bytes from strangers. Only a `200` that holds the fields the
//! hub reads, with amounts in range and a currency it knows, is one; unknown
//! fields are ignored, and an unknown state becomes the state that makes the
//! hub read again or tell staff. Of an error only Stripe's code for it is
//! kept, never its sentence, which can name a person.

// Bytes from strangers reach this crate. In code outside tests, no index,
// slice, arithmetic, cast or call in the lists of clippy.toml may panic or
// wrap: use get, checked_*, try_from and iterators. See docs/engineering.md,
// "Types that refuse wrong states".
#![cfg_attr(
    not(test),
    warn(
        clippy::indexing_slicing,
        clippy::arithmetic_side_effects,
        clippy::cast_possible_truncation,
        clippy::cast_sign_loss,
        clippy::cast_possible_wrap,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic,
        clippy::unreachable,
        clippy::string_slice,
        clippy::disallowed_methods,
        clippy::disallowed_macros
    )
)]

mod act;
mod model;
mod monthly;
mod provider;
mod read;
mod webhook;

use std::fmt::{self, Write as _};
use std::time::Duration;

use bytes::Bytes;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::Value;
use tokio::time::Instant;
use ws_core::{BalanceOwner, ConnectedAccountId, ProviderError};
use ws_fetch::{Answer, FetchError, HubClient, Method};
use zeroize::Zeroizing;

pub use crate::webhook::{MAX_AGE, WebhookSecret};

/// Where Stripe answers.
pub const API: &str = "https://api.stripe.com";

/// The version of the interface that every request names. The webhook endpoint
/// at Stripe has to be set to the same one.
pub const API_VERSION: &str = "2026-12-16.endive";

/// The largest answer the client reads. A page of ten disputes stays below it,
/// each with the 150,000 characters of evidence that Stripe takes, in German
/// or English.
pub const MAX_ANSWER_LEN: usize = 4 * 1024 * 1024;

/// The time limit on one call, every request it takes included. The
/// payments module gives up on a call after the same time.
const CALL_TIME: Duration = Duration::from_secs(30);

/// Whether money moves.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// A sandbox: no card is charged.
    Test,
    /// Real money.
    Live,
}

/// A secret or a restricted key of a Stripe account. It never prints.
pub struct SecretKey {
    bearer: Zeroizing<String>,
    mode: Mode,
}

impl SecretKey {
    /// The key `text`, which says itself whether it is a live one.
    ///
    /// # Errors
    ///
    /// [`SetupError::Key`], without the text, if it is no key for servers.
    pub fn new(text: &str) -> Result<Self, SetupError> {
        let starts = |kinds: [&str; 2]| kinds.iter().any(|kind| text.starts_with(kind));
        let mode = if starts(["sk_test_", "rk_test_"]) {
            Mode::Test
        } else if starts(["sk_live_", "rk_live_"]) {
            Mode::Live
        } else {
            return Err(SetupError::Key);
        };
        if !is_word(text) {
            return Err(SetupError::Key);
        }
        let bearer = Zeroizing::new(format!("Bearer {text}"));
        Ok(Self { bearer, mode })
    }

    /// Whether the key moves real money.
    pub fn mode(&self) -> Mode {
        self.mode
    }
}

impl fmt::Debug for SecretKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SecretKey({:?}, <redacted>)", self.mode)
    }
}

/// A setting the client cannot use. No variant holds a secret.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SetupError {
    /// The key is not one of Stripe's for servers.
    #[error("the key does not begin with sk_test_, rk_test_, sk_live_ or rk_live_")]
    Key,
    /// The webhook secret is none of Stripe's.
    #[error("the webhook secret does not begin with whsec_")]
    WebhookSecret,
    /// The base or the system's certificate roots are not usable.
    #[error("{0}")]
    Client(FetchError),
}

/// Asks Stripe, one connection per request.
pub struct Stripe {
    client: HubClient,
    key: SecretKey,
    webhook_secrets: Vec<WebhookSecret>,
}

impl Stripe {
    /// A client for the account of `key`, which takes events signed with one
    /// of `webhook_secrets`. The endpoint for the platform's own events and
    /// the one for those of connected accounts have a secret each, and Stripe
    /// signs with two while one replaces another. It reads the system's
    /// certificate roots from disk.
    ///
    /// # Errors
    ///
    /// [`SetupError::Client`] if the system holds no certificate root.
    pub fn new(key: SecretKey, webhook_secrets: Vec<WebhookSecret>) -> Result<Self, SetupError> {
        Self::with_base(API, key, webhook_secrets)
    }

    /// As [`Stripe::new`], for the server at `base`, which is `https`, or
    /// `http` to a loopback address, as for [`HubClient::new`].
    ///
    /// # Errors
    ///
    /// [`SetupError::Client`] also for any other base.
    pub fn with_base(
        base: &str,
        key: SecretKey,
        webhook_secrets: Vec<WebhookSecret>,
    ) -> Result<Self, SetupError> {
        let client = HubClient::new(base).map_err(SetupError::Client)?;
        Ok(Self {
            client,
            key,
            webhook_secrets,
        })
    }

    /// Reads `path`, on the account of `owner` if there is one.
    async fn get<T: DeserializeOwned>(
        &self,
        path: &str,
        owner: Option<&ConnectedAccountId>,
        deadline: Instant,
    ) -> Result<T, ProviderError> {
        self.ask(Method::GET, path, owner, Vec::new(), Bytes::new(), deadline)
            .await
    }

    /// Sends `form` to `path`, on the account of `owner` if there is one. Under a key, Stripe answers a repeat with its
    /// first answer.
    async fn post<T: DeserializeOwned>(
        &self,
        path: &str,
        owner: Option<&ConnectedAccountId>,
        form: Form,
        idempotency_key: Option<&str>,
        deadline: Instant,
    ) -> Result<T, ProviderError> {
        let mut headers = vec![("content-type", "application/x-www-form-urlencoded")];
        if let Some(key) = idempotency_key {
            headers.push(("idempotency-key", key));
        }
        self.ask(
            Method::POST,
            path,
            owner,
            headers,
            Bytes::from(form.0),
            deadline,
        )
        .await
    }

    async fn delete<T: DeserializeOwned>(
        &self,
        path: &str,
        deadline: Instant,
    ) -> Result<T, ProviderError> {
        self.ask(
            Method::DELETE,
            path,
            None,
            Vec::new(),
            Bytes::new(),
            deadline,
        )
        .await
    }

    async fn ask<T: DeserializeOwned>(
        &self,
        method: Method,
        path: &str,
        owner: Option<&ConnectedAccountId>,
        mut headers: Vec<(&str, &str)>,
        body: Bytes,
        deadline: Instant,
    ) -> Result<T, ProviderError> {
        headers.push(("authorization", self.key.bearer.as_str()));
        headers.push(("stripe-version", API_VERSION));
        if let Some(owner) = owner {
            headers.push(("stripe-account", owner.as_str()));
        }
        let sent = self
            .client
            .send(method, path, &headers, body, MAX_ANSWER_LEN, deadline);
        read(sent.await)
    }

    /// Every object of the list at `path`, whose query ends with the `limit`
    /// of a page. What Stripe adds meanwhile stands before the first page and
    /// is left out: the next call lists it.
    async fn list<T: DeserializeOwned>(
        &self,
        path: &str,
        owner: Option<&ConnectedAccountId>,
        deadline: Instant,
    ) -> Result<Vec<T>, ProviderError> {
        let mut found = Vec::new();
        let mut after = String::new();
        loop {
            let page = format!("{path}{after}");
            let page: Page = self.get(&page, owner, deadline).await?;
            let last = page.data.last().and_then(|last| last.get("id")?.as_str());
            let last = last.map(str::to_owned);
            for object in page.data {
                found.push(serde_json::from_value(object).map_err(|_| malformed())?);
            }
            if !page.has_more {
                return Ok(found);
            }
            let last = last.ok_or_else(malformed)?;
            after = format!("&starting_after={}", word(&last)?);
        }
    }
}

impl fmt::Debug for Stripe {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut shown = f.debug_struct("Stripe");
        shown.field("key", &self.key).finish_non_exhaustive()
    }
}

/// The account a call about `owner` runs on, if it is not the platform's.
fn on(owner: &BalanceOwner) -> Option<&ConnectedAccountId> {
    match owner {
        BalanceOwner::Platform => None,
        BalanceOwner::Connected(account) => Some(account),
    }
}

/// The fields of a request, in the order they are given.
#[derive(Default)]
struct Form(String);

impl Form {
    /// Adds a field. `name` comes from the code of this crate, `value` from
    /// anywhere.
    fn with(mut self, name: &str, value: &str) -> Self {
        if !self.0.is_empty() {
            self.0.push('&');
        }
        self.0.push_str(name);
        self.0.push('=');
        for byte in value.bytes() {
            if byte.is_ascii_alphanumeric() || b"-._~".contains(&byte) {
                self.0.push(char::from(byte));
            } else {
                // Writing to a string cannot fail.
                let _ = write!(self.0, "%{byte:02X}");
            }
        }
        self
    }
}

/// A page of a list. The `id` of its last object says where the next begins.
#[derive(Deserialize)]
struct Page {
    data: Vec<Value>,
    has_more: bool,
}

/// When a call that begins now has to be over.
fn in_time() -> Instant {
    let now = Instant::now();
    now.checked_add(CALL_TIME).unwrap_or(now)
}

/// The object an answer holds, or what its failure means for the caller:
/// refused, or unknown, which includes everything that is no answer of
/// Stripe's.
fn read<T: DeserializeOwned>(answer: Result<Answer, FetchError>) -> Result<T, ProviderError> {
    let unknown = |why: String| Err(ProviderError::Transient(why));
    let answer = match answer {
        Ok(answer) => answer,
        Err(error) => return unknown(error.code().to_owned()),
    };
    if answer.status == 200 {
        return serde_json::from_slice(&answer.body).map_err(|_| malformed());
    }
    // A proxy's page says nothing about the call, whatever its status is.
    let Ok(Failed { error }) = serde_json::from_slice(&answer.body) else {
        return unknown(answer.status.to_string());
    };
    let code = error.code.filter(|code| is_word(code)).unwrap_or_default();
    let said = format!("{} {code}", answer.status);
    match answer.status {
        400 | 402 if error.kind == "idempotency_error" => Err(ProviderError::IdempotencyConflict),
        400 | 402 => Err(ProviderError::Refused(said)),
        // What another account holds, or one that left the platform.
        403 if code == "account_invalid" => Err(ProviderError::NotFound),
        404 => Err(ProviderError::NotFound),
        // A key without the right, a busy key or limit, a server's error: the
        // same call can succeed once that is over.
        _ => unknown(said),
    }
}

#[derive(Deserialize)]
struct Failed {
    error: Failure,
}

#[derive(Deserialize)]
struct Failure {
    #[serde(rename = "type")]
    kind: String,
    code: Option<String>,
}

/// An answer that does not hold what Stripe documents. What was asked for may
/// have happened.
fn malformed() -> ProviderError {
    ProviderError::Transient("the answer is not what Stripe documents".to_owned())
}

/// What Stripe answered, if it is about what the hub asked for. Otherwise
/// nobody can say what became of the call.
fn same<T>(is_same: bool, answered: T) -> Result<T, ProviderError> {
    is_same.then_some(answered).ok_or_else(malformed)
}

/// Whether `text` is made of what Stripe's ids and codes are made of, so it
/// can stand in a path and in a log.
fn is_word(text: &str) -> bool {
    let is_fine = |byte: u8| byte.is_ascii_alphanumeric() || byte == b'_';
    (1..=255).contains(&text.len()) && text.bytes().all(is_fine)
}

/// An id to put into a path. One that Stripe cannot have made names nothing.
fn word(id: &str) -> Result<&str, ProviderError> {
    is_word(id).then_some(id).ok_or(ProviderError::NotFound)
}
