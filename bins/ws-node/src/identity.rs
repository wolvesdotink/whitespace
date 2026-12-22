//! The node's ML-DSA-65 identity key: generated once, stored as a seed in
//! the node's Postgres database, and read on every later start. The
//! provider id follows from it.

use std::fmt;

use sqlx::PgPool;
use ws_core::Migration;
use ws_crypto::{SIGNING_SEED_LEN, SignatureAlgorithm, SigningKey};
use ws_protocol::ProviderId;
use zeroize::Zeroizing;

const SCHEMA: &str = "node";

/// The migrations of the `node` schema.
pub const MIGRATIONS: &[Migration] = &[
    Migration::new(
        1,
        "identity_key",
        include_str!("../migrations/0001_identity_key.sql"),
    ),
    Migration::new(
        2,
        "served_accounts",
        include_str!("../migrations/0002_served_accounts.sql"),
    ),
    Migration::new(
        3,
        "hub_keys",
        include_str!("../migrations/0003_hub_keys.sql"),
    ),
];

/// Applies the `node` schema migrations.
///
/// # Errors
///
/// A database or migration error.
pub async fn migrate(pool: &PgPool) -> Result<(), NodeIdentityError> {
    ws_core::migrate(pool, SCHEMA, MIGRATIONS).await?;
    Ok(())
}

/// Loads or creates the node's identity signing key. Two calls on an
/// empty database converge: the insert does nothing on conflict, and both
/// calls read the same row.
///
/// # Errors
///
/// A database or randomness error.
pub async fn identity_key(pool: &PgPool) -> Result<IdentityKey, NodeIdentityError> {
    let seed: Zeroizing<[u8; SIGNING_SEED_LEN]> = Zeroizing::new(ws_crypto::random_bytes()?);
    sqlx::query("INSERT INTO node.identity_key (seed) VALUES ($1) ON CONFLICT DO NOTHING")
        .bind(seed.as_slice())
        .execute(pool)
        .await?;
    let stored: Zeroizing<Vec<u8>> = Zeroizing::new(
        sqlx::query_scalar("SELECT seed FROM node.identity_key")
            .fetch_one(pool)
            .await?,
    );
    let key_seed: Zeroizing<[u8; SIGNING_SEED_LEN]> = Zeroizing::new(
        stored
            .as_slice()
            .try_into()
            .map_err(|_| NodeIdentityError::Corrupt)?,
    );
    let key = SigningKey::from_random_seed(SignatureAlgorithm::MlDsa65, &key_seed);
    Ok(IdentityKey { key })
}

/// The node's identity key. Its key id is the provider id.
pub struct IdentityKey {
    key: SigningKey,
}

impl IdentityKey {
    /// The provider id: the key id of this identity key's verifying half.
    pub fn provider_id(&self) -> ProviderId {
        ProviderId::of(self.key.verifying_key())
    }

    /// The signing key, for the connection statement.
    pub fn signing_key(&self) -> &SigningKey {
        &self.key
    }
}

impl fmt::Debug for IdentityKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("IdentityKey")
            .field("provider_id", &self.provider_id())
            .finish_non_exhaustive()
    }
}

/// An error from the identity key operations.
#[derive(Debug, thiserror::Error)]
pub enum NodeIdentityError {
    /// The database failed.
    #[error("database: {0}")]
    Database(#[from] sqlx::Error),
    /// The migration failed.
    #[error("migration: {0}")]
    Migration(#[from] ws_core::Error),
    /// The random source failed.
    #[error("randomness: {0}")]
    Randomness(#[from] ws_crypto::Error),
    /// The stored seed has the wrong length.
    #[error("the stored identity key seed is corrupt")]
    Corrupt,
}
