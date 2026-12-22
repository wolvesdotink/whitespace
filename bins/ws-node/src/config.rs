//! The settings of `ws-node`, read once at start. The README lists them
//! with their defaults.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;

use ws_app::config::{CommonConfig, ConfigError, Vars};
use ws_crypto::{SignatureAlgorithm, VerifyingKey};
use ws_protocol::{ProviderId, UnixTime, check_base_url};
use ws_storage::{Cutoffs, HubKeys};
use ws_storage_http::{HubConfig, Limits, PollTimings};

const ADDR: &str = "WS_NODE_ADDR";
const DIR: &str = "WS_NODE_DIR";
const PROVIDER_ID: &str = "WS_NODE_PROVIDER_ID";
const BASE_URL: &str = "WS_NODE_BASE_URL";
const HUB_BASE: &str = "WS_NODE_HUB_BASE";
const HUB_GRANT_KEY: &str = "WS_NODE_HUB_GRANT_KEY";
const RETIRED_GRANT_KEY: &str = "WS_NODE_RETIRED_GRANT_KEY";
const GRANT_KEY_ROTATED_AT: &str = "WS_NODE_GRANT_KEY_ROTATED_AT";
const SWEEP_INTERVAL: &str = "WS_NODE_SWEEP_INTERVAL_SECS";
const MAX_ACCOUNT_BYTES: &str = "WS_NODE_MAX_ACCOUNT_BYTES";
const MAX_UPLOADS: &str = "WS_NODE_MAX_UPLOADS";
const POLL_INTERVAL: &str = "WS_NODE_POLL_INTERVAL_SECS";

/// Names of every required setting, for error messages.
const REQUIRED: [&str; 5] = [DIR, PROVIDER_ID, BASE_URL, HUB_BASE, HUB_GRANT_KEY];

/// The settings.
#[derive(Debug)]
pub struct Config {
    /// The database and logging settings that every binary reads.
    pub common: CommonConfig,
    /// `WS_NODE_ADDR`: the address to listen on.
    pub addr: SocketAddr,
    /// `WS_NODE_DIR`: the directory the filesystem backend uses.
    pub dir: PathBuf,
    /// `WS_NODE_PROVIDER_ID`: this provider's id, 64 lowercase hex digits.
    pub provider_id: ProviderId,
    /// `WS_NODE_BASE_URL`: the provider's public base URL for the
    /// description.
    pub base_url: String,
    /// The hub grant keys the provider verifies with.
    pub hub_keys: HubKeys,
    /// The hub to poll for delist pages.
    pub hub: HubConfig,
    /// How often the provider sweeps.
    pub sweep_interval: Duration,
    /// Per-account byte limit.
    pub max_account_bytes: u64,
    /// Per-account concurrent upload limit.
    pub max_uploads: u32,
    /// The HTTP limits of `ws-storage-http`.
    pub limits: Limits,
    /// The poll interval override, if set.
    pub poll_interval: Duration,
}

impl Config {
    /// Default for `WS_NODE_ADDR`: loopback, so the node faces no network
    /// until a proxy is put in front.
    pub const DEFAULT_ADDR: SocketAddr = SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 8070);

    /// Reads every setting through `vars`.
    ///
    /// # Errors
    ///
    /// The first setting that is missing or wrong. No error holds a secret.
    pub fn from_vars(vars: &Vars<'_>) -> Result<Self, ConfigError> {
        let common = CommonConfig::from_vars(vars)?;
        let addr = vars.parse(ADDR, Self::DEFAULT_ADDR, |value| {
            value
                .parse()
                .map_err(|_| "is not a socket address such as 127.0.0.1:8070".to_owned())
        })?;
        let dir = PathBuf::from(required(vars, DIR)?);
        let provider_id = parse_provider_id(vars)?;
        let base_url = parse_base_url(vars)?;
        let hub_base = required(vars, HUB_BASE)?;
        let hub_keys = parse_hub_keys(vars)?;
        let sweep_interval = Duration::from_secs(vars.integer(SWEEP_INTERVAL, 300, 1..=600)?);
        let max_account_bytes = vars.integer(MAX_ACCOUNT_BYTES, 10_737_418_240u64, 1..=1 << 50)?;
        let max_uploads: u32 = vars.integer(MAX_UPLOADS, 8u32, 1..=1024)?;
        let poll_interval = Duration::from_secs(vars.integer(POLL_INTERVAL, 60, 1..=300)?);
        let hub = HubConfig {
            base: hub_base,
            timings: PollTimings {
                interval: poll_interval,
                ..PollTimings::default()
            },
        };
        Ok(Self {
            common,
            addr,
            dir,
            provider_id,
            base_url,
            hub_keys,
            hub,
            sweep_interval,
            max_account_bytes,
            max_uploads,
            limits: Limits::default(),
            poll_interval,
        })
    }

    /// The names of every setting this binary reads, for the README test.
    pub fn setting_names() -> Vec<&'static str> {
        vec![
            "DATABASE_URL",
            "WS_DATABASE_POOL_SIZE",
            "WS_LOG_FORMAT",
            "RUST_LOG",
            ADDR,
            DIR,
            PROVIDER_ID,
            BASE_URL,
            HUB_BASE,
            HUB_GRANT_KEY,
            RETIRED_GRANT_KEY,
            GRANT_KEY_ROTATED_AT,
            SWEEP_INTERVAL,
            MAX_ACCOUNT_BYTES,
            MAX_UPLOADS,
            POLL_INTERVAL,
        ]
    }

    /// The defaults, as text, for the README test. `None` means required.
    pub fn setting_defaults() -> Vec<(&'static str, Option<&'static str>)> {
        vec![
            ("DATABASE_URL", None),
            ("WS_DATABASE_POOL_SIZE", Some("10")),
            ("WS_LOG_FORMAT", Some("text")),
            ("RUST_LOG", Some("info")),
            (ADDR, Some("127.0.0.1:8070")),
            (DIR, None),
            (PROVIDER_ID, None),
            (BASE_URL, None),
            (HUB_BASE, None),
            (HUB_GRANT_KEY, None),
            (RETIRED_GRANT_KEY, Some("none")),
            (GRANT_KEY_ROTATED_AT, Some("none")),
            (SWEEP_INTERVAL, Some("300")),
            (MAX_ACCOUNT_BYTES, Some("10737418240")),
            (MAX_UPLOADS, Some("8")),
            (POLL_INTERVAL, Some("60")),
        ]
    }
}

fn required(vars: &Vars<'_>, name: &'static str) -> Result<String, ConfigError> {
    vars.get(name).ok_or_else(|| ConfigError {
        var: name,
        reason: format!("is not set. The node needs {}", REQUIRED.join(", ")),
    })
}

fn parse_provider_id(vars: &Vars<'_>) -> Result<ProviderId, ConfigError> {
    let text = required(vars, PROVIDER_ID)?;
    parse_hex_id(&text)
        .map(ProviderId::from_bytes)
        .ok_or_else(|| ConfigError {
            var: PROVIDER_ID,
            reason: "is not 64 lowercase hex digits".to_owned(),
        })
}

fn parse_base_url(vars: &Vars<'_>) -> Result<String, ConfigError> {
    let url = required(vars, BASE_URL)?;
    if check_base_url(url.as_bytes()).is_err() {
        return Err(ConfigError {
            var: BASE_URL,
            reason: "is not an HTTP or HTTPS base URL without credentials, a query, a fragment \
                     or a trailing slash"
                .to_owned(),
        });
    }
    Ok(url)
}

fn parse_hub_keys(vars: &Vars<'_>) -> Result<HubKeys, ConfigError> {
    let text = required(vars, HUB_GRANT_KEY)?;
    let current = parse_verifying_key(&text).ok_or_else(|| ConfigError {
        var: HUB_GRANT_KEY,
        reason: "is not an ML-DSA-65 verifying key in base64url without padding".to_owned(),
    })?;
    let keys = HubKeys::new(current);
    let retired_text = vars.get(RETIRED_GRANT_KEY);
    let rotated_text = vars.get(GRANT_KEY_ROTATED_AT);
    match (retired_text, rotated_text) {
        (None, None) => Ok(keys),
        (Some(_), None) => Err(ConfigError {
            var: GRANT_KEY_ROTATED_AT,
            reason: format!("is not set, but {RETIRED_GRANT_KEY} is. Set both or neither"),
        }),
        (None, Some(_)) => Err(ConfigError {
            var: RETIRED_GRANT_KEY,
            reason: format!("is not set, but {GRANT_KEY_ROTATED_AT} is. Set both or neither"),
        }),
        (Some(key_text), Some(time_text)) => {
            let retired_key = parse_verifying_key(&key_text).ok_or_else(|| ConfigError {
                var: RETIRED_GRANT_KEY,
                reason: "is not an ML-DSA-65 verifying key in base64url without padding".to_owned(),
            })?;
            let rotated_at: u64 = time_text.parse().map_err(|_| ConfigError {
                var: GRANT_KEY_ROTATED_AT,
                reason: "is not a whole number of seconds since the Unix epoch".to_owned(),
            })?;
            let rotated_at = UnixTime::from_secs(rotated_at);
            let cutoffs = Cutoffs::after_rotation(rotated_at, UnixTime::NEVER);
            keys.with_retired(retired_key, rotated_at, cutoffs)
                .map_err(|_| ConfigError {
                    var: RETIRED_GRANT_KEY,
                    reason: format!("is the same key as {HUB_GRANT_KEY}. Use a different key"),
                })
        }
    }
}

/// Parses 64 lowercase hex digits into 32 bytes.
fn parse_hex_id(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 {
        return None;
    }
    let mut bytes = [0u8; 32];
    for (i, pair) in text.as_bytes().as_chunks::<2>().0.iter().enumerate() {
        let hi = hex_digit(pair[0])?;
        let lo = hex_digit(pair[1])?;
        bytes[i] = hi << 4 | lo;
    }
    Some(bytes)
}

fn hex_digit(c: u8) -> Option<u8> {
    match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    }
}

/// Parses a base64url-encoded ML-DSA-65 verifying key.
fn parse_verifying_key(text: &str) -> Option<VerifyingKey> {
    let bytes = base64url_decode(text)?;
    VerifyingKey::from_bytes(&bytes)
        .ok()
        .filter(|key| key.algorithm() == SignatureAlgorithm::MlDsa65)
}

/// Strict base64url decoding without padding.
fn base64url_decode(input: &str) -> Option<Vec<u8>> {
    if input.is_empty() {
        return Some(Vec::new());
    }
    let len = input.len();
    let rem = len % 4;
    if rem == 1 {
        return None;
    }
    let out_len = len / 4 * 3
        + match rem {
            2 => 1,
            3 => 2,
            _ => 0,
        };
    let mut out = Vec::with_capacity(out_len);
    let bytes = input.as_bytes();
    let full_chunks = len / 4;
    for i in 0..full_chunks {
        let base = i * 4;
        let a = b64_val(bytes[base])?;
        let b = b64_val(bytes[base + 1])?;
        let c = b64_val(bytes[base + 2])?;
        let d = b64_val(bytes[base + 3])?;
        let n = (u32::from(a) << 18) | (u32::from(b) << 12) | (u32::from(c) << 6) | u32::from(d);
        out.push((n >> 16) as u8);
        out.push((n >> 8) as u8);
        out.push(n as u8);
    }
    let tail = &bytes[full_chunks * 4..];
    match tail.len() {
        2 => {
            let a = b64_val(tail[0])?;
            let b = b64_val(tail[1])?;
            if b & 0x0F != 0 {
                return None;
            }
            out.push((u16::from(a) << 2 | u16::from(b) >> 4) as u8);
        }
        3 => {
            let a = b64_val(tail[0])?;
            let b = b64_val(tail[1])?;
            let c = b64_val(tail[2])?;
            if c & 0x03 != 0 {
                return None;
            }
            let n = (u32::from(a) << 10) | (u32::from(b) << 4) | (u32::from(c) >> 2);
            out.push((n >> 8) as u8);
            out.push(n as u8);
        }
        0 => {}
        _ => return None,
    }
    Some(out)
}

fn b64_val(c: u8) -> Option<u8> {
    match c {
        b'A'..=b'Z' => Some(c - b'A'),
        b'a'..=b'z' => Some(c - b'a' + 26),
        b'0'..=b'9' => Some(c - b'0' + 52),
        b'-' => Some(62),
        b'_' => Some(63),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_id_parsing() {
        assert!(parse_hex_id(&"0f".repeat(32)).is_some());
        assert!(parse_hex_id(&"0f".repeat(16)).is_none());
        assert!(parse_hex_id(&"0F".repeat(32)).is_none());
    }
}
