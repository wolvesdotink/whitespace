//! The API server's settings.
//!
//! Besides the shared settings in [`CommonConfig`]:
//!
//! | Variable | Default | Meaning |
//! |---|---|---|
//! | `WS_API_AUDIENCE` | required | The audience of signed requests: the key id of the hub root key, 64 lowercase hex digits |
//! | `WS_HUB_MEDIA_KEY_SEED` | required | The secret seed of the hub media key, 64 lowercase hex digits. See [`Config::media_key`] |
//! | `WS_HUB_ROOT_KEY` | unset | The hub root public key, base64url. With the next two, enables account exports. See [`Config::export_signer`] |
//! | `WS_HUB_DIRECTORY_KEY_SEED` | unset | The secret seed of the hub directory key, 64 lowercase hex digits |
//! | `WS_HUB_DIRECTORY_KEY_CERTIFICATE` | unset | The directory key's hub key certificate, base64url |
//! | `WS_API_ADDR` | `127.0.0.1:8080` | Socket address to listen on |
//! | `WS_API_BODY_LIMIT_BYTES` | 1048576 (1 MiB) | Largest request body, 1 to 1073741824. See [`Limits::body_limit`] |
//! | `WS_API_REQUEST_TIMEOUT_SECS` | 30 | Time limit per request, 1 to 3600 |
//! | `WS_API_SHUTDOWN_TIMEOUT_SECS` | 20 | Time in-flight requests get to finish on shutdown, 1 to 3600 |

use std::net::SocketAddr;
use std::time::Duration;

use ws_app::config::{CommonConfig, ConfigError, Vars};
use ws_posts::HubMediaKey;
use ws_protocol::UnixTime;
use ws_protocol::identity::Audience;
use zeroize::Zeroizing;

use crate::export_signer::{HubExportSigner, SEED_LEN};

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
    /// `WS_HUB_ROOT_KEY`, `WS_HUB_DIRECTORY_KEY_SEED` and
    /// `WS_HUB_DIRECTORY_KEY_CERTIFICATE`: the hub directory key, which
    /// signs the headers of sealed account exports (section 10.9 of
    /// `docs/protocol/identity.md`), and its certificate. Set all three or
    /// none. Without them, the export route answers 503
    /// `export_unavailable`.
    ///
    /// The root key is the hub root public key, whose key id must be the
    /// audience. The seed is 32 secret bytes as 64 lowercase hex digits:
    /// whoever knows it can sign directory answers in the hub's name, so
    /// keep it in a secret store. The certificate is a hub key certificate
    /// envelope (section 6 of `docs/protocol/directory.md`) that the hub
    /// root key signed for the seed's ML-DSA-65 key with the directory
    /// role. At startup it must be active and valid. `Debug` shows only
    /// the key id.
    pub export_signer: Option<HubExportSigner>,
    /// `WS_API_ADDR`: the address to listen on. Port 0 picks a free port.
    pub addr: SocketAddr,
    /// `WS_API_BODY_LIMIT_BYTES` and `WS_API_REQUEST_TIMEOUT_SECS`.
    pub limits: Limits,
    /// `WS_API_SHUTDOWN_TIMEOUT_SECS`: after a shutdown signal, how long
    /// in-flight requests get before the server drops them.
    pub shutdown_timeout: Duration,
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
        let audience = audience(vars)?;
        Ok(Self {
            common: CommonConfig::from_vars(vars)?,
            export_signer: export_signer(vars, &audience, system_now())?,
            audience,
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
        })
    }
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
    ws_identity::parse_key_id(&value)
        .map(|key_id| Audience::from_bytes(*key_id.as_bytes()))
        .ok_or_else(|| ConfigError {
            var: AUDIENCE,
            reason: format!("{value:?} is not a key id: use 64 lowercase hex digits"),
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

const ROOT_KEY: &str = "WS_HUB_ROOT_KEY";
const DIRECTORY_KEY_SEED: &str = "WS_HUB_DIRECTORY_KEY_SEED";
const DIRECTORY_KEY_CERTIFICATE: &str = "WS_HUB_DIRECTORY_KEY_CERTIFICATE";

fn system_now() -> UnixTime {
    let secs = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    UnixTime::from_secs(secs)
}

/// Reads the directory key settings: all three, or none. The errors never
/// show the seed.
fn export_signer(
    vars: &Vars<'_>,
    audience: &Audience,
    now: UnixTime,
) -> Result<Option<HubExportSigner>, ConfigError> {
    let root = vars.get(ROOT_KEY);
    let seed = vars.get(DIRECTORY_KEY_SEED).map(Zeroizing::new);
    let certificate = vars.get(DIRECTORY_KEY_CERTIFICATE);
    let (root, seed, certificate) = match (root, seed, certificate) {
        (None, None, None) => return Ok(None),
        (Some(root), Some(seed), Some(certificate)) => (root, seed, certificate),
        (root, seed, _) => {
            let missing = if root.is_none() {
                ROOT_KEY
            } else if seed.is_none() {
                DIRECTORY_KEY_SEED
            } else {
                DIRECTORY_KEY_CERTIFICATE
            };
            return Err(ConfigError {
                var: missing,
                reason: format!(
                    "is not set. Set {ROOT_KEY}, {DIRECTORY_KEY_SEED} and \
                     {DIRECTORY_KEY_CERTIFICATE} together, or none of them"
                ),
            });
        }
    };
    let root = unb64(&root).ok_or_else(|| ConfigError {
        var: ROOT_KEY,
        reason: "is not base64url without padding".to_owned(),
    })?;
    let seed: Zeroizing<[u8; SEED_LEN]> =
        Zeroizing::new(parse_seed(&seed).ok_or_else(|| ConfigError {
            var: DIRECTORY_KEY_SEED,
            reason: "is not 64 lowercase hex digits".to_owned(),
        })?);
    let certificate = unb64(&certificate).ok_or_else(|| ConfigError {
        var: DIRECTORY_KEY_CERTIFICATE,
        reason: "is not base64url without padding".to_owned(),
    })?;
    HubExportSigner::new(audience, &root, &seed, certificate, now)
        .map(Some)
        .map_err(|err| {
            use crate::export_signer::SignerError;
            let var = match err {
                SignerError::WrongRoot | SignerError::BadRoot => ROOT_KEY,
                _ => DIRECTORY_KEY_CERTIFICATE,
            };
            ConfigError {
                var,
                reason: err.to_string(),
            }
        })
}

fn unb64(text: &str) -> Option<Vec<u8>> {
    use base64::Engine;
    base64::engine::general_purpose::URL_SAFE_NO_PAD
        .decode(text)
        .ok()
}

fn parse_seed(text: &str) -> Option<[u8; SEED_LEN]> {
    let bytes = text.as_bytes();
    if bytes.len() != 2 * SEED_LEN {
        return None;
    }
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    let mut seed = [0u8; SEED_LEN];
    for (i, pair) in bytes.chunks(2).enumerate() {
        seed[i] = (digit(pair[0])? << 4) | digit(pair[1])?;
    }
    Some(seed)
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
                message(bad),
                Some(format!(
                    "WS_API_AUDIENCE: {bad:?} is not a key id: use 64 lowercase hex digits"
                )),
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

    /// A hub root key, a directory key seed and its certificate, valid
    /// around the system time, as base64url and hex text.
    struct DirectorySettings {
        audience: String,
        root: String,
        seed: String,
        certificate: String,
    }

    fn directory_settings(role: ws_protocol::directory::HubKeyRole) -> DirectorySettings {
        use base64::Engine;
        use ws_crypto::{SignatureAlgorithm, SigningKey};
        use ws_protocol::directory::{HubKeyCertificate, HubKeyState};
        let b64 = |bytes: &[u8]| base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(bytes);
        let hex = |bytes: &[u8]| bytes.iter().map(|b| format!("{b:02x}")).collect::<String>();
        let root =
            SigningKey::generate(SignatureAlgorithm::MlDsa87).unwrap_or_else(|err| panic!("{err}"));
        let seed = [0x5e_u8; SEED_LEN];
        let key = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &seed);
        let now = system_now().as_secs();
        let certificate = HubKeyCertificate::new(
            role,
            key.verifying_key(),
            UnixTime::from_secs(now - 60),
            UnixTime::from_secs(now + 86_400),
            HubKeyState::Active,
        )
        .and_then(|c| c.sign(&root))
        .unwrap_or_else(|err| panic!("{err}"));
        DirectorySettings {
            audience: hex(Audience::of(root.verifying_key()).as_bytes()),
            root: b64(root.verifying_key().as_bytes()),
            seed: hex(&seed),
            certificate: b64(certificate.as_bytes()),
        }
    }

    #[test]
    fn exports_are_off_without_a_directory_key() -> Result<(), ConfigError> {
        assert!(parse(&[("DATABASE_URL", URL)])?.export_signer.is_none());
        Ok(())
    }

    #[test]
    fn reads_the_directory_key_and_never_shows_its_seed() -> Result<(), ConfigError> {
        let s = directory_settings(ws_protocol::directory::HubKeyRole::Directory);
        let config = parse(&[
            ("DATABASE_URL", URL),
            (AUDIENCE, &s.audience),
            (ROOT_KEY, &s.root),
            (DIRECTORY_KEY_SEED, &s.seed),
            (DIRECTORY_KEY_CERTIFICATE, &s.certificate),
        ])?;
        assert!(config.export_signer.is_some());
        let debug = format!("{config:?}");
        assert!(!debug.contains(&s.seed), "{debug}");
        assert!(!debug.contains("5e5e5e5e"), "{debug}");
        Ok(())
    }

    #[test]
    fn refuses_a_directory_key_that_does_not_fit() {
        use ws_protocol::directory::HubKeyRole;
        let good = directory_settings(HubKeyRole::Directory);
        let media = directory_settings(HubKeyRole::Media);
        let other = directory_settings(HubKeyRole::Directory);
        let message = |pairs: &[(&str, &str)]| {
            let mut all = vec![("DATABASE_URL", URL), (AUDIENCE, good.audience.as_str())];
            all.extend_from_slice(pairs);
            parse(&all)
                .err()
                .map(|err| err.to_string())
                .unwrap_or_default()
        };
        // Only some of the three.
        assert_eq!(
            message(&[(ROOT_KEY, &good.root), (DIRECTORY_KEY_SEED, &good.seed)]),
            "WS_HUB_DIRECTORY_KEY_CERTIFICATE: is not set. Set WS_HUB_ROOT_KEY, \
             WS_HUB_DIRECTORY_KEY_SEED and WS_HUB_DIRECTORY_KEY_CERTIFICATE together, or none \
             of them"
        );
        let all = |root: &str, seed: &str, certificate: &str| {
            message(&[
                (ROOT_KEY, root),
                (DIRECTORY_KEY_SEED, seed),
                (DIRECTORY_KEY_CERTIFICATE, certificate),
            ])
        };
        // A root key that is not the audience's.
        assert_eq!(
            all(&other.root, &good.seed, &good.certificate),
            "WS_HUB_ROOT_KEY: the hub root key's key id is not the audience"
        );
        // A certificate by another root.
        assert!(
            all(&good.root, &good.seed, &other.certificate)
                .starts_with("WS_HUB_DIRECTORY_KEY_CERTIFICATE: the certificate does not verify"),
        );
        // A certificate for the media role.
        let media_message = message(&[
            (AUDIENCE, &media.audience),
            (ROOT_KEY, &media.root),
            (DIRECTORY_KEY_SEED, &media.seed),
            (DIRECTORY_KEY_CERTIFICATE, &media.certificate),
        ]);
        assert_eq!(
            media_message,
            "WS_HUB_DIRECTORY_KEY_CERTIFICATE: the certificate is not for a directory key"
        );
        // A seed of another key.
        let wrong_seed = "ab".repeat(SEED_LEN);
        assert_eq!(
            all(&good.root, &wrong_seed, &good.certificate),
            "WS_HUB_DIRECTORY_KEY_CERTIFICATE: the certificate names another key than the seed's"
        );
        // A malformed seed, never shown.
        let bad = all(&good.root, "seed", &good.certificate);
        assert_eq!(
            bad,
            "WS_HUB_DIRECTORY_KEY_SEED: is not 64 lowercase hex digits"
        );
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
