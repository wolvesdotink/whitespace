//! The last step of the way back by mail: section 4 of
//! `docs/decisions/0016-sign-in.md` and section 23.4 of
//! `docs/protocol/identity.md`.
//!
//! One transaction ends every device, records the new root key and takes the
//! new device. So no moment has an account without a device, with which nobody
//! could come back a second time.

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_crypto::ContentHash;
use ws_protocol::directory::RootKeyStep;
use ws_protocol::identity::{Audience, SignedBackupKey, VerifiedBackupKey, VerifiedRequest};
use ws_protocol::limits::{MAX_ROOT_KEY_CHANGE_DEVICES, MAX_ROOT_KEY_CHANGES};
use ws_protocol::{AccountId, KeyId, UnixTime};

use super::emails::{self, NewConsent, NextConsent, Notice, row_id};
use super::openers::{self, NewList, NextOpeners};
use super::recoveries::{self, Attempt, lock_account, over, refuse};
use super::{
    NewDevice, begin, check_chain, check_change_time, check_dated, check_fresh, conflict_refusal,
    from_db, hub_clock, insert_device, key_id, lock_keys, lock_root_key, peek_hub_clock,
    recorded_change, root_key_replaced, stamp_device, unpublished, unstage_device, write_change,
    write_due, write_undue,
};
use crate::email_key::{EmailKey, ID_LEN};
use crate::env::Env;
use crate::error::{Code, Failure, Place};
use crate::hooks::hook;

type Tx = Transaction<'static, Postgres>;

/// What the device that began an attempt has to sign over, from the day on
/// which it can finish.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ToSign {
    /// The last consent of the root key that is lost, as received.
    pub(crate) consent: Vec<u8>,
    /// The address as the person typed it, for the consent of the new root key.
    pub(crate) address: String,
    /// The hash of the last change of the account's root key.
    pub(crate) previous_change: Option<Vec<u8>>,
    /// The key ids of the devices that end, in order.
    pub(crate) devices: Vec<KeyId>,
}

/// What the device sends for the last step, verified as far as that needs no
/// table.
pub(crate) struct LastStep<'a> {
    pub(crate) request: &'a VerifiedRequest,
    pub(crate) code: &'a str,
    /// A recovery.
    pub(crate) recovery: &'a RootKeyStep,
    pub(crate) device: NewDevice<'a>,
    pub(crate) consent: &'a NewConsent,
    pub(crate) openers: Option<&'a NewList>,
    pub(crate) backup_key: Option<&'a SignedBackupKey>,
}

/// The parts of a [`LastStep`] that the hub's tables agree with.
struct Checked<'a> {
    number: i32,
    openers: Option<NextOpeners<'a>>,
    backup_key: Option<VerifiedBackupKey>,
    consent: Option<NextConsent>,
}

/// The attempt of `account` that the device key `signer` began, and its id.
async fn own(
    conn: &mut PgConnection,
    account: &AccountId,
    signer: &KeyId,
) -> Result<(Attempt, [u8; ID_LEN]), Failure> {
    let row: Option<(i64, Vec<u8>)> = sqlx::query_as(
        "SELECT started_at, id FROM identity.recoveries WHERE account = $1 AND key_id = $2",
    )
    .bind(&account.as_bytes()[..])
    .bind(&signer.as_bytes()[..])
    .fetch_optional(conn)
    .await?;
    let (started_at, id) = row.ok_or_else(over)?;
    let started_at = from_db(started_at)?;
    Ok((Attempt { started_at }, row_id(&id)?))
}

/// Whether `attempt` can finish at `clock`.
fn check_ready(attempt: Attempt, clock: UnixTime) -> Result<(), Failure> {
    if clock.as_secs() >= attempt.ends_at() {
        return Err(over());
    }
    if clock.as_secs() < attempt.opens_at() {
        return refuse(
            Code::RecoveryNotReady,
            "The 14 days are not over, in which somebody can stop it.",
        );
    }
    Ok(())
}

/// The devices that a recovery has to list as ended: those that no earlier
/// change ended, revoked ones too, so that what they signed stays valid. Of
/// more than a list can hold, the ones the hub recorded last and those it
/// recorded first, half each (section 9.6).
async fn devices_to_end(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Vec<KeyId>, Failure> {
    let half = i64::try_from(MAX_ROOT_KEY_CHANGE_DEVICES / 2);
    let half = half.map_err(|_| Failure::Internal("a limit beyond the database"))?;
    let keys: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT key_id FROM (
             SELECT key_id, row_number() OVER (ORDER BY recorded_at, key_id) AS first,
                    row_number() OVER (ORDER BY recorded_at DESC, key_id DESC) AS last
             FROM identity.device_keys WHERE account = $1 AND left_out IS NULL
         ) AS open WHERE first <= $2 OR last <= $2 ORDER BY key_id",
    )
    .bind(&account.as_bytes()[..])
    .bind(half)
    .fetch_all(conn)
    .await?;
    keys.iter().map(|key| key_id(key)).collect()
}

/// What the device `signer`, which began the attempt of `account`, has to sign.
/// `None` before the day on which it can finish.
pub(crate) async fn to_sign(
    pool: &PgPool,
    account: &AccountId,
    signer: &KeyId,
    key: &EmailKey,
    env: &Env,
) -> Result<Option<ToSign>, Failure> {
    let mut tx = begin(pool).await?;
    lock_account(&mut tx, account).await?;
    let clock = peek_hub_clock(&mut tx, env).await?;
    let (attempt, _) = own(&mut tx, account, signer).await?;
    if check_ready(attempt, clock).is_err() {
        return Ok(None);
    }
    let (held, consent) = emails::read(&mut tx, account, Some(key)).await?;
    let consent = consent.map(|(envelope, _)| envelope);
    let (held, consent) = held.zip(consent).ok_or_else(over)?;
    let previous_change = sqlx::query_scalar(
        "SELECT hash FROM identity.root_key_changes WHERE account = $1
         ORDER BY number DESC LIMIT 1",
    )
    .bind(&account.as_bytes()[..])
    .fetch_optional(&mut *tx)
    .await?;
    Ok(Some(ToSign {
        consent,
        address: held.address.typed().to_owned(),
        previous_change,
        devices: devices_to_end(&mut tx, account).await?,
    }))
}

/// Sends a code for the last step to the address of `account`, for the device
/// that began the attempt. The one before it ends.
pub(crate) async fn ask_code(
    pool: &PgPool,
    account: &AccountId,
    request: &VerifiedRequest,
    key: &EmailKey,
    env: &Env,
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    lock_account(&mut tx, account).await?;
    let clock = hub_clock(&mut tx, env).await?;
    let sent = async {
        check_fresh(request, clock)?;
        let (attempt, id) = own(&mut tx, account, &request.key_id()).await?;
        check_ready(attempt, clock)?;
        let (held, _) = emails::read(&mut tx, account, Some(key)).await?;
        let address = held.ok_or_else(over)?.address;
        emails::send_code(&mut tx, account, Some(&id), &address, key, clock).await
    };
    let sent = sent.await;
    match sent {
        Ok(()) | Err(Failure::Refused(_) | Failure::RateLimited(_)) => tx.commit().await?,
        Err(_) => tx.rollback().await?,
    }
    sent
}

/// When the hub recorded `recovery`, if it did.
pub(crate) async fn finished(
    pool: &PgPool,
    account: &AccountId,
    recovery: &[u8],
) -> Result<Option<u64>, Failure> {
    recorded_change(pool, account, &ContentHash::of(recovery)).await
}

/// The last step. Returns when the hub took it, and whether this call did: a
/// copy of it may have come first.
///
/// Holds the row of the account first, as whatever stops an attempt does. So a
/// stop that was answered comes before this, and it finds no attempt. Then it
/// goes the way of [`record_root_key_change`](super::record_root_key_change).
pub(crate) async fn finish(
    pool: &PgPool,
    account: &AccountId,
    step: &LastStep<'_>,
    (audience, key): (&Audience, &EmailKey),
    env: &Env,
) -> Result<(u64, bool), Failure> {
    let hash = ContentHash::of(step.recovery.as_bytes());
    let new_key = &step.device.key_id;
    hook!(env, ChangeVerified);
    let mut tx = begin(pool).await?;
    lock_account(&mut tx, account).await?;
    if let Some(at) = recorded_change(&mut *tx, account, &hash).await? {
        return Ok((at, false));
    }
    let (attempt, id) = own(&mut tx, account, new_key).await?;
    let keys = lock_keys(&mut tx, account).await?;
    let devices = devices_to_end(&mut tx, account).await?;
    // The row of the new device key is a device key row too, so it comes before
    // the root key: another account may have it, and change to the same one.
    if let Err(conflict) = insert_device(&mut tx, account, &step.device, env).await? {
        tx.commit().await?;
        return Err(conflict_refusal(&conflict));
    }
    lock_root_key(&mut tx, step.recovery.new_root_key().as_bytes()).await?;
    let clock = hub_clock(&mut tx, env).await?;
    write_due(&mut tx, account, &keys, clock).await?;
    let checked = async {
        check_fresh(step.request, clock)?;
        check_ready(attempt, clock)?;
        emails::read_code(&mut tx, account, Some(&id), step.code, key, clock).await?;
        check(&mut tx, account, step, &devices, (audience, key), clock).await
    };
    let checked = match checked.await {
        Ok(checked) => checked,
        Err(refusal @ Failure::Refused(_)) => {
            // The tries of the code count.
            unstage_device(&mut tx, new_key).await?;
            tx.commit().await?;
            return Err(refusal);
        }
        Err(failure) => return Err(failure),
    };
    // Only now, because a step that is refused leaves a block as it was. What is
    // written first is what the directory says ended the device.
    write_undue(&mut tx, account, &keys, clock).await?;
    record(&mut tx, account, step, &hash, checked, key, clock).await?;
    hook!(env, ChangeRecorded);
    tx.commit().await?;
    Ok((clock.as_secs(), true))
}

async fn check<'a>(
    tx: &mut Tx,
    account: &AccountId,
    step: &LastStep<'a>,
    devices: &[KeyId],
    (audience, key): (&Audience, &EmailKey),
    clock: UnixTime,
) -> Result<Checked<'a>, Failure> {
    let RootKeyStep::Recovery(recovery) = step.recovery else {
        return Err(Failure::Internal("a way back without a recovery"));
    };
    let recovery = recovery.contents();
    let (fields, new) = (recovery.fields(), recovery.new_root_key());
    let root_key: Vec<u8> =
        sqlx::query_scalar("SELECT root_key FROM identity.accounts WHERE account = $1")
            .bind(&account.as_bytes()[..])
            .fetch_one(&mut **tx)
            .await?;
    if root_key != recovery.old_root_key().as_bytes() {
        return Err(root_key_replaced());
    }
    let number = check_chain(tx, account, fields, new, MAX_ROOT_KEY_CHANGES).await??;
    check_change_time(fields, clock)?;
    // An older consent verifies too, and only the hub knows that it is not the
    // last one.
    let last = emails::consent(tx, account).await?;
    if last.as_deref() != Some(recovery.consent().as_bytes()) {
        return refuse(
            Code::EmailConsentWrong,
            "The consent in the statement is not the last one of the account.",
        );
    }
    if !fields.devices.iter().map(|(key, _)| key).eq(devices) {
        return refuse(
            Code::DevicesChanged,
            "The statement does not end the devices that the account has. Read them again.",
        );
    }
    check_dated(step.device.issued_at, clock, "certificate")?;
    let backup_key = step
        .backup_key
        .map(|statement| statement.verify(new, account, None, clock))
        .transpose()
        .map_err(|err| Failure::protocol(err, Place::Content, "backup key"))?;
    let openers = step
        .openers
        .map(|list| openers::check_first(account, new, audience, list, None, clock))
        .transpose()?;
    let (of, signer) = (
        (account, recovery.old_root_key(), audience),
        &step.device.key_id,
    );
    let brought = Some(step.consent);
    let consent = emails::check_change(tx, of, signer, new, brought, Some(key), clock).await?;
    Ok(Checked {
        number,
        openers,
        backup_key,
        consent,
    })
}

async fn record(
    tx: &mut Tx,
    account: &AccountId,
    step: &LastStep<'_>,
    hash: &ContentHash,
    checked: Checked<'_>,
    key: &EmailKey,
    clock: UnixTime,
) -> Result<(), Failure> {
    let new_key = &step.device.key_id;
    let by = (checked.number, None);
    write_change(tx, account, step.recovery, hash, by, clock, Some(new_key)).await?;
    stamp_device(tx, new_key, clock).await?;
    // What the root key that is lost sealed opens for nobody any more.
    openers::end_all(tx, account).await?;
    for statement in [
        "DELETE FROM identity.backup_keys WHERE account = $1",
        "DELETE FROM identity.earlier_backups WHERE account = $1",
    ] {
        sqlx::query(statement)
            .bind(&account.as_bytes()[..])
            .execute(&mut **tx)
            .await?;
    }
    if let Some(openers) = checked.openers {
        openers.write(tx, new_key, clock).await?;
    }
    if let Some(statement) = checked.backup_key {
        super::write_backup_key(tx, account, &statement).await?;
    }
    emails::write_change(tx, account, checked.consent, Some(key), clock).await?;
    recoveries::end(tx, account).await?;
    let recovered = ws_core::AccountRecovered::new(account, new_key, clock);
    ws_core::publish(tx, &recovered)
        .await
        .map_err(unpublished)?;
    emails::notify_always(tx, account, Notice::WayBackDone, clock).await
}
