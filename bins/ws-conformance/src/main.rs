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

use ws_crypto::{SIGNING_SEED_LEN, SignatureAlgorithm, SigningKey};
use ws_protocol::UnixTime;

fn parse_seed(hex: &str) -> Result<[u8; SIGNING_SEED_LEN], String> {
    if hex.len() != SIGNING_SEED_LEN.checked_mul(2).unwrap_or(0) {
        return Err("seed must be exactly 64 hex digits".into());
    }
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err("seed must contain only hex digits".into());
    }
    let mut seed = [0u8; SIGNING_SEED_LEN];
    for (i, byte) in seed.iter_mut().enumerate() {
        let start = i.checked_mul(2).unwrap_or(0);
        let pair = hex
            .get(start..start.checked_add(2).unwrap_or(0))
            .ok_or("seed too short")?;
        *byte = u8::from_str_radix(pair, 16).map_err(|e| format!("{e}"))?;
    }
    Ok(seed)
}

fn signing_key(seed_hex: Option<&str>) -> Result<SigningKey, String> {
    match seed_hex {
        Some(hex) => {
            let seed = parse_seed(hex)?;
            Ok(SigningKey::from_random_seed(
                SignatureAlgorithm::MlDsa65,
                &seed,
            ))
        }
        None => SigningKey::generate(SignatureAlgorithm::MlDsa65)
            .map_err(|e| format!("random source failed: {e}")),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let mut base_url = None;
    let mut print_key = false;
    let mut i = 1;
    while i < args.len() {
        match args.get(i).map(String::as_str) {
            Some("--print-key") => {
                print_key = true;
            }
            Some(arg) if !arg.starts_with('-') && base_url.is_none() => {
                base_url = Some(arg.to_owned());
            }
            Some(other) => {
                eprintln!("unknown argument: {other}");
                eprintln!("usage: ws-conformance <base URL> [--print-key]");
                return ExitCode::from(2);
            }
            None => break,
        }
        i = i.saturating_add(1);
    }

    let seed_env = std::env::var("WS_CONFORMANCE_SEED").ok();
    let key = match signing_key(seed_env.as_deref()) {
        Ok(k) => k,
        Err(e) => {
            eprintln!("bad seed: {e}");
            return ExitCode::from(2);
        }
    };

    if print_key {
        println!("{}", hex(key.verifying_key().as_bytes()));
        return ExitCode::SUCCESS;
    }

    let base_url = match base_url {
        Some(url) => url,
        None => {
            eprintln!("usage: ws-conformance <base URL> [--print-key]");
            return ExitCode::from(2);
        }
    };

    if let Err(e) = ws_protocol::check_base_url(base_url.as_bytes()) {
        eprintln!("bad base URL: {e}");
        return ExitCode::from(2);
    }

    if base_url.starts_with("https://") {
        eprintln!(
            "the suite speaks plain HTTP only, for a provider under test \
             on a local address or behind a tunnel"
        );
        return ExitCode::from(2);
    }

    if seed_env.is_none() {
        println!(
            "no WS_CONFORMANCE_SEED set; generated a random key\n\
             verification key: {}",
            hex(key.verifying_key().as_bytes())
        );
    }

    let now = UnixTime::from_secs(now_secs());
    let results = match ws_conformance::run(&base_url, &key, now).await {
        Ok(r) => r,
        Err(e) => {
            eprintln!("{e}");
            return ExitCode::from(2);
        }
    };

    let mut passed = 0usize;
    let mut failed = 0usize;
    for result in &results {
        println!("{}", ws_conformance::format_result(result));
        match &result.outcome {
            ws_conformance::Outcome::Passed => {
                passed = passed.saturating_add(1);
            }
            ws_conformance::Outcome::Failed { .. } => {
                failed = failed.saturating_add(1);
            }
        }
    }
    println!();
    println!("{passed} passed, {failed} failed, {} total", results.len());

    if failed > 0 {
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}
