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
//! [`HubKeys::load`] checks them once, at the start of the process, with
//! the hub clock: every certificate verifies under the root key, no key is
//! certified for two roles, and each working key the hub holds has a
//! certificate for its role under which the hub may sign at that time.
//! Anything else is an error that names the key or the file and says why,
//! and the process does not start.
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
//!   retirement names (section 6.4). A verifier keeps using a key until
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
use ws_protocol::limits::MAX_CLOCK_SKEW_SECS;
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
    /// The hub may not sign with the key at the time of the check.
    Unusable {
        /// The role.
        role: HubKeyRole,
        /// Its key id.
        key_id: KeyId,
        /// Why.
        why: Unusable,
    },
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
    /// A certificate retires the key, and its since has passed.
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
                "a certificate retires it at {}, and the hub stops signing with it then",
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
            Self::Unusable { role, key_id, why } => write!(
                f,
                "the hub may not sign with its {} key (key id {}): {why}",
                role_name(*role),
                hex(key_id.as_bytes())
            ),
        }
    }
}

impl std::error::Error for KeyError {}

/// Reads the hub root public key from `path`: the 2593 bytes of an encoded
/// ML-DSA-87 verifying key, nothing else.
///
/// # Errors
///
/// [`KeyError::Read`] or [`KeyError::RootKey`].
pub fn read_root_key(path: &Path) -> Result<VerifyingKey, KeyError> {
    let bytes = std::fs::read(path).map_err(|err| KeyError::Read {
        path: path.display().to_string(),
        reason: err.to_string(),
    })?;
    VerifyingKey::from_bytes(&bytes)
        .ok()
        .filter(|key| key.algorithm() == SignatureAlgorithm::MlDsa87)
        .ok_or_else(|| KeyError::RootKey {
            path: path.display().to_string(),
        })
}

/// Reads hub key certificates from `path`: a file that holds one envelope,
/// or a directory in which every file whose name does not start with `.`
/// holds one envelope, read in the order of their names. Subdirectories
/// are not read. A file that is not a certificate makes [`HubKeys::load`]
/// refuse, so a stray file is never ignored.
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
        let bytes = std::fs::read(path).map_err(|err| read_error(path, err))?;
        return Ok(vec![CertificateFile {
            name: path.display().to_string(),
            bytes,
        }]);
    }
    let mut paths = Vec::new();
    for entry in std::fs::read_dir(path).map_err(|err| read_error(path, err))? {
        let entry = entry.map_err(|err| read_error(path, err))?;
        let hidden = entry.file_name().to_string_lossy().starts_with('.');
        let file = entry
            .file_type()
            .map_err(|err| read_error(&entry.path(), err))?
            .is_file();
        if file && !hidden {
            paths.push(entry.path());
        }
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
            let bytes = std::fs::read(&file).map_err(|err| read_error(&file, err))?;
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

/// The hub root key, every certificate it signed for the hub, and when the
/// hub may sign with each of its working keys. Build it with
/// [`HubKeys::load`].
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
    ///    `root` and joins a keyring as a verifier's does (sections 11.1
    ///    and 6.5). A certificate that fails, or names a key the keyring
    ///    holds for another role, refuses the whole set.
    /// 2. No verifying key is configured for two roles in `working`.
    /// 3. Each key of `working` has certificates for its role, and the
    ///    hub may sign with it at `now`.
    ///
    /// Certificates for other keys, such as a retired media key or a
    /// successor that is not in use yet, are kept and served. Certificates
    /// with the same bytes are served once.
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
            root: root.clone(),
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
            let since = match working.state {
                HubKeyState::Revoked(since) => since,
                _ => UnixTime::from_secs(0),
            };
            return Err(unusable(Unusable::Revoked { since }));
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

    #[test]
    fn a_retired_key_signs_until_its_since() {
        let since = NOW + 100;
        let keys = load(
            &[directory(NOW, NOW + 5000, HubKeyState::Retired(t(since)))],
            NOW,
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(check(&keys, since - 1), Ok(()));
        assert_eq!(
            check(&keys, since),
            Err(Unusable::Retired { since: t(since) })
        );
        // A since after valid until: valid until ends it.
        let keys = load(
            &[directory(NOW, NOW + 50, HubKeyState::Retired(t(NOW + 60)))],
            NOW,
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(check(&keys, NOW + 49), Ok(()));
        assert_eq!(
            check(&keys, NOW + 50),
            Err(Unusable::Expired {
                valid_until: t(NOW + 50)
            })
        );
        // Equal times: since at valid until.
        let keys = load(
            &[directory(NOW, NOW + 50, HubKeyState::Retired(t(NOW + 50)))],
            NOW,
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(check(&keys, NOW + 49), Ok(()));
        assert_eq!(
            check(&keys, NOW + 50),
            Err(Unusable::Retired { since: t(NOW + 50) })
        );
    }

    #[test]
    fn a_retirement_merges_with_an_active_certificate() {
        // The renewal says retired: the keyring keeps the retirement, so
        // the earlier active certificate does not extend the window.
        let keys = load(
            &[
                directory(NOW, NOW + 5000, HubKeyState::Active),
                directory(NOW + 1, NOW + 6000, HubKeyState::Retired(t(NOW + 200))),
            ],
            NOW + 1,
        )
        .unwrap_or_else(|err| panic!("{err}"));
        assert_eq!(check(&keys, NOW + 199), Ok(()));
        assert_eq!(
            check(&keys, NOW + 200),
            Err(Unusable::Retired {
                since: t(NOW + 200)
            })
        );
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
}
