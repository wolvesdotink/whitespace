//! Wakes the phone app through the push service of its platform: so far
//! [`ApplePush`], a [`PushProvider`](ws_core::PushProvider) for iPhones.
//!
//! A closed app shows nothing by itself, so each push asks the phone to
//! show a text. The hub sends only the names of two texts of the app, the
//! same whatever happened. The README says what an operator sets up and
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
#[cfg(test)]
mod tests;

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use base64::Engine;
use base64::engine::general_purpose::{STANDARD, URL_SAFE_NO_PAD};
use rustls_pki_types::PrivatePkcs8KeyDer;
use rustls_pki_types::pem::PemObject;
use serde_json::Value;
use ws_core::PushError;
use zeroize::Zeroizing;

pub use apple::ApplePush;

/// The names of the app's two texts, which its translations define.
const TITLE_KEY: &str = "push_title";
const BODY_KEY: &str = "push_body";

/// How long a service keeps a push for a phone that is offline: the 14 days
/// a new sign-in leaves its owner to notice it.
const KEPT_SECS: u64 = 14 * 24 * 3600;

/// One name for every push, so that the next replaces one that waits.
const COLLAPSE: &str = "wake";

/// The time of one push, below the 30 seconds the notifications module
/// gives it.
const PUSH_TIME: Duration = Duration::from_secs(20);

/// The most of an answer that is read: an error is one short word.
const MAX_ANSWER: usize = 4096;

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

/// The private key in a PEM file that a setting holds in base64.
fn private_key(setting: &str) -> Option<PrivatePkcs8KeyDer<'static>> {
    let file = Zeroizing::new(STANDARD.decode(setting).ok()?);
    PrivatePkcs8KeyDer::from_pem_slice(&file).ok()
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
