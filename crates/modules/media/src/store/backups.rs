//! The backups of messages (section 11 of `docs/protocol/messaging.md`): the
//! sealed index of each device, and which parts it names.
//!
//! A part is a row of `media.attachments` without a conversation. Its lease
//! is renewed while an index names it.

use std::collections::HashSet;

use ws_protocol::backup::SealedBackupIndex;

use super::*;
use crate::acting::refuse_new_device;

/// The most indexes of an account.
const MAX_BACKUPS: i64 = 20;

/// What a device backed up.
pub(crate) struct NewBackup {
    pub(crate) index: SealedBackupIndex,
    /// The parts that the index names.
    pub(crate) parts: Vec<ContentId>,
}

/// Records the backup of `key`, in the place of its last one. A part that no
/// index names any more goes with its last lease.
pub(crate) async fn record(
    state: &AppState,
    (account, key): (AccountId, KeyId),
    backup: NewBackup,
) -> Result<UnixTime, Failure> {
    let directory = crate::routes::directory(state)?;
    let id = &account.as_bytes()[..];
    let parts = derivation::db_ids(&backup.parts);

    let mut tx = begin(state.pool()).await?;
    lock_issuance(&mut tx, &account).await?;
    lock_standing(&mut tx, crate::routes::standing(state)?, &account).await?;
    // The device ended since it signed the request, or it ends after this
    // backup, which `end_before` then finds.
    let device = directory.lock_device_key(&mut tx, &key).await?;
    if device.is_none_or(|device| device.revoked_at.is_some()) {
        return Err(Failure::refuse(
            Code::WrongSigner,
            "The device was signed out while the request ran.",
        ));
    }
    let now = directory.hub_clock(&mut tx).await?;
    // Shared until the commit, so a renewal that would end a part waits, and
    // then finds it named.
    let kept: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT content_id FROM media.attachments
         WHERE account = $1 AND content_id = ANY($2) AND group_id IS NULL AND ended_at IS NULL
         ORDER BY content_id FOR SHARE",
    )
    .bind(id)
    .bind(&parts)
    .fetch_all(&mut *tx)
    .await?;
    let kept: HashSet<_> = kept.into_iter().collect();
    let named = backup.parts.iter().zip(&parts);
    let missing: Vec<_> = named
        .filter(|(_, part)| !kept.contains(*part))
        .map(|(id, _)| *id)
        .collect();
    if !missing.is_empty() {
        return Err(Failure::about(
            Code::ObjectsMissing,
            "The hub does not keep these parts. Seal and upload them again.",
            missing,
        ));
    }
    let others: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM media.backups
         WHERE account = $1 AND device_key_id <> $2",
    )
    .bind(id)
    .bind(&key.as_bytes()[..])
    .fetch_one(&mut *tx)
    .await?;
    if others >= MAX_BACKUPS {
        return Err(Failure::refuse(
            Code::OverLimit,
            "The account keeps the backups of as many devices as it may.",
        ));
    }
    let before = forget_parts(&mut tx, &account, &key).await?;
    sqlx::query(
        "INSERT INTO media.backups (account, device_key_id, sealed, written_at)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (account, device_key_id) DO UPDATE SET sealed = excluded.sealed,
             written_at = excluded.written_at",
    )
    .bind(id)
    .bind(&key.as_bytes()[..])
    .bind(backup.index.as_bytes())
    .bind(db_time(now)?)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO media.backup_parts (account, device_key_id, content_id)
         SELECT DISTINCT $1::bytea, $2::bytea, part FROM unnest($3::bytea[]) part",
    )
    .bind(id)
    .bind(&key.as_bytes()[..])
    .bind(&parts)
    .execute(&mut *tx)
    .await?;
    end_unnamed(&mut tx, &account, &before, now).await?;
    tx.commit().await?;
    Ok(now)
}

/// Takes `index` in the place of the one that the hub got from `device` at
/// `written_at`, for the device `key` of the same account. It is the same
/// backup, sealed to another key, so its parts and its time stay. A new device
/// does so with its own alone, as with the deletion.
pub(crate) async fn reseal(
    state: &AppState,
    (account, key): (AccountId, KeyId),
    device: &KeyId,
    index: &SealedBackupIndex,
    written_at: UnixTime,
) -> Result<(), Failure> {
    let mut tx = begin(state.pool()).await?;
    lock_issuance(&mut tx, &account).await?;
    lock_standing(&mut tx, crate::routes::standing(state)?, &account).await?;
    if *device != key {
        refuse_new_device(state, &mut tx, key).await?;
    }
    let taken = sqlx::query(
        "UPDATE media.backups SET sealed = $4
         WHERE account = $1 AND device_key_id = $2 AND written_at = $3",
    )
    .bind(&account.as_bytes()[..])
    .bind(&device.as_bytes()[..])
    .bind(db_time(written_at)?)
    .bind(index.as_bytes())
    .execute(&mut *tx)
    .await?;
    if taken.rows_affected() == 0 {
        return Err(Failure::refuse(
            Code::BackupNotFound,
            "The account keeps no backup of this device from this time.",
        ));
    }
    tx.commit().await?;
    Ok(())
}

/// Ends the renewals of those of `parts` that no index of `account` names.
async fn end_unnamed(
    conn: &mut PgConnection,
    account: &AccountId,
    parts: &[Vec<u8>],
    now: UnixTime,
) -> Result<(), Failure> {
    sqlx::query(
        "UPDATE media.attachments a SET ended_at = $3
         WHERE account = $1 AND content_id = ANY($2) AND group_id IS NULL AND ended_at IS NULL
           AND NOT EXISTS (SELECT 1 FROM media.backup_parts p
                           WHERE p.account = a.account AND p.content_id = a.content_id)",
    )
    .bind(&account.as_bytes()[..])
    .bind(parts)
    .bind(db_time(now)?)
    .execute(conn)
    .await?;
    Ok(())
}

/// Deletes the names that the index of `device` gives to parts, and returns
/// their content ids for [`end_unnamed`].
async fn forget_parts(
    conn: &mut PgConnection,
    account: &AccountId,
    device: &KeyId,
) -> Result<Vec<Vec<u8>>, Failure> {
    let parts = sqlx::query_scalar(
        "DELETE FROM media.backup_parts WHERE account = $1 AND device_key_id = $2
         RETURNING content_id",
    )
    .bind(&account.as_bytes()[..])
    .bind(&device.as_bytes()[..]);
    Ok(parts.fetch_all(conn).await?)
}

/// Deletes the backup of `device`, for the device `key` of the same account.
/// Again, it changes nothing. A new device deletes its own alone.
pub(crate) async fn delete(
    state: &AppState,
    (account, key): (AccountId, KeyId),
    device: &KeyId,
) -> Result<(), Failure> {
    let directory = crate::routes::directory(state)?;
    let mut tx = begin(state.pool()).await?;
    lock_issuance(&mut tx, &account).await?;
    lock_standing(&mut tx, crate::routes::standing(state)?, &account).await?;
    if *device != key {
        refuse_new_device(state, &mut tx, key).await?;
    }
    let now = directory.hub_clock(&mut tx).await?;
    let parts = forget_parts(&mut tx, &account, device).await?;
    sqlx::query("DELETE FROM media.backups WHERE account = $1 AND device_key_id = $2")
        .bind(&account.as_bytes()[..])
        .bind(&device.as_bytes()[..])
        .execute(&mut *tx)
        .await?;
    end_unnamed(&mut tx, &account, &parts, now).await?;
    tx.commit().await?;
    Ok(())
}

/// Deletes the backups that the devices of `account` other than `device` brought
/// until `at`, when all of them ended. Again, it changes nothing.
///
/// One that a second new device brings in that same second goes too, and its
/// next one stays.
pub(crate) async fn end_before(
    pool: &PgPool,
    account: &AccountId,
    device: &KeyId,
    at: UnixTime,
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    lock_issuance(&mut tx, account).await?;
    let ended: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT device_key_id FROM media.backups
         WHERE account = $1 AND device_key_id <> $2 AND written_at <= $3",
    )
    .bind(&account.as_bytes()[..])
    .bind(&device.as_bytes()[..])
    .bind(db_time(at)?)
    .fetch_all(&mut *tx)
    .await?;
    let parts: Vec<Vec<u8>> = sqlx::query_scalar(
        "DELETE FROM media.backup_parts WHERE account = $1 AND device_key_id = ANY($2)
         RETURNING content_id",
    )
    .bind(&account.as_bytes()[..])
    .bind(&ended)
    .fetch_all(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM media.backups WHERE account = $1 AND device_key_id = ANY($2)")
        .bind(&account.as_bytes()[..])
        .bind(&ended)
        .execute(&mut *tx)
        .await?;
    end_unnamed(&mut tx, account, &parts, at).await?;
    tx.commit().await?;
    Ok(())
}

/// Whether an index of `account` names `part`.
pub(crate) async fn names(
    conn: &mut PgConnection,
    account: &AccountId,
    part: &ContentId,
) -> Result<bool, Failure> {
    let part = part.to_bytes();
    let named = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM media.backup_parts WHERE account = $1 AND content_id = $2)",
    )
    .bind(&account.as_bytes()[..])
    .bind(&part[..]);
    Ok(named.fetch_one(conn).await?)
}

/// [`names`], after it waited for a backup under way. A later one that names
/// `part` waits until the end of the transaction on `conn`.
pub(crate) async fn names_from_now(
    conn: &mut PgConnection,
    account: &AccountId,
    part: &ContentId,
) -> Result<bool, Failure> {
    sqlx::query(
        "SELECT 1 FROM media.attachments WHERE account = $1 AND content_id = $2 FOR UPDATE",
    )
    .bind(&account.as_bytes()[..])
    .bind(&part.to_bytes()[..])
    .execute(&mut *conn)
    .await?;
    // A statement of its own sees what that backup committed.
    names(conn, account, part).await
}

/// A backup without its index: the device, when it brought it, the size of
/// the sealed index and the hash of the key it is sealed to.
pub(crate) type BackupRow = (Vec<u8>, i64, i32, Vec<u8>);

/// The backups of `account`, the last one first.
pub(crate) async fn list(
    pool: &PgPool,
    account: &AccountId,
) -> Result<Vec<BackupRow>, sqlx::Error> {
    // Bytes 5 to 36 of a sealed index: section 11.3.
    sqlx::query_as(
        "SELECT device_key_id, written_at, octet_length(sealed), substring(sealed FROM 6 FOR 32)
         FROM media.backups WHERE account = $1 ORDER BY written_at DESC, device_key_id",
    )
    .bind(&account.as_bytes()[..])
    .fetch_all(pool)
    .await
}

/// When `device` of `account` brought its backup, and the sealed index.
pub(crate) async fn read(
    pool: &PgPool,
    account: &AccountId,
    device: &KeyId,
) -> Result<Option<(i64, Vec<u8>)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT written_at, sealed FROM media.backups WHERE account = $1 AND device_key_id = $2",
    )
    .bind(&account.as_bytes()[..])
    .bind(&device.as_bytes()[..])
    .fetch_optional(pool)
    .await
}

/// The backups of `account` for its export: device, time and sealed index of
/// the first one after the device `after`. One at a time, since each index can
/// have half a megabyte.
pub(crate) async fn export_next(
    conn: &mut PgConnection,
    account: &AccountId,
    after: &[u8],
) -> Result<Option<(Vec<u8>, i64, Vec<u8>)>, sqlx::Error> {
    sqlx::query_as(
        "SELECT device_key_id, written_at, sealed FROM media.backups
         WHERE account = $1 AND device_key_id > $2 ORDER BY device_key_id LIMIT 1",
    )
    .bind(&account.as_bytes()[..])
    .bind(after)
    .fetch_optional(conn)
    .await
}
