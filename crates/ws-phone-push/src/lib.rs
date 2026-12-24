//! Wakes the phone app through the push service of its platform:
//! [`ApplePush`] and [`GooglePush`], each a
//! [`PushProvider`](ws_core::PushProvider).
//!
//! A closed app shows nothing by itself, so each push asks the phone to
//! show a text. The hub sends only the names of two texts of the app, which
//! follow from what the account chose and not from what happened. The README says what an operator sets up and
//! what each answer means. The hosts are constants: a client names only a
//! token, which `accepts` checks.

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

mod apple;
mod google;
#[cfg(test)]
mod tests;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use rustls_pki_types::PrivatePkcs8KeyDer;
use rustls_pki_types::pem::PemObject;
use serde_json::Value;
use tracing::error;
use ws_core::{PushError, PushText};
use zeroize::Zeroizing;

pub use apple::ApplePush;
use apple::TOO_MANY_TOKENS;
pub use google::GooglePush;

/// The names of the app's title and body for `text`, which its translations
/// define.
const fn names(text: PushText) -> (&'static str, &'static str) {
    match text {
        PushText::SignIn => ("push_title", "push_body"),
        PushText::News => ("push_news_title", "push_news_body"),
    }
}

/// How long a service keeps a push for a phone that is offline: the 14 days
/// a new sign-in leaves its owner to notice it.
const KEPT_SECS: u64 = 14 * 24 * 3600;

/// One name for every push, so that the next replaces one that waits.
const COLLAPSE: &str = "wake";

/// The time of one push, below the 30 seconds the notifications module
/// gives it.
const PUSH_TIME: Duration = Duration::from_secs(20);

/// The most of an answer that is read: one holds an access token.
const MAX_ANSWER: usize = 16 * 1024;

/// A setting a sender cannot use.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvalidSetting {
    /// The environment variable.
    pub var: &'static str,
    /// What is wrong with it, without its value.
    pub reason: &'static str,
}

fn failed(why: impl Into<String>) -> PushError {
    PushError(why.into())
}

/// The error for an answer that keeps the target, with its word if the
/// sender knows it. What may come from the settings is logged for the
/// operator. A phone that got too many pushes says nothing of the hub.
fn refusal(service: &str, status: u16, reason: Option<&'static str>) -> PushError {
    let reason = reason.unwrap_or("no known reason");
    if (400..500).contains(&status) && (status != 429 || reason == TOO_MANY_TOKENS) {
        error!(
            service,
            status, reason, "a push service refuses this hub's settings, or one phone's address"
        );
    }
    failed(format!("status {status}, {reason}"))
}

/// The private key in a PEM file.
fn private_key(file: &[u8]) -> Option<PrivatePkcs8KeyDer<'static>> {
    PrivatePkcs8KeyDer::from_pem_slice(file).ok()
}

/// The key file that a setting holds in base64.
fn key_file(setting: &str) -> Option<Zeroizing<Vec<u8>>> {
    STANDARD.decode(setting).ok().map(Zeroizing::new)
}

/// Seconds since the Unix epoch.
fn now() -> Result<u64, PushError> {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    now.map(|time| time.as_secs())
        .map_err(|_| failed("the clock"))
}

/// A JSON Web Token (RFC 7519) that `sign` signs.
fn token(
    header: &Value,
    claims: &Value,
    sign: impl FnOnce(&[u8]) -> Option<Vec<u8>>,
) -> Result<String, PushError> {
    let part = |value: &Value| URL_SAFE_NO_PAD.encode(value.to_string());
    let text = format!("{}.{}", part(header), part(claims));
    let signature = sign(text.as_bytes()).ok_or_else(|| failed("signing"))?;
    Ok(format!("{text}.{}", URL_SAFE_NO_PAD.encode(signature)))
}
