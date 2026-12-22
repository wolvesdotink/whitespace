//! Conformance suite for the Whitespace storage protocol HTTP binding.
//!
//! [`run`] sends HTTP requests to a storage provider at a base URL, checks
//! each answer against the binding (`docs/protocol/storage-http.md`) and
//! returns one [`CheckResult`] per check. The suite plays the hub: it
//! holds a grant signing key and signs grants and leases itself. The
//! operator configures the provider under test with the matching
//! verification key.
//!
//! The suite talks HTTP only. It never touches the provider's directory or
//! database, and depends on no module crate.

#![warn(missing_docs)]

mod check;
mod client;

pub use check::{CheckResult, Outcome};

use ws_crypto::SigningKey;
use ws_protocol::ProviderId;

/// Keys the suite uses to sign grants and leases.
pub struct SuiteKeys {
    /// The hub grant signing key.
    pub grant_key: SigningKey,
    /// The provider id the provider under test claims.
    pub provider_id: ProviderId,
}

/// Runs every check against the provider at `base_url` and returns the
/// results.
///
/// The base URL follows section 3.1 of the binding: scheme, host, optional
/// port and optional path, no trailing slash.
pub async fn run(base_url: &str, keys: &SuiteKeys) -> Vec<CheckResult> {
    let client = client::Client::new(base_url);
    check::run_all(&client, keys).await
}

/// A summary line for one check result.
pub fn format_result(result: &CheckResult) -> String {
    match &result.outcome {
        Outcome::Passed => format!("{} ({}): passed", result.name, result.section),
        Outcome::Failed { expected, got } => {
            format!(
                "{} ({}): FAILED -- expected: {expected}, got: {got}",
                result.name, result.section,
            )
        }
    }
}
