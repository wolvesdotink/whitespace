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

#![warn(missing_docs)]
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

pub use check::{CheckResult, Outcome};

use ws_crypto::SigningKey;
use ws_protocol::UnixTime;

/// Keys the suite uses to sign grants and leases.
pub(crate) struct SuiteKeys<'a> {
    /// The hub grant signing key.
    pub(crate) grant_key: &'a SigningKey,
    /// The provider id the provider under test claims.
    pub(crate) provider_id: ws_protocol::ProviderId,
}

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
    let c = client::Client::new(base_url)?;
    let desc_resp = c.get("/provider").await?;
    if desc_resp.status != hyper::StatusCode::OK {
        return Err(format!(
            "provider description returned {}",
            desc_resp.status
        ));
    }
    let desc = ws_protocol::http::ProviderDescription::from_bytes(&desc_resp.body)
        .map_err(|e| format!("invalid provider description: {e}"))?;
    let keys = SuiteKeys {
        grant_key,
        provider_id: desc.provider(),
    };
    Ok(check::run_all(&c, &keys, now).await)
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
