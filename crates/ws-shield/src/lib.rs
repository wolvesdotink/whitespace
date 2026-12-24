//! Asks Shield, the list of known pictures of child abuse that Project
//! Arachnid of the Canadian Centre for Child Protection keeps, whether it
//! knows a picture. See `docs/decisions/0010-known-images.md`.
//!
//! Only fingerprints leave the hub, one a request: no picture, no content id,
//! no account and no address. The host is a constant. An answer in a form that
//! the README does not name is no answer, so the picture waits for one: it
//! never counts as unknown to the list.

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

#[cfg(test)]
mod tests;

use std::fmt;
use std::time::Duration;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};
use tokio::time::Instant;
use ws_core::{KnownImage, ModerationScanner, ScannerError, ScannerFuture};
use ws_fetch::{FetchError, HubClient};
use zeroize::Zeroizing;

const BASE: &str = "https://shield.projectarachnid.com";

/// The name of the list, as staff read it.
const LIST: &str = "Shield";

/// What Shield calls a picture it does not know.
const UNKNOWN: &str = "no-known-match";

/// The time for all fingerprints of a picture. The media module waits no
/// longer.
const TIME: Duration = Duration::from_secs(10);

/// The most of an answer that is read: one holds what is said of one picture.
const MAX_ANSWER: usize = 16 * 1024;

/// The most characters of a category that are kept. Shield's own have 24.
const MAX_CATEGORY: usize = 64;

/// Why there is no client.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ShieldError {
    /// HTTP Basic ends the user name at its first colon.
    #[error("holds a colon, which no user name can")]
    User,
    /// This system cannot set up HTTPS.
    #[error("needs HTTPS, which this system cannot set up: {0}")]
    Https(#[from] FetchError),
}

/// Shield, with the operator's access. `Debug` shows none of it.
pub struct Shield {
    host: HubClient,
    authorization: Zeroizing<String>,
}

impl fmt::Debug for Shield {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Shield").finish_non_exhaustive()
    }
}

impl Shield {
    /// A client with the user name and the password that Shield gave the
    /// operator. It reads the system's certificate roots and sends nothing.
    ///
    /// # Errors
    ///
    /// The [`ShieldError`]. None quotes a value.
    pub fn new(user: &str, password: &str) -> Result<Self, ShieldError> {
        Self::at(BASE, user, password)
    }

    fn at(base: &str, user: &str, password: &str) -> Result<Self, ShieldError> {
        if user.contains(':') {
            return Err(ShieldError::User);
        }
        let access = Zeroizing::new(format!("{user}:{password}"));
        let encoded = Zeroizing::new(STANDARD.encode(access.as_bytes()));
        Ok(Self {
            host: HubClient::new(base)?,
            authorization: Zeroizing::new(format!("Basic {}", encoded.as_str())),
        })
    }

    async fn ask(
        &self,
        fingerprint: &[u8; 32],
        deadline: Instant,
    ) -> Result<Option<KnownImage>, ScannerError> {
        let hash = STANDARD.encode(fingerprint);
        let body = json!({ "hashes": [&hash] }).to_string();
        let headers = [
            ("content-type", "application/json"),
            ("authorization", self.authorization.as_str()),
        ];
        let sent = self
            .host
            .post("/v1/pdq/", &headers, body.into(), MAX_ANSWER, deadline);
        let answer = sent.await.map_err(|err| ScannerError(err.to_string()))?;
        match answer.status {
            200 => read(&answer.body, &hash).ok_or_else(|| failed("an answer in an unknown form")),
            401 | 403 => Err(failed("it refuses the user name or the password")),
            status => Err(ScannerError(format!("status {status}"))),
        }
    }
}

impl ModerationScanner for Shield {
    fn find<'a>(&'a self, fingerprints: &'a [[u8; 32]]) -> ScannerFuture<'a> {
        Box::pin(async move {
            let deadline = Instant::now().checked_add(TIME);
            let deadline = deadline.ok_or_else(|| failed("the clock"))?;
            for fingerprint in fingerprints {
                let known = self.ask(fingerprint, deadline).await?;
                if known.is_some() {
                    return Ok(known);
                }
            }
            Ok(None)
        })
    }
}

fn failed(why: &str) -> ScannerError {
    ScannerError(why.to_owned())
}

/// What `body` says of `hash`, or `None` if it does not say it in a form the
/// README names. Shield says that more categories may come, so every word but
/// [`UNKNOWN`] is a match.
fn read(body: &[u8], hash: &str) -> Option<Option<KnownImage>> {
    let answer: Value = serde_json::from_slice(body).ok()?;
    let found = answer.get("scanned_hashes")?.get(hash)?;
    if found.is_null() {
        return Some(None);
    }
    let category = found.get("classification")?.as_str()?;
    if category.is_empty() {
        return None;
    }
    Some((category != UNKNOWN).then(|| KnownImage {
        list: LIST.to_owned(),
        category: category.chars().take(MAX_CATEGORY).collect(),
        exact: found.get("match_type").and_then(Value::as_str) == Some("exact"),
    }))
}
