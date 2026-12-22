//! Conformance suite for the Whitespace storage protocol HTTP binding.
//!
//! Usage: `ws-conformance <base URL> [--print-key]`
//!
//! The suite holds its own hub grant signing key. Set `WS_CONFORMANCE_SEED`
//! to 64 hex digits for a repeatable key; without it, a random key is
//! generated and the verification key is printed first. `--print-key`
//! prints the verification key and exits.

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a command-line program: its output goes to stdout, its errors to stderr"
)]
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

use std::process::ExitCode;

use ws_conformance::Outcome;
use ws_crypto::{SIGNING_SEED_LEN, SignatureAlgorithm, SigningKey};
use ws_protocol::UnixTime;

const USAGE: &str = "usage: ws-conformance <base URL> [--print-key]";

fn parse_seed(hex: &str) -> Result<[u8; SIGNING_SEED_LEN], String> {
    const DIGITS: usize = SIGNING_SEED_LEN * 2;
    if hex.len() != DIGITS {
        return Err("seed must be exactly 64 hex digits".into());
    }
    let digits: Vec<u8> = hex
        .chars()
        .map(|c| c.to_digit(16).and_then(|digit| u8::try_from(digit).ok()))
        .collect::<Option<_>>()
        .ok_or("seed must contain only hex digits")?;
    let mut seed = [0u8; SIGNING_SEED_LEN];
    for (byte, [high, low]) in seed.iter_mut().zip(digits.as_chunks().0) {
        *byte = (high << 4) | low;
    }
    Ok(seed)
}

/// The suite's key, and whether it is a random one of this run.
fn signing_key() -> Result<(SigningKey, bool), String> {
    let algorithm = SignatureAlgorithm::MlDsa65;
    match std::env::var("WS_CONFORMANCE_SEED") {
        Ok(hex) => {
            let seed = parse_seed(&hex).map_err(|e| format!("bad seed: {e}"))?;
            Ok((SigningKey::from_random_seed(algorithm, &seed), false))
        }
        Err(std::env::VarError::NotPresent) => SigningKey::generate(algorithm)
            .map(|key| (key, true))
            .map_err(|e| format!("random source failed: {e}")),
        Err(std::env::VarError::NotUnicode(_)) => {
            Err("WS_CONFORMANCE_SEED is not valid Unicode".into())
        }
    }
}

/// Runs the command line. Returns whether every check passed.
async fn run() -> Result<bool, String> {
    let mut base_url = None;
    let mut print_key = false;
    for arg in std::env::args().skip(1) {
        if arg == "--print-key" {
            print_key = true;
        } else if !arg.starts_with('-') && base_url.is_none() {
            base_url = Some(arg);
        } else {
            return Err(format!("unknown argument: {arg}\n{USAGE}"));
        }
    }
    let (key, random) = signing_key()?;
    let public: String = key
        .verifying_key()
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    if print_key {
        println!("{public}");
        return Ok(true);
    }

    let base_url = base_url.ok_or(USAGE)?;
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    let now = UnixTime::from_secs(now.as_secs());
    let results = ws_conformance::run(&base_url, &key, now).await?;

    // After the run, so a refused address leaves standard output empty.
    if random {
        println!("no WS_CONFORMANCE_SEED set; generated a random key");
        println!("verification key: {public}");
    }
    for result in &results {
        println!("{}", ws_conformance::format_result(result));
    }
    let (passed, failed): (Vec<_>, Vec<_>) = results
        .iter()
        .partition(|result| matches!(result.outcome, Outcome::Passed));
    println!();
    println!(
        "{} passed, {} failed, {} total",
        passed.len(),
        failed.len(),
        results.len()
    );
    Ok(failed.is_empty())
}

#[tokio::main]
async fn main() -> ExitCode {
    match run().await {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::from(1),
        Err(e) => {
            eprintln!("{e}");
            ExitCode::from(2)
        }
    }
}
