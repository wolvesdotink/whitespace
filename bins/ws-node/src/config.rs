//! The settings of `ws-node`, read once at start. The README lists them
//! with their defaults.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;

use ws_process::config::{CommonConfig, ConfigError, Vars};
use ws_protocol::UnixTime;
use ws_storage::{
    Cutoffs, DEFAULT_MAX_STORED_BYTES, DEFAULT_MAX_UPLOADS, HubKeys, parse_grant_verifying_key,
};
use ws_storage_http::{HubConfig, Limits, PollTimings};

const ADDR: &str = "WS_NODE_ADDR";
const DIR: &str = "WS_NODE_DIR";
const REMOVED_PROVIDER_ID: &str = "WS_NODE_PROVIDER_ID";
const HUB_BASE: &str = "WS_NODE_HUB_BASE";
const HUB_GRANT_KEY: &str = "WS_NODE_HUB_GRANT_KEY";
const RETIRED_GRANT_KEY: &str = "WS_NODE_RETIRED_GRANT_KEY";
const GRANT_KEY_ROTATED_AT: &str = "WS_NODE_GRANT_KEY_ROTATED_AT";
const SWEEP_INTERVAL: &str = "WS_NODE_SWEEP_INTERVAL_SECS";
const MAX_ACCOUNT_BYTES: &str = "WS_NODE_MAX_ACCOUNT_BYTES";
const MAX_UPLOADS: &str = "WS_NODE_MAX_UPLOADS";
const POLL_INTERVAL: &str = "WS_NODE_POLL_INTERVAL_SECS";

/// Names of every required setting, for error messages.
const REQUIRED: [&str; 3] = [DIR, HUB_BASE, HUB_GRANT_KEY];

/// The settings.
#[derive(Debug, Clone)]
pub struct Config {
    /// The database and logging settings that every binary reads.
    pub common: CommonConfig,
    /// `WS_NODE_ADDR`: the address to listen on.
    pub addr: SocketAddr,
    /// `WS_NODE_DIR`: the directory the filesystem backend uses.
    pub dir: PathBuf,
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
        if vars.get(REMOVED_PROVIDER_ID).is_some() {
            return Err(ConfigError {
                var: REMOVED_PROVIDER_ID,
                reason: "was removed. The provider id now follows from the node's identity key. \
                         Use ws-node --print-provider-id to see it"
                    .to_owned(),
            });
        }
        let addr = vars.parse(ADDR, Self::DEFAULT_ADDR, |value| {
            value
                .parse()
                .map_err(|_| "is not a socket address such as 127.0.0.1:8070".to_owned())
        })?;
        let dir = PathBuf::from(required(vars, DIR)?);
        let hub_base = parse_hub_base(vars)?;
        let hub_keys = parse_hub_keys(vars)?;
        let sweep_interval = Duration::from_secs(vars.integer(SWEEP_INTERVAL, 300, 1..=600)?);
        let max_account_bytes =
            vars.integer(MAX_ACCOUNT_BYTES, DEFAULT_MAX_STORED_BYTES, 1..=1 << 50)?;
        let max_uploads: u32 = vars.integer(MAX_UPLOADS, DEFAULT_MAX_UPLOADS, 1..=1024)?;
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
            hub_keys,
            hub,
            sweep_interval,
            max_account_bytes,
            max_uploads,
            limits: Limits::default(),
        })
    }
}

fn required(vars: &Vars<'_>, name: &'static str) -> Result<String, ConfigError> {
    vars.get(name).ok_or_else(|| ConfigError {
        var: name,
        reason: format!("is not set. The node needs {}", REQUIRED.join(", ")),
    })
}

/// Validates the hub base URL: it must be a plain `http://` URL with a host,
/// as `HttpDelistSource::new` checks. The delist poller asks it over plain
/// HTTP because delist pages are signed: a local proxy reaches a hub behind
/// TLS.
fn parse_hub_base(vars: &Vars<'_>) -> Result<String, ConfigError> {
    let url = required(vars, HUB_BASE)?;
    ws_storage_http::HttpDelistSource::new(&url, Duration::from_secs(1)).map_err(|_| {
        ConfigError {
            var: HUB_BASE,
            reason: "is not an http:// URL with a host. The delist poll uses plain HTTP; a \
                     proxy in front reaches a hub behind TLS"
                .to_owned(),
        }
    })?;
    Ok(url)
}

fn parse_hub_keys(vars: &Vars<'_>) -> Result<HubKeys, ConfigError> {
    let text = required(vars, HUB_GRANT_KEY)?;
    let current = parse_grant_verifying_key(&text).ok_or_else(|| ConfigError {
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
            let retired_key = parse_grant_verifying_key(&key_text).ok_or_else(|| ConfigError {
                var: RETIRED_GRANT_KEY,
                reason: "is not an ML-DSA-65 verifying key in base64url without padding".to_owned(),
            })?;
            let now = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |since| since.as_secs());
            let rotated_at = time_text
                .parse::<u64>()
                .ok()
                .filter(|at| *at <= now)
                .ok_or_else(|| ConfigError {
                    var: GRANT_KEY_ROTATED_AT,
                    reason: "is not a time in seconds since the Unix epoch that has passed"
                        .to_owned(),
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
