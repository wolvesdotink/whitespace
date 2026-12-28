//! The key packages of each device, and how a transaction of this module
//! begins.
//!
//! Each route is one call into this store, and each call is one
//! transaction at `READ COMMITTED`.
//!
//! # Lock order of the key packages
//!
//! 1. Account standing, shared, through `AccountStanding::lock_standing`:
//!    the caller's, and on a fetch the target's in the same call.
//! 2. The caller's device key, shared, through
//!    `KeyDirectory::lock_device_key`: publish.
//! 3. The account's advisory lock, see [`lock_account`]: publish, delete.
//! 4. Counts of fetches, in the order of their ids: a fetch from another
//!    account. It waits for one of the same account for the same device.
//! 5. Rows. Publish and delete wait for a row only while a fetch holds it.
//!    A fetch skips locked rows, so it never waits here.

use std::time::Duration;

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{AccountStanding, AppState, KeyDirectory, MessagePushes, RateLimited, Standing};
use ws_crypto::ContentHash;
use ws_protocol::{AccountId, KeyId, UnixTime, post::KeyStatus};

use crate::error::{Code, Failure};

/// How long the hub hands out a regular key package: 7 days (messaging
/// section 6.5).
const REGULAR_LIFETIME_SECS: i64 = 7 * 24 * 3600;
/// How long the hub hands out a last-resort key package: 1 year (messaging
/// section 6.5).
const LAST_RESORT_LIFETIME_SECS: i64 = 365 * 24 * 3600;
/// Most regular key packages one device may store.
pub const MAX_PACKAGES_PER_DEVICE: usize = 100;
/// Most key packages in one publish request.
pub const MAX_PACKAGES_PER_REQUEST: usize = 20;
/// Largest key package the hub accepts: 25 KiB, above the 21 KB measured.
pub const MAX_KEY_PACKAGE_SIZE: usize = 25 * 1024;
/// Most key packages of one device that another account gets per day of the hub
/// clock (messaging section 6.4).
const MAX_FETCHES_PER_DAY: i16 = 2;
const DAY_SECS: i64 = 24 * 3600;
/// Most devices with key packages per account (messaging section 13.4).
pub const MAX_DEVICES_PER_ACCOUNT: usize = 10;

/// The first key of every advisory lock of this module, "msgs" in ASCII.
const LOCK_CLASS: i32 = 0x6d73_6773;

/// The condition for a key package the hub may hand out or count: of
/// account `$1`, not consumed, not expired at `$2`, and of a device in
/// `$3`, the answer of [`active_devices`].
macro_rules! usable {
    () => {
        "account = $1 AND NOT consumed AND expires_at > $2 AND device_key_id = ANY($3)"
    };
}

/// A transaction of this module.
pub type Tx = Transaction<'static, Postgres>;

/// The hub's id of a key package: the first 16 bytes of its BLAKE3 hash.
pub type PackageId = [u8; 16];

/// Begins a transaction and locks the standing of `accounts`, the caller
/// first. Refuses a deleted caller. Returns the standings.
pub async fn begin(
    state: &AppState,
    accounts: &[AccountId],
) -> Result<(Tx, Vec<Standing>), Failure> {
    let mut tx = ws_core::begin_write(state.pool()).await?;
    let standings = standing(state)?.lock_standing(&mut tx, accounts).await?;
    if standings.first() == Some(&Standing::Deleted) {
        return Err(Failure::refuse(
            Code::AccountDeleted,
            "The hub deleted this account.",
        ));
    }
    Ok((tx, standings))
}

/// The ids of `accounts`, as an array for a statement.
pub fn ids(accounts: &[AccountId]) -> Vec<Vec<u8>> {
    let ids = accounts.iter().map(|account| account.as_bytes().to_vec());
    ids.collect()
}

/// The app's account standing.
pub fn standing(state: &AppState) -> Result<&dyn AccountStanding, Failure> {
    state
        .account_standing()
        .ok_or(Failure::Internal("the app has no account standing"))
}

/// The app's key directory.
pub fn directory(state: &AppState) -> Result<&dyn KeyDirectory, Failure> {
    state
        .key_directory()
        .ok_or(Failure::Internal("the app has no key directory"))
}

/// Who wakes devices for messages.
pub fn pushes(state: &AppState) -> Result<&dyn MessagePushes, Failure> {
    state
        .message_pushes()
        .ok_or(Failure::Internal("the app wakes nobody for a message"))
}

/// Makes the publishes and deletes of one account go one after the other
/// until the transaction ends. Two accounts whose keys collide only wait
/// for each other.
async fn lock_account(conn: &mut PgConnection, account: &AccountId) -> Result<(), sqlx::Error> {
    let [a, b, c, d, ..] = *account.as_bytes();
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(LOCK_CLASS)
        .bind(i32::from_be_bytes([a, b, c, d]))
        .execute(conn)
        .await?;
    Ok(())
}

/// The devices of `account` with rows here whose key the directory knows
/// and has not revoked.
async fn active_devices(
    conn: &mut PgConnection,
    directory: &dyn KeyDirectory,
    account: &AccountId,
) -> Result<Vec<Vec<u8>>, Failure> {
    let stored: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT DISTINCT device_key_id FROM messaging.key_packages WHERE account = $1",
    )
    .bind(&account.as_bytes()[..])
    .fetch_all(&mut *conn)
    .await?;
    let ids: Vec<KeyId> = stored
        .into_iter()
        .filter_map(|id| <[u8; 32]>::try_from(id).ok().map(KeyId::from_bytes))
        .collect();
    let records = directory.device_keys(conn, &ids).await?;
    Ok(records
        .into_iter()
        .filter(|(_, record)| record.revoked_at.is_none())
        .map(|(id, _)| id.as_bytes().to_vec())
        .collect())
}

/// A key package a device asks the hub to store.
pub struct Entry {
    /// The serialized MLS key package.
    pub bytes: Vec<u8>,
    /// Whether it is the device's last-resort package.
    pub last_resort: bool,
}

/// Checks and stores a batch for the caller's device, all or nothing.
/// Returns the id of each entry and whether the hub holds it as
/// last-resort.
///
/// An id the hub holds keeps its row as it is, used and expired ones too,
/// and counts against no limit. The other rows of the account go once they
/// expired or their device is gone. A used one stays until then, so that a
/// late repeat of its batch does not bring it back.
pub async fn publish(
    state: &AppState,
    account: AccountId,
    device: KeyId,
    entries: &[Entry],
    now: i64,
) -> Result<Vec<(PackageId, bool)>, Failure> {
    let directory = directory(state)?;
    let (mut tx, _) = begin(state, &[account]).await?;
    let record = directory
        .lock_device_key(&mut tx, &device)
        .await?
        .filter(|record| record.revoked_at.is_none())
        .ok_or_else(|| {
            Failure::refuse(
                Code::InvalidKeyPackage,
                "The device key is unknown or revoked.",
            )
        })?;
    let checked = check(entries, &record, now)?;
    lock_account(&mut tx, &account).await?;

    let account = &account.as_bytes()[..];
    let device = &device.as_bytes()[..];
    let ids: Vec<&[u8]> = checked.iter().map(|(id, _)| &id[..]).collect();
    let active = active_devices(&mut tx, directory, &record.account).await?;
    sqlx::query(
        "DELETE FROM messaging.key_packages WHERE account = $1 AND id <> ALL($4) \
         AND (expires_at <= $2 OR device_key_id <> ALL($3))",
    )
    .bind(account)
    .bind(now)
    .bind(&active)
    .bind(&ids)
    .execute(&mut *tx)
    .await?;

    let mut held: Vec<(Vec<u8>, bool)> =
        sqlx::query_as("SELECT id, last_resort FROM messaging.key_packages WHERE id = ANY($1)")
            .bind(&ids)
            .fetch_all(&mut *tx)
            .await?;
    let mut published = Vec::with_capacity(entries.len());
    let mut fresh = Vec::new();
    for (entry, (id, expires_at)) in entries.iter().zip(&checked) {
        let known = held.iter().find(|(held, _)| held == id).map(|(_, l)| *l);
        if known.is_none() {
            held.push((id.to_vec(), entry.last_resort));
            fresh.push((id, entry, expires_at));
        }
        published.push((*id, known.unwrap_or(entry.last_resort)));
    }

    let (devices, regular): (i64, i64) = sqlx::query_as(concat!(
        "SELECT count(DISTINCT device_key_id) FILTER (WHERE device_key_id <> $4), \
         count(*) FILTER (WHERE device_key_id = $4 AND NOT last_resort) \
         FROM messaging.key_packages WHERE ",
        usable!()
    ))
    .bind(account)
    .bind(now)
    .bind(&active)
    .bind(device)
    .fetch_one(&mut *tx)
    .await?;
    let stored = |count: i64| usize::try_from(count).unwrap_or(usize::MAX);
    if !fresh.is_empty() && stored(devices) >= MAX_DEVICES_PER_ACCOUNT {
        return Err(Failure::refuse(
            Code::TooManyDevices,
            format!("At most {MAX_DEVICES_PER_ACCOUNT} devices of an account hold key packages."),
        ));
    }
    let added = fresh.iter().filter(|(_, e, _)| !e.last_resort).count();
    if stored(regular).saturating_add(added) > MAX_PACKAGES_PER_DEVICE {
        return Err(Failure::refuse(
            Code::DevicePackageLimitReached,
            format!("A device stores at most {MAX_PACKAGES_PER_DEVICE} regular key packages."),
        ));
    }

    for (id, entry, expires_at) in fresh {
        if entry.last_resort {
            sqlx::query(
                "UPDATE messaging.key_packages SET consumed = TRUE, key_package = '' \
                 WHERE device_key_id = $1 AND last_resort AND NOT consumed",
            )
            .bind(device)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query(
            "INSERT INTO messaging.key_packages \
             (id, account, device_key_id, key_package, last_resort, published_at, expires_at) \
             VALUES ($1, $2, $3, $4, $5, $6, $7)",
        )
        .bind(&id[..])
        .bind(account)
        .bind(device)
        .bind(&entry.bytes)
        .bind(entry.last_resort)
        .bind(now)
        .bind(expires_at)
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(published)
}

/// Verifies each entry as a key package of the device in `record`. Returns
/// its id and until when the hub hands it out: the hub's window, or the
/// leaf's own lifetime if that ends first.
fn check(
    entries: &[Entry],
    record: &ws_core::DeviceKeyRecord,
    now: i64,
) -> Result<Vec<(PackageId, i64)>, Failure> {
    let provider = ws_mls::provider()
        .map_err(|_| Failure::Internal("the OpenMLS provider could not start"))?;
    let key = ws_crypto::VerifyingKey::from_bytes(&record.key)
        .map_err(|_| Failure::Internal("the directory holds an unusable device key"))?;
    let device = ws_mls::DeviceKeyAnswer {
        key: &key,
        account: record.account,
        status: KeyStatus::Active,
    };
    let time = UnixTime::from_secs(u64::try_from(now).unwrap_or(0));
    let mut checked = Vec::with_capacity(entries.len());
    for (index, entry) in entries.iter().enumerate() {
        let not_after = ws_mls::verify_key_package(&provider, &entry.bytes, &device, time)
            .map_err(|error| Failure::Entry(index, error.to_string()))?;
        let mut id = PackageId::default();
        let hash = ContentHash::of(&entry.bytes);
        id.iter_mut()
            .zip(hash.as_bytes())
            .for_each(|(to, from)| *to = *from);
        let window = if entry.last_resort {
            LAST_RESORT_LIFETIME_SECS
        } else {
            REGULAR_LIFETIME_SECS
        };
        let not_after = i64::try_from(not_after.as_secs()).unwrap_or(i64::MAX);
        checked.push((id, now.saturating_add(window).min(not_after)));
    }
    Ok(checked)
}

/// Hands out one key package per active device of `target`, as the device
/// key id and the package: a regular one, which is consumed, or else the
/// last-resort one, which stays.
///
/// A block, a target that is not active or whose account a decision closed
/// and a target without packages take the same statements to the same empty
/// answer.
///
/// Another account gets no package of a device above [`MAX_FETCHES_PER_DAY`],
/// and a refusal if that is every device with a package.
pub async fn fetch(
    state: &AppState,
    caller: AccountId,
    target: AccountId,
    now: i64,
) -> Result<Vec<(Vec<u8>, Vec<u8>)>, Failure> {
    let blocks = state
        .block_check()
        .ok_or(Failure::Internal("the app has no block check"))?;
    let (mut tx, standings) = begin(state, &[caller, target]).await?;
    let blocked = blocks.blocked_between(&mut tx, &caller, &target).await?;
    let mut devices = active_devices(&mut tx, directory(state)?, &target).await?;
    let hidden = standing(state)?.hidden(&mut tx, &[target]).await?;
    if blocked || !hidden.is_empty() || standings.last() != Some(&Standing::Active) {
        devices.clear();
    }
    if caller != target {
        within_limit(&mut tx, state, &caller, &target, &mut devices, now).await?;
    }
    let mut packages: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(concat!(
        "WITH next AS MATERIALIZED (
             SELECT p.* FROM unnest($3::bytea[]) AS d (device) CROSS JOIN LATERAL (
                 SELECT id, key_package FROM messaging.key_packages
                 WHERE device_key_id = d.device AND NOT last_resort AND ",
        usable!(),
        "    ORDER BY published_at, id LIMIT 1 FOR UPDATE SKIP LOCKED
             ) p
         )
         UPDATE messaging.key_packages k SET consumed = TRUE, key_package = ''
         FROM next WHERE k.id = next.id
         RETURNING k.device_key_id, next.key_package"
    ))
    .bind(&target.as_bytes()[..])
    .bind(now)
    .bind(&devices)
    .fetch_all(&mut *tx)
    .await?;
    devices.retain(|device| !packages.iter().any(|(served, _)| served == device));
    let last_resort: Vec<(Vec<u8>, Vec<u8>)> = sqlx::query_as(concat!(
        "SELECT device_key_id, key_package FROM messaging.key_packages WHERE last_resort AND ",
        usable!()
    ))
    .bind(&target.as_bytes()[..])
    .bind(now)
    .bind(&devices)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    packages.extend(last_resort);
    Ok(packages)
}

/// Counts one package for `caller` of each device in `devices` that has a
/// usable one, and leaves the devices that are still within the limit.
async fn within_limit(
    conn: &mut PgConnection,
    state: &AppState,
    caller: &AccountId,
    target: &AccountId,
    devices: &mut Vec<Vec<u8>>,
    now: i64,
) -> Result<(), Failure> {
    let stocked: Vec<Vec<u8>> = sqlx::query_scalar(concat!(
        "SELECT DISTINCT device_key_id FROM messaging.key_packages WHERE ",
        usable!()
    ))
    .bind(&target.as_bytes()[..])
    .bind(now)
    .bind(&*devices)
    .fetch_all(&mut *conn)
    .await?;
    // Not stored: a clock that steps back finds the count of its own day.
    let (day, left) = today(state, conn).await?;
    let ids: Vec<Vec<u8>> = stocked
        .iter()
        .map(|device| fetch_id(caller, device, day))
        .collect();
    let counted: Vec<Vec<u8>> = sqlx::query_scalar(
        "INSERT INTO messaging.fetches AS f (id, day, taken) \
         SELECT id, $2, 1 FROM unnest($1::bytea[]) AS i (id) ORDER BY id \
         ON CONFLICT (id) DO UPDATE SET taken = f.taken + 1 WHERE f.taken < $3 \
         RETURNING f.id",
    )
    .bind(&ids)
    .bind(day)
    .bind(MAX_FETCHES_PER_DAY)
    .fetch_all(conn)
    .await?;
    if counted.is_empty() && !stocked.is_empty() {
        return Err(Failure::Limited(RateLimited::new(left)));
    }
    devices.retain(|device| counted.contains(&fetch_id(caller, device, day)));
    Ok(())
}

/// The day of the hub clock, and how long it still lasts. The reading is not
/// stored.
pub async fn today(state: &AppState, conn: &mut PgConnection) -> Result<(i64, Duration), Failure> {
    let clock = directory(state)?.peek_hub_clock(conn).await?;
    let clock = i64::try_from(clock.as_secs()).unwrap_or(i64::MAX);
    let left = DAY_SECS.saturating_sub(clock.rem_euclid(DAY_SECS));
    let left = Duration::from_secs(u64::try_from(left).unwrap_or(0));
    Ok((clock.div_euclid(DAY_SECS), left))
}

/// The name of a count. A hash keeps the ids out of plain sight, no more:
/// whoever reads the database can try every account with every device.
fn fetch_id(caller: &AccountId, device: &[u8], day: i64) -> Vec<u8> {
    let parts: [&[u8]; 4] = [
        b"ws-messaging fetch",
        caller.as_bytes(),
        device,
        &day.to_be_bytes(),
    ];
    ContentHash::of(&parts.concat()).as_bytes().to_vec()
}

/// Removes the counts of the days before `now`, a reading of the hub clock.
/// Those that a fetch holds wait for the next round, so neither waits for the
/// other.
pub async fn forget_fetches(pool: &PgPool, now: i64) -> Result<(), sqlx::Error> {
    sqlx::query(
        "DELETE FROM messaging.fetches WHERE id IN \
         (SELECT id FROM messaging.fetches WHERE day < $1 FOR UPDATE SKIP LOCKED)",
    )
    .bind(now.div_euclid(DAY_SECS))
    .execute(pool)
    .await?;
    Ok(())
}

/// The usable key packages of each active device of `account`: the device
/// key id, how many regular ones, and whether a last-resort one is there.
pub async fn count(
    state: &AppState,
    account: AccountId,
    now: i64,
) -> Result<Vec<(Vec<u8>, i64, bool)>, Failure> {
    let (mut tx, _) = begin(state, &[account]).await?;
    let devices = active_devices(&mut tx, directory(state)?, &account).await?;
    let counts = sqlx::query_as(concat!(
        "SELECT device_key_id, count(*) FILTER (WHERE NOT last_resort), bool_or(last_resort) \
         FROM messaging.key_packages WHERE ",
        usable!(),
        " GROUP BY device_key_id ORDER BY device_key_id"
    ))
    .bind(&account.as_bytes()[..])
    .bind(now)
    .bind(&devices)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(counts)
}

/// Deletes the key packages of the caller's device: those in `ids`, or all
/// of them for `None`.
pub async fn delete(
    state: &AppState,
    account: AccountId,
    device: KeyId,
    ids: Option<&[PackageId]>,
) -> Result<(), Failure> {
    let (mut tx, _) = begin(state, &[account]).await?;
    lock_account(&mut tx, &account).await?;
    let ids: Option<Vec<&[u8]>> = ids.map(|ids| ids.iter().map(|id| &id[..]).collect());
    sqlx::query(
        "DELETE FROM messaging.key_packages \
         WHERE device_key_id = $1 AND ($2::bytea[] IS NULL OR id = ANY($2))",
    )
    .bind(&device.as_bytes()[..])
    .bind(ids)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Removes every key package of a deleted account.
pub async fn erase_account(pool: &PgPool, account: &AccountId) -> Result<(), sqlx::Error> {
    sqlx::query("DELETE FROM messaging.key_packages WHERE account = $1")
        .bind(&account.as_bytes()[..])
        .execute(pool)
        .await?;
    Ok(())
}
