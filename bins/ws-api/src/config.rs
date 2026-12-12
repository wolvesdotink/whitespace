//! The API server's settings.
//!
//! Besides the shared settings in [`CommonConfig`]:
//!
//! | Variable | Default | Meaning |
//! |---|---|---|
//! | `WS_API_AUDIENCE` | required | The audience of signed requests: the key id of the hub root key, 64 lowercase hex digits |
//! | `WS_HUB_MEDIA_KEY_SEED` | required | The secret seed of the hub media key, 64 lowercase hex digits. See [`Config::media_key`] |
//! | `WS_API_ADDR` | `127.0.0.1:8080` | Socket address to listen on |
//! | `WS_API_BODY_LIMIT_BYTES` | 1048576 (1 MiB) | Largest request body, 1 to 1073741824. See [`Limits::body_limit`] |
//! | `WS_API_REQUEST_TIMEOUT_SECS` | 30 | Time limit per request, 1 to 3600 |
//! | `WS_API_SHUTDOWN_TIMEOUT_SECS` | 20 | Time in-flight requests get to finish on shutdown, 1 to 3600 |
//!
//! Hosted storage, see [`HostedConfig`]. The first four turn it on and
//! have no default. With none of the ten set, hosted storage is off.
//! With some set and one of the first four missing, the server refuses to
//! start and names the missing ones.
//!
//! | Variable | Default | Meaning |
//! |---|---|---|
//! | `WS_STORAGE_DIR` | none | The directory of the provider's filesystem backend |
//! | `WS_STORAGE_PROVIDER_ID` | none | The provider id, 64 lowercase hex digits |
//! | `WS_STORAGE_BASE_URL` | none | The provider's public base URL. Must be an HTTP or HTTPS base URL ending in `/hosted-storage`, without credentials, a query, a fragment or a trailing slash |
//! | `WS_HUB_GRANT_KEY_SEED` | none | The secret seed of the hub grant key, 64 lowercase hex digits |
//! | `WS_HUB_RETIRED_GRANT_KEY` | none | The ML-DSA-65 verification key of the hub grant key before the last rotation, as `ws-api --print-grant-key` printed it: base64url without padding. Public. With `WS_HUB_GRANT_KEY_ROTATED_AT`, or neither |
//! | `WS_HUB_GRANT_KEY_ROTATED_AT` | none | When the retired grant key stopped signing, seconds since the Unix epoch, not in the future |
//! | `WS_STORAGE_MAX_ACCOUNT_BYTES` | 10737418240 (10 GiB) | The most bytes one account may store, 1 to 2^50 |
//! | `WS_STORAGE_MAX_UPLOADS` | 8 | The most uploads one account may run at once, 1 to 1024 |
//! | `WS_STORAGE_SWEEP_INTERVAL_SECS` | 300 | How often the provider sweeps, 1 to 600 |
//! | `WS_MEDIA_LEASE_DAYS` | 7 | The lease term of a manifest without an expiry time, 2 to 365 days |

use std::net::SocketAddr;
use std::path::PathBuf;
use std::time::Duration;

use ws_app::config::{CommonConfig, ConfigError, Vars};
use ws_crypto::VerifyingKey;
use ws_media::GrantKey;
use ws_posts::HubMediaKey;
use ws_protocol::identity::Audience;
use ws_protocol::{ProviderId, UnixTime, check_base_url};

/// Limits applied to every request.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// The largest request body in bytes.
    ///
    /// A request whose `Content-Length` is larger gets 413 before the
    /// handler runs. Without `Content-Length`, the limit applies while the
    /// handler reads the body: reading past it fails with a body error.
    /// axum's buffering extractors, such as `Json` and `Bytes`, turn that
    /// error into 413. A handler that streams the body itself receives
    /// the error and chooses the response. A handler that never reads its
    /// body is not stopped. The limit bounds what the server buffers, and
    /// an unread body is never buffered.
    pub body_limit: usize,
    /// How long a request may take before it gets 503.
    pub request_timeout: Duration,
}

impl Default for Limits {
    /// 1 MiB bodies and a 30-second timeout.
    fn default() -> Self {
        Self {
            body_limit: 1024 * 1024,
            request_timeout: Duration::from_secs(30),
        }
    }
}

/// Everything the API server reads from the environment.
#[derive(Debug, Clone)]
pub struct Config {
    /// The settings shared with the worker.
    pub common: CommonConfig,
    /// `WS_API_AUDIENCE`: the audience that signed requests must name, the
    /// key id of the hub root key (section 10.2 of
    /// `docs/protocol/identity.md`). Required. The hub's own keys do not
    /// exist yet, so the key id is configured rather than computed.
    pub audience: Audience,
    /// `WS_HUB_MEDIA_KEY_SEED`: the 32-byte seed of the hub media key, the
    /// ML-DSA-65 key that signs publication records (section 12.5 of
    /// `docs/protocol/posts.md`), as 64 lowercase hex digits. Required:
    /// the hub signs every published post with it. Whoever knows the seed
    /// can sign records in the hub's name, so keep it in a secret store and
    /// never in a file in the repository. `Debug` shows only the key id.
    ///
    /// To rotate the key, start the hub with a new seed. The posts module
    /// keeps every key that signed a stored record in its own table. No
    /// route serves the keys yet: the signed key directory will.
    pub media_key: HubMediaKey,
    /// `WS_API_ADDR`: the address to listen on. Port 0 picks a free port.
    pub addr: SocketAddr,
    /// `WS_API_BODY_LIMIT_BYTES` and `WS_API_REQUEST_TIMEOUT_SECS`.
    pub limits: Limits,
    /// `WS_API_SHUTDOWN_TIMEOUT_SECS`: after a shutdown signal, how long
    /// in-flight requests get before the server drops them.
    pub shutdown_timeout: Duration,
    /// Hosted storage, or `None` when it is off.
    pub hosted: Option<HostedConfig>,
}

/// The path the hub serves its hosted provider under. The base URL must
/// end in it.
pub const STORAGE_PATH: &str = "/hosted-storage";

/// The settings of hosted storage: the hub's own storage provider, which
/// the server runs in the same process and serves under
/// [`STORAGE_PATH`], and the media module's grants and leases for it.
#[derive(Debug, Clone)]
pub struct HostedConfig {
    /// `WS_STORAGE_DIR`: the directory of the filesystem backend. Only one
    /// process may use a directory at a time, so run one API process per
    /// directory.
    pub dir: PathBuf,
    /// `WS_STORAGE_PROVIDER_ID`: the provider id grants and leases name.
    pub provider_id: ProviderId,
    /// `WS_STORAGE_BASE_URL`: the provider's public base URL, which the
    /// hub hands to apps with each grant. It passes section 3 of
    /// `docs/protocol/storage-http.md` and ends in [`STORAGE_PATH`].
    pub base_url: String,
    /// `WS_HUB_GRANT_KEY_SEED`: the seed of the hub grant key, which signs
    /// grants and leases. Whoever knows it can make the provider store and
    /// keep bytes, so keep it in a secret store. It must differ from the
    /// hub media key's seed. `Debug` shows only the key id.
    pub grant_key: GrantKey,
    /// `WS_HUB_RETIRED_GRANT_KEY` and `WS_HUB_GRANT_KEY_ROTATED_AT`: the
    /// verification key of the hub grant key before the last rotation and
    /// when it stopped signing, or `None`. The provider keeps accepting
    /// what it signed through the cut-offs of section 12 of
    /// `docs/protocol/storage.md`.
    pub retired_grant_key: Option<RetiredGrantKey>,
    /// `WS_STORAGE_MAX_ACCOUNT_BYTES`, `WS_STORAGE_MAX_UPLOADS` and
    /// `WS_MEDIA_LEASE_DAYS`.
    pub limits: ws_media::Limits,
    /// `WS_STORAGE_SWEEP_INTERVAL_SECS`: how often the provider deletes
    /// the bytes of objects that ended. Section 10.4 asks for deletion
    /// within an hour, so at most ten minutes.
    pub sweep_interval: Duration,
}

/// A hub grant key after a rotation: its verification key and when it
/// stopped signing. The hub signs nothing with it, so it needs no secret.
#[derive(Debug, Clone)]
pub struct RetiredGrantKey {
    /// The ML-DSA-65 verification key the provider verifies with.
    pub key: VerifyingKey,
    /// The retirement time T of section 12: the provider refuses grants
    /// and leases it signed from T plus 3900 seconds, and delist pages
    /// from T plus 900 seconds.
    pub rotated_at: UnixTime,
}

impl Config {
    /// Default for `WS_API_ADDR`. Loopback, so a server started by hand is
    /// not reachable from the network by accident.
    pub const DEFAULT_ADDR: SocketAddr =
        SocketAddr::new(std::net::IpAddr::V4(std::net::Ipv4Addr::LOCALHOST), 8080);
    /// Default for `WS_API_SHUTDOWN_TIMEOUT_SECS`. Below the 30 seconds most
    /// orchestrators wait before they kill a process.
    pub const DEFAULT_SHUTDOWN_TIMEOUT: Duration = Duration::from_secs(20);

    /// Reads and checks every setting.
    pub fn from_vars(vars: &Vars<'_>) -> Result<Self, ConfigError> {
        let defaults = Limits::default();
        let seconds = |name, default: Duration| {
            vars.integer(name, default.as_secs(), 1..=3600)
                .map(Duration::from_secs)
        };
        Ok(Self {
            common: CommonConfig::from_vars(vars)?,
            audience: audience(vars)?,
            media_key: media_key(vars)?,
            addr: vars.parse("WS_API_ADDR", Self::DEFAULT_ADDR, |value| {
                value
                    .parse()
                    .map_err(|_| "is not a socket address such as 127.0.0.1:8080".to_owned())
            })?,
            limits: Limits {
                body_limit: vars.integer(
                    "WS_API_BODY_LIMIT_BYTES",
                    defaults.body_limit,
                    1..=1024 * 1024 * 1024,
                )?,
                request_timeout: seconds("WS_API_REQUEST_TIMEOUT_SECS", defaults.request_timeout)?,
            },
            shutdown_timeout: seconds(
                "WS_API_SHUTDOWN_TIMEOUT_SECS",
                Self::DEFAULT_SHUTDOWN_TIMEOUT,
            )?,
            hosted: hosted(vars)?,
        })
    }
}

const STORAGE_DIR: &str = "WS_STORAGE_DIR";
const PROVIDER_ID: &str = "WS_STORAGE_PROVIDER_ID";
const BASE_URL: &str = "WS_STORAGE_BASE_URL";
const GRANT_KEY_SEED: &str = "WS_HUB_GRANT_KEY_SEED";
const RETIRED_GRANT_KEY: &str = "WS_HUB_RETIRED_GRANT_KEY";
/// The setting that `WS_HUB_RETIRED_GRANT_KEY` replaced. A hub that finds
/// it refuses to start, so a rotation never runs without the retired key
/// by mistake.
const RETIRED_GRANT_KEY_SEED: &str = "WS_HUB_RETIRED_GRANT_KEY_SEED";
const GRANT_KEY_ROTATED_AT: &str = "WS_HUB_GRANT_KEY_ROTATED_AT";
const MAX_ACCOUNT_BYTES: &str = "WS_STORAGE_MAX_ACCOUNT_BYTES";
const MAX_UPLOADS: &str = "WS_STORAGE_MAX_UPLOADS";
const SWEEP_INTERVAL: &str = "WS_STORAGE_SWEEP_INTERVAL_SECS";
const LEASE_DAYS: &str = "WS_MEDIA_LEASE_DAYS";

/// The settings that turn hosted storage on.
const REQUIRED: [&str; 4] = [STORAGE_DIR, PROVIDER_ID, BASE_URL, GRANT_KEY_SEED];

/// Every setting of hosted storage.
const HOSTED: [&str; 10] = [
    STORAGE_DIR,
    PROVIDER_ID,
    BASE_URL,
    GRANT_KEY_SEED,
    RETIRED_GRANT_KEY,
    GRANT_KEY_ROTATED_AT,
    MAX_ACCOUNT_BYTES,
    MAX_UPLOADS,
    SWEEP_INTERVAL,
    LEASE_DAYS,
];

/// The reason given for a base URL that breaks the rules. It never echoes
/// the value, which could hold credentials.
const BASE_URL_RULE: &str = "Must be an HTTP or HTTPS base URL ending in `/hosted-storage`, \
                             without credentials, a query, a fragment or a trailing slash.";

/// Reads the hosted storage settings: `None` when none is set, an error
/// naming the missing ones when some are set and one that turns it on is
/// missing. A half-configured hub would otherwise start without the
/// storage its operator meant to run, and apps would learn only from
/// `hosted_storage_off` answers.
fn hosted(vars: &Vars<'_>) -> Result<Option<HostedConfig>, ConfigError> {
    if vars.get(RETIRED_GRANT_KEY_SEED).is_some() {
        return Err(ConfigError {
            var: RETIRED_GRANT_KEY_SEED,
            reason: format!(
                "is no longer read. Set {RETIRED_GRANT_KEY} to the retired key's verification \
                 key, which `ws-api --print-grant-key` prints from its seed, and remove the seed"
            ),
        });
    }
    let set: Vec<&str> = HOSTED
        .into_iter()
        .filter(|name| vars.get(name).is_some())
        .collect();
    if set.is_empty() {
        return Ok(None);
    }
    let missing: Vec<&str> = REQUIRED
        .into_iter()
        .filter(|name| vars.get(name).is_none())
        .collect();
    if let Some(first) = missing.first() {
        return Err(ConfigError {
            var: first,
            reason: format!(
                "is not set, but {} {} set. Hosted storage needs all of {}, or none of {}",
                set.join(", "),
                if set.len() == 1 { "is" } else { "are" },
                REQUIRED.join(", "),
                HOSTED.join(", "),
            ),
        });
    }
    let required = |name: &'static str| vars.get(name).unwrap_or_default();
    let provider_id = ws_identity::parse_key_id(&required(PROVIDER_ID))
        .map(|id| ProviderId::from_bytes(*id.as_bytes()))
        .ok_or_else(|| ConfigError {
            var: PROVIDER_ID,
            reason: "is not 64 lowercase hex digits".to_owned(),
        })?;
    let base_url = required(BASE_URL);
    if check_base_url(base_url.as_bytes()).is_err() || !base_url.ends_with(STORAGE_PATH) {
        return Err(ConfigError {
            var: BASE_URL,
            reason: BASE_URL_RULE.to_owned(),
        });
    }
    let grant_seed = required(GRANT_KEY_SEED);
    let grant_key = GrantKey::from_seed_hex(&grant_seed).ok_or_else(|| ConfigError {
        var: GRANT_KEY_SEED,
        reason: "is not 64 lowercase hex digits".to_owned(),
    })?;
    if vars.get(MEDIA_KEY_SEED).as_deref() == Some(grant_seed.as_str()) {
        return Err(ConfigError {
            var: GRANT_KEY_SEED,
            reason: format!("is the same seed as {MEDIA_KEY_SEED}. Use a key of its own"),
        });
    }
    let retired_grant_key = retired_grant_key(vars, &grant_key)?;
    let defaults = ws_media::Limits::default();
    let limits = ws_media::Limits {
        max_stored_bytes: vars.integer(
            MAX_ACCOUNT_BYTES,
            defaults.max_stored_bytes,
            1..=1 << 50,
        )?,
        max_uploads: vars.integer(
            MAX_UPLOADS,
            defaults.max_uploads,
            1..=ws_media::MAX_MAX_UPLOADS,
        )?,
        lease_term_secs: vars
            .integer(
                LEASE_DAYS,
                defaults.lease_term_secs / 86_400,
                ws_media::MIN_LEASE_TERM_SECS / 86_400..=ws_media::MAX_LEASE_TERM_SECS / 86_400,
            )?
            .saturating_mul(86_400),
    };
    Ok(Some(HostedConfig {
        dir: PathBuf::from(required(STORAGE_DIR)),
        provider_id,
        base_url,
        grant_key,
        retired_grant_key,
        limits,
        sweep_interval: Duration::from_secs(vars.integer(SWEEP_INTERVAL, 300, 1..=600)?),
    }))
}

/// Reads the retired hub grant key: both settings or neither. The retired
/// key must be an ML-DSA-65 verification key other than the current one,
/// and its rotation time may not lie in the future, which would stretch
/// the cut-offs of section 12.
fn retired_grant_key(
    vars: &Vars<'_>,
    current: &GrantKey,
) -> Result<Option<RetiredGrantKey>, ConfigError> {
    let key = vars.get(RETIRED_GRANT_KEY);
    let rotated_at = vars.get(GRANT_KEY_ROTATED_AT);
    let (key, rotated_at) = match (key, rotated_at) {
        (None, None) => return Ok(None),
        (Some(key), Some(rotated_at)) => (key, rotated_at),
        (Some(_), None) => {
            return Err(ConfigError {
                var: GRANT_KEY_ROTATED_AT,
                reason: format!("is not set, but {RETIRED_GRANT_KEY} is. Set both or neither"),
            });
        }
        (None, Some(_)) => {
            return Err(ConfigError {
                var: RETIRED_GRANT_KEY,
                reason: format!("is not set, but {GRANT_KEY_ROTATED_AT} is. Set both or neither"),
            });
        }
    };
    let key = ws_media::parse_grant_verifying_key(&key).ok_or_else(|| ConfigError {
        var: RETIRED_GRANT_KEY,
        reason: "is not an ML-DSA-65 verification key in base64url without padding, as \
                 `ws-api --print-grant-key` prints it"
            .to_owned(),
    })?;
    if key.as_bytes() == current.verifying_key().as_bytes() {
        return Err(ConfigError {
            var: RETIRED_GRANT_KEY,
            reason: format!(
                "is the verification key of {GRANT_KEY_SEED}. Give the key before the rotation"
            ),
        });
    }
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    let rotated_at = rotated_at
        .parse::<u64>()
        .ok()
        .filter(|at| *at <= now)
        .ok_or_else(|| ConfigError {
            var: GRANT_KEY_ROTATED_AT,
            reason: "is not a time in seconds since the Unix epoch that has passed".to_owned(),
        })?;
    Ok(Some(RetiredGrantKey {
        key,
        rotated_at: UnixTime::from_secs(rotated_at),
    }))
}

/// The verification key of the hub grant key that `WS_HUB_GRANT_KEY_SEED`
/// in `vars` generates, in the form `WS_HUB_RETIRED_GRANT_KEY` takes. It
/// reads no other setting. `ws-api --print-grant-key` prints it, so an
/// operator can record it before a rotation.
///
/// # Errors
///
/// A [`ConfigError`] if the seed is missing or is not 64 lowercase hex
/// digits. The error never shows the seed.
pub fn grant_verifying_key(vars: &Vars<'_>) -> Result<String, ConfigError> {
    let seed = vars.get(GRANT_KEY_SEED).ok_or_else(|| ConfigError {
        var: GRANT_KEY_SEED,
        reason: "is not set".to_owned(),
    })?;
    GrantKey::from_seed_hex(&seed)
        .map(|key| key.verifying_key_text())
        .ok_or_else(|| ConfigError {
            var: GRANT_KEY_SEED,
            reason: "is not 64 lowercase hex digits".to_owned(),
        })
}

const AUDIENCE: &str = "WS_API_AUDIENCE";

/// Reads `WS_API_AUDIENCE`, which has no default: a hub that guessed its
/// audience would refuse every signed request, or accept requests meant
/// for another service.
fn audience(vars: &Vars<'_>) -> Result<Audience, ConfigError> {
    let value = vars.get(AUDIENCE).ok_or_else(|| ConfigError {
        var: AUDIENCE,
        reason: "is not set. Set it to the key id of the hub root key, 64 lowercase hex digits"
            .to_owned(),
    })?;
    // The error does not echo the value: a seed set here by mistake must
    // not reach the logs.
    ws_identity::parse_key_id(&value)
        .map(|key_id| Audience::from_bytes(*key_id.as_bytes()))
        .ok_or_else(|| ConfigError {
            var: AUDIENCE,
            reason: "is not a key id: use 64 lowercase hex digits".to_owned(),
        })
}

const MEDIA_KEY_SEED: &str = "WS_HUB_MEDIA_KEY_SEED";

/// Reads `WS_HUB_MEDIA_KEY_SEED`, which has no default: a hub must not
/// sign records with a key nobody chose. The error never shows the value.
fn media_key(vars: &Vars<'_>) -> Result<HubMediaKey, ConfigError> {
    let value = vars.get(MEDIA_KEY_SEED).ok_or_else(|| ConfigError {
        var: MEDIA_KEY_SEED,
        reason: "is not set. Set it to a secret seed of 64 lowercase hex digits, such as the \
                 output of `openssl rand -hex 32`"
            .to_owned(),
    })?;
    HubMediaKey::from_seed_hex(&value).ok_or_else(|| ConfigError {
        var: MEDIA_KEY_SEED,
        reason: "is not 64 lowercase hex digits".to_owned(),
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;

    // Written in pieces so the secret scanner in CI does not take this made-up
    // URL for a credential.
    const URL: &str = concat!("postgres://app:", "hunter2", "@db.internal/whitespace");
    const KEY_ID: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    /// A made-up seed for these tests only.
    const SEED: &str = "5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed";

    /// Parses `pairs` plus an audience and a media key seed, unless
    /// `pairs` sets them.
    fn parse(pairs: &[(&str, &str)]) -> Result<Config, ConfigError> {
        let mut map: HashMap<&str, &str> =
            HashMap::from([(AUDIENCE, KEY_ID), (MEDIA_KEY_SEED, SEED)]);
        map.extend(pairs.iter().copied());
        Config::from_vars(&Vars::new(|name| map.get(name).map(|v| (*v).to_owned())))
    }

    #[test]
    fn defaults() -> Result<(), ConfigError> {
        let config = parse(&[("DATABASE_URL", URL)])?;
        assert_eq!(config.addr.to_string(), "127.0.0.1:8080");
        assert_eq!(config.limits.body_limit, 1_048_576);
        assert_eq!(config.limits.request_timeout, Duration::from_secs(30));
        assert_eq!(config.shutdown_timeout, Duration::from_secs(20));
        assert_eq!(config.common.pool_size, 10);
        assert_eq!(config.audience.as_bytes()[..2], [0x01, 0x23]);
        Ok(())
    }

    #[test]
    fn requires_a_valid_audience() {
        let message = |value: &str| {
            parse(&[("DATABASE_URL", URL), (AUDIENCE, value)])
                .err()
                .map(|err| err.to_string())
        };
        assert_eq!(
            message("").as_deref(),
            Some(
                "WS_API_AUDIENCE: is not set. Set it to the key id of the hub root key, \
                 64 lowercase hex digits"
            )
        );
        let upper = KEY_ID.to_uppercase();
        let short = &KEY_ID[..62];
        for bad in [upper.as_str(), short, "hub", &format!("{KEY_ID}00")] {
            assert_eq!(
                message(bad).as_deref(),
                Some("WS_API_AUDIENCE: is not a key id: use 64 lowercase hex digits"),
            );
        }
    }

    #[test]
    fn requires_a_valid_media_key_seed_and_never_shows_it() {
        let message = |value: &str| {
            parse(&[("DATABASE_URL", URL), (MEDIA_KEY_SEED, value)])
                .err()
                .map(|err| err.to_string())
        };
        assert_eq!(
            message("").as_deref(),
            Some(
                "WS_HUB_MEDIA_KEY_SEED: is not set. Set it to a secret seed of 64 lowercase hex \
                 digits, such as the output of `openssl rand -hex 32`"
            )
        );
        let upper = SEED.to_uppercase();
        for bad in [upper.as_str(), &SEED[..62], &format!("{SEED}00"), "seed"] {
            let message = message(bad).unwrap_or_default();
            assert_eq!(
                message,
                "WS_HUB_MEDIA_KEY_SEED: is not 64 lowercase hex digits"
            );
        }
        let config = parse(&[("DATABASE_URL", URL)]).unwrap_or_else(|err| panic!("{err}"));
        let expected = HubMediaKey::from_seed_hex(SEED).unwrap_or_else(|| panic!("seed"));
        assert_eq!(config.media_key.key_id(), expected.key_id());
        let debug = format!("{config:?}");
        assert!(!debug.contains(SEED), "{debug}");
        assert!(!debug.contains("5eed5eed"), "{debug}");
    }

    #[test]
    fn reads_every_setting() -> Result<(), ConfigError> {
        let config = parse(&[
            ("DATABASE_URL", URL),
            ("WS_API_ADDR", "[::]:0"),
            ("WS_API_BODY_LIMIT_BYTES", "1"),
            ("WS_API_REQUEST_TIMEOUT_SECS", "3600"),
            ("WS_API_SHUTDOWN_TIMEOUT_SECS", "1"),
        ])?;
        assert_eq!(config.addr.to_string(), "[::]:0");
        assert_eq!(config.limits.body_limit, 1);
        assert_eq!(config.limits.request_timeout, Duration::from_secs(3600));
        assert_eq!(config.shutdown_timeout, Duration::from_secs(1));
        Ok(())
    }

    #[test]
    fn rejects_invalid_values_with_a_useful_message() {
        let cases = [
            (
                "WS_API_ADDR",
                "localhost:8080",
                "WS_API_ADDR: \"localhost:8080\" is not a socket address such as 127.0.0.1:8080",
            ),
            (
                "WS_API_ADDR",
                "127.0.0.1",
                "WS_API_ADDR: \"127.0.0.1\" is not a socket address such as 127.0.0.1:8080",
            ),
            (
                "WS_API_BODY_LIMIT_BYTES",
                "0",
                "WS_API_BODY_LIMIT_BYTES: \"0\" is not a whole number from 1 to 1073741824",
            ),
            (
                "WS_API_BODY_LIMIT_BYTES",
                "1073741825",
                "WS_API_BODY_LIMIT_BYTES: \"1073741825\" is not a whole number from 1 to 1073741824",
            ),
            (
                "WS_API_BODY_LIMIT_BYTES",
                "-1",
                "WS_API_BODY_LIMIT_BYTES: \"-1\" is not a whole number from 1 to 1073741824",
            ),
            (
                "WS_API_REQUEST_TIMEOUT_SECS",
                "0",
                "WS_API_REQUEST_TIMEOUT_SECS: \"0\" is not a whole number from 1 to 3600",
            ),
            (
                "WS_API_REQUEST_TIMEOUT_SECS",
                "1.5",
                "WS_API_REQUEST_TIMEOUT_SECS: \"1.5\" is not a whole number from 1 to 3600",
            ),
            (
                "WS_API_SHUTDOWN_TIMEOUT_SECS",
                "3601",
                "WS_API_SHUTDOWN_TIMEOUT_SECS: \"3601\" is not a whole number from 1 to 3600",
            ),
        ];
        for (var, value, message) in cases {
            match parse(&[("DATABASE_URL", URL), (var, value)]) {
                Ok(config) => panic!("{var}={value} was accepted: {config:?}"),
                Err(err) => assert_eq!(err.to_string(), message),
            }
        }
    }

    const DIR: &str = "/var/lib/whitespace/storage";
    const PROVIDER: &str = "7070707070707070707070707070707070707070707070707070707070707070";
    const HUB_URL: &str = "https://hub.example/hosted-storage";
    /// A made-up grant key seed for these tests only.
    const GRANT_SEED: &str = "9a9a9a9a9a9a9a9a9a9a9a9a9a9a9a9a9a9a9a9a9a9a9a9a9a9a9a9a9a9a9a9a";

    fn with_storage(extra: &[(&'static str, &str)]) -> Result<Config, ConfigError> {
        let mut pairs = vec![
            ("DATABASE_URL", URL),
            (STORAGE_DIR, DIR),
            (PROVIDER_ID, PROVIDER),
            (BASE_URL, HUB_URL),
            (GRANT_KEY_SEED, GRANT_SEED),
        ];
        pairs.extend_from_slice(extra);
        parse(&pairs)
    }

    #[test]
    fn hosted_storage_is_off_without_its_settings() -> Result<(), ConfigError> {
        assert!(parse(&[("DATABASE_URL", URL)])?.hosted.is_none());
        Ok(())
    }

    #[test]
    fn hosted_storage_has_defaults_and_hides_its_seed() -> Result<(), ConfigError> {
        let hosted = with_storage(&[])?
            .hosted
            .unwrap_or_else(|| panic!("hosted storage is off"));
        assert_eq!(hosted.dir, PathBuf::from(DIR));
        assert_eq!(hosted.provider_id, ProviderId::from_bytes([0x70; 32]));
        assert_eq!(hosted.base_url, HUB_URL);
        assert_eq!(hosted.limits.max_stored_bytes, 10 * 1024 * 1024 * 1024);
        assert_eq!(hosted.limits.max_uploads, 8);
        assert_eq!(hosted.limits.lease_term_secs, 7 * 86_400);
        assert_eq!(hosted.sweep_interval, Duration::from_secs(300));
        let expected = GrantKey::from_seed_hex(GRANT_SEED).unwrap_or_else(|| panic!("seed"));
        assert_eq!(hosted.grant_key.key_id(), expected.key_id());
        let debug = format!("{hosted:?}");
        assert!(!debug.contains("9a9a9a9a"), "{debug}");
        Ok(())
    }

    #[test]
    fn hosted_storage_reads_every_setting_at_its_bounds() -> Result<(), ConfigError> {
        let low = with_storage(&[
            (MAX_ACCOUNT_BYTES, "1"),
            (MAX_UPLOADS, "1"),
            (SWEEP_INTERVAL, "1"),
            (LEASE_DAYS, "2"),
        ])?
        .hosted
        .unwrap_or_else(|| panic!("hosted storage is off"));
        assert_eq!(low.limits.max_stored_bytes, 1);
        assert_eq!(low.limits.max_uploads, 1);
        assert_eq!(low.sweep_interval, Duration::from_secs(1));
        assert_eq!(low.limits.lease_term_secs, 2 * 86_400);
        let high = with_storage(&[
            (MAX_ACCOUNT_BYTES, "1125899906842624"),
            (MAX_UPLOADS, "1024"),
            (SWEEP_INTERVAL, "600"),
            (LEASE_DAYS, "365"),
        ])?
        .hosted
        .unwrap_or_else(|| panic!("hosted storage is off"));
        assert_eq!(high.limits.max_stored_bytes, 1 << 50);
        assert_eq!(high.limits.max_uploads, 1024);
        assert_eq!(high.sweep_interval, Duration::from_secs(600));
        assert_eq!(high.limits.lease_term_secs, 365 * 86_400);
        Ok(())
    }

    #[test]
    fn hosted_storage_refuses_values_past_its_bounds() {
        let cases = [
            (
                MAX_ACCOUNT_BYTES,
                "0",
                "is not a whole number from 1 to 1125899906842624",
            ),
            (
                MAX_ACCOUNT_BYTES,
                "1125899906842625",
                "is not a whole number from 1 to 1125899906842624",
            ),
            (MAX_UPLOADS, "0", "is not a whole number from 1 to 1024"),
            (MAX_UPLOADS, "1025", "is not a whole number from 1 to 1024"),
            (SWEEP_INTERVAL, "0", "is not a whole number from 1 to 600"),
            (SWEEP_INTERVAL, "601", "is not a whole number from 1 to 600"),
            (LEASE_DAYS, "1", "is not a whole number from 2 to 365"),
            (LEASE_DAYS, "366", "is not a whole number from 2 to 365"),
        ];
        for (var, value, reason) in cases {
            let message = with_storage(&[(var, value)])
                .err()
                .map(|err| err.to_string());
            assert_eq!(message, Some(format!("{var}: {value:?} {reason}")));
        }
    }

    #[test]
    fn half_configured_hosted_storage_refuses_to_start() {
        let message = parse(&[
            ("DATABASE_URL", URL),
            (STORAGE_DIR, DIR),
            (MAX_UPLOADS, "4"),
        ])
        .err()
        .map(|err| err.to_string());
        assert_eq!(
            message.as_deref(),
            Some(
                "WS_STORAGE_PROVIDER_ID: is not set, but WS_STORAGE_DIR, WS_STORAGE_MAX_UPLOADS \
                 are set. Hosted storage needs all of WS_STORAGE_DIR, WS_STORAGE_PROVIDER_ID, \
                 WS_STORAGE_BASE_URL, WS_HUB_GRANT_KEY_SEED, or none of WS_STORAGE_DIR, \
                 WS_STORAGE_PROVIDER_ID, WS_STORAGE_BASE_URL, WS_HUB_GRANT_KEY_SEED, \
                 WS_HUB_RETIRED_GRANT_KEY, WS_HUB_GRANT_KEY_ROTATED_AT, \
                 WS_STORAGE_MAX_ACCOUNT_BYTES, WS_STORAGE_MAX_UPLOADS, \
                 WS_STORAGE_SWEEP_INTERVAL_SECS, WS_MEDIA_LEASE_DAYS"
            )
        );
        let message = parse(&[("DATABASE_URL", URL), (LEASE_DAYS, "7")])
            .err()
            .map(|err| err.var);
        assert_eq!(message, Some(STORAGE_DIR));
    }

    #[test]
    fn hosted_storage_refuses_settings_that_break_the_protocol() {
        let message = |var: &'static str, value: &'static str| {
            with_storage(&[(var, value)])
                .err()
                .map(|err| err.to_string())
        };
        for url in [
            "https://hub.example/hosted-storage/",
            "https://hub.example/storage",
            "ftp://hub.example/hosted-storage",
            "hub.example/hosted-storage",
            "https://hub.example/hosted-storage?x=1",
            "https://hub.example/hosted-storage#x",
        ] {
            assert_eq!(
                message(BASE_URL, url).as_deref(),
                Some(
                    "WS_STORAGE_BASE_URL: Must be an HTTP or HTTPS base URL ending in \
                     `/hosted-storage`, without credentials, a query, a fragment or a \
                     trailing slash."
                ),
                "{url}"
            );
        }
        // Plain HTTP passes; TLS carries no security property here.
        assert!(message(BASE_URL, "http://hub.example/hosted-storage").is_none());
        assert_eq!(
            message(PROVIDER_ID, "70").as_deref(),
            Some("WS_STORAGE_PROVIDER_ID: is not 64 lowercase hex digits")
        );
        assert_eq!(
            message(GRANT_KEY_SEED, "seed").as_deref(),
            Some("WS_HUB_GRANT_KEY_SEED: is not 64 lowercase hex digits")
        );
        assert_eq!(
            message(GRANT_KEY_SEED, SEED).as_deref(),
            Some(
                "WS_HUB_GRANT_KEY_SEED: is the same seed as WS_HUB_MEDIA_KEY_SEED. Use a key of \
                 its own"
            )
        );
    }

    /// A base URL with credentials is refused, and neither the error nor
    /// any debug output shows the password. The URL is built at run time,
    /// so no file holds a literal URL with credentials.
    #[test]
    fn a_base_url_with_credentials_never_shows_them() {
        let password = ["s3ntinel", "Pa55"].concat();
        let user = ["https", "://", "op"].concat();
        let url = format!("{user}:{password}@hub.example/hosted-storage");
        let mut map: HashMap<&str, String> = HashMap::from([
            (AUDIENCE, KEY_ID.to_owned()),
            (MEDIA_KEY_SEED, SEED.to_owned()),
            ("DATABASE_URL", URL.to_owned()),
            (STORAGE_DIR, DIR.to_owned()),
            (PROVIDER_ID, PROVIDER.to_owned()),
            (GRANT_KEY_SEED, GRANT_SEED.to_owned()),
        ]);
        map.insert(BASE_URL, url);
        let result = Config::from_vars(&Vars::new(|name| map.get(name).cloned()));
        let Err(err) = result else {
            panic!("a base URL with credentials was accepted");
        };
        let shown = format!("{err} {err:?}");
        assert!(!shown.contains(&password), "{shown}");
        assert!(shown.contains("without credentials"), "{shown}");
    }

    const RETIRED_SEED: &str = "4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b4b";

    /// The verification key of the retired test key, as
    /// `ws-api --print-grant-key` prints it.
    fn retired_key() -> String {
        GrantKey::from_seed_hex(RETIRED_SEED)
            .unwrap_or_else(|| panic!("seed"))
            .verifying_key_text()
    }

    #[test]
    fn a_retired_grant_key_is_read_and_checked() {
        let retired_text = retired_key();
        let config = with_storage(&[
            (RETIRED_GRANT_KEY, retired_text.as_str()),
            (GRANT_KEY_ROTATED_AT, "1700000000"),
        ])
        .unwrap_or_else(|err| panic!("{err}"));
        let hosted = config
            .hosted
            .unwrap_or_else(|| panic!("hosted storage is off"));
        let retired = hosted
            .retired_grant_key
            .clone()
            .unwrap_or_else(|| panic!("no retired key"));
        let expected = GrantKey::from_seed_hex(RETIRED_SEED).unwrap_or_else(|| panic!("seed"));
        assert_eq!(retired.key.as_bytes(), expected.verifying_key().as_bytes());
        assert_eq!(retired.rotated_at, UnixTime::from_secs(1_700_000_000));
        assert!(
            with_storage(&[])
                .unwrap_or_else(|err| panic!("{err}"))
                .hosted
                .is_some_and(|hosted| hosted.retired_grant_key.is_none())
        );

        let message =
            |pairs: &[(&'static str, &str)]| with_storage(pairs).err().map(|err| err.to_string());
        assert_eq!(
            message(&[(RETIRED_GRANT_KEY, retired_text.as_str())]).as_deref(),
            Some(
                "WS_HUB_GRANT_KEY_ROTATED_AT: is not set, but WS_HUB_RETIRED_GRANT_KEY is. Set \
                 both or neither"
            )
        );
        assert_eq!(
            message(&[(GRANT_KEY_ROTATED_AT, "1700000000")]).as_deref(),
            Some(
                "WS_HUB_RETIRED_GRANT_KEY: is not set, but WS_HUB_GRANT_KEY_ROTATED_AT is. Set \
                 both or neither"
            )
        );
        let current = GrantKey::from_seed_hex(GRANT_SEED)
            .unwrap_or_else(|| panic!("seed"))
            .verifying_key_text();
        assert_eq!(
            message(&[
                (RETIRED_GRANT_KEY, current.as_str()),
                (GRANT_KEY_ROTATED_AT, "1700000000")
            ])
            .as_deref(),
            Some(
                "WS_HUB_RETIRED_GRANT_KEY: is the verification key of WS_HUB_GRANT_KEY_SEED. \
                 Give the key before the rotation"
            )
        );
        for bad_time in ["soon", "-1", "18446744073709551615"] {
            assert_eq!(
                message(&[
                    (RETIRED_GRANT_KEY, retired_text.as_str()),
                    (GRANT_KEY_ROTATED_AT, bad_time)
                ])
                .as_deref(),
                Some(
                    "WS_HUB_GRANT_KEY_ROTATED_AT: is not a time in seconds since the Unix epoch \
                     that has passed"
                ),
                "{bad_time}"
            );
        }
        // A seed where the verification key belongs is refused, and the
        // error does not show it.
        let shown = message(&[
            (RETIRED_GRANT_KEY, RETIRED_SEED),
            (GRANT_KEY_ROTATED_AT, "1700000000"),
        ])
        .unwrap_or_default();
        assert_eq!(
            shown,
            "WS_HUB_RETIRED_GRANT_KEY: is not an ML-DSA-65 verification key in base64url \
             without padding, as `ws-api --print-grant-key` prints it"
        );
        // The setting it replaced stops the start, without showing the seed.
        let shown = message(&[(RETIRED_GRANT_KEY_SEED, RETIRED_SEED)]).unwrap_or_default();
        assert!(
            shown.starts_with("WS_HUB_RETIRED_GRANT_KEY_SEED: is no longer read"),
            "{shown}"
        );
        assert!(!shown.contains(RETIRED_SEED), "{shown}");
    }

    #[test]
    fn the_grant_verifying_key_comes_from_the_seed_alone() {
        let vars = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(key, _)| *key == name)
                    .map(|(_, value)| (*value).to_owned())
            }
        };
        let lookup = vars(&[(GRANT_KEY_SEED, RETIRED_SEED)]);
        assert_eq!(
            grant_verifying_key(&Vars::new(lookup)).ok(),
            Some(retired_key())
        );
        let lookup = vars(&[]);
        assert_eq!(
            grant_verifying_key(&Vars::new(lookup))
                .err()
                .map(|err| err.to_string())
                .as_deref(),
            Some("WS_HUB_GRANT_KEY_SEED: is not set")
        );
        let lookup = vars(&[(GRANT_KEY_SEED, "4b4b")]);
        assert_eq!(
            grant_verifying_key(&Vars::new(lookup))
                .err()
                .map(|err| err.to_string())
                .as_deref(),
            Some("WS_HUB_GRANT_KEY_SEED: is not 64 lowercase hex digits")
        );
    }

    #[test]
    fn shared_settings_are_checked_too() {
        let err = parse(&[]).err().map(|err| err.to_string());
        assert_eq!(err.as_deref(), Some("DATABASE_URL: is not set"));
    }

    #[test]
    fn debug_output_hides_the_database_url() -> Result<(), ConfigError> {
        let debug = format!("{:?}", parse(&[("DATABASE_URL", URL)])?);
        assert!(!debug.contains("hunter2"), "{debug}");
        assert!(debug.contains("<redacted>"), "{debug}");
        Ok(())
    }
}
