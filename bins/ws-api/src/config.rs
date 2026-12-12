//! The API server's settings.
//!
//! Besides the shared settings in [`CommonConfig`]:
//!
//! | Variable | Default | Meaning |
//! |---|---|---|
//! | `WS_HUB_ROOT_KEY_FILE` | required | The file with the hub root public key, 2593 bytes as `ws-rootkey generate` writes it. See [`Config::root_key`] |
//! | `WS_HUB_KEY_CERTIFICATES` | required | One regular certificate file or a directory of regular certificate files. See [`Config::certificates`] |
//! | `WS_HUB_MEDIA_KEY_SEED` | required | The secret seed of the hub media key, 64 lowercase hex digits. See [`Config::media_key`] |
//! | `WS_HUB_DIRECTORY_KEY_SEED` | required | The secret seed of the hub directory key, 64 lowercase hex digits. See [`Config::directory_key`] |
//! | `WS_HUB_GRANT_KEY_SEED` | unset | The secret seed of the hub grant key, 64 lowercase hex digits. See [`Config::grant_key`] |
//! | `WS_DIRECTORY_PROVIDERS_FILE` | unset: no provider | The storage providers the directory answers for. See [`Config::providers`] |
//! | `WS_API_AUDIENCE` | the key id of the hub root key | If set, it must equal the key id of the hub root key, 64 lowercase hex digits |
//! | `WS_API_ADDR` | `127.0.0.1:8080` | Socket address to listen on |
//! | `WS_API_BODY_LIMIT_BYTES` | 1048576 (1 MiB) | Largest request body, 1 to 1073741824. See [`Limits::body_limit`] |
//! | `WS_API_REQUEST_TIMEOUT_SECS` | 30 | Time limit per request, 1 to 3600 |
//! | `WS_API_SHUTDOWN_TIMEOUT_SECS` | 20 | Time in-flight requests get to finish on shutdown, 1 to 3600 |

use std::net::SocketAddr;
use std::path::Path;
use std::time::Duration;

use ws_app::config::{CommonConfig, ConfigError, Vars};
use ws_crypto::{SIGNING_SEED_LEN, SignatureAlgorithm, SigningKey, VerifyingKey};
use ws_directory::{CertificateFile, DirectoryKey, ProviderSetting};
use ws_posts::HubMediaKey;
use ws_protocol::KeyId;
use ws_protocol::directory::HUB_WORKING_KEY_ALGORITHM;
use ws_protocol::identity::Audience;
use zeroize::Zeroizing;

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

/// Everything the API server reads from the environment, and the files
/// its settings name.
#[derive(Debug)]
pub struct Config {
    /// The settings shared with the worker.
    pub common: CommonConfig,
    /// The audience that signed requests must name: the key id of the hub
    /// root key (section 10.2 of `docs/protocol/identity.md`), computed
    /// from [`root_key`](Self::root_key). `WS_API_AUDIENCE` may name it
    /// too, and the server refuses to start if it names another.
    pub audience: Audience,
    /// `WS_HUB_ROOT_KEY_FILE`: the hub root public key, from a file of
    /// exactly the 2593 bytes of the encoded ML-DSA-87 verifying key, as
    /// `ws-rootkey generate` writes it. Required. The hub holds only the
    /// public key: the root key signs certificates offline (section 6.3 of
    /// `docs/protocol/directory.md`).
    pub root_key: VerifyingKey,
    /// `WS_HUB_KEY_CERTIFICATES`: the hub key certificates the root key
    /// signed, as envelope files. Use one regular certificate file or a directory of regular certificate files. The loader skips hidden entries and subdirectories and rejects other non-hidden entries.
    /// Symbolic links are followed. Each file is at most
    /// [`ws_protocol::limits::MAX_ENVELOPE_LEN`] bytes. Required. They are
    /// checked at start with the certificates the hub accepted at earlier
    /// starts, see [`crate::load_hub_keys`], and served at
    /// `/directory/hub-keys`.
    pub certificates: Vec<CertificateFile>,
    /// `WS_HUB_MEDIA_KEY_SEED`: the 32-byte seed of the hub media key, the
    /// ML-DSA-65 key that signs publication records (section 12.5 of
    /// `docs/protocol/posts.md`), as 64 lowercase hex digits. Required:
    /// the hub signs every published post with it. Whoever knows the seed
    /// can sign records in the hub's name, so keep it in a secret store and
    /// never in a file in the repository. `Debug` shows only the key id.
    ///
    /// To rotate the key, start the hub with a new seed and a certificate
    /// for it. The posts module keeps every key that signed a stored record
    /// in its own table.
    pub media_key: HubMediaKey,
    /// `WS_HUB_DIRECTORY_KEY_SEED`: the 32-byte seed of the hub directory
    /// key, the ML-DSA-65 key that signs the directory's answers (section
    /// 6.1 of `docs/protocol/directory.md`), as 64 lowercase hex digits.
    /// Required. A secret like the media key seed. `Debug` shows only the
    /// key id.
    pub directory_key: DirectoryKey,
    /// `WS_HUB_GRANT_KEY_SEED`: the 32-byte seed of the hub grant key, as
    /// 64 lowercase hex digits. Optional: nothing in this server signs with
    /// it yet, and only its verifying key is kept. When it is set, the
    /// server checks at start that a certificate lets it sign, as for the
    /// other working keys, so that it is ready when the storage side
    /// needs it.
    pub grant_key: Option<VerifyingKey>,
    /// `WS_DIRECTORY_PROVIDERS_FILE`: the storage providers the directory
    /// answers for, from a JSON file, see [`ws_directory::parse_providers`].
    /// Unset: the directory answers for no provider.
    pub providers: Vec<ProviderSetting>,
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
        let common = CommonConfig::from_vars(vars)?;
        let root_key = root_key(vars)?;
        Ok(Self {
            common,
            audience: audience(vars, &root_key)?,
            certificates: certificates(vars)?,
            media_key: media_key(vars, &root_key)?,
            directory_key: directory_key(vars, &root_key)?,
            grant_key: grant_key(vars, &root_key)?,
            providers: providers(vars)?,
            root_key,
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

/// Reads `WS_API_AUDIENCE`, which may only confirm the key id of
/// `root_key`: a hub that named another audience would refuse every signed
/// request, or accept requests meant for another service.
fn audience(vars: &Vars<'_>, root_key: &VerifyingKey) -> Result<Audience, ConfigError> {
    let computed = Audience::from_bytes(*KeyId::of(root_key).as_bytes());
    let Some(value) = vars.get(AUDIENCE) else {
        return Ok(computed);
    };
    let named = ws_identity::parse_key_id(&value)
        .map(|key_id| Audience::from_bytes(*key_id.as_bytes()))
        .ok_or_else(|| ConfigError {
            var: AUDIENCE,
            reason: format!("{value:?} is not a key id: use 64 lowercase hex digits"),
        })?;
    if named != computed {
        return Err(ConfigError {
            var: AUDIENCE,
            reason: format!(
                "{value:?} is not the key id of the hub root key in {ROOT_KEY_FILE}. Leave it \
                 unset, or set it to that key id"
            ),
        });
    }
    Ok(named)
}

const ROOT_KEY_FILE: &str = "WS_HUB_ROOT_KEY_FILE";

fn required(vars: &Vars<'_>, var: &'static str, what: &str) -> Result<String, ConfigError> {
    vars.get(var).ok_or_else(|| ConfigError {
        var,
        reason: format!("is not set. Set it to {what}"),
    })
}

fn root_key(vars: &Vars<'_>) -> Result<VerifyingKey, ConfigError> {
    let path = required(
        vars,
        ROOT_KEY_FILE,
        "the path of the hub root public key, as `ws-rootkey generate` writes it",
    )?;
    ws_directory::read_root_key(Path::new(&path)).map_err(|err| ConfigError {
        var: ROOT_KEY_FILE,
        reason: err.to_string(),
    })
}

const CERTIFICATES: &str = "WS_HUB_KEY_CERTIFICATES";

fn certificates(vars: &Vars<'_>) -> Result<Vec<CertificateFile>, ConfigError> {
    let path = required(
        vars,
        CERTIFICATES,
        "a hub key certificate file, or a directory of them, as `ws-rootkey certify` writes them",
    )?;
    ws_directory::read_certificates(Path::new(&path)).map_err(|err| ConfigError {
        var: CERTIFICATES,
        reason: err.to_string(),
    })
}

const DIRECTORY_KEY_SEED: &str = "WS_HUB_DIRECTORY_KEY_SEED";

/// The message for a seed setting that is not set.
const SEED_HINT: &str =
    "a secret seed of 64 lowercase hex digits, such as the output of `openssl rand -hex 32`";

fn directory_key(vars: &Vars<'_>, root_key: &VerifyingKey) -> Result<DirectoryKey, ConfigError> {
    let seed = working_seed(vars, DIRECTORY_KEY_SEED, root_key)?;
    Ok(DirectoryKey::from_seed(&seed))
}

const GRANT_KEY_SEED: &str = "WS_HUB_GRANT_KEY_SEED";

/// Reads `WS_HUB_GRANT_KEY_SEED` and keeps only the verifying key. The
/// error never shows the value, and the seed's memory is cleared.
fn grant_key(
    vars: &Vars<'_>,
    root_key: &VerifyingKey,
) -> Result<Option<VerifyingKey>, ConfigError> {
    if vars.get(GRANT_KEY_SEED).is_none() {
        return Ok(None);
    }
    let seed = working_seed(vars, GRANT_KEY_SEED, root_key)?;
    let key = SigningKey::from_random_seed(HUB_WORKING_KEY_ALGORITHM, &seed);
    Ok(Some(key.verifying_key().clone()))
}

/// Reads the seed of a working key from `var`, which is required.
///
/// The value goes into cleared memory as soon as it is read, and is
/// decoded in place into cleared memory, also when it is malformed. No
/// error shows it.
///
/// The seed must not be the seed of the hub root key: the root key stays
/// offline (section 6.3 of `docs/protocol/directory.md`), and a working
/// key made from the root seed would put that seed on the hub. The root
/// key is ML-DSA-87 and the working keys ML-DSA-65, so the key ids of the
/// two never match: the check derives the ML-DSA-87 key of the seed and
/// compares it with `root_key`.
fn working_seed(
    vars: &Vars<'_>,
    var: &'static str,
    root_key: &VerifyingKey,
) -> Result<Zeroizing<[u8; SIGNING_SEED_LEN]>, ConfigError> {
    let value = Zeroizing::new(required(vars, var, SEED_HINT)?);
    let mut seed = Zeroizing::new([0u8; SIGNING_SEED_LEN]);
    if !decode_seed(value.as_bytes(), &mut seed) {
        return Err(ConfigError {
            var,
            reason: "is not 64 lowercase hex digits".to_owned(),
        });
    }
    let as_root = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa87, &seed);
    if as_root.verifying_key() == root_key {
        return Err(ConfigError {
            var,
            reason: format!(
                "is the seed of the hub root key in {ROOT_KEY_FILE}. Keep the root seed offline, \
                 and give each working key a seed of its own"
            ),
        });
    }
    Ok(seed)
}

/// Decodes 64 lowercase hex digits into `seed`, in place. Returns whether
/// `text` was that.
fn decode_seed(text: &[u8], seed: &mut [u8; SIGNING_SEED_LEN]) -> bool {
    if text.len() != 2 * SIGNING_SEED_LEN {
        return false;
    }
    let digit = |c: u8| match c {
        b'0'..=b'9' => Some(c - b'0'),
        b'a'..=b'f' => Some(c - b'a' + 10),
        _ => None,
    };
    for (byte, pair) in seed.iter_mut().zip(text.as_chunks::<2>().0) {
        match (digit(pair[0]), digit(pair[1])) {
            (Some(high), Some(low)) => *byte = (high << 4) | low,
            _ => return false,
        }
    }
    true
}

const PROVIDERS_FILE: &str = "WS_DIRECTORY_PROVIDERS_FILE";

fn providers(vars: &Vars<'_>) -> Result<Vec<ProviderSetting>, ConfigError> {
    let Some(path) = vars.get(PROVIDERS_FILE) else {
        return Ok(Vec::new());
    };
    ws_directory::read_providers(Path::new(&path)).map_err(|err| ConfigError {
        var: PROVIDERS_FILE,
        reason: err.to_string(),
    })
}

const MEDIA_KEY_SEED: &str = "WS_HUB_MEDIA_KEY_SEED";

/// Reads `WS_HUB_MEDIA_KEY_SEED`, which has no default: a hub must not
/// sign records with a key nobody chose. The error never shows the value.
fn media_key(vars: &Vars<'_>, root_key: &VerifyingKey) -> Result<HubMediaKey, ConfigError> {
    let seed = working_seed(vars, MEDIA_KEY_SEED, root_key)?;
    Ok(HubMediaKey::from_seed(&seed))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::path::PathBuf;

    use super::*;

    // Written in pieces so the secret scanner in CI does not take this made-up
    // URL for a credential.
    const URL: &str = concat!("postgres://app:", "hunter2", "@db.internal/whitespace");
    /// A key id that is not the test root key's.
    const KEY_ID: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
    /// Made-up seeds for these tests only.
    const SEED: &str = "5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed5eed";
    const DIRECTORY_SEED: &str = "d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1d1";
    const GRANT_SEED: &str = "6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a6a";

    fn root() -> SigningKey {
        SigningKey::from_random_seed(SignatureAlgorithm::MlDsa87, &[0x01; 32])
    }

    fn root_id() -> String {
        KeyId::of(root().verifying_key())
            .as_bytes()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect()
    }

    /// The files the settings name: the root key and a certificate file.
    /// The file's bytes are read here and checked only at start.
    struct Files(PathBuf);

    impl Files {
        fn new() -> Self {
            let name: [u8; 16] = ws_crypto::random_bytes().unwrap_or_else(|e| panic!("{e}"));
            let hex: String = name.iter().map(|b| format!("{b:02x}")).collect();
            let dir = std::env::temp_dir().join(format!("ws-api-config-{hex}"));
            std::fs::create_dir_all(&dir).unwrap_or_else(|e| panic!("{e}"));
            std::fs::write(dir.join("root.public"), root().verifying_key().as_bytes())
                .unwrap_or_else(|e| panic!("{e}"));
            std::fs::write(dir.join("hub.cert"), b"certificate bytes")
                .unwrap_or_else(|e| panic!("{e}"));
            Self(dir)
        }

        fn path(&self, name: &str) -> String {
            self.0.join(name).display().to_string()
        }
    }

    impl Drop for Files {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    /// Parses `pairs` plus the root key, the certificates and the seeds of
    /// the media and directory keys, unless `pairs` sets them.
    fn parse(pairs: &[(&str, &str)]) -> Result<Config, ConfigError> {
        let files = Files::new();
        let root = files.path("root.public");
        let certificates = files.path("hub.cert");
        let mut map: HashMap<&str, &str> = HashMap::from([
            (ROOT_KEY_FILE, root.as_str()),
            (CERTIFICATES, certificates.as_str()),
            (MEDIA_KEY_SEED, SEED),
            (DIRECTORY_KEY_SEED, DIRECTORY_SEED),
        ]);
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
        assert!(config.grant_key.is_none());
        assert!(config.providers.is_empty());
        Ok(())
    }

    #[test]
    fn the_audience_is_the_root_key_id_and_may_only_confirm_it() {
        let config = parse(&[("DATABASE_URL", URL)]).unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(
            config.audience.as_bytes(),
            KeyId::of(root().verifying_key()).as_bytes()
        );
        assert_eq!(&config.root_key, root().verifying_key());
        let id = root_id();
        let confirmed = parse(&[("DATABASE_URL", URL), (AUDIENCE, id.as_str())])
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(confirmed.audience, config.audience);

        let message = |value: &str| {
            parse(&[("DATABASE_URL", URL), (AUDIENCE, value)])
                .err()
                .map(|err| err.to_string())
        };
        assert_eq!(
            message(KEY_ID),
            Some(format!(
                "WS_API_AUDIENCE: \"{KEY_ID}\" is not the key id of the hub root key in \
                 WS_HUB_ROOT_KEY_FILE. Leave it unset, or set it to that key id"
            ))
        );
        let upper = id.to_uppercase();
        let short = &id[..62];
        for bad in [upper.as_str(), short, "hub", &format!("{id}00")] {
            assert_eq!(
                message(bad),
                Some(format!(
                    "WS_API_AUDIENCE: {bad:?} is not a key id: use 64 lowercase hex digits"
                )),
            );
        }
    }

    #[test]
    fn requires_the_root_key_and_certificates() {
        let files = Files::new();
        let message = |pairs: &[(&str, &str)]| {
            let mut all = vec![("DATABASE_URL", URL)];
            all.extend_from_slice(pairs);
            parse(&all).err().map(|err| err.to_string())
        };
        assert_eq!(
            message(&[(ROOT_KEY_FILE, "")]).as_deref(),
            Some(
                "WS_HUB_ROOT_KEY_FILE: is not set. Set it to the path of the hub root public \
                 key, as `ws-rootkey generate` writes it"
            )
        );
        // A working key, or anything else, is not a root key.
        let working = files.0.join("working.public");
        std::fs::write(
            &working,
            SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &[0x02; 32])
                .verifying_key()
                .as_bytes(),
        )
        .unwrap_or_else(|e| panic!("{e}"));
        let working = working.display().to_string();
        let refused = message(&[(ROOT_KEY_FILE, working.as_str())]).unwrap_or_default();
        assert!(
            refused.starts_with("WS_HUB_ROOT_KEY_FILE: ")
                && refused.contains("does not hold a hub root key"),
            "{refused}"
        );
        let missing = files.path("missing");
        let refused = message(&[(ROOT_KEY_FILE, missing.as_str())]).unwrap_or_default();
        assert!(
            refused.starts_with("WS_HUB_ROOT_KEY_FILE: cannot read"),
            "{refused}"
        );

        assert_eq!(
            message(&[(CERTIFICATES, "")]).as_deref(),
            Some(
                "WS_HUB_KEY_CERTIFICATES: is not set. Set it to a hub key certificate file, or a \
                 directory of them, as `ws-rootkey certify` writes them"
            )
        );
        // A directory with only a hidden file holds no certificate.
        let empty = files.0.join("empty");
        std::fs::create_dir_all(&empty).unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(empty.join(".keep"), b"").unwrap_or_else(|e| panic!("{e}"));
        let empty = empty.display().to_string();
        assert_eq!(
            message(&[(CERTIFICATES, empty.as_str())]),
            Some(format!(
                "WS_HUB_KEY_CERTIFICATES: {empty} holds no hub key certificate"
            ))
        );
        // A directory reads every visible file, in name order.
        std::fs::write(files.0.join("empty").join("b.cert"), b"b")
            .unwrap_or_else(|e| panic!("{e}"));
        std::fs::write(files.0.join("empty").join("a.cert"), b"a")
            .unwrap_or_else(|e| panic!("{e}"));
        let config = parse(&[("DATABASE_URL", URL), (CERTIFICATES, empty.as_str())])
            .unwrap_or_else(|err| panic!("{err}"));
        let bytes: Vec<&[u8]> = config.certificates.iter().map(|c| &c.bytes[..]).collect();
        assert_eq!(bytes, [&b"a"[..], &b"b"[..]]);
    }

    #[test]
    fn requires_a_directory_key_seed_and_reads_a_grant_key_seed() {
        let message = |pairs: &[(&str, &str)]| {
            let mut all = vec![("DATABASE_URL", URL)];
            all.extend_from_slice(pairs);
            parse(&all).err().map(|err| err.to_string())
        };
        assert_eq!(
            message(&[(DIRECTORY_KEY_SEED, "")]).as_deref(),
            Some(
                "WS_HUB_DIRECTORY_KEY_SEED: is not set. Set it to a secret seed of 64 lowercase \
                 hex digits, such as the output of `openssl rand -hex 32`"
            )
        );
        for bad in [&DIRECTORY_SEED[..62], "D1"] {
            assert_eq!(
                message(&[(DIRECTORY_KEY_SEED, bad)]).as_deref(),
                Some("WS_HUB_DIRECTORY_KEY_SEED: is not 64 lowercase hex digits")
            );
            assert_eq!(
                message(&[(GRANT_KEY_SEED, bad)]).as_deref(),
                Some("WS_HUB_GRANT_KEY_SEED: is not 64 lowercase hex digits")
            );
        }
        let config = parse(&[("DATABASE_URL", URL)]).unwrap_or_else(|err| panic!("{err}"));
        assert!(config.grant_key.is_none());
        assert!(config.providers.is_empty());
        let expected =
            DirectoryKey::from_seed_hex(DIRECTORY_SEED).unwrap_or_else(|| panic!("seed"));
        assert_eq!(config.directory_key.key_id(), expected.key_id());
        let config = parse(&[("DATABASE_URL", URL), (GRANT_KEY_SEED, GRANT_SEED)])
            .unwrap_or_else(|err| panic!("{err}"));
        let grant = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &[0x6a; 32]);
        assert_eq!(config.grant_key.as_ref(), Some(grant.verifying_key()));
        let debug = format!("{config:?}");
        for seed in [SEED, DIRECTORY_SEED, GRANT_SEED] {
            assert!(!debug.contains(seed), "{debug}");
            assert!(!debug.contains(&seed[..8]), "{debug}");
        }
    }

    #[test]
    fn the_root_seed_is_refused_in_every_working_key_setting() {
        // The test root key is the ML-DSA-87 key of 32 bytes of 0x01. As an
        // ML-DSA-65 seed it gives a key id unlike every other key's, so only
        // the derived root key shows the reuse.
        let root_seed = "01".repeat(32);
        for var in [MEDIA_KEY_SEED, DIRECTORY_KEY_SEED, GRANT_KEY_SEED] {
            let err = parse(&[("DATABASE_URL", URL), (var, root_seed.as_str())])
                .err()
                .map(|err| err.to_string())
                .unwrap_or_default();
            assert_eq!(
                err,
                format!(
                    "{var}: is the seed of the hub root key in WS_HUB_ROOT_KEY_FILE. Keep the \
                     root seed offline, and give each working key a seed of its own"
                )
            );
            assert!(!err.contains(&root_seed[..8]), "{err}");
        }
    }

    #[test]
    fn reads_the_providers_file() {
        let files = Files::new();
        let key = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &[0x05; 32]);
        let encoded: String = {
            use base64::Engine;
            base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(key.verifying_key().as_bytes())
        };
        let one = format!(
            r#"{{"providers":[{{"identity_key":"{encoded}","addresses":["https://media.example"]}}]}}"#
        );
        let path = files.0.join("providers.json");
        std::fs::write(&path, &one).unwrap_or_else(|e| panic!("{e}"));
        let path = path.display().to_string();
        let config = parse(&[("DATABASE_URL", URL), (PROVIDERS_FILE, path.as_str())])
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(config.providers.len(), 1);
        assert_eq!(config.providers[0].identity_key(), key.verifying_key());

        // A provider listed twice is refused.
        let twice = format!(
            r#"{{"providers":[{{"identity_key":"{encoded}","addresses":["https://a.example"]}},{{"identity_key":"{encoded}","addresses":["https://b.example"]}}]}}"#
        );
        std::fs::write(files.0.join("providers.json"), twice).unwrap_or_else(|e| panic!("{e}"));
        let err = parse(&[("DATABASE_URL", URL), (PROVIDERS_FILE, path.as_str())])
            .err()
            .map(|err| err.to_string())
            .unwrap_or_default();
        assert!(
            err.starts_with("WS_DIRECTORY_PROVIDERS_FILE: ") && err.contains("listed twice"),
            "{err}"
        );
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
