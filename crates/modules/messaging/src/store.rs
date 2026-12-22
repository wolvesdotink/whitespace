//! Key package storage.
//!
//! # Lock order
//!
//! 1. Account standings (shared, through `AccountStanding::lock_standing`).
//! 2. Key package rows, through the unique constraint on insert and
//!    `FOR UPDATE SKIP LOCKED` on fetch.
//!
//! The erasure handler deletes by account; two concurrent erasures of
//! different accounts never contend.

use sqlx::{PgPool, Postgres, Transaction};
use ws_core::AccountStanding;
use ws_protocol::{AccountId, KeyId};

use crate::error::{Code, Failure};

/// Regular key package lifetime: 7 days (messaging section 6.5).
pub const REGULAR_LIFETIME_SECS: i64 = 7 * 24 * 3600;

/// Last-resort key package lifetime: 1 year (messaging section 6.5).
pub const LAST_RESORT_LIFETIME_SECS: i64 = 365 * 24 * 3600;

/// Most regular key packages one device may store: 100.
pub const MAX_PACKAGES_PER_DEVICE: i64 = 100;

/// Most key packages in one publish request: 20.
pub const MAX_PACKAGES_PER_REQUEST: usize = 20;

/// Largest key package the hub accepts: 25 KiB (measured at about 21 KB).
pub const MAX_KEY_PACKAGE_SIZE: usize = 25 * 1024;

/// Most devices with key packages per account: 10 (messaging section 13.4).
pub const MAX_DEVICES_PER_ACCOUNT: i64 = 10;

fn id(account: &AccountId) -> &[u8] {
    &account.as_bytes()[..]
}

fn key_id_bytes(key_id: &KeyId) -> &[u8] {
    &key_id.as_bytes()[..]
}

fn deleted() -> Failure {
    Failure::refuse(Code::AccountDeleted, "The hub deleted this account.")
}

fn lookup_failure(error: ws_core::LookupError) -> Failure {
    match error {
        ws_core::LookupError::Database(err) => Failure::Database(err),
        ws_core::LookupError::Internal(what) => Failure::Internal(what),
        ws_core::LookupError::HubKeyUnusable(_) => {
            Failure::Internal("a lookup of another module found a hub key unusable")
        }
        ws_core::LookupError::Busy => Failure::Internal("a lookup of another module was busy"),
    }
}

/// Begins a writing transaction at `READ COMMITTED`.
async fn begin(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// One key package published by a device.
pub struct PublishEntry {
    /// The first 16 bytes of BLAKE3(key_package_bytes).
    pub pkg_id: [u8; 16],
    /// The serialized MLS key package.
    pub key_package: Vec<u8>,
    /// Whether this is the last-resort package.
    pub last_resort: bool,
    /// Seconds since the Unix epoch when this expires.
    pub expires_at: i64,
}

/// Publishes a batch of key packages for one device.
///
/// If a package's id already exists, the insert is a no-op
/// (convergence). If a last-resort package is published, the existing
/// unconsumed last-resort for this device is marked consumed first.
///
/// Returns how many packages were inserted.
pub async fn publish(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    account: &AccountId,
    device_key_id: &KeyId,
    packages: &[PublishEntry],
    now_secs: i64,
) -> Result<u64, Failure> {
    let mut tx = begin(pool).await?;
    let standings = standing
        .lock_standing(&mut tx, std::slice::from_ref(account))
        .await
        .map_err(lookup_failure)?;
    if standings.first().copied() != Some(ws_core::Standing::Active) {
        return Err(deleted());
    }

    // Count how many devices this account uses for messaging.
    let device_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(DISTINCT device_key_id) FROM messaging.key_packages \
         WHERE account = $1 AND device_key_id != $2 AND NOT consumed",
    )
    .bind(id(account))
    .bind(key_id_bytes(device_key_id))
    .fetch_one(&mut *tx)
    .await?;

    // The count is of other devices; if this device has no packages yet
    // it would be a new device.
    let device_has_packages: bool = sqlx::query_scalar(
        "SELECT EXISTS(SELECT 1 FROM messaging.key_packages \
         WHERE device_key_id = $1 AND NOT consumed)",
    )
    .bind(key_id_bytes(device_key_id))
    .fetch_one(&mut *tx)
    .await?;

    if !device_has_packages && device_count >= MAX_DEVICES_PER_ACCOUNT {
        return Err(Failure::refuse(
            Code::TooManyDevices,
            "An account may have at most 10 devices with key packages.",
        ));
    }

    // Count unconsumed regular packages for this device.
    let current_count: i64 = sqlx::query_scalar(
        "SELECT COUNT(*) FROM messaging.key_packages \
         WHERE device_key_id = $1 AND NOT consumed AND NOT last_resort",
    )
    .bind(key_id_bytes(device_key_id))
    .fetch_one(&mut *tx)
    .await?;

    let new_regular = i64::try_from(packages.iter().filter(|p| !p.last_resort).count())
        .unwrap_or(i64::MAX);
    if current_count.saturating_add(new_regular) > MAX_PACKAGES_PER_DEVICE {
        return Err(Failure::refuse(
            Code::DevicePackageLimitReached,
            "A device may store at most 100 regular key packages.",
        ));
    }

    let mut inserted = 0u64;
    for entry in packages {
        if entry.last_resort {
            // Replace existing unconsumed last-resort for this device.
            sqlx::query(
                "UPDATE messaging.key_packages SET consumed = TRUE \
                 WHERE device_key_id = $1 AND last_resort AND NOT consumed",
            )
            .bind(key_id_bytes(device_key_id))
            .execute(&mut *tx)
            .await?;
        }

        let result = sqlx::query(
            "INSERT INTO messaging.key_packages \
             (id, account, device_key_id, key_package, last_resort, published_at, expires_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7) \
             ON CONFLICT (id) DO NOTHING",
        )
        .bind(&entry.pkg_id[..])
        .bind(id(account))
        .bind(key_id_bytes(device_key_id))
        .bind(&entry.key_package)
        .bind(entry.last_resort)
        .bind(now_secs)
        .bind(entry.expires_at)
        .execute(&mut *tx)
        .await?;

        inserted = inserted.saturating_add(result.rows_affected());
    }

    tx.commit().await?;
    Ok(inserted)
}

/// One key package handed out by a fetch.
pub struct FetchedPackage {
    /// The serialized MLS key package.
    pub key_package: Vec<u8>,
    /// The device key id of the device that published it.
    pub device_key_id: [u8; 32],
}

/// Fetches one key package per device of `target`, consuming each in the
/// same transaction. Expired packages are skipped. Returns an empty list
/// for an account with no packages.
///
/// For each device, picks one unconsumed regular package (preferring the
/// oldest). If none remains, hands out the last-resort without consuming
/// it.
pub async fn fetch(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    target: &AccountId,
    now_secs: i64,
) -> Result<Vec<FetchedPackage>, Failure> {
    let mut tx = begin(pool).await?;
    let standings = standing
        .lock_standing(&mut tx, std::slice::from_ref(caller))
        .await
        .map_err(lookup_failure)?;
    if standings.first().copied() != Some(ws_core::Standing::Active) {
        return Err(deleted());
    }

    // Find the distinct devices of the target that have unconsumed packages.
    let devices: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT DISTINCT device_key_id FROM messaging.key_packages \
         WHERE account = $1 AND NOT consumed AND expires_at > $2",
    )
    .bind(id(target))
    .bind(now_secs)
    .fetch_all(&mut *tx)
    .await?;

    let mut result = Vec::with_capacity(devices.len());

    for device_key_id in &devices {
        // Try to get a regular (non-last-resort) package, oldest first.
        // FOR UPDATE SKIP LOCKED so two concurrent fetches never get the
        // same one-time package.
        let row: Option<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
            "SELECT id, key_package FROM messaging.key_packages \
             WHERE device_key_id = $1 AND NOT consumed AND NOT last_resort \
             AND expires_at > $2 \
             ORDER BY published_at ASC \
             LIMIT 1 \
             FOR UPDATE SKIP LOCKED",
        )
        .bind(device_key_id)
        .bind(now_secs)
        .fetch_optional(&mut *tx)
        .await?;

        if let Some((pkg_id, key_package)) = row {
            // Consume it.
            sqlx::query("UPDATE messaging.key_packages SET consumed = TRUE WHERE id = $1")
                .bind(&pkg_id)
                .execute(&mut *tx)
                .await?;
            if let Ok(dk) = <[u8; 32]>::try_from(device_key_id.as_slice()) {
                result.push(FetchedPackage {
                    key_package,
                    device_key_id: dk,
                });
            }
        } else {
            // No regular package left: use the last-resort (not consumed).
            let row: Option<(Vec<u8>,)> = sqlx::query_as(
                "SELECT key_package FROM messaging.key_packages \
                 WHERE device_key_id = $1 AND NOT consumed AND last_resort \
                 AND expires_at > $2 \
                 LIMIT 1",
            )
            .bind(device_key_id)
            .bind(now_secs)
            .fetch_optional(&mut *tx)
            .await?;

            if let Some((key_package,)) = row
                && let Ok(dk) = <[u8; 32]>::try_from(device_key_id.as_slice())
            {
                result.push(FetchedPackage {
                    key_package,
                    device_key_id: dk,
                });
            }
        }
    }

    tx.commit().await?;
    Ok(result)
}

/// One device's count of unused key packages.
pub struct DeviceCount {
    /// The device key id, 32 bytes.
    pub device_key_id: Vec<u8>,
    /// How many unconsumed regular packages remain.
    pub regular: i64,
    /// Whether the device has an unconsumed last-resort package.
    pub last_resort: bool,
}

/// Returns the count of unused key packages for each device of `account`.
pub async fn count(pool: &PgPool, account: &AccountId) -> Result<Vec<DeviceCount>, Failure> {
    let rows: Vec<(Vec<u8>, i64, bool)> = sqlx::query_as(
        "SELECT device_key_id, \
         COUNT(*) FILTER (WHERE NOT last_resort) AS regular, \
         bool_or(last_resort) AS has_last_resort \
         FROM messaging.key_packages \
         WHERE account = $1 AND NOT consumed \
         GROUP BY device_key_id",
    )
    .bind(id(account))
    .fetch_all(pool)
    .await?;

    Ok(rows
        .into_iter()
        .map(|(device_key_id, regular, last_resort)| DeviceCount {
            device_key_id,
            regular,
            last_resort,
        })
        .collect())
}

/// Deletes specific key packages that belong to the caller's device.
/// Returns how many were deleted.
pub async fn delete_by_ids(
    pool: &PgPool,
    device_key_id: &KeyId,
    ids: &[[u8; 16]],
) -> Result<u64, Failure> {
    let mut deleted = 0u64;
    let mut tx = begin(pool).await?;
    for pkg_id in ids {
        let result = sqlx::query(
            "DELETE FROM messaging.key_packages \
             WHERE id = $1 AND device_key_id = $2",
        )
        .bind(&pkg_id[..])
        .bind(key_id_bytes(device_key_id))
        .execute(&mut *tx)
        .await?;
        deleted = deleted.saturating_add(result.rows_affected());
    }
    tx.commit().await?;
    Ok(deleted)
}

/// Deletes all key packages of one device.
pub async fn delete_all_for_device(
    pool: &PgPool,
    device_key_id: &KeyId,
) -> Result<u64, Failure> {
    let result = sqlx::query(
        "DELETE FROM messaging.key_packages WHERE device_key_id = $1",
    )
    .bind(key_id_bytes(device_key_id))
    .execute(pool)
    .await?;
    Ok(result.rows_affected())
}

/// Removes all key packages of an account (account deletion).
pub async fn erase_account(
    conn: &mut sqlx::PgConnection,
    account: &AccountId,
) -> Result<u64, sqlx::Error> {
    let result = sqlx::query("DELETE FROM messaging.key_packages WHERE account = $1")
        .bind(id(account))
        .execute(conn)
        .await?;
    Ok(result.rows_affected())
}

/// Removes expired key packages. The fetch skips them in its query;
/// this removes the rows so they stop taking space.
pub async fn remove_expired(pool: &PgPool, now_secs: i64) -> Result<u64, Failure> {
    let result = sqlx::query(
        "DELETE FROM messaging.key_packages WHERE expires_at <= $1",
    )
    .bind(now_secs)
    .execute(pool)
    .await?;
    Ok(result.rows_affected())
}
