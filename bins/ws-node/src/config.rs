//! The settings of `ws-node`, read once at start. The README lists them
//! with their defaults.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::PathBuf;
use std::time::Duration;

use ws_process::config::{CommonConfig, ConfigError, Vars};
use ws_s3::{Bucket, Credentials, SettingsError};
use ws_storage::{ClaimTimings, DEFAULT_MAX_STORED_BYTES, DEFAULT_MAX_UPLOADS, S3Backend};
use ws_storage_http::{HubConfig, Limits, PollTimings};

const ADDR: &str = "WS_NODE_ADDR";
const DIR: &str = "WS_NODE_DIR";
const BUCKET_URL: &str = "WS_NODE_S3_BUCKET_URL";
const REGION: &str = "WS_NODE_S3_REGION";
const ACCESS_KEY_ID: &str = "WS_NODE_S3_ACCESS_KEY_ID";
const SECRET_ACCESS_KEY: &str = "WS_NODE_S3_SECRET_ACCESS_KEY";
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

/// The most downloads at once from a bucket. Each holds one read of the
/// backend, 1 MiB, while its reader is slow.
const MAX_BUCKET_DOWNLOADS: usize = 1024;

/// Where the node keeps the bytes.
#[derive(Debug, Clone)]
pub enum Place {
    /// `WS_NODE_DIR`: a directory.
    Directory(PathBuf),
    /// The settings that start with `WS_NODE_S3_`: a bucket.
    Bucket(BucketConfig),
}

/// A bucket and the key pair that opens it.
#[derive(Debug, Clone)]
pub struct BucketConfig {
    /// `WS_NODE_S3_BUCKET_URL`: the URL of the bucket itself.
    pub url: String,
    /// `WS_NODE_S3_REGION`: the region that the signatures name.
    pub region: String,
    /// `WS_NODE_S3_ACCESS_KEY_ID` and `WS_NODE_S3_SECRET_ACCESS_KEY`.
    pub credentials: Credentials,
    /// The times of the claim on the bucket. No setting changes them: all
    /// processes on a bucket must agree on them.
    pub timings: ClaimTimings,
}

impl BucketConfig {
    /// A client for the bucket.
    ///
    /// # Errors
    ///
    /// As [`Bucket::new`].
    pub fn bucket(&self) -> Result<Bucket, SettingsError> {
        Bucket::new(&self.url, &self.region, self.credentials.clone())
    }
}

/// The settings.
#[derive(Debug, Clone)]
pub struct Config {
    /// The database and logging settings that every binary reads.
    pub common: CommonConfig,
    /// `WS_NODE_ADDR`: the address to listen on.
    pub addr: SocketAddr,
    /// Where the node keeps the bytes.
    pub place: Place,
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
        let place = place(vars)?;
        let limits = match &place {
            Place::Directory(_) => Limits::default(),
            Place::Bucket(_) => Limits {
                max_concurrent_uploads: S3Backend::MAX_UPLOADS,
                max_concurrent_downloads: MAX_BUCKET_DOWNLOADS,
                ..Limits::default()
            },
        };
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
            place,
            hub,
            sweep_interval,
            max_account_bytes,
            max_uploads,
            limits,
        })
    }
}

fn required(vars: &Vars<'_>, name: &'static str) -> Result<String, ConfigError> {
    vars.get(name).ok_or_else(|| ConfigError {
        var: name,
        reason: "is not set, and the node needs it".to_owned(),
    })
}

/// The directory or the bucket, of which exactly one must be set.
fn place(vars: &Vars<'_>) -> Result<Place, ConfigError> {
    let of_bucket = [BUCKET_URL, REGION, ACCESS_KEY_ID, SECRET_ACCESS_KEY];
    let of_bucket = of_bucket.into_iter().find(|var| vars.get(var).is_some());
    let (var, reason) = match (vars.get(DIR), of_bucket) {
        (Some(dir), None) => return Ok(Place::Directory(dir.into())),
        (None, Some(_)) => return parse_bucket(vars).map(Place::Bucket),
        (Some(_), Some(var)) => (
            var,
            "is set beside WS_NODE_DIR. A node keeps its files in a directory or in a bucket, \
             not in both",
        ),
        (None, None) => (
            DIR,
            "is not set, and WS_NODE_S3_BUCKET_URL neither. The node needs one of them",
        ),
    };
    let reason = reason.to_owned();
    Err(ConfigError { var, reason })
}

/// The settings of a bucket, if [`Bucket`] takes them. The reasons quote no
/// value.
fn parse_bucket(vars: &Vars<'_>) -> Result<BucketConfig, ConfigError> {
    let refused = |error: SettingsError| ConfigError {
        var: match &error {
            SettingsError::Url | SettingsError::Tls(_) => BUCKET_URL,
            SettingsError::Region => REGION,
            SettingsError::AccessKeyId => ACCESS_KEY_ID,
            SettingsError::SecretAccessKey => SECRET_ACCESS_KEY,
        },
        reason: format!("cannot be used: {error}"),
    };
    let config = BucketConfig {
        url: required(vars, BUCKET_URL)?,
        region: required(vars, REGION)?,
        credentials: Credentials::new(
            required(vars, ACCESS_KEY_ID)?,
            required(vars, SECRET_ACCESS_KEY)?,
        )
        .map_err(refused)?,
        timings: ClaimTimings::default(),
    };
    config.bucket().map_err(refused)?;
    Ok(config)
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
