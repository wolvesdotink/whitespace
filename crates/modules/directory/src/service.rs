//! [`SignedDirectory`]: the directory's keys and settings, and the
//! [`HubDirectory`] that other modules ask for signed answers.

use std::any::Any;
use std::collections::BTreeMap;

use ws_core::{AppState, HubDirectory, LookupFuture, SignedAnswers};
use ws_protocol::directory::HubKeyRole;
use ws_protocol::{KeyId, ProviderId};

use crate::env::Env;
use crate::error::Failure;
use crate::keys::{HubKeys, KeyError, Unusable};
use crate::settings::{DirectoryKey, ProviderSetting};
use crate::store::{self, Context};

/// The hub's keys, its directory key and the providers it answers for.
/// The binary builds it from its settings and puts it into the app state
/// with [`AppState::with_hub_directory`]. The module's routes find it
/// there, and other modules ask it for answers through
/// [`HubDirectory`].
pub struct SignedDirectory {
    keys: HubKeys,
    signer: DirectoryKey,
    providers: BTreeMap<ProviderId, ProviderSetting>,
    env: Env,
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
        Ok(Self {
            keys,
            signer,
            providers: providers
                .into_iter()
                .map(|setting| (setting.provider(), setting))
                .collect(),
            env: Env::default(),
        })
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
            let key_standings = if device_keys.is_empty() {
                Vec::new()
            } else {
                let cx = self.context(state)?;
                store::key_standings(&cx, device_keys)
                    .await?
                    .answers
                    .into_iter()
                    .map(|(_, answer)| answer.envelope)
                    .collect()
            };
            // The standings are signed by the directory key: a viewer needs
            // its certificates to verify them.
            let mut wanted = hub_keys.to_vec();
            if !key_standings.is_empty() {
                wanted.push(self.signer.key_id());
            }
            let hub_key_certificates = self.keys.certificates_for(&wanted);
            Ok(SignedAnswers {
                key_standings,
                hub_key_certificates,
            })
        })
    }
}
