//! Receiving keys: section 20.3 of `docs/protocol/identity.md`.

use sqlx::{PgConnection, PgPool};
use ws_core::Caller;
use ws_crypto::VerifyingKey;
use ws_protocol::identity::SignedReceivingKey;
use ws_protocol::post::KeyStatus;
use ws_protocol::{AccountId, KeyId};

use super::{KeyState, begin, from_db, key_id, key_state, peek_hub_clock, signer_ended, to_db};
use crate::env::Env;
use crate::error::{Failure, Place};

/// How many devices one page lists: each has an envelope of 5 KB.
pub(crate) const RECIPIENT_PAGE: i64 = 20;

/// Stores the receiving key that the caller's device signed, in place of the
/// one before.
pub(crate) async fn put_receiving_key(
    pool: &PgPool,
    caller: &Caller,
    envelope: &[u8],
    env: &Env,
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    let (account, device) = (caller.account(), caller.key_id());
    let id = &device.as_bytes()[..];
    let device_key: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT device_key FROM identity.device_keys
         WHERE key_id = $1 AND account = $2 FOR NO KEY UPDATE",
    )
    .bind(id)
    .bind(&account.as_bytes()[..])
    .fetch_optional(&mut *tx)
    .await?;
    let device_key = device_key.ok_or_else(signer_ended)?;
    // The clock tells a paused key from one whose revocation is due, and neither
    // acts. So nothing here rests on the reading, and it is not stored.
    let clock = peek_hub_clock(&mut tx, env).await?;
    if key_state(&mut tx, &device, clock).await? != KeyState::Acts {
        return Err(signer_ended());
    }
    let device_key = VerifyingKey::from_bytes(&device_key)
        .map_err(|_| Failure::Internal("a stored key does not parse"))?;
    SignedReceivingKey::from_bytes(envelope)
        .and_then(|signed| signed.verify(&device_key, &account, KeyStatus::Active, env.now()))
        .map_err(|err| Failure::protocol(err, Place::Content, "receiving key"))?;
    sqlx::query(
        "INSERT INTO identity.receiving_keys (key_id, envelope) VALUES ($1, $2)
         ON CONFLICT (key_id) DO UPDATE SET envelope = EXCLUDED.envelope",
    )
    .bind(id)
    .bind(envelope)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

type RecipientRow = (Vec<u8>, Vec<u8>, i64, Vec<u8>);

/// A device that may receive a share.
pub(crate) struct Recipient {
    pub(crate) account: Vec<u8>,
    pub(crate) key_id: Vec<u8>,
    pub(crate) recorded_at: u64,
    /// Its receiving key, as it signed it.
    pub(crate) envelope: Vec<u8>,
}

/// The devices of `accounts` that may receive a key of an organisation: with a
/// receiving key, neither ended nor paused, of a person who is neither
/// suspended nor closed. One page in the order of their key ids, after `after`.
pub(crate) async fn recipients(
    conn: &mut PgConnection,
    accounts: &[AccountId],
    after: Option<&KeyId>,
    env: &Env,
) -> Result<Vec<Recipient>, Failure> {
    let clock = peek_hub_clock(conn, env).await?;
    let accounts: Vec<Vec<u8>> = accounts.iter().map(|a| a.as_bytes().to_vec()).collect();
    let rows: Vec<RecipientRow> = sqlx::query_as(
        "SELECT d.account, d.key_id, d.recorded_at, r.envelope
         FROM identity.receiving_keys r JOIN identity.device_keys d ON d.key_id = r.key_id
         WHERE d.account = ANY($1) AND ($2::bytea IS NULL OR d.key_id > $2)
           AND NOT EXISTS (SELECT 1 FROM identity.waiting_revocations w WHERE w.key_id = d.key_id)
           AND NOT EXISTS (SELECT 1 FROM identity.suspensions p
                           WHERE p.account = d.account AND (p.ends_at IS NULL OR p.ends_at > $3))
         ORDER BY d.key_id LIMIT $4",
    )
    .bind(&accounts)
    .bind(after.map(|key| key.as_bytes().to_vec()))
    .bind(to_db(clock.as_secs())?)
    .bind(RECIPIENT_PAGE)
    .fetch_all(conn)
    .await?;
    let recipient = |(account, key_id, recorded_at, envelope)| {
        Ok(Recipient {
            account,
            key_id,
            recorded_at: from_db(recorded_at)?,
            envelope,
        })
    };
    rows.into_iter().map(recipient).collect()
}

/// The key id of the current voice key of `organisation`, whose account the
/// caller holds.
pub(crate) async fn voice_key(
    conn: &mut PgConnection,
    organisation: &AccountId,
) -> Result<KeyId, Failure> {
    let id: Vec<u8> = sqlx::query_scalar(
        "SELECT voice_key FROM identity.accounts WHERE account = $1 AND voice_key IS NOT NULL",
    )
    .bind(&organisation.as_bytes()[..])
    .fetch_one(conn)
    .await?;
    key_id(&id)
}
