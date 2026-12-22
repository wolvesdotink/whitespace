//! The settings of `ws-node`, read once at start. The README lists them
//! with their defaults.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;

use ws_process::config::{CommonConfig, ConfigError, Vars};
use ws_storage::{DEFAULT_MAX_STORED_BYTES, DEFAULT_MAX_UPLOADS};
use ws_storage_http::{HubConfig, Limits, PollTimings};

const ADDR: &str = "WS_NODE_ADDR";
const DIR: &str = "WS_NODE_DIR";
/// Settings of earlier versions, each with what took its place. A node that
/// ignored one would run otherwise than its operator thinks.
const REMOVED: [(&str, &str); 4] = [
    (
        "WS_NODE_PROVIDER_ID",
        "was removed. The provider id now follows from the node's identity key. Use ws-node \
         --print-provider-id to see it",
    ),
    ("WS_NODE_HUB_GRANT_KEY", GRANT_KEYS_REMOVED),
    ("WS_NODE_RETIRED_GRANT_KEY", GRANT_KEYS_REMOVED),
    ("WS_NODE_GRANT_KEY_ROTATED_AT", GRANT_KEYS_REMOVED),
];
const GRANT_KEYS_REMOVED: &str = "was removed. The node reads the hub's keys from the hub that \
                                  ws-node --connect names. Unset it, start the node and run \
                                  that command";
const HUB_BASE: &str = "WS_NODE_HUB_BASE";
const SWEEP_INTERVAL: &str = "WS_NODE_SWEEP_INTERVAL_SECS";
const MAX_ACCOUNT_BYTES: &str = "WS_NODE_MAX_ACCOUNT_BYTES";
const MAX_UPLOADS: &str = "WS_NODE_MAX_UPLOADS";
const POLL_INTERVAL: &str = "WS_NODE_POLL_INTERVAL_SECS";

/// Names of every required setting, for error messages.
const REQUIRED: [&str; 2] = [DIR, HUB_BASE];

/// The settings.
#[derive(Debug, Clone)]
pub struct Config {
    /// The database and logging settings that every binary reads.
    pub common: CommonConfig,
    /// `WS_NODE_ADDR`: the address to listen on.
    pub addr: SocketAddr,
    /// `WS_NODE_DIR`: the directory the filesystem backend uses.
    pub dir: PathBuf,
    /// The hub to read keys and delist pages from.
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
        if let Some((var, reason)) = REMOVED.into_iter().find(|(var, _)| vars.get(var).is_some()) {
            let reason = reason.to_owned();
            return Err(ConfigError { var, reason });
        }
        let addr = vars.parse(ADDR, Self::DEFAULT_ADDR, |value| {
            value
                .parse()
                .map_err(|_| "is not a socket address such as 127.0.0.1:8070".to_owned())
        })?;
        let dir = PathBuf::from(required(vars, DIR)?);
        let hub_base = parse_hub_base(vars)?;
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

/// The hub's base URL, if [`HubClient`](ws_fetch::HubClient) takes it.
fn parse_hub_base(vars: &Vars<'_>) -> Result<String, ConfigError> {
    let url = required(vars, HUB_BASE)?;
    ws_fetch::HubClient::new(&url).map_err(|error| ConfigError {
        var: HUB_BASE,
        reason: format!(
            "cannot be used ({error}). Give an https:// URL without a slash at the end, or \
             http:// with a loopback address such as 127.0.0.1 for a hub on this machine"
        ),
    })?;
    Ok(url)
}
