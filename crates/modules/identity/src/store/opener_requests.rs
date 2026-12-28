//! What a device without an opener at hand asks the others of its account:
//! section 21.6 of `docs/protocol/identity.md`.
//!
//! A request changes nothing. The hub keeps the last one of each device until
//! its opener is in the list, somebody of the account deletes it, the device
//! or the root key ends, or its time is over.

use sqlx::{PgConnection, PgPool};
use ws_core::Caller;
use ws_crypto::VerifyingKey;
use ws_protocol::identity::{Audience, SignedOpenerRequest, VerifiedOpenerRequest};
use ws_protocol::limits::{MAX_CLOCK_SKEW_SECS, MAX_OPENER_REQUEST_AGE_SECS};
use ws_protocol::post::KeyStatus;
use ws_protocol::{AccountId, KeyId, UnixTime};

use super::openers::{check_acts, lock_for};
use super::{begin, is_new, peek_hub_clock, signer_too_new, to_db, unpublished};
use crate::env::Env;
use crate::error::{Code, Failure, Place};

/// Stores `request` in place of an earlier one of the caller's device. A
/// repeat of the last one succeeds and changes nothing.
///
/// Publishes [`ws_core::AccountKeysChanged`] for one that is new, because
/// somebody has to answer it on another device.
pub(crate) async fn put(
    pool: &PgPool,
    caller: &Caller,
    audience: &Audience,
    request: &SignedOpenerRequest,
    env: &Env,
) -> Result<(), Failure> {
    let (account, device) = (caller.account(), caller.key_id());
    let mut tx = begin(pool).await?;
    let (root_key, clock) = lock_for(&mut tx, caller, env).await?;
    let checked = check(&mut tx, caller, &root_key, audience, request, clock).await;
    let request = match checked {
        Ok(request) => request,
        Err(refusal) => {
            tx.commit().await?;
            return Err(refusal);
        }
    };
    let ends_at = (request.contents().signed_at())
        .saturating_add(MAX_OPENER_REQUEST_AGE_SECS + MAX_CLOCK_SKEW_SECS);
    let written = sqlx::query(
        "INSERT INTO identity.opener_requests AS held (device, account, opener, envelope, ends_at)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (device) DO UPDATE
         SET opener = excluded.opener, envelope = excluded.envelope, ends_at = excluded.ends_at
         WHERE held.envelope <> excluded.envelope",
    )
    .bind(&device.as_bytes()[..])
    .bind(&account.as_bytes()[..])
    .bind(&request.contents().entry().public_key_hash().as_bytes()[..])
    .bind(request.as_bytes())
    .bind(to_db(ends_at.as_secs())?)
    .execute(&mut *tx)
    .await?;
    if written.rows_affected() > 0 {
        let asked = ws_core::AccountKeysChanged::new(&account, &device);
        ws_core::publish(&mut tx, &asked)
            .await
            .map_err(unpublished)?;
    }
    tx.commit().await?;
    Ok(())
}

/// Verifies `request` as one that the caller's device signed for an opener
/// that no account has.
async fn check(
    conn: &mut PgConnection,
    caller: &Caller,
    root_key: &VerifyingKey,
    audience: &Audience,
    request: &SignedOpenerRequest,
    clock: UnixTime,
) -> Result<VerifiedOpenerRequest, Failure> {
    let device = caller.key_id();
    check_acts(conn, &device, clock).await?;
    let device_key: Vec<u8> =
        sqlx::query_scalar("SELECT device_key FROM identity.device_keys WHERE key_id = $1")
            .bind(&device.as_bytes()[..])
            .fetch_one(&mut *conn)
            .await?;
    let device_key = VerifyingKey::from_bytes(&device_key)
        .map_err(|_| Failure::Internal("a stored key does not parse"))?;
    let (account, status) = (caller.account(), KeyStatus::Active);
    let request = request
        .verify(&device_key, &account, audience, status, root_key, clock)
        .map_err(|err| Failure::protocol(err, Place::Content, "opener request"))?;
    let known: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM identity.openers WHERE opener = $1)")
            .bind(&request.contents().entry().public_key_hash().as_bytes()[..])
            .fetch_one(conn)
            .await?;
    if known {
        return Err(Failure::refuse(
            Code::OpenerInUse,
            Place::Content,
            "The opener opens an account already.",
        ));
    }
    Ok(request)
}

/// Deletes the request of `device`, if the caller's account has one. A new
/// device takes back its own only: a thief could otherwise keep the owner's
/// from ever being answered.
pub(crate) async fn delete(
    pool: &PgPool,
    caller: &Caller,
    device: &KeyId,
    env: &Env,
) -> Result<(), Failure> {
    let (account, signer) = (caller.account(), caller.key_id());
    let mut tx = begin(pool).await?;
    let (_, clock) = lock_for(&mut tx, caller, env).await?;
    let allowed = match check_acts(&mut tx, &signer, clock).await {
        Ok(()) if *device != signer && is_new(&mut tx, &signer, clock).await? => {
            Err(signer_too_new())
        }
        checked => checked,
    };
    if allowed.is_ok() {
        sqlx::query("DELETE FROM identity.opener_requests WHERE device = $1 AND account = $2")
            .bind(&device.as_bytes()[..])
            .bind(&account.as_bytes()[..])
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    allowed
}

/// The requests of `account`, each with its device. With a clock, those that
/// somebody can answer then: none whose time is over, and none of a paused
/// device, which may be a thief's.
pub(crate) async fn of_account(
    conn: &mut PgConnection,
    account: &AccountId,
    open_at: Option<UnixTime>,
) -> Result<Vec<(Vec<u8>, Vec<u8>)>, Failure> {
    let open_at = open_at.map(|clock| to_db(clock.as_secs())).transpose()?;
    let requests = sqlx::query_as(
        "SELECT device, envelope FROM identity.opener_requests r
         WHERE account = $1 AND ($2::bigint IS NULL OR ends_at > $2 AND NOT EXISTS (
             SELECT 1 FROM identity.waiting_revocations w WHERE w.key_id = r.device))
         ORDER BY device",
    )
    .bind(&account.as_bytes()[..])
    .bind(open_at);
    Ok(requests.fetch_all(conn).await?)
}

/// Deletes the requests whose time is over, which nobody gets any more. Leaves
/// out one that a transaction holds, so it waits for nobody: it does not hold the
/// account, which puts the others that take several of these rows in an order.
pub(crate) async fn delete_expired(pool: &PgPool, env: &Env) -> Result<(), Failure> {
    let clock = peek_hub_clock(&mut *pool.acquire().await?, env).await?;
    sqlx::query(
        "DELETE FROM identity.opener_requests WHERE device IN (
             SELECT device FROM identity.opener_requests WHERE ends_at <= $1
             FOR UPDATE SKIP LOCKED)",
    )
    .bind(to_db(clock.as_secs())?)
    .execute(pool)
    .await?;
    Ok(())
}
