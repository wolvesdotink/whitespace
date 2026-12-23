//! Conformance suite for the Whitespace storage protocol HTTP binding.
//!
//! [`run`] sends HTTP requests to a storage provider at a base URL, checks
//! each answer against the binding (`docs/protocol/storage-http.md`) and
//! returns one [`CheckResult`] per check. The suite plays the hub: it
//! holds a grant signing key and signs grants and leases itself. The
//! operator configures the provider under test with the matching
//! verification key.
//!
//! The suite touches the provider only over HTTP. It depends on no module
//! crate.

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

mod check;
mod client;
mod expect;
pub mod hub;

pub use check::{CheckResult, Outcome};

use ws_crypto::SigningKey;
use ws_protocol::UnixTime;

/// Runs every check against the provider at `base_url` and returns the
/// results. `now` is the current time, used to sign grants and leases.
///
/// Returns `Err` when the provider description cannot be fetched, which
/// means the suite cannot run at all.
pub async fn run(
    base_url: &str,
    grant_key: &SigningKey,
    now: UnixTime,
) -> Result<Vec<CheckResult>, String> {
    Ok(check::run_all(&suite(base_url, grant_key, now).await?).await)
}

/// Runs the checks of what ends with time, and returns their results.
/// `set_clock` moves the provider clock (storage section 10.3) forward to
/// the time it gets, and returns once the provider reads it. The checks
/// move it from `now` by less than a day, so the provider takes no grant
/// signed at the real time afterwards.
///
/// # Errors
///
/// As for [`run`].
pub async fn run_with_clock(
    base_url: &str,
    grant_key: &SigningKey,
    now: UnixTime,
    set_clock: impl AsyncFn(UnixTime) -> Result<(), String>,
) -> Result<Vec<CheckResult>, String> {
    let suite = suite(base_url, grant_key, now).await?;
    Ok(check::run_with_clock(suite, set_clock).await)
}

async fn suite<'a>(
    base_url: &str,
    grant_key: &'a SigningKey,
    now: UnixTime,
) -> Result<check::Suite<'a>, String> {
    let client = client::Client::new(base_url)?;
    let r = client.get("/provider").await?;
    if r.status != hyper::StatusCode::OK {
        return Err(format!("provider description returned {}", r.status));
    }
    let description = ws_protocol::http::ProviderDescription::from_bytes(&r.body)
        .map_err(|e| format!("invalid provider description: {e}"))?;
    Ok(check::Suite {
        client,
        grant_key,
        provider: description.provider(),
        now,
    })
}

/// A summary line for one check result.
pub fn format_result(result: &CheckResult) -> String {
    match &result.outcome {
        Outcome::Passed => format!("{} ({}): passed", result.name, result.section),
        Outcome::Failed { reason } => {
            format!("{} ({}): FAILED -- {reason}", result.name, result.section)
        }
    }
}
