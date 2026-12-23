//! [`SignedDirectory`]: the directory's keys and settings, its start, and
//! the [`HubDirectory`] that other modules ask for signed answers.

use std::any::Any;
use std::collections::BTreeMap;
use std::sync::Arc;

use sqlx::{PgConnection, PgPool};
use tokio::sync::{Semaphore, SemaphorePermit};
use tokio::time::timeout;
use ws_core::{
    AnsweredStanding, AppState, HubDirectory, KeyDirectory, LookupError, LookupFuture,
    SignedAnswers,
};
use ws_crypto::{ContentHash, VerifyingKey};
use ws_protocol::directory::{HubKeyRole, HubKeyState};
use ws_protocol::{KeyId, ProviderId, UnixTime};

use crate::env::Env;
use crate::error::Failure;
use crate::keys::{CertificateFile, HubKeys, KeyError, Unusable, VerifiedCertificates};
use crate::settings::{DirectoryKey, ProviderSetting};
use crate::store::{self, Context, Keys, Limits};
use crate::text;

/// The hub's keys, its directory key and the providers it answers for.
/// The binary builds it with [`start`](Self::start) and puts it into the
/// app state with [`AppState::with_hub_directory`]. The module's routes
/// find it there, and other modules ask it for answers through
/// [`HubDirectory`].
pub struct SignedDirectory {
    keys: HubKeys,
    /// Shared with the [`DirectoryExportSigner`](crate::DirectoryExportSigner)
    /// of [`export_signer`](Self::export_signer): one key in memory.
    signer: Arc<DirectoryKey>,
    providers: BTreeMap<ProviderId, ProviderSetting>,
    fingerprint: [u8; 32],
    limits: Limits,
    admission: Semaphore,
    waiting: Semaphore,
    route_signing: Semaphore,
    post_signing: Semaphore,
    env: Env,
}

/// A check of the hub's keys that the binary adds to a start, see
/// [`StartSettings::check`].
pub struct KeyCheck(Box<CheckFn>);

type CheckFn = dyn Fn(&HubKeys) -> Result<(), KeyError> + Send + Sync;

impl KeyCheck {
    /// The check `check`.
    pub fn new(check: impl Fn(&HubKeys) -> Result<(), KeyError> + Send + Sync + 'static) -> Self {
        Self(Box::new(check))
    }
}

impl std::fmt::Debug for KeyCheck {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("KeyCheck")
    }
}

/// The hub key settings of a process, before they are checked.
#[derive(Debug)]
pub struct StartSettings {
    /// The hub root public key.
    pub root_key: VerifyingKey,
    /// The configured certificate files, in their order.
    pub certificates: Vec<CertificateFile>,
    /// The working keys the process signs with, with their roles: the
    /// media key, the directory key and, if configured, the grant key.
    pub working: Vec<(HubKeyRole, VerifyingKey)>,
    /// The directory key. Its verifying key must be in `working` for the
    /// directory role.
    pub directory_key: DirectoryKey,
    /// The providers the directory answers for.
    pub providers: Vec<ProviderSetting>,
    /// A check of the checked keys that the start runs before it activates
    /// the configuration, or `None`. A refusal is a working-key refusal of
    /// step 7 of [`SignedDirectory::start`].
    pub check: Option<KeyCheck>,
}

/// Why the directory did not start.
#[derive(Debug)]
pub enum StartError {
    /// The database failed.
    Database(sqlx::Error),
    /// The hub clock could not be read.
    Clock(LookupError),
    /// The hub's keys do not hold up.
    Keys(KeyError),
}

impl std::fmt::Display for StartError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Database(err) => write!(f, "database: {err}"),
            Self::Clock(err) => write!(f, "hub clock: {err}"),
            Self::Keys(err) => write!(f, "hub keys: {err}"),
        }
    }
}

impl std::error::Error for StartError {}

impl From<sqlx::Error> for StartError {
    fn from(err: sqlx::Error) -> Self {
        Self::Database(err)
    }
}

impl From<LookupError> for StartError {
    fn from(err: LookupError) -> Self {
        match err {
            LookupError::Database(err) => Self::Database(err),
            other => Self::Clock(other),
        }
    }
}

impl From<KeyError> for StartError {
    fn from(err: KeyError) -> Self {
        Self::Keys(err)
    }
}

/// The fingerprint of a configuration: the hub root key, every working key
/// with its role, the directory key, every provider setting and the set of
/// certificates the process holds.
fn fingerprint(
    keys: &HubKeys,
    signer: &KeyId,
    providers: &BTreeMap<ProviderId, ProviderSetting>,
) -> [u8; 32] {
    let count = |n: usize| u64::try_from(n).unwrap_or(u64::MAX).to_be_bytes();
    let mut bytes = b"whitespace hub key configuration v2".to_vec();
    bytes.extend_from_slice(KeyId::of(keys.root_key()).as_bytes());
    bytes.extend_from_slice(signer.as_bytes());
    let working: Vec<(HubKeyRole, KeyId)> = keys.working_keys().collect();
    bytes.extend_from_slice(&count(working.len()));
    for (role, id) in working {
        bytes.push(role.code());
        bytes.extend_from_slice(id.as_bytes());
    }
    bytes.extend_from_slice(&count(providers.len()));
    for (id, setting) in providers {
        bytes.extend_from_slice(id.as_bytes());
        bytes.extend_from_slice(setting.digest());
    }
    let mut certificates: Vec<[u8; 32]> = keys
        .certificates()
        .map(|c| *ContentHash::of(c).as_bytes())
        .collect();
    certificates.sort_unstable();
    bytes.extend_from_slice(&count(certificates.len()));
    for hash in certificates {
        bytes.extend_from_slice(&hash);
    }
    *ContentHash::of(&bytes).as_bytes()
}

/// The first working key of `working` that an earlier activation replaced
/// with another key of the same role, as the error a start refuses with.
async fn superseded(
    conn: &mut PgConnection,
    working: &[(HubKeyRole, &VerifyingKey)],
) -> Result<Option<KeyError>, sqlx::Error> {
    for (role, key) in working {
        let key_id = KeyId::of(key);
        if store::is_superseded(conn, i16::from(role.code()), &key_id).await? {
            return Ok(Some(KeyError::Superseded {
                role: *role,
                key_id,
            }));
        }
    }
    Ok(None)
}

/// Commits the activation transaction `tx` of a start that refuses with
/// `err`, and returns the refusal. If `stored_new` is true, it marks a
/// previously activated configuration unusable before committing. A
/// never-activated configuration keeps its initial fingerprint.
async fn refuse(
    mut tx: sqlx::Transaction<'static, sqlx::Postgres>,
    stored_new: bool,
    err: KeyError,
) -> StartError {
    if stored_new && let Err(db) = store::mark_unusable(&mut tx).await {
        return db.into();
    }
    match tx.commit().await {
        Ok(()) => err.into(),
        Err(db) => db.into(),
    }
}

/// Which signing permits a lookup uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Class {
    /// A request to a directory route.
    Route,
    /// A lookup for a post read, through [`HubDirectory`].
    Posts,
}

impl SignedDirectory {
    /// Verifies the combined certificate set, stores its new certificates,
    /// checks the hub's keys and activates this process's configuration,
    /// in one transaction:
    ///
    /// 1. It takes the configuration row exclusively, so it waits for every
    ///    transaction that holds it shared, which each one that signs does,
    ///    and for every other start.
    /// 2. Startup loads the certificates already committed to the database
    ///    when it reads them, then adds the configured files. Omitting a
    ///    file from a sequential restart preserves its stored certificate.
    /// 3. It peeks at the hub clock through `clock` and verifies every
    ///    certificate under the hub root key at that reading
    ///    ([`VerifiedCertificates::verify`]). If verification fails,
    ///    startup ensures the stored hub clock is at least as late as the
    ///    peeked reading, commits without storing certificates, and
    ///    returns the refusal.
    /// 4. It stores every certificate the database does not hold yet.
    /// 5. It refuses a working key that an earlier activation replaced
    ///    with another key of the same role, then checks the working keys
    ///    at the peeked reading with [`HubKeys::with_working`]. If either
    ///    check refuses, startup ensures the stored hub clock is at least
    ///    as late as the peeked reading, commits, and returns the refusal.
    /// 6. It takes and stores a final reading, at least the peeked one,
    ///    and checks again that the hub may sign with each working key at
    ///    it. If not, it commits the reading and fails.
    /// 7. It builds the directory, checks that its signer is a configured
    ///    directory working key, and runs the check of the settings, if
    ///    any. If either check fails, it commits the final clock reading
    ///    and refuses. Otherwise it
    ///    updates the configuration fingerprint if it differs, records
    ///    each working key as the last working key for its role, marks any
    ///    replaced working key as superseded, and commits.
    ///
    /// When a verification or working-key refusal commits, the stored hub
    /// clock is at least as late as the reading that decided the refusal.
    /// A working-key refusal that commits new certificates (at step 5, 6
    /// or 7) also marks a previously activated configuration unusable in
    /// the same transaction. Before the first successful activation, a
    /// committed refusal leaves the configuration row at its
    /// never-activated value, creating the row if needed. A refusal that
    /// commits no new certificate preserves the existing fingerprint and
    /// last working keys. After successful activation, the configuration
    /// row holds the process's fingerprint, which covers the certificate
    /// set. So whenever a process passes the configuration check, the
    /// certificate set it loaded at start equals the set the database
    /// retains, and every check under the configuration row may rely on
    /// the process's keyring as the retained set.
    ///
    /// Omitting a role deactivates it and preserves the identity of its
    /// last working key. Activating a different key for that role
    /// supersedes the previous key.
    ///
    /// After a committed activation or key refusal, a later start reads
    /// the hub clock at least as late as the earlier decision. Returns the
    /// directory and the final reading.
    ///
    /// The fingerprint covers the hub root key, every working key and its
    /// role, the directory key, the provider settings and the certificate
    /// set. Each fenced operation checks the active fingerprint. A
    /// matching process can serve, and a mismatch at that check returns 503
    /// `hub_key_unusable`. A response based on a transaction that completed
    /// before cutover can arrive after cutover.
    ///
    /// Version 1 does not support replacing the hub root in an existing
    /// deployment. Startup verifies retained certificates against the
    /// configured root and refuses a root under which they do not verify.
    ///
    /// # Errors
    ///
    /// [`StartError`] with the first problem.
    pub async fn start(
        pool: &PgPool,
        clock: &dyn KeyDirectory,
        settings: StartSettings,
    ) -> Result<(Self, UnixTime), StartError> {
        let StartSettings {
            root_key,
            certificates: configured,
            working,
            directory_key,
            providers,
            check,
        } = settings;
        let mut tx = store::begin_activation(pool).await?;
        let mut certificates: Vec<CertificateFile> = store::stored_certificates(&mut tx)
            .await?
            .into_iter()
            .map(|bytes| CertificateFile {
                name: format!(
                    "the certificate the hub accepted at an earlier start (BLAKE3 {})",
                    text::hex(ContentHash::of(&bytes).as_bytes())
                ),
                bytes,
            })
            .collect();
        for file in configured {
            if !certificates.iter().any(|held| held.bytes == file.bytes) {
                certificates.push(file);
            }
        }
        let peeked = clock.peek_hub_clock(&mut tx).await?;
        let verified = match VerifiedCertificates::verify(&root_key, &certificates, peeked) {
            Ok(verified) => verified,
            Err(err) => {
                clock.hub_clock_at_least(&mut tx, peeked).await?;
                tx.commit().await?;
                return Err(err.into());
            }
        };
        let stored_new =
            store::store_certificates(&mut tx, verified.certificates(), peeked).await? > 0;
        let refs: Vec<(HubKeyRole, &VerifyingKey)> =
            working.iter().map(|(role, key)| (*role, key)).collect();
        let checked = match superseded(&mut tx, &refs).await? {
            Some(err) => Err(err),
            None => HubKeys::with_working(verified, &refs, peeked),
        };
        let keys = match checked {
            Ok(keys) => keys,
            Err(err) => {
                clock.hub_clock_at_least(&mut tx, peeked).await?;
                return Err(refuse(tx, stored_new, err).await);
            }
        };
        let now = clock.hub_clock_at_least(&mut tx, peeked).await?;
        for (role, key) in &refs {
            if let Err(err) = keys.check_signing(*role, &KeyId::of(key), now) {
                return Err(refuse(tx, stored_new, err).await);
            }
        }
        let directory = match Self::new(keys, directory_key, providers) {
            Ok(directory) => directory,
            Err(err) => return Err(refuse(tx, stored_new, err).await),
        };
        if let Some(KeyCheck(check)) = &check
            && let Err(err) = check(&directory.keys)
        {
            return Err(refuse(tx, stored_new, err).await);
        }
        let roles: Vec<(i16, KeyId)> = directory
            .keys
            .working_keys()
            .map(|(role, id)| (i16::from(role.code()), id))
            .collect();
        store::write_activation(&mut tx, &directory.fingerprint, &roles, now).await?;
        tx.commit().await?;
        Ok((directory, now))
    }

    /// The directory that signs with `signer`, a working key of `keys`,
    /// and answers for `providers`. It serves nothing until
    /// [`start`](Self::start) activated its configuration.
    ///
    /// [`crate::parse_providers`] refuses a provider listed twice. Here a
    /// later setting with the same provider id replaces an earlier one.
    fn new(
        keys: HubKeys,
        signer: DirectoryKey,
        providers: Vec<ProviderSetting>,
    ) -> Result<Self, KeyError> {
        if !keys.holds(HubKeyRole::Directory, &signer.key_id()) {
            return Err(KeyError::Unusable {
                role: HubKeyRole::Directory,
                key_id: signer.key_id(),
                why: Unusable::NotConfigured,
            });
        }
        let providers: BTreeMap<ProviderId, ProviderSetting> = providers
            .into_iter()
            .map(|setting| (setting.provider(), setting))
            .collect();
        let limits = Limits::default();
        Ok(Self {
            fingerprint: fingerprint(&keys, &signer.key_id(), &providers),
            keys,
            signer: Arc::new(signer),
            providers,
            admission: Semaphore::new(limits.route_lookups),
            waiting: Semaphore::new(limits.route_waiting),
            route_signing: Semaphore::new(limits.route_signing),
            post_signing: Semaphore::new(limits.post_signing),
            limits,
            env: Env::default(),
        })
    }

    /// Checks that a verifier uses each hub key of `hub_keys` at `now`,
    /// with the certificates the hub serves: one names it, none revokes
    /// it, and `now` is within its certificates' time. Otherwise what the
    /// key signed would not verify, and the hub says so instead of serving
    /// it as if it did.
    fn check_hub_keys(&self, hub_keys: &[KeyId], now: UnixTime) -> Result<(), LookupError> {
        for id in hub_keys {
            let keyring = self.keys.keyring();
            let why = match keyring.standing(id) {
                None => Some("no certificate the hub holds names it".to_owned()),
                Some(standing) => match standing.state() {
                    HubKeyState::Revoked(since) => Some(format!(
                        "a certificate revokes it since {}",
                        since.as_secs()
                    )),
                    _ if now >= standing.valid_until() => Some(format!(
                        "its certificates ran out at {}",
                        standing.valid_until().as_secs()
                    )),
                    _ => keyring
                        .usable(standing.role(), id, now)
                        .err()
                        .map(|err| format!("a verifier refuses it with {}", err.code())),
                },
            };
            if let Some(why) = why {
                return Err(LookupError::HubKeyUnusable(format!(
                    "what the hub key {} signed does not verify: {why}",
                    text::hex(id.as_bytes())
                )));
            }
        }
        Ok(())
    }

    /// The same directory, pausing at the points `hooks` asks for. Only in
    /// this crate's unit tests.
    #[cfg(test)]
    pub(crate) fn with_hooks(mut self, hooks: std::sync::Arc<dyn crate::hooks::Hooks>) -> Self {
        self.env = self.env.with_hooks(hooks);
        self
    }

    /// The same directory with the work limits `limits`. Only in this
    /// crate's unit tests.
    #[cfg(test)]
    pub(crate) fn with_limits(mut self, limits: Limits) -> Self {
        self.admission = Semaphore::new(limits.route_lookups);
        self.waiting = Semaphore::new(limits.route_waiting);
        self.route_signing = Semaphore::new(limits.route_signing);
        self.post_signing = Semaphore::new(limits.post_signing);
        self.limits = limits;
        self
    }

    /// A place among the route requests that run at once. If every place is
    /// taken, the request waits for one in turn, and gets 503 `busy` once
    /// its wait is over, or at once if too many wait already. A route takes
    /// its place before it reads anything.
    pub(crate) async fn admit(&self) -> Result<SemaphorePermit<'_>, Failure> {
        if let Ok(place) = self.admission.try_acquire() {
            return Ok(place);
        }
        let _waiting = self.waiting.try_acquire().map_err(|_| Failure::Busy)?;
        timeout(self.limits.route_wait, self.admission.acquire())
            .await
            .map_err(|_| Failure::Busy)?
            .map_err(|_| Failure::Internal("the route places are closed"))
    }

    /// The hub's keys and certificates.
    pub fn keys(&self) -> &HubKeys {
        &self.keys
    }

    /// The key id of the directory key.
    pub fn directory_key_id(&self) -> KeyId {
        self.signer.key_id()
    }

    /// The directory key, shared.
    pub(crate) fn shared_signer(&self) -> Arc<DirectoryKey> {
        Arc::clone(&self.signer)
    }

    /// The fingerprint of this process's hub key configuration.
    pub(crate) fn configuration(&self) -> &[u8; 32] {
        &self.fingerprint
    }

    /// The provider with id `provider`, if the settings name it.
    pub(crate) fn provider(&self, provider: &ProviderId) -> Option<&ProviderSetting> {
        self.providers.get(provider)
    }

    /// Finds the directory in `state`.
    pub(crate) fn of(state: &AppState) -> Result<&Self, Failure> {
        let directory: &dyn Any = state
            .hub_directory()
            .ok_or(Failure::Internal("the app has no key directory that signs"))?;
        directory.downcast_ref::<Self>().ok_or(Failure::Internal(
            "the app's signing directory is not this module's",
        ))
    }

    /// What a lookup of `class` needs, from `state`.
    pub(crate) fn context<'a>(
        &'a self,
        state: &'a AppState,
        class: Class,
    ) -> Result<Context<'a>, Failure> {
        Ok(Context {
            pool: state.pool(),
            records: state
                .key_records()
                .ok_or(Failure::Internal("the app has no key records"))?,
            nodes: state.connected_nodes(),
            clock: state
                .key_directory()
                .ok_or(Failure::Internal("the app has no key directory"))?,
            keys: &self.keys,
            signer: &self.signer,
            fingerprint: &self.fingerprint,
            permits: match class {
                Class::Route => &self.route_signing,
                Class::Posts => &self.post_signing,
            },
            limits: self.limits,
            env: &self.env,
        })
    }
}

impl std::fmt::Debug for SignedDirectory {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SignedDirectory")
            .field("signer", &self.signer)
            .field("providers", &self.providers.len())
            .finish_non_exhaustive()
    }
}

impl HubDirectory for SignedDirectory {
    fn answers<'a>(
        &'a self,
        state: &'a AppState,
        device_keys: &'a [KeyId],
        hub_keys: &'a [KeyId],
    ) -> LookupFuture<'a, SignedAnswers> {
        Box::pin(async move {
            let cx = self.context(state, Class::Posts)?;
            let (standings, now) = if device_keys.is_empty() {
                (
                    Vec::new(),
                    store::current_clock(&cx, UnixTime::from_secs(0)).await?,
                )
            } else {
                let served = store::key_standings(&cx, Keys::Listed(device_keys))
                    .await?
                    .ok_or(Failure::Internal("a key list without an answer"))?;
                (served.answers, served.now)
            };
            // The final lookup transaction checked that this keyring
            // matched the retained certificate set. Use that same keyring
            // to filter standings and check media signers for this
            // response. A verifier leaves a device key that the keyring
            // holds as a hub key out (section 10.3, step 5): its standing
            // is left out too, and a caller that needs it reads again.
            let keyring = self.keys.keyring();
            let standings: Vec<_> = standings
                .into_iter()
                .filter(|s| keyring.standing(&s.key_id).is_none())
                .collect();
            if let Err(refused) = self.check_hub_keys(hub_keys, now) {
                // The refusal holds from now on, also if the system clock
                // steps back.
                store::current_clock(&cx, now).await?;
                return Err(refused);
            }
            // The standings are signed by the directory key: a viewer needs
            // its certificates to verify them.
            let mut wanted = hub_keys.to_vec();
            if !standings.is_empty() {
                wanted.push(self.signer.key_id());
            }
            let hub_key_certificates = self.keys.certificates_for(&wanted);
            Ok(SignedAnswers {
                standings: standings
                    .iter()
                    .map(|s| AnsweredStanding {
                        key_id: s.key_id,
                        account: s.account,
                        revoked_at: s.revoked_at,
                    })
                    .collect(),
                key_standings: standings.into_iter().map(|s| s.answer.envelope).collect(),
                hub_key_certificates,
            })
        })
    }

    fn check_configuration<'a>(&'a self, conn: &'a mut PgConnection) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            store::check_fingerprint(conn, &self.fingerprint)
                .await
                .map_err(LookupError::from)
        })
    }

    fn check_hub_keys(&self, hub_keys: &[KeyId], now: UnixTime) -> Result<(), LookupError> {
        SignedDirectory::check_hub_keys(self, hub_keys, now)
    }

    fn certified_hub_keys(&self, ids: &[KeyId]) -> Vec<KeyId> {
        let keyring = self.keys.keyring();
        let mut found: Vec<KeyId> = ids
            .iter()
            .filter(|id| keyring.standing(id).is_some())
            .copied()
            .collect();
        found.sort_unstable();
        found.dedup();
        found
    }
}
