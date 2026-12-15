//! The hub's working keys and the certificates the offline hub root key
//! signed for them (section 6 of `docs/protocol/directory.md`).
//!
//! The hub never holds the hub root key. It holds:
//!
//! - the hub root public key, which ships with the app;
//! - the seeds of its working keys: the media key, the directory key and,
//!   if configured, the grant key;
//! - every hub key certificate the root signed, as envelope files.
//!
//! The start checks them once, with the hub clock, in two steps.
//! [`VerifiedCertificates::verify`] checks that every certificate verifies
//! under the root key and that no key is certified for two roles. Startup
//! verifies the entire combined certificate set before storing any new
//! certificate. After the combined set verifies, a committed working-key
//! refusal retains any new certificates and leaves the stored hub clock at
//! least as late as the reading that decided the refusal.
//! [`HubKeys::with_working`] checks that each working key the hub holds has
//! a certificate for its role under which the hub may sign at that time.
//! [`HubKeys::load`] runs both. Anything else is an error that names the
//! key or the file and says why, and the process does not start.
//!
//! # When the hub may sign
//!
//! Each working key gets a [`SigningWindow`] from what the certificates
//! say about it, merged as a verifier's keyring merges them (section 6.5):
//!
//! - It opens 300 seconds, the clock skew, before the earliest issued at.
//!   A verifier accepts an answer dated up to the skew before that time
//!   (section 11.3, step 3), whatever its own clock says, so the hub may
//!   sign from then on.
//! - It closes at the latest valid until, or at the since of a retirement
//!   if that comes first: the hub stops signing with a key at the time its
//!   retirement names (section 6.4). This holds for the media and grant
//!   keys, whose retirement takes effect at its since. A retired directory
//!   key has no window at all: a verifier refuses its answers as soon as
//!   it adds the retirement, whatever the since. A verifier keeps using a key until
//!   the skew after its valid until by its own clock, which can run ahead
//!   of the hub's, so the hub keeps no such margin and stops at valid
//!   until itself.
//! - A revoked key has no window.
//!
//! The window is fixed for the life of the process: the hub reads the
//! certificates once. A renewed certificate takes effect when the process
//! starts again with it. Once the hub clock reaches the end of the window,
//! [`HubKeys::check_signing`] refuses, and the module that would sign
//! refuses the request with `hub_key_unusable` (503) and logs an error,
//! instead of signing an answer that no verifier accepts.

use std::collections::BTreeMap;
use std::fmt;
use std::path::Path;

use ws_crypto::{SignatureAlgorithm, VerifyingKey};
use ws_protocol::directory::{HubKeyRole, HubKeyState, HubKeyring, SignedHubKeyCertificate};
use ws_protocol::limits::{MAX_CLOCK_SKEW_SECS, MAX_ENVELOPE_LEN};
use ws_protocol::{KeyId, UnixTime};

/// How long before the end of a working key's window the hub warns at
/// start: 60 days. Section 6.3 asks the operator to renew every
/// certificate at least every 30 days, so that each always has at least 60
/// more days.
pub const RENEWAL_MARGIN_SECS: u64 = 60 * 86_400;

/// One certificate file as the hub read it: a name for messages and the
/// envelope bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CertificateFile {
    /// Where the bytes came from, for messages.
    pub name: String,
    /// The certificate envelope, exactly as the root signed it.
    pub bytes: Vec<u8>,
}

/// Why the hub's keys do not hold up. Every message names the key or the
/// file and says what is wrong.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum KeyError {
    /// A file could not be read.
    Read {
        /// The path.
        path: String,
        /// The operating system's message.
        reason: String,
    },
    /// The root key file does not hold an encoded ML-DSA-87 verifying key.
    RootKey {
        /// The path.
        path: String,
    },
    /// The certificate path names a directory without a certificate.
    NoCertificates {
        /// The path.
        path: String,
    },
    /// A certificate does not verify, or contradicts an earlier one.
    Certificate {
        /// The file.
        name: String,
        /// The protocol's error code, such as `bad_signature` or
        /// `role_conflict`.
        code: &'static str,
    },
    /// The same verifying key is configured for two roles.
    KeyListedTwice {
        /// The first role.
        first: HubKeyRole,
        /// The second role.
        second: HubKeyRole,
    },
    /// No certificate names a configured working key.
    Uncertified {
        /// The role it is configured for.
        role: HubKeyRole,
        /// Its key id.
        key_id: KeyId,
    },
    /// The certificates name the key for another role.
    WrongRole {
        /// The role it is configured for.
        role: HubKeyRole,
        /// Its key id.
        key_id: KeyId,
        /// The role the certificates name.
        certified: HubKeyRole,
    },
    /// A later start replaced this working key of its role with another
    /// key, so the hub never signs with it again.
    Superseded {
        /// The role.
        role: HubKeyRole,
        /// Its key id.
        key_id: KeyId,
    },
    /// The hub may not sign with the key at the time of the check.
    Unusable {
        /// The role.
        role: HubKeyRole,
        /// Its key id.
        key_id: KeyId,
        /// Why.
        why: Unusable,
    },
    /// A check that the binary adds to the start refuses the keys, see
    /// [`StartSettings::check`](crate::StartSettings::check). The text says
    /// why.
    Refused(String),
}

/// Why the hub may not sign with a working key at a time.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Unusable {
    /// A certificate revokes the key.
    Revoked {
        /// The since of the revocation.
        since: UnixTime,
    },
    /// The key is certified only from a later time.
    NotYetCertified {
        /// The first second the hub may sign.
        from: UnixTime,
    },
    /// The latest valid until of its certificates has passed.
    Expired {
        /// The latest valid until.
        valid_until: UnixTime,
    },
    /// A certificate retires the key, and its since has passed, or the key
    /// is the directory key, which signs nothing once a retirement names
    /// it.
    Retired {
        /// The since of the retirement.
        since: UnixTime,
    },
    /// The hub holds no working key of that role and key id.
    NotConfigured,
}

impl fmt::Display for Unusable {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Revoked { since } => write!(
                f,
                "a certificate revokes it (since {}), so nothing it signs counts",
                since.as_secs()
            ),
            Self::NotYetCertified { from } => write!(
                f,
                "its certificates let the hub sign only from {}",
                from.as_secs()
            ),
            Self::Expired { valid_until } => write!(
                f,
                "its certificates ran out at {}. Sign a new certificate with the hub root key \
                 and start the hub with it",
                valid_until.as_secs()
            ),
            Self::Retired { since } => write!(
                f,
                "a certificate retires it at {}. The hub signs nothing with a retired key after \
                 its since, and nothing at all with a retired directory key",
                since.as_secs()
            ),
            Self::NotConfigured => write!(f, "the hub holds no such working key"),
        }
    }
}

fn role_name(role: HubKeyRole) -> String {
    match role {
        HubKeyRole::Grant => "grant".to_owned(),
        HubKeyRole::Media => "media".to_owned(),
        HubKeyRole::Directory => "directory".to_owned(),
        HubKeyRole::Other(code) => format!("unknown role {code}"),
    }
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl fmt::Display for KeyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Read { path, reason } => write!(f, "cannot read {path}: {reason}"),
            Self::RootKey { path } => write!(
                f,
                "{path} does not hold a hub root key: an encoded ML-DSA-87 verifying key of 2593 \
                 bytes, as `ws-rootkey generate` writes it"
            ),
            Self::NoCertificates { path } => {
                write!(f, "{path} holds no hub key certificate")
            }
            Self::Certificate { name, code } => write!(
                f,
                "the hub key certificate {name} is refused with {code}: it must be signed by the \
                 configured hub root key, and must not name a key for a second role"
            ),
            Self::KeyListedTwice { first, second } => write!(
                f,
                "the same key is configured as the {} key and the {} key. Each role needs a key \
                 of its own",
                role_name(*first),
                role_name(*second)
            ),
            Self::Uncertified { role, key_id } => write!(
                f,
                "no hub key certificate names the {} key (key id {})",
                role_name(*role),
                hex(key_id.as_bytes())
            ),
            Self::WrongRole {
                role,
                key_id,
                certified,
            } => write!(
                f,
                "the {} key (key id {}) is certified as a {} key",
                role_name(*role),
                hex(key_id.as_bytes()),
                role_name(*certified)
            ),
            Self::Superseded { role, key_id } => write!(
                f,
                "the {} key (key id {}) was replaced: a later start activated another {} key, \
                 and the hub never signs again with a working key that a later start replaced. \
                 To go back after a mistaken cutover, certify and configure a new working key",
                role_name(*role),
                hex(key_id.as_bytes()),
                role_name(*role)
            ),
            Self::Unusable { role, key_id, why } => write!(
                f,
                "the hub may not sign with its {} key (key id {}): {why}",
                role_name(*role),
                hex(key_id.as_bytes())
            ),
            Self::Refused(why) => f.write_str(why),
        }
    }
}

impl std::error::Error for KeyError {}

/// Opens `path` for reading if it is a regular file, after following
/// symbolic links. Anything else, such as a FIFO that would block the
/// start, is refused.
///
/// It checks the path's metadata first, so it opens no device or FIFO
/// that is there from the start. A path replaced after that check is
/// opened without blocking, see [`open_validated`], and the opened
/// descriptor decides.
fn open_regular(path: &Path) -> Result<std::fs::File, KeyError> {
    let read_error = |err: std::io::Error| KeyError::Read {
        path: path.display().to_string(),
        reason: err.to_string(),
    };
    if !std::fs::metadata(path).map_err(read_error)?.is_file() {
        return Err(KeyError::Read {
            path: path.display().to_string(),
            reason: "is not a regular file".to_owned(),
        });
    }
    open_validated(path)
}

/// Opens `path` for reading without blocking and returns it only if the
/// opened descriptor is a regular file. On Unix the open uses `O_NONBLOCK`,
/// so a FIFO without a writer does not block it, and `O_NOCTTY`, so a
/// terminal never becomes the process's controlling terminal.
fn open_validated(path: &Path) -> Result<std::fs::File, KeyError> {
    let read_error = |err: std::io::Error| KeyError::Read {
        path: path.display().to_string(),
        reason: err.to_string(),
    };
    let file = open_nonblocking(path).map_err(read_error)?;
    if !file.metadata().map_err(read_error)?.is_file() {
        return Err(KeyError::Read {
            path: path.display().to_string(),
            reason: "is not a regular file".to_owned(),
        });
    }
    Ok(file)
}

#[cfg(unix)]
fn open_nonblocking(path: &Path) -> std::io::Result<std::fs::File> {
    use rustix::fs::{Mode, OFlags};
    let fd = rustix::fs::open(
        path,
        OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOCTTY | OFlags::CLOEXEC,
        Mode::empty(),
    )?;
    Ok(std::fs::File::from(fd))
}

#[cfg(not(unix))]
fn open_nonblocking(path: &Path) -> std::io::Result<std::fs::File> {
    std::fs::File::open(path)
}

/// Reads the regular file `path` if it holds at most `max` bytes. It
/// accepts a symbolic link to a regular file, verifies the opened
/// descriptor, and reads at most `max` plus one bytes.
///
/// # Errors
///
/// [`KeyError::Read`] if the file is not a regular file, cannot be read,
/// or holds more than `max` bytes.
pub fn read_bounded(path: &Path, max: usize) -> Result<Vec<u8>, KeyError> {
    use std::io::Read;
    let file = open_regular(path)?;
    let mut bytes = Vec::with_capacity(max.min(64 * 1024));
    file.take(u64::try_from(max).unwrap_or(u64::MAX).saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|err| KeyError::Read {
            path: path.display().to_string(),
            reason: err.to_string(),
        })?;
    if bytes.len() > max {
        return Err(KeyError::Read {
            path: path.display().to_string(),
            reason: format!("is larger than {max} bytes"),
        });
    }
    Ok(bytes)
}

/// Reads the hub root public key from `path`: the 2593 bytes of an encoded
/// ML-DSA-87 verifying key, nothing else, from a regular file.
///
/// # Errors
///
/// [`KeyError::Read`] or [`KeyError::RootKey`].
pub fn read_root_key(path: &Path) -> Result<VerifyingKey, KeyError> {
    let len = SignatureAlgorithm::MlDsa87.verifying_key_len();
    let bytes = read_bounded(path, len).map_err(|err| match err {
        KeyError::Read { reason, .. } if reason.starts_with("is larger") => KeyError::RootKey {
            path: path.display().to_string(),
        },
        other => other,
    })?;
    VerifyingKey::from_bytes(&bytes)
        .ok()
        .filter(|key| key.algorithm() == SignatureAlgorithm::MlDsa87)
        .ok_or_else(|| KeyError::RootKey {
            path: path.display().to_string(),
        })
}

/// Reads hub key certificates from `path`: one regular certificate file,
/// or a directory of them.
///
/// The loader accepts symbolic links to regular files and skips hidden
/// entries and subdirectories when reading a certificate directory. It
/// verifies the opened descriptor and reads at most the configured size
/// limit plus one byte.
///
/// In detail: a link to a directory is skipped as a subdirectory, and a
/// hidden entry is one whose name starts with `.`. Any other entry, such
/// as a FIFO, a socket, a device or a link that leads nowhere, stops the
/// start with [`KeyError::Read`] that names it, so no certificate is left
/// out unnoticed. Files are read in the order of their names, each with
/// the envelope length limit as its size limit. A file that is not a
/// certificate makes [`HubKeys::load`] refuse.
///
/// # Errors
///
/// [`KeyError::Read`], or [`KeyError::NoCertificates`] for a directory
/// without a certificate file.
pub fn read_certificates(path: &Path) -> Result<Vec<CertificateFile>, KeyError> {
    let read_error = |path: &Path, err: std::io::Error| KeyError::Read {
        path: path.display().to_string(),
        reason: err.to_string(),
    };
    let metadata = std::fs::metadata(path).map_err(|err| read_error(path, err))?;
    if !metadata.is_dir() {
        let bytes = read_bounded(path, MAX_ENVELOPE_LEN)?;
        return Ok(vec![CertificateFile {
            name: path.display().to_string(),
            bytes,
        }]);
    }
    let mut paths = Vec::new();
    for entry in std::fs::read_dir(path).map_err(|err| read_error(path, err))? {
        let entry = entry.map_err(|err| read_error(path, err))?;
        if entry.file_name().to_string_lossy().starts_with('.') {
            continue;
        }
        let file = entry.path();
        let target = std::fs::metadata(&file).map_err(|err| read_error(&file, err))?;
        if target.is_dir() {
            continue;
        }
        if !target.is_file() {
            return Err(KeyError::Read {
                path: file.display().to_string(),
                reason: "is neither a regular file nor a directory. A certificate directory \
                         holds regular certificate files, and hidden entries and \
                         subdirectories, which the hub skips"
                    .to_owned(),
            });
        }
        paths.push(file);
    }
    paths.sort();
    if paths.is_empty() {
        return Err(KeyError::NoCertificates {
            path: path.display().to_string(),
        });
    }
    paths
        .into_iter()
        .map(|file| {
            let bytes = read_bounded(&file, MAX_ENVELOPE_LEN)?;
            Ok(CertificateFile {
                name: file.display().to_string(),
                bytes,
            })
        })
        .collect()
}

/// The time span in which the hub may sign with a working key: from `from`
/// up to, but not including, `until`. See the module docs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SigningWindow {
    /// The first second the hub may sign.
    pub from: UnixTime,
    /// The first second the hub may no longer sign.
    pub until: UnixTime,
}

impl SigningWindow {
    /// Whether the hub may sign at `at`.
    pub fn contains(&self, at: UnixTime) -> bool {
        self.from <= at && at < self.until
    }
}

/// What the hub knows about one of its working keys.
#[derive(Debug, Clone)]
struct Working {
    role: HubKeyRole,
    state: HubKeyState,
    window: Option<SigningWindow>,
    valid_until: UnixTime,
}

/// Hub key certificates that verified under the hub root key, merged into
/// a keyring as a verifier merges them (sections 11.1 and 6.5), each once,
/// in the order the hub read them. What a start stores, also when it then
/// refuses its working keys. Build it with [`VerifiedCertificates::verify`].
#[derive(Debug, Clone)]
pub struct VerifiedCertificates {
    root: VerifyingKey,
    keyring: HubKeyring,
    certificates: Vec<(KeyId, Vec<u8>)>,
}

impl VerifiedCertificates {
    /// Verifies every certificate in `files`, in their order, under `root`
    /// at `now`, and merges it into a keyring. A certificate that fails, or
    /// names a key the keyring holds for another role, refuses the whole
    /// set. Certificates with the same bytes are kept once.
    ///
    /// # Errors
    ///
    /// [`KeyError::RootKey`] for a root key that is not ML-DSA-87, or
    /// [`KeyError::Certificate`] for the first certificate that fails.
    pub fn verify(
        root: &VerifyingKey,
        files: &[CertificateFile],
        now: UnixTime,
    ) -> Result<Self, KeyError> {
        let mut keyring = HubKeyring::new(root).map_err(|_| KeyError::RootKey {
            path: "the configured hub root key".to_owned(),
        })?;
        let mut certificates: Vec<(KeyId, Vec<u8>)> = Vec::new();
        for file in files {
            keyring
                .add(&file.bytes, now)
                .map_err(|err| KeyError::Certificate {
                    name: file.name.clone(),
                    code: err.code(),
                })?;
            if certificates.iter().all(|(_, bytes)| *bytes != file.bytes) {
                let key_id = SignedHubKeyCertificate::from_bytes(&file.bytes)
                    .and_then(|signed| signed.verify(root, now))
                    .map(|verified| verified.contents().key_id())
                    .map_err(|err| KeyError::Certificate {
                        name: file.name.clone(),
                        code: err.code(),
                    })?;
                certificates.push((key_id, file.bytes.clone()));
            }
        }
        Ok(Self {
            root: root.clone(),
            keyring,
            certificates,
        })
    }

    /// The keyring the certificates build.
    pub fn keyring(&self) -> &HubKeyring {
        &self.keyring
    }

    /// Every certificate with the key id it names, in the order the hub
    /// read them, each once.
    pub fn certificates(&self) -> impl Iterator<Item = (&KeyId, &[u8])> {
        self.certificates
            .iter()
            .map(|(id, bytes)| (id, bytes.as_slice()))
    }
}

/// The hub root key, every certificate it signed for the hub, and when the
/// hub may sign with each of its working keys. Build it with
/// [`HubKeys::load`], or with [`HubKeys::with_working`] from certificates
/// verified before.
#[derive(Debug, Clone)]
pub struct HubKeys {
    root: VerifyingKey,
    keyring: HubKeyring,
    certificates: Vec<(KeyId, Vec<u8>)>,
    working: BTreeMap<KeyId, Working>,
}

impl HubKeys {
    /// Checks the hub's keys at `now`, a reading of the hub clock:
    ///
    /// 1. Every certificate in `files`, in their order, verifies under
    ///    `root` and joins a keyring as a verifier's does
    ///    ([`VerifiedCertificates::verify`]).
    /// 2. The working keys hold up ([`HubKeys::with_working`]).
    ///
    /// # Errors
    ///
    /// The first [`KeyError`] in that order.
    pub fn load(
        root: &VerifyingKey,
        files: &[CertificateFile],
        working: &[(HubKeyRole, &VerifyingKey)],
        now: UnixTime,
    ) -> Result<Self, KeyError> {
        Self::with_working(
            VerifiedCertificates::verify(root, files, now)?,
            working,
            now,
        )
    }

    /// Checks the working keys against `certificates` at `now`:
    ///
    /// 1. No verifying key is configured for two roles in `working`.
    /// 2. Each key of `working` has certificates for its role, and the
    ///    hub may sign with it at `now`.
    ///
    /// Certificates for other keys, such as a retired media key or a
    /// successor that is not in use yet, are kept and served.
    ///
    /// # Errors
    ///
    /// The first [`KeyError`] in that order.
    pub fn with_working(
        certificates: VerifiedCertificates,
        working: &[(HubKeyRole, &VerifyingKey)],
        now: UnixTime,
    ) -> Result<Self, KeyError> {
        let VerifiedCertificates {
            root,
            keyring,
            certificates,
        } = certificates;
        let mut held: BTreeMap<KeyId, Working> = BTreeMap::new();
        for (role, key) in working {
            let key_id = KeyId::of(key);
            if let Some(earlier) = held.get(&key_id) {
                return Err(KeyError::KeyListedTwice {
                    first: earlier.role,
                    second: *role,
                });
            }
            let standing = keyring.standing(&key_id).ok_or(KeyError::Uncertified {
                role: *role,
                key_id,
            })?;
            if standing.role() != *role {
                return Err(KeyError::WrongRole {
                    role: *role,
                    key_id,
                    certified: standing.role(),
                });
            }
            let from = UnixTime::from_secs(
                standing
                    .issued_from()
                    .as_secs()
                    .saturating_sub(MAX_CLOCK_SKEW_SECS),
            );
            let window = match standing.state() {
                HubKeyState::Revoked(_) => None,
                // A verifier refuses every answer of a retired directory
                // key from the moment it adds the retirement, whatever its
                // since (section 6.4), so the hub never signs with one.
                HubKeyState::Retired(_) if *role == HubKeyRole::Directory => None,
                HubKeyState::Active => Some(SigningWindow {
                    from,
                    until: standing.valid_until(),
                }),
                HubKeyState::Retired(since) => Some(SigningWindow {
                    from,
                    until: standing.valid_until().min(since),
                }),
            };
            held.insert(
                key_id,
                Working {
                    role: *role,
                    state: standing.state(),
                    window,
                    valid_until: standing.valid_until(),
                },
            );
        }
        let keys = Self {
            root,
            keyring,
            certificates,
            working: held,
        };
        for (role, key) in working {
            keys.check_signing(*role, &KeyId::of(key), now)?;
        }
        Ok(keys)
    }

    /// The hub root key.
    pub fn root_key(&self) -> &VerifyingKey {
        &self.root
    }

    /// The keyring the certificates build, as a verifier would hold it.
    pub fn keyring(&self) -> &HubKeyring {
        &self.keyring
    }

    /// Every certificate, in the order the hub read them, each once.
    pub fn certificates(&self) -> impl Iterator<Item = &[u8]> {
        self.certificates.iter().map(|(_, bytes)| bytes.as_slice())
    }

    /// The certificates of the hub key with key id `key_id`, in the order
    /// the hub read them.
    pub fn certificates_of<'a>(&'a self, key_id: &'a KeyId) -> impl Iterator<Item = &'a [u8]> {
        self.certificates
            .iter()
            .filter(move |(id, _)| id == key_id)
            .map(|(_, bytes)| bytes.as_slice())
    }

    /// The certificates of the hub keys `wanted`, in the order the hub
    /// serves all of them, each once.
    pub fn certificates_for(&self, wanted: &[KeyId]) -> Vec<Vec<u8>> {
        self.certificates
            .iter()
            .filter(|(id, _)| wanted.contains(id))
            .map(|(_, bytes)| bytes.clone())
            .collect()
    }

    /// Every working key the hub holds, with its role, in ascending order
    /// of key id.
    pub fn working_keys(&self) -> impl Iterator<Item = (HubKeyRole, KeyId)> + '_ {
        self.working.iter().map(|(id, working)| (working.role, *id))
    }

    /// Whether the hub holds a working key with key id `key_id` for
    /// `role`, whatever its window.
    pub fn holds(&self, role: HubKeyRole, key_id: &KeyId) -> bool {
        self.working.get(key_id).is_some_and(|w| w.role == role)
    }

    /// The window of the working key `key_id`, if the hub holds it and it
    /// is not revoked.
    pub fn window(&self, key_id: &KeyId) -> Option<SigningWindow> {
        self.working.get(key_id).and_then(|w| w.window)
    }

    /// Checks that the hub may sign with its working key `key_id` of
    /// `role` at `at`, a reading of the hub clock.
    ///
    /// # Errors
    ///
    /// [`KeyError::Unusable`] with the reason.
    pub fn check_signing(
        &self,
        role: HubKeyRole,
        key_id: &KeyId,
        at: UnixTime,
    ) -> Result<(), KeyError> {
        let unusable = |why| KeyError::Unusable {
            role,
            key_id: *key_id,
            why,
        };
        let Some(working) = self.working.get(key_id).filter(|w| w.role == role) else {
            return Err(unusable(Unusable::NotConfigured));
        };
        let Some(window) = working.window else {
            return Err(unusable(match working.state {
                HubKeyState::Retired(since) => Unusable::Retired { since },
                HubKeyState::Revoked(since) => Unusable::Revoked { since },
                HubKeyState::Active => Unusable::Revoked {
                    since: UnixTime::from_secs(0),
                },
            }));
        };
        if at < window.from {
            return Err(unusable(Unusable::NotYetCertified { from: window.from }));
        }
        if at >= window.until {
            return Err(unusable(match working.state {
                HubKeyState::Retired(since) if since <= working.valid_until => {
                    Unusable::Retired { since }
                }
                _ => Unusable::Expired {
                    valid_until: working.valid_until,
                },
            }));
        }
        Ok(())
    }

    /// A message for each working key whose window ends within
    /// [`RENEWAL_MARGIN_SECS`] after `now`, for the log at start.
    pub fn renewal_warnings(&self, now: UnixTime) -> Vec<String> {
        self.working
            .iter()
            .filter_map(|(key_id, working)| {
                let window = working.window?;
                (window.until < now.saturating_add(RENEWAL_MARGIN_SECS)).then(|| {
                    format!(
                        "the hub may sign with its {} key (key id {}) only until {}. Renew its \
                         certificate with the hub root key",
                        role_name(working.role),
                        hex(key_id.as_bytes()),
                        window.until.as_secs()
                    )
                })
            })
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use ws_crypto::SigningKey;
    use ws_protocol::directory::HubKeyCertificate;
    use ws_protocol::limits::MAX_HUB_KEY_CERTIFICATE_LIFETIME_SECS;

    use super::*;

    const NOW: u64 = 1_800_000_000;

    fn t(secs: u64) -> UnixTime {
        UnixTime::from_secs(secs)
    }

    fn root() -> SigningKey {
        SigningKey::from_random_seed(SignatureAlgorithm::MlDsa87, &[0x01; 32])
    }

    fn key(seed: u8) -> SigningKey {
        SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &[seed; 32])
    }

    fn file(
        signer: &SigningKey,
        seed: u8,
        role: HubKeyRole,
        issued_at: u64,
        valid_until: u64,
        state: HubKeyState,
    ) -> CertificateFile {
        let bytes = HubKeyCertificate::new(
            role,
            key(seed).verifying_key(),
            t(issued_at),
            t(valid_until),
            state,
        )
        .and_then(|c| c.sign(signer))
        .unwrap_or_else(|err| panic!("{err}"))
        .as_bytes()
        .to_vec();
        CertificateFile {
            name: format!("cert-{seed}-{issued_at}"),
            bytes,
        }
    }

    fn directory(issued_at: u64, valid_until: u64, state: HubKeyState) -> CertificateFile {
        file(
            &root(),
            3,
            HubKeyRole::Directory,
            issued_at,
            valid_until,
            state,
        )
    }

    fn load(files: &[CertificateFile], now: u64) -> Result<HubKeys, KeyError> {
        let k = key(3);
        HubKeys::load(
            root().verifying_key(),
            files,
            &[(HubKeyRole::Directory, k.verifying_key())],
            t(now),
        )
    }

    fn check(keys: &HubKeys, at: u64) -> Result<(), Unusable> {
        keys.check_signing(
            HubKeyRole::Directory,
            &KeyId::of(key(3).verifying_key()),
            t(at),
        )
        .map_err(|err| match err {
            KeyError::Unusable { why, .. } => why,
            other => panic!("{other}"),
        })
    }

    #[test]
    fn the_window_opens_the_skew_before_the_earliest_issued_at() {
        let issued = NOW + 1000;
        let keys = load(
            &[directory(issued, issued + 5000, HubKeyState::Active)],
            issued,
        )
        .unwrap_or_else(|err| panic!("{err}"));
        let from = issued - MAX_CLOCK_SKEW_SECS;
        assert_eq!(
            check(&keys, from - 1),
            Err(Unusable::NotYetCertified { from: t(from) })
        );
        assert_eq!(check(&keys, from), Ok(()));
        assert_eq!(check(&keys, from + 1), Ok(()));
    }

    #[test]
    fn a_certificate_issued_up_to_the_skew_ahead_is_usable_at_once() {
        // Issued at now + 300: the keyring takes it, and the window opens
        // at now.
        let keys = load(
            &[directory(NOW + 300, NOW + 5000, HubKeyState::Active)],
            NOW,
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(check(&keys, NOW), Ok(()));
        // Issued at now + 301: refused by the keyring, so the hub does not
        // start.
        let refused = load(
            &[directory(NOW + 301, NOW + 5000, HubKeyState::Active)],
            NOW,
        );
        assert!(matches!(
            refused,
            Err(KeyError::Certificate {
                code: "not_yet_valid",
                ..
            })
        ));
    }

    #[test]
    fn the_window_closes_at_valid_until() {
        let until = NOW + 5000;
        let keys = load(&[directory(NOW, until, HubKeyState::Active)], NOW)
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(check(&keys, until - 1), Ok(()));
        let expired = Err(Unusable::Expired {
            valid_until: t(until),
        });
        assert_eq!(check(&keys, until), expired);
        assert_eq!(check(&keys, until + 1), expired);
        // At start, the same boundary.
        assert!(load(&[directory(NOW, until, HubKeyState::Active)], until - 1).is_ok());
        assert!(matches!(
            load(&[directory(NOW, until, HubKeyState::Active)], until),
            Err(KeyError::Unusable {
                why: Unusable::Expired { .. },
                ..
            })
        ));
    }

    #[test]
    fn the_longest_certificate_and_the_top_of_u64() {
        let limit = MAX_HUB_KEY_CERTIFICATE_LIFETIME_SECS;
        let keys = load(&[directory(NOW, NOW + limit, HubKeyState::Active)], NOW)
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(check(&keys, NOW + limit - 1), Ok(()));
        assert!(check(&keys, NOW + limit).is_err());

        let top = u64::MAX;
        let issued = top - limit;
        let keys = load(&[directory(issued, top, HubKeyState::Active)], issued)
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(check(&keys, top - 1), Ok(()));
        assert_eq!(
            check(&keys, top),
            Err(Unusable::Expired {
                valid_until: t(top)
            })
        );
        // Issued at 0: the window opens at 0, not below.
        let keys = load(&[directory(0, limit, HubKeyState::Active)], 0)
            .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(
            keys.window(&KeyId::of(key(3).verifying_key()))
                .map(|w| w.from),
            Some(t(0))
        );
    }

    fn media(issued_at: u64, valid_until: u64, state: HubKeyState) -> CertificateFile {
        file(&root(), 3, HubKeyRole::Media, issued_at, valid_until, state)
    }

    fn load_media(files: &[CertificateFile], now: u64) -> Result<HubKeys, KeyError> {
        let k = key(3);
        HubKeys::load(
            root().verifying_key(),
            files,
            &[(HubKeyRole::Media, k.verifying_key())],
            t(now),
        )
    }

    fn check_media(keys: &HubKeys, at: u64) -> Result<(), Unusable> {
        keys.check_signing(HubKeyRole::Media, &KeyId::of(key(3).verifying_key()), t(at))
            .map_err(|err| match err {
                KeyError::Unusable { why, .. } => why,
                other => panic!("{other}"),
            })
    }

    #[test]
    fn a_retired_media_key_signs_until_its_since() {
        let since = NOW + 100;
        let keys = load_media(
            &[media(NOW, NOW + 5000, HubKeyState::Retired(t(since)))],
            NOW,
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(check_media(&keys, since - 1), Ok(()));
        assert_eq!(
            check_media(&keys, since),
            Err(Unusable::Retired { since: t(since) })
        );
        // A since after valid until: valid until ends it.
        let keys = load_media(
            &[media(NOW, NOW + 50, HubKeyState::Retired(t(NOW + 60)))],
            NOW,
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(check_media(&keys, NOW + 49), Ok(()));
        assert_eq!(
            check_media(&keys, NOW + 50),
            Err(Unusable::Expired {
                valid_until: t(NOW + 50)
            })
        );
        // Equal times: since at valid until.
        let keys = load_media(
            &[media(NOW, NOW + 50, HubKeyState::Retired(t(NOW + 50)))],
            NOW,
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(check_media(&keys, NOW + 49), Ok(()));
        assert_eq!(
            check_media(&keys, NOW + 50),
            Err(Unusable::Retired { since: t(NOW + 50) })
        );
    }

    #[test]
    fn a_retirement_merges_with_an_active_certificate() {
        // The renewal says retired: the keyring keeps the retirement, so
        // the earlier active certificate does not extend the window.
        let keys = load_media(
            &[
                media(NOW, NOW + 5000, HubKeyState::Active),
                media(NOW + 1, NOW + 6000, HubKeyState::Retired(t(NOW + 200))),
            ],
            NOW + 1,
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(check_media(&keys, NOW + 199), Ok(()));
        assert_eq!(
            check_media(&keys, NOW + 200),
            Err(Unusable::Retired {
                since: t(NOW + 200)
            })
        );
    }

    #[test]
    fn a_retired_directory_key_never_signs_whatever_its_since() {
        // A verifier refuses a retired directory key's answers as soon as
        // it adds the retirement, so a since before, at or after now, and
        // a retirement merged with an active certificate, all stop the
        // start.
        for since in [NOW - 1, NOW, NOW + 30, NOW + 4000] {
            let refused = load(
                &[
                    directory(NOW, NOW + 5000, HubKeyState::Active),
                    directory(NOW, NOW + 5000, HubKeyState::Retired(t(since))),
                ],
                NOW,
            );
            assert_eq!(
                refused.err(),
                Some(KeyError::Unusable {
                    role: HubKeyRole::Directory,
                    key_id: KeyId::of(key(3).verifying_key()),
                    why: Unusable::Retired { since: t(since) },
                }),
                "since {since}"
            );
        }
    }

    #[test]
    fn a_revoked_key_never_signs_whatever_its_since() {
        // Since in the future: revoked from the moment the hub reads it.
        let refused = load(
            &[
                directory(NOW, NOW + 5000, HubKeyState::Active),
                directory(NOW, NOW + 5000, HubKeyState::Revoked(t(NOW + 4000))),
            ],
            NOW,
        );
        assert_eq!(
            refused.err(),
            Some(KeyError::Unusable {
                role: HubKeyRole::Directory,
                key_id: KeyId::of(key(3).verifying_key()),
                why: Unusable::Revoked {
                    since: t(NOW + 4000)
                },
            })
        );
    }

    #[test]
    fn configuration_that_breaks_the_protocol_is_refused() {
        let k3 = key(3);
        let k4 = key(4);
        // A key certified for another role.
        let media = file(
            &root(),
            3,
            HubKeyRole::Media,
            NOW,
            NOW + 5000,
            HubKeyState::Active,
        );
        assert_eq!(
            load(std::slice::from_ref(&media), NOW).err(),
            Some(KeyError::WrongRole {
                role: HubKeyRole::Directory,
                key_id: KeyId::of(k3.verifying_key()),
                certified: HubKeyRole::Media,
            })
        );
        // One key for two roles, certified or not.
        let both = HubKeys::load(
            root().verifying_key(),
            std::slice::from_ref(&media),
            &[
                (HubKeyRole::Media, k3.verifying_key()),
                (HubKeyRole::Directory, k3.verifying_key()),
            ],
            t(NOW),
        );
        assert_eq!(
            both.err(),
            Some(KeyError::KeyListedTwice {
                first: HubKeyRole::Media,
                second: HubKeyRole::Directory,
            })
        );
        // Two certificates naming one key for two roles.
        let conflict = load(
            &[
                directory(NOW, NOW + 5000, HubKeyState::Active),
                media.clone(),
            ],
            NOW,
        );
        assert!(
            matches!(conflict, Err(KeyError::Certificate { ref name, .. }) if *name == media.name),
            "{conflict:?}"
        );
        // A working key without a certificate.
        let uncertified = HubKeys::load(
            root().verifying_key(),
            &[directory(NOW, NOW + 5000, HubKeyState::Active)],
            &[
                (HubKeyRole::Directory, k3.verifying_key()),
                (HubKeyRole::Grant, k4.verifying_key()),
            ],
            t(NOW),
        );
        assert_eq!(
            uncertified.err(),
            Some(KeyError::Uncertified {
                role: HubKeyRole::Grant,
                key_id: KeyId::of(k4.verifying_key()),
            })
        );
        // A certificate signed by another root.
        let stranger = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa87, &[0x09; 32]);
        let forged = file(
            &stranger,
            3,
            HubKeyRole::Directory,
            NOW,
            NOW + 5000,
            HubKeyState::Active,
        );
        assert!(matches!(
            load(&[forged], NOW),
            Err(KeyError::Certificate {
                code: "wrong_signer",
                ..
            })
        ));
        // Bytes that are no certificate.
        let junk = CertificateFile {
            name: "junk".to_owned(),
            bytes: b"not an envelope".to_vec(),
        };
        assert!(matches!(
            load(&[junk], NOW),
            Err(KeyError::Certificate {
                code: "malformed",
                ..
            })
        ));
    }

    #[test]
    fn certificates_are_served_once_in_file_order() {
        let a = directory(NOW, NOW + 5000, HubKeyState::Active);
        let media = file(
            &root(),
            5,
            HubKeyRole::Media,
            NOW,
            NOW + 5000,
            HubKeyState::Active,
        );
        let keys =
            load(&[a.clone(), media.clone(), a.clone()], NOW).unwrap_or_else(|err| panic!("{err}"));
        let served: Vec<&[u8]> = keys.certificates().collect();
        assert_eq!(served, [&a.bytes[..], &media.bytes[..]]);
        let media_id = KeyId::of(key(5).verifying_key());
        assert_eq!(
            keys.certificates_for(&[media_id]),
            std::slice::from_ref(&media.bytes)
        );
        assert!(keys.certificates_for(&[]).is_empty());
    }

    #[test]
    fn a_warning_comes_within_60_days_of_the_window_end() {
        let until = NOW + RENEWAL_MARGIN_SECS;
        let keys = load(&[directory(NOW, until, HubKeyState::Active)], NOW)
            .unwrap_or_else(|err| panic!("{err}"));
        assert!(keys.renewal_warnings(t(NOW - 1)).is_empty());
        assert!(keys.renewal_warnings(t(NOW)).is_empty());
        let warnings = keys.renewal_warnings(t(NOW + 1));
        assert_eq!(warnings.len(), 1);
        assert!(warnings[0].contains("directory key"), "{warnings:?}");
    }

    /// A directory under the system temp directory, removed on drop.
    struct Dir(std::path::PathBuf);

    impl Dir {
        fn new() -> Self {
            let tag: [u8; 16] = ws_crypto::random_bytes().unwrap_or_else(|e| panic!("{e}"));
            let path = std::env::temp_dir().join(format!("ws-directory-keys-{}", hex(&tag)));
            std::fs::create_dir_all(&path).unwrap_or_else(|e| panic!("{e}"));
            Self(path)
        }

        fn write(&self, name: &str, bytes: &[u8]) -> std::path::PathBuf {
            let path = self.0.join(name);
            std::fs::write(&path, bytes).unwrap_or_else(|e| panic!("{e}"));
            path
        }
    }

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_retirement_is_read_and_a_special_file_stops_the_start() {
        let dir = Dir::new();
        let active = directory(NOW, NOW + 5000, HubKeyState::Active);
        let retired = media(NOW, NOW + 5000, HubKeyState::Retired(t(NOW + 10)));
        let store = Dir::new();
        dir.write("a.cert", &active.bytes);
        let target = store.write("retired.cert", &retired.bytes);
        std::os::unix::fs::symlink(&target, dir.0.join("b.cert")).unwrap_or_else(|e| panic!("{e}"));
        // Hidden entries and subdirectories, also behind a link, are
        // skipped.
        dir.write(".hidden", b"not a certificate");
        std::fs::create_dir(dir.0.join("sub")).unwrap_or_else(|e| panic!("{e}"));
        std::os::unix::fs::symlink(&store.0, dir.0.join("linked-dir"))
            .unwrap_or_else(|e| panic!("{e}"));
        let files = read_certificates(&dir.0).unwrap_or_else(|err| panic!("{err}"));
        let bytes: Vec<&[u8]> = files.iter().map(|f| &f.bytes[..]).collect();
        assert_eq!(bytes, [&active.bytes[..], &retired.bytes[..]]);

        // A FIFO in the directory, or named directly, stops the start
        // before it is opened, so it never blocks.
        let fifo = dir.0.join("c.cert");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(made.success());
        let err = read_certificates(&dir.0).err().map(|e| e.to_string());
        assert!(
            err.as_deref()
                .is_some_and(|e| e.contains("c.cert") && e.contains("neither a regular file")),
            "{err:?}"
        );
        let err = read_certificates(&fifo).err().map(|e| e.to_string());
        assert!(
            err.as_deref()
                .is_some_and(|e| e.contains("is not a regular file")),
            "{err:?}"
        );
        assert!(read_root_key(&fifo).is_err());
        std::fs::remove_file(&fifo).unwrap_or_else(|e| panic!("{e}"));
        // A link that leads nowhere is not skipped.
        std::os::unix::fs::symlink(dir.0.join("gone"), dir.0.join("d.cert"))
            .unwrap_or_else(|e| panic!("{e}"));
        let err = read_certificates(&dir.0).err().map(|e| e.to_string());
        assert!(
            err.as_deref().is_some_and(|e| e.contains("d.cert")),
            "{err:?}"
        );
    }

    /// A path that passed the metadata check and was then replaced with a
    /// FIFO: the open returns at once, without a writer on the FIFO, and
    /// the opened descriptor is refused. The open runs on a thread of its
    /// own, so a blocking open fails the test instead of hanging it.
    #[cfg(unix)]
    #[test]
    fn a_fifo_behind_a_checked_path_is_opened_without_blocking_and_refused() {
        let dir = Dir::new();
        let fifo = dir.0.join("replaced.cert");
        let made = std::process::Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .unwrap_or_else(|e| panic!("{e}"));
        assert!(made.success());
        let (sender, receiver) = std::sync::mpsc::channel();
        let path = fifo.clone();
        std::thread::spawn(move || {
            let _ = sender.send(open_validated(&path).err().map(|e| e.to_string()));
        });
        let err = receiver
            .recv_timeout(std::time::Duration::from_secs(30))
            .unwrap_or_else(|_| panic!("opening a FIFO blocked"));
        assert!(
            err.as_deref()
                .is_some_and(|e| e.contains("is not a regular file")),
            "{err:?}"
        );
        // A regular file passes the same open.
        let file = dir.write("regular.cert", b"bytes");
        assert!(open_validated(&file).is_ok());
    }

    #[test]
    fn oversized_inputs_are_refused_without_reading_them_whole() {
        let dir = Dir::new();
        let big = dir.write("big.cert", &vec![0u8; MAX_ENVELOPE_LEN + 1]);
        let err = read_certificates(&big).err().map(|e| e.to_string());
        assert!(
            err.as_deref().is_some_and(|e| e.contains("is larger than")),
            "{err:?}"
        );
        let root_len = SignatureAlgorithm::MlDsa87.verifying_key_len();
        let mut long = root().verifying_key().as_bytes().to_vec();
        long.push(0);
        let path = dir.write("root.public", &long);
        assert!(matches!(
            read_root_key(&path),
            Err(KeyError::RootKey { .. })
        ));
        let path = dir.write("root.public", &long[..root_len]);
        assert_eq!(
            read_root_key(&path).ok().as_ref(),
            Some(root().verifying_key())
        );
        let providers = dir.write(
            "providers.json",
            &vec![b' '; crate::settings::MAX_PROVIDERS_FILE_LEN + 1],
        );
        let err = crate::read_providers(&providers).err().map(|e| e.0);
        assert!(
            err.as_deref().is_some_and(|e| e.contains("is larger than")),
            "{err:?}"
        );
    }
}
