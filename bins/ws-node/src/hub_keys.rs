//! The hub grant keys the node verifies with. The node learns them from the
//! hub, and trusts nothing but the hub root key id its operator gave to
//! `ws-node --connect`.

use std::future::Future;
use std::sync::{PoisonError, RwLock};
use std::time::Duration;

use base64::engine::{Engine, general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use sqlx::PgPool;
use tokio::sync::Notify;
use tokio::time::Instant;
use tracing::{info, warn};
use ws_crypto::VerifyingKey;
use ws_fetch::{FetchError, HubClient, deadline_for_size};
use ws_protocol::directory::{HubKeyRole, HubKeyState, HubKeyring};
use ws_protocol::{KeyId, StructureType, UnixTime};
use ws_storage::{Cutoffs, KeySource, OsClock, PgStateStore, StateStore, StorageError};

/// The pause after a read that worked: the hour for which a cache may keep
/// the hub's answer, so a shorter one could read the same answer again.
/// Directory section 6.3 asks for a read a day. The pause bounds how long
/// a revoked key counts here; a successor's first grant or lease is a
/// signer the node does not know, which brings the next read forward.
const PERIOD: Duration = Duration::from_secs(3600);

/// The shortest pause between two requests for the certificates, and the
/// pause after a read that failed. Anyone can send a grant with a made-up
/// signer, so without a bound a stranger could make the node ask in a loop.
/// It is the pause of the delist poll: at worst the hub gets one more
/// request for each of those.
const MIN_PAUSE: Duration = Duration::from_secs(60);

/// How often a node without a hub looks in its own database for the one
/// that `--connect` records.
const CONNECT_PAUSE: Duration = Duration::from_secs(1);

/// The largest answer. The hub renews three keys a month (directory section
/// 6.3) and keeps every certificate, 9 kB each in base64: 4 MiB last for
/// more than ten years.
const MAX_ANSWER: usize = 4 * 1024 * 1024;

/// Why a read of the hub's keys changed nothing. The node keeps the keys it
/// had.
#[derive(Debug, thiserror::Error)]
pub enum HubKeysError {
    /// The database failed.
    #[error("database: {0}")]
    Database(#[from] sqlx::Error),
    /// The provider clock could not be read.
    #[error("the provider clock: {0}")]
    Clock(#[from] StorageError),
    /// The hub's address is not allowed, or the request to it failed.
    #[error("the request to the hub failed: {0}")]
    Fetch(#[from] FetchError),
    /// The hub answered with this status.
    #[error("the hub answered with status {0}")]
    Status(u16),
    /// The answer is not what the route gives.
    #[error("the hub's answer is malformed")]
    Malformed,
    /// The hub's root key has another key id than `--connect` recorded.
    #[error(
        "the hub at WS_NODE_HUB_BASE has the root key id {0}, not the one given to ws-node \
         --connect"
    )]
    OtherRoot(String),
    /// No certificate of the answer verifies under the hub root key.
    #[error("no hub key certificate of the answer verifies")]
    NoCertificate,
    /// A stored key or certificate does not verify any more. Leaving it out
    /// could bring a revoked key back, so the node does not start.
    #[error("the hub keys stored in the database are corrupt: {0}")]
    Corrupt(ws_protocol::Error),
}

/// What the node knows of its hub's keys. The database owns it; this holds
/// a copy for the provider, which asks under its locks.
pub struct NodeHubKeys {
    pool: PgPool,
    /// Holds the provider clock, the one time floor of the node.
    state: PgStateStore,
    hub: HubClient,
    /// `None` until the node verified the root key of a hub.
    keyring: RwLock<Option<HubKeyring>>,
    /// Told when an envelope names a signer that has no usable key.
    unknown_signer: Notify,
}

#[derive(Deserialize)]
struct RootKeyAnswer {
    root_key: String,
}

#[derive(Deserialize)]
struct CertificatesAnswer {
    certificates: Vec<String>,
}

impl NodeHubKeys {
    /// The keys the node verified last, to be read again from the hub at
    /// `base`. The node's schema and that of `state` must be migrated.
    ///
    /// # Errors
    ///
    /// [`HubKeysError::Database`], [`HubKeysError::Corrupt`], and
    /// [`HubKeysError::Fetch`] if [`HubClient::new`] refuses `base`.
    pub async fn load(pool: PgPool, state: PgStateStore, base: &str) -> Result<Self, HubKeysError> {
        let hub = HubClient::new(base)?;
        let root: Option<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
            "SELECT root_key_id, root_key FROM node.connected_hub WHERE root_key IS NOT NULL",
        )
        .fetch_optional(&pool)
        .await?;
        let certificates: Vec<Vec<u8>> =
            sqlx::query_scalar("SELECT envelope FROM node.hub_key_certificates ORDER BY id")
                .fetch_all(&pool)
                .await?;
        if root.is_none() && !certificates.is_empty() {
            return Err(HubKeysError::Corrupt(ws_protocol::Error::WrongSigner));
        }
        let mut keyring = None;
        if let Some((id, root)) = root {
            let root = VerifyingKey::from_bytes(&root)
                .map_err(|_| HubKeysError::Corrupt(ws_protocol::Error::Malformed))?;
            if id != KeyId::of(&root).as_bytes() {
                return Err(HubKeysError::Corrupt(ws_protocol::Error::WrongSigner));
            }
            let mut stored = HubKeyring::new(&root).map_err(HubKeysError::Corrupt)?;
            for certificate in &certificates {
                // None was dated in the future when the node took it. A
                // clock set back since then must not drop a revocation, and
                // a key is used only from its issued at on, whatever is
                // passed here.
                stored
                    .add(certificate, UnixTime::NEVER)
                    .map_err(HubKeysError::Corrupt)?;
            }
            keyring = Some(stored);
        }
        Ok(Self {
            pool,
            state,
            hub,
            keyring: RwLock::new(keyring),
            unknown_signer: Notify::new(),
        })
    }

    /// Reads the hub's certificates, and its root key if the node has none
    /// yet, verifies them, stores what is new and then uses it. Returns
    /// whether the node has a hub to ask. The keyring only learns, so an
    /// older set of certificates takes nothing back. Of two calls at once
    /// one could forget what the other learned, so one task makes them all.
    ///
    /// # Errors
    ///
    /// The [`HubKeysError`] of the step that failed.
    pub async fn read(&self) -> Result<bool, HubKeysError> {
        let known = self
            .keyring
            .read()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        let mut keyring = match known {
            Some(keyring) => keyring,
            None => match self.read_root().await? {
                Some(keyring) => keyring,
                None => return Ok(false),
            },
        };
        let answer: CertificatesAnswer = self.ask("/directory/hub-keys").await?;
        let sent = answer.certificates.len();
        let now = self.state.clock(&OsClock).await?;
        // Each certificate stands for itself, so one that does not verify,
        // such as one of a later version, holds up no other.
        let verified: Vec<Vec<u8>> = answer
            .certificates
            .iter()
            .filter_map(|text| URL_SAFE_NO_PAD.decode(text).ok())
            .filter(|envelope| keyring.add(envelope, now).is_ok())
            .collect();
        if verified.is_empty() {
            return Err(HubKeysError::NoCertificate);
        }
        if verified.len() < sent {
            let verified = verified.len();
            warn!(sent, verified, "some hub key certificates do not verify");
        }
        let stored = sqlx::query(
            "INSERT INTO node.hub_key_certificates (envelope)
             SELECT envelope FROM unnest($1) WITH ORDINALITY AS sent (envelope, place)
             ORDER BY place
             ON CONFLICT DO NOTHING",
        )
        .bind(verified)
        .execute(&self.pool)
        .await?;
        self.use_keyring(keyring);
        if stored.rows_affected() > 0 {
            let new = stored.rows_affected();
            info!(new, "learned hub key certificates");
        }
        Ok(true)
    }

    /// An empty keyring of the connected hub, whose root key this reads,
    /// checks against the recorded key id and stores. `None` without a hub.
    async fn read_root(&self) -> Result<Option<HubKeyring>, HubKeysError> {
        let recorded: Option<Vec<u8>> =
            sqlx::query_scalar("SELECT root_key_id FROM node.connected_hub")
                .fetch_optional(&self.pool)
                .await?;
        let Some(recorded) = recorded else {
            return Ok(None);
        };
        let answer: RootKeyAnswer = self.ask("/directory/hub-root-key").await?;
        let root = URL_SAFE_NO_PAD
            .decode(answer.root_key)
            .ok()
            .and_then(|bytes| VerifyingKey::from_bytes(&bytes).ok())
            .ok_or(HubKeysError::Malformed)?;
        let id = KeyId::of(&root);
        if recorded != id.as_bytes() {
            return Err(HubKeysError::OtherRoot(crate::hex(id.as_bytes())));
        }
        let keyring = HubKeyring::new(&root).map_err(|_| HubKeysError::Malformed)?;
        sqlx::query("UPDATE node.connected_hub SET root_key = $1")
            .bind(root.as_bytes())
            .execute(&self.pool)
            .await?;
        self.use_keyring(keyring.clone());
        Ok(Some(keyring))
    }

    async fn ask<T: DeserializeOwned>(&self, path: &str) -> Result<T, HubKeysError> {
        let now = Instant::now();
        let deadline = u64::try_from(MAX_ANSWER)
            .ok()
            .and_then(deadline_for_size)
            .and_then(|time| now.checked_add(time))
            .unwrap_or(now);
        let answer = self.hub.get(path, MAX_ANSWER, deadline).await?;
        if answer.status != 200 {
            return Err(HubKeysError::Status(answer.status));
        }
        serde_json::from_slice(&answer.body).map_err(|_| HubKeysError::Malformed)
    }

    fn use_keyring(&self, keyring: HubKeyring) {
        let mut used = self.keyring.write().unwrap_or_else(PoisonError::into_inner);
        *used = Some(keyring);
    }

    /// Keeps the keys fresh until the future is dropped.
    pub(crate) async fn keep_reading(&self) {
        self.repeat(|| async {
            match self.read().await {
                Ok(true) => PERIOD,
                Ok(false) => CONNECT_PAUSE,
                Err(error) => {
                    warn!(%error, "could not read the hub's keys; the node keeps those it has");
                    MIN_PAUSE
                }
            }
        })
        .await;
    }

    /// Runs `read`, then waits for the pause it returns, or for an unknown
    /// signer once [`MIN_PAUSE`] has passed, and starts over.
    async fn repeat<F: Future<Output = Duration>>(&self, mut read: impl FnMut() -> F) {
        loop {
            let pause = read().await;
            let least = pause.min(MIN_PAUSE);
            tokio::time::sleep(least).await;
            tokio::select! {
                () = tokio::time::sleep(pause.saturating_sub(least)) => {}
                () = self.unknown_signer.notified() => {}
            }
        }
    }
}

impl KeySource for NodeHubKeys {
    fn hub_grant_key(
        &self,
        signer: &KeyId,
        structure: StructureType,
        now: UnixTime,
    ) -> Option<VerifyingKey> {
        let keyring = self.keyring.read().unwrap_or_else(PoisonError::into_inner);
        let usable = keyring
            .as_ref()
            .and_then(|keyring| keyring.usable(HubKeyRole::Grant, signer, now).ok());
        let Some(held) = usable else {
            self.unknown_signer.notify_one();
            return None;
        };
        if let HubKeyState::Retired(at) = held.state() {
            let until = Cutoffs::after_rotation(at, UnixTime::NEVER).of(structure)?;
            if now >= until {
                return None;
            }
        }
        Some(held.key().clone())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// Reads happen at 0, 3600 and 7200 seconds without a signer to ask
    /// about, and with one in every second once a minute.
    #[tokio::test(start_paused = true)]
    async fn unknown_signers_bring_the_next_read_forward_to_a_minute_at_most() {
        let pool = PgPool::connect_lazy("postgres://127.0.0.1/unused").unwrap();
        let keys = NodeHubKeys {
            state: PgStateStore::new(pool.clone()),
            pool,
            hub: HubClient::new("http://127.0.0.1:1").unwrap(),
            keyring: RwLock::new(None),
            unknown_signer: Notify::new(),
        };
        let reads = Cell::new(0);
        let read = || {
            reads.set(reads.get() + 1);
            std::future::ready(PERIOD)
        };
        let quiet = tokio::time::timeout(PERIOD * 2 + MIN_PAUSE / 2, keys.repeat(read));
        assert!(quiet.await.is_err());
        assert_eq!(reads.replace(0), 3);

        let junk = async {
            loop {
                let signer = KeyId::from_bytes([1; 32]);
                keys.hub_grant_key(&signer, StructureType::UploadGrant, UnixTime::NEVER);
                tokio::time::sleep(Duration::from_secs(1)).await;
            }
        };
        let busy = async { tokio::join!(keys.repeat(read), junk) };
        let busy = tokio::time::timeout(MIN_PAUSE * 10 + MIN_PAUSE / 2, busy);
        assert!(busy.await.is_err());
        assert_eq!(reads.get(), 11);
    }
}
