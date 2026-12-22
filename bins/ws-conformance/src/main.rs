//! Conformance suite for the Whitespace storage protocol HTTP binding.
//!
//! Usage: `ws-conformance <base URL> [--seed <hex>] [--print-key]`
//!
//! The suite holds its own hub grant signing key. Pass a 64-character hex
//! seed with `--seed` to get a repeatable key; without one, a random key
//! is generated for the run. `--print-key` prints the verification key in
//! the hex form a provider's settings take, then exits.

#![expect(
    clippy::print_stdout,
    clippy::print_stderr,
    reason = "a command-line program: its output goes to stdout, its errors to stderr"
)]

use std::process::ExitCode;

use ws_crypto::{SIGNING_SEED_LEN, SignatureAlgorithm, SigningKey};
use ws_protocol::ProviderId;

fn parse_seed(hex: &str) -> Option<[u8; SIGNING_SEED_LEN]> {
    if hex.len() != SIGNING_SEED_LEN * 2 {
        return None;
    }
    let mut seed = [0u8; SIGNING_SEED_LEN];
    for (i, byte) in seed.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(seed)
}

fn signing_key(seed: Option<&str>) -> SigningKey {
    match seed {
        Some(hex) => {
            let seed = parse_seed(hex).expect("seed must be 64 lowercase hex digits");
            SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &seed)
        }
        None => SigningKey::generate(SignatureAlgorithm::MlDsa65).expect("random source failed"),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[tokio::main]
async fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let mut base_url = None;
    let mut seed = None;
    let mut print_key = false;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--seed" => {
                i += 1;
                seed = Some(args.get(i).expect("--seed needs a value").as_str());
            }
            "--print-key" => {
                print_key = true;
            }
            arg if !arg.starts_with('-') && base_url.is_none() => {
                base_url = Some(arg);
            }
            other => {
                eprintln!("unknown argument: {other}");
                eprintln!("usage: ws-conformance <base URL> [--seed <hex>] [--print-key]");
                return ExitCode::FAILURE;
            }
        }
        i += 1;
    }

    let key = signing_key(seed);

    if print_key {
        println!("{}", hex(key.verifying_key().as_bytes()));
        return ExitCode::SUCCESS;
    }

    let base_url = match base_url {
        Some(url) => url,
        None => {
            eprintln!("usage: ws-conformance <base URL> [--seed <hex>] [--print-key]");
            return ExitCode::FAILURE;
        }
    };

    // Fetch the description to learn the provider id.
    let temp_client = ws_conformance::run; // just to reference the crate
    let _ = temp_client;

    // We need the provider id from the description. Do a preliminary fetch.
    let provider_id = match fetch_provider_id(base_url).await {
        Ok(id) => id,
        Err(e) => {
            eprintln!("cannot reach the provider: {e}");
            return ExitCode::FAILURE;
        }
    };

    let keys = ws_conformance::SuiteKeys {
        grant_key: key,
        provider_id,
    };

    let results = ws_conformance::run(base_url, &keys).await;

    let mut passed = 0usize;
    let mut failed = 0usize;
    for result in &results {
        println!("{}", ws_conformance::format_result(result));
        match &result.outcome {
            ws_conformance::Outcome::Passed => passed += 1,
            ws_conformance::Outcome::Failed { .. } => failed += 1,
        }
    }
    println!();
    println!("{passed} passed, {failed} failed, {} total", results.len());

    if failed > 0 {
        ExitCode::FAILURE
    } else {
        ExitCode::SUCCESS
    }
}

async fn fetch_provider_id(base_url: &str) -> Result<ProviderId, String> {
    use ws_protocol::http::ProviderDescription;
    let uri: hyper::Uri = base_url.parse().map_err(|e| format!("{e}"))?;
    let authority = uri.authority().ok_or("no authority in URL")?;
    let authority = if authority.port().is_some() {
        authority.as_str().to_owned()
    } else {
        format!("{}:80", authority.host())
    };
    let prefix = uri.path().trim_end_matches('/');

    let stream = tokio::net::TcpStream::connect(&authority)
        .await
        .map_err(|e| format!("{e}"))?;
    let (mut sender, connection) =
        hyper::client::conn::http1::handshake(hyper_util::rt::TokioIo::new(stream))
            .await
            .map_err(|e| format!("{e}"))?;
    let driver = tokio::spawn(connection);

    let request = hyper::Request::get(format!("{prefix}/provider"))
        .header(hyper::header::HOST, authority.as_str())
        .body(http_body_util::Empty::<bytes::Bytes>::new())
        .map_err(|e| format!("{e}"))?;
    let response = sender
        .send_request(request)
        .await
        .map_err(|e| format!("{e}"))?;
    if response.status() != hyper::StatusCode::OK {
        return Err(format!("status {}", response.status()));
    }
    use http_body_util::BodyExt;
    let body = response
        .into_body()
        .collect()
        .await
        .map_err(|e| format!("{e}"))?
        .to_bytes();
    let desc = ProviderDescription::from_bytes(&body).map_err(|e| format!("{e}"))?;
    driver.abort();
    Ok(desc.provider())
}
