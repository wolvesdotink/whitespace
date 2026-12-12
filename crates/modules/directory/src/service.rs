//! [`SignedDirectory`]: the directory's keys and settings, and the
//! [`HubDirectory`] that other modules ask for signed answers.

use std::any::Any;
use std::collections::BTreeMap;

use sqlx::PgPool;
use tokio::sync::Semaphore;
use ws_core::{AnsweredStanding, AppState, HubDirectory, LookupError, LookupFuture, SignedAnswers};
use ws_crypto::ContentHash;
use ws_protocol::directory::{HubKeyRole, HubKeyState};
use ws_protocol::{KeyId, ProviderId, UnixTime};

use crate::env::Env;
use crate::error::Failure;
use crate::keys::{CertificateFile, HubKeys, KeyError, Unusable};
use crate::settings::{DirectoryKey, ProviderSetting};
use crate::store::{self, Context, Keys};
use crate::text;

/// The hub's keys, its directory key and the providers it answers for.
/// The binary builds it from its settings, calls
/// [`activate`](Self::activate), and puts it into the app state with
/// [`AppState::with_hub_directory`]. The module's routes find it there,
/// and other modules ask it for answers through [`HubDirectory`].
pub struct SignedDirectory {
    keys: HubKeys,
    signer: DirectoryKey,
    providers: BTreeMap<ProviderId, ProviderSetting>,
    fingerprint: [u8; 32],
    permits: Semaphore,
    env: Env,
}

/// The hub key certificates the hub accepted at earlier starts, as files
/// for [`HubKeys::load`], in the order the hub first accepted them. The
/// binary loads them with the certificate files it is configured with, so
/// no deployment drops a retirement or revocation the hub once served.
///
/// # Errors
///
/// If the database fails.
pub async fn stored_certificates(pool: &PgPool) -> Result<Vec<CertificateFile>, sqlx::Error> {
    Ok(store::stored_certificates(pool)
        .await?
        .into_iter()
        .map(|bytes| CertificateFile {
            name: format!(
                "the certificate the hub accepted at an earlier start (BLAKE3 {})",
                text::hex(ContentHash::of(&bytes).as_bytes())
            ),
            bytes,
        })
        .collect())
}

/// The fingerprint of a configuration: the directory key id and every
/// provider setting, in order of provider id.
fn fingerprint(signer: &KeyId, providers: &BTreeMap<ProviderId, ProviderSetting>) -> [u8; 32] {
    let mut bytes = b"whitespace directory configuration v1".to_vec();
    bytes.extend_from_slice(signer.as_bytes());
    for (id, setting) in providers {
        bytes.extend_from_slice(id.as_bytes());
        bytes.extend_from_slice(setting.digest());
    }
    *ContentHash::of(&bytes).as_bytes()
}

impl SignedDirectory {
    /// The directory that signs with `signer`, a working key of `keys`,
    /// and answers for `providers`.
    ///
    /// # Errors
    ///
    /// [`KeyError::Unusable`] with [`Unusable::NotConfigured`] if `keys`
    /// does not hold `signer` as its directory key: [`HubKeys::load`]
    /// must have checked it.
    ///
    /// [`crate::parse_providers`] refuses a provider listed twice. Here a
    /// later setting with the same provider id replaces an earlier one.
    pub fn new(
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
        Ok(Self {
            fingerprint: fingerprint(&signer.key_id(), &providers),
            keys,
            signer,
            providers,
            permits: Semaphore::new(store::SIGNING_PERMITS),
            env: Env::default(),
        })
    }

    /// Makes this directory's configuration the one that serves, at `now`,
    /// a reading of the hub clock. Stores every certificate of its keys
    /// that the database does not hold yet, and deletes the stored entries
    /// of providers it does not answer for.
    ///
    /// All serving processes for one hub must use the same directory key and provider settings, and a change to either requires a cutover that stops the old configuration from serving.
    ///
    /// Once a process with another configuration activated its own, this
    /// one refuses every answer with `hub_key_unusable`, so two processes
    /// with different settings never replace each other's answers. A
    /// process that never activated serves nothing.
    ///
    /// # Errors
    ///
    /// If the database fails.
    pub async fn activate(&self, pool: &PgPool, now: UnixTime) -> Result<(), sqlx::Error> {
        let certificates: Vec<&[u8]> = self.keys.certificates().collect();
        let providers: Vec<ProviderId> = self.providers.keys().copied().collect();
        store::activate(pool, &self.fingerprint, &certificates, &providers, now).await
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

    /// The hub's keys and certificates.
    pub fn keys(&self) -> &HubKeys {
        &self.keys
    }

    /// The key id of the directory key.
    pub fn directory_key_id(&self) -> KeyId {
        self.signer.key_id()
    }

    /// The provider with id `provider`, if the hub answers for it.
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

    /// What a lookup needs, from `state`.
    pub(crate) fn context<'a>(&'a self, state: &'a AppState) -> Result<Context<'a>, Failure> {
        Ok(Context {
            pool: state.pool(),
            records: state
                .key_records()
                .ok_or(Failure::Internal("the app has no key records"))?,
            clock: state
                .key_directory()
                .ok_or(Failure::Internal("the app has no key directory"))?,
            keys: &self.keys,
            signer: &self.signer,
            fingerprint: &self.fingerprint,
            permits: &self.permits,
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
            let cx = self.context(state)?;
            let (standings, now) = if device_keys.is_empty() {
                (Vec::new(), store::current_clock(&cx).await?)
            } else {
                let served = store::key_standings(&cx, Keys::Listed(device_keys))
                    .await?
                    .ok_or(Failure::Internal("a key list without an answer"))?;
                (served.answers, served.now)
            };
            self.check_hub_keys(hub_keys, now)?;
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
}
