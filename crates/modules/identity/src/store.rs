//! The hub's records: accounts, device keys, revocations, replay records
//! and the hub clock. Every query of the module lives here.
//!
//! # Locking
//!
//! Section 11 of `docs/protocol/identity.md` asks for one atomic step per
//! request, ordered against the recording of a revocation and the deletion
//! of replay records of the same key. Here the lock on a key is a row lock
//! on its `device_keys` row, taken with `SELECT ... FOR NO KEY UPDATE` as
//! the first statement of the transaction. The hub clock is read only after
//! that lock is held. [`accept_request`] and [`record_revocation`] follow
//! this order, and replay records are deleted only inside them.

use sqlx::{PgConnection, PgPool};
use ws_protocol::{AccountId, KeyId, UnixTime, identity::VerifiedRequest};

use crate::clock::Clock;
use crate::error::{Code, Failure, Place};

/// How long a reserved account id waits for its first device certificate.
pub const RESERVATION_LIFETIME_SECS: u64 = 600;

/// How many expired reservations one new reservation deletes at most.
const RESERVATION_CLEANUP_BATCH: i64 = 100;

/// Which statement revoked a key.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum RevocationKind {
    /// A device revocation, signed by the root key.
    DeviceRevocation,
    /// A sign-out, signed by the device key itself.
    SignOut,
}

impl RevocationKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::DeviceRevocation => "device_revocation",
            Self::SignOut => "sign_out",
        }
    }

    fn parse(text: &str) -> Result<Self, Failure> {
        match text {
            "device_revocation" => Ok(Self::DeviceRevocation),
            "sign_out" => Ok(Self::SignOut),
            _ => Err(Failure::Internal("unknown revocation kind in the database")),
        }
    }
}

/// A recorded revocation or sign-out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Revocation {
    pub(crate) kind: RevocationKind,
    pub(crate) envelope: Vec<u8>,
    pub(crate) recorded_at: u64,
}

/// A recorded device key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Device {
    pub(crate) key_id: KeyId,
    pub(crate) certificate: Vec<u8>,
    pub(crate) recorded_at: u64,
    pub(crate) revocation: Option<Revocation>,
}

/// Everything the hub records about the keys of one account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct AccountKeys {
    pub(crate) root_key: Vec<u8>,
    pub(crate) root_key_recorded_at: u64,
    pub(crate) devices: Vec<Device>,
}

/// A device key and its certificate, verified and ready to record.
pub(crate) struct NewDevice<'a> {
    pub(crate) key_id: KeyId,
    pub(crate) device_key: &'a [u8],
    pub(crate) certificate: &'a [u8],
}

fn to_db(secs: u64) -> Result<i64, Failure> {
    i64::try_from(secs).map_err(|_| Failure::Internal("time beyond the range of the database"))
}

fn from_db(secs: i64) -> Result<u64, Failure> {
    u64::try_from(secs).map_err(|_| Failure::Internal("negative time in the database"))
}

fn key_id(bytes: &[u8]) -> Result<KeyId, Failure> {
    <[u8; 32]>::try_from(bytes)
        .map(KeyId::from_bytes)
        .map_err(|_| Failure::Internal("key id of the wrong length in the database"))
}

/// Reads the hub clock: the larger of the system time from `system` and
/// the largest value stored so far. The system time is read here, so a
/// caller that holds a lock reads it after taking the lock. The reading is stored in the same transaction, so it is durable
/// as soon as anything that acted on it is.
///
/// The update only writes when the system time is ahead, so most readings
/// within one second do not contend for the row. A transaction that does
/// write holds the row until it commits. Another transaction whose update
/// would also match waits for it and then sees the new value, and the
/// second statement reads the latest committed value. So a reading is
/// never below a value that was committed before it was taken.
pub(crate) async fn hub_clock(
    conn: &mut PgConnection,
    system: &dyn Clock,
) -> Result<UnixTime, Failure> {
    let system = to_db(system.now().as_secs())?;
    sqlx::query("UPDATE identity.clock SET value = $1 WHERE value < $1")
        .bind(system)
        .execute(&mut *conn)
        .await?;
    let value: i64 = sqlx::query_scalar("SELECT value FROM identity.clock")
        .fetch_one(&mut *conn)
        .await?;
    Ok(UnixTime::from_secs(from_db(value)?))
}

/// Hands out a fresh account id for `root_key` and keeps it open until the
/// returned expiry. Also deletes a batch of expired reservations. The ids
/// stay issued, so they are never handed out again.
pub(crate) async fn reserve(
    pool: &PgPool,
    root_key: &[u8],
    system: &dyn Clock,
) -> Result<(AccountId, UnixTime), Failure> {
    let mut tx = pool.begin().await?;
    let clock = hub_clock(&mut tx, system).await?;
    sqlx::query(
        "DELETE FROM identity.reservations WHERE account IN (
            SELECT account FROM identity.reservations WHERE expires_at < $1 LIMIT $2
        )",
    )
    .bind(to_db(clock.as_secs())?)
    .bind(RESERVATION_CLEANUP_BATCH)
    .execute(&mut *tx)
    .await?;

    let expires_at = clock.saturating_add(RESERVATION_LIFETIME_SECS);
    // 128 random bits do not collide in practice. The loop makes the
    // uniqueness of section 5.1 a property of the records, not of luck.
    for _ in 0..4 {
        let bytes: [u8; 16] =
            ws_crypto::random_bytes().map_err(|_| Failure::Internal("the random source failed"))?;
        let inserted = sqlx::query(
            "INSERT INTO identity.account_ids (account, issued_at) VALUES ($1, $2)
             ON CONFLICT DO NOTHING",
        )
        .bind(&bytes[..])
        .bind(to_db(clock.as_secs())?)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        if inserted == 1 {
            sqlx::query(
                "INSERT INTO identity.reservations (account, root_key, expires_at)
                 VALUES ($1, $2, $3)",
            )
            .bind(&bytes[..])
            .bind(root_key)
            .bind(to_db(expires_at.as_secs())?)
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            return Ok((AccountId::from_bytes(bytes), expires_at));
        }
    }
    Err(Failure::Internal("no fresh account id after four draws"))
}

/// The root key an open or expired reservation holds for `account`.
pub(crate) async fn reservation_root_key(
    pool: &PgPool,
    account: &AccountId,
) -> Result<Option<Vec<u8>>, Failure> {
    Ok(
        sqlx::query_scalar("SELECT root_key FROM identity.reservations WHERE account = $1")
            .bind(&account.as_bytes()[..])
            .fetch_optional(pool)
            .await?,
    )
}

/// The current root key of `account`, if the account exists.
pub(crate) async fn root_key(
    pool: &PgPool,
    account: &AccountId,
) -> Result<Option<Vec<u8>>, Failure> {
    Ok(
        sqlx::query_scalar("SELECT root_key FROM identity.accounts WHERE account = $1")
            .bind(&account.as_bytes()[..])
            .fetch_optional(pool)
            .await?,
    )
}

/// What happened to a device key that could not be inserted.
enum Conflict {
    /// The key is certified for this account already, and not revoked.
    SameAccount,
    /// The key is certified for another account.
    OtherAccount,
    /// The key has a recorded revocation or sign-out.
    Revoked,
}

/// Inserts a device key, or says why it exists already.
///
/// `ON CONFLICT DO NOTHING` waits for a concurrent insert of the same key
/// id to finish, so of two racing inserts exactly one wins and the other
/// sees the winner's row.
async fn insert_device(
    conn: &mut PgConnection,
    account: &AccountId,
    device: &NewDevice<'_>,
    clock: UnixTime,
) -> Result<Result<(), Conflict>, Failure> {
    let inserted = sqlx::query(
        "INSERT INTO identity.device_keys (key_id, account, device_key, certificate, recorded_at)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (key_id) DO NOTHING",
    )
    .bind(&device.key_id.as_bytes()[..])
    .bind(&account.as_bytes()[..])
    .bind(device.device_key)
    .bind(device.certificate)
    .bind(to_db(clock.as_secs())?)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if inserted == 1 {
        return Ok(Ok(()));
    }
    let (owner, revoked): (Vec<u8>, bool) = sqlx::query_as(
        "SELECT d.account, r.key_id IS NOT NULL
         FROM identity.device_keys d LEFT JOIN identity.revocations r ON r.key_id = d.key_id
         WHERE d.key_id = $1",
    )
    .bind(&device.key_id.as_bytes()[..])
    .fetch_one(&mut *conn)
    .await?;
    Ok(Err(if revoked {
        Conflict::Revoked
    } else if owner == account.as_bytes() {
        Conflict::SameAccount
    } else {
        Conflict::OtherAccount
    }))
}

fn conflict_refusal(conflict: &Conflict) -> Failure {
    match conflict {
        Conflict::Revoked => Failure::refuse(
            Code::Revoked,
            Place::Content,
            "The device key was revoked. A revoked key never acts again.",
        ),
        Conflict::OtherAccount | Conflict::SameAccount => Failure::refuse(
            Code::KeyInUse,
            Place::Content,
            "The device key is certified for another account.",
        ),
    }
}

/// The result of [`create_account`].
pub(crate) enum Creation {
    /// The account and its first device key were recorded.
    Created,
    /// There is no open reservation of this id for this root key.
    NoReservation,
}

/// Creates `account` with `root_key` and its first device key, and closes
/// the reservation, in one transaction. Nothing is recorded if the device
/// key is taken or revoked.
pub(crate) async fn create_account(
    pool: &PgPool,
    account: &AccountId,
    root_key: &[u8],
    device: &NewDevice<'_>,
    system: &dyn Clock,
) -> Result<Creation, Failure> {
    let mut tx = pool.begin().await?;
    let clock = hub_clock(&mut tx, system).await?;
    let closed = sqlx::query(
        "DELETE FROM identity.reservations
         WHERE account = $1 AND root_key = $2 AND expires_at >= $3",
    )
    .bind(&account.as_bytes()[..])
    .bind(root_key)
    .bind(to_db(clock.as_secs())?)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if closed == 0 {
        return Ok(Creation::NoReservation);
    }
    sqlx::query(
        "INSERT INTO identity.accounts (account, root_key, recorded_at) VALUES ($1, $2, $3)",
    )
    .bind(&account.as_bytes()[..])
    .bind(root_key)
    .bind(to_db(clock.as_secs())?)
    .execute(&mut *tx)
    .await?;
    if let Err(conflict) = insert_device(&mut tx, account, device, clock).await? {
        // Dropping the transaction rolls it back: no account, and the
        // reservation stays open for another device key.
        return Err(conflict_refusal(&conflict));
    }
    tx.commit().await?;
    Ok(Creation::Created)
}

/// Records a device key for an existing account. Returns the recorded
/// device and whether this call recorded it. A key that already acts for
/// this account keeps the certificate recorded first.
pub(crate) async fn add_device(
    pool: &PgPool,
    account: &AccountId,
    device: &NewDevice<'_>,
    system: &dyn Clock,
) -> Result<(Device, bool), Failure> {
    let mut tx = pool.begin().await?;
    let clock = hub_clock(&mut tx, system).await?;
    let created = match insert_device(&mut tx, account, device, clock).await? {
        Ok(()) => true,
        Err(Conflict::SameAccount) => false,
        Err(conflict) => return Err(conflict_refusal(&conflict)),
    };
    let recorded = load_device(&mut tx, &device.key_id).await?;
    tx.commit().await?;
    Ok((recorded, created))
}

/// The device key `key_id` of `account` and whether it is revoked, as
/// encoded verifying key bytes.
pub(crate) async fn device_key(
    pool: &PgPool,
    account: &AccountId,
    key_id: &KeyId,
) -> Result<Option<(Vec<u8>, bool)>, Failure> {
    Ok(sqlx::query_as(
        "SELECT d.device_key, r.key_id IS NOT NULL
         FROM identity.device_keys d LEFT JOIN identity.revocations r ON r.key_id = d.key_id
         WHERE d.key_id = $1 AND d.account = $2",
    )
    .bind(&key_id.as_bytes()[..])
    .bind(&account.as_bytes()[..])
    .fetch_optional(pool)
    .await?)
}

/// Records the revocation or sign-out of `key_id`, which must be a device
/// key of `account`. Returns the device and whether this call recorded the
/// revocation. If the key is revoked already, the first record stands and
/// R does not change.
///
/// Takes the key's lock first, then reads the hub clock for R. A request of
/// the key is therefore accepted before R is recorded, or sees the
/// revocation and is refused.
pub(crate) async fn record_revocation(
    pool: &PgPool,
    account: &AccountId,
    key_id: &KeyId,
    kind: RevocationKind,
    envelope: &[u8],
    system: &dyn Clock,
) -> Result<(Device, bool), Failure> {
    let mut tx = pool.begin().await?;
    let owner: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT account FROM identity.device_keys WHERE key_id = $1 FOR NO KEY UPDATE",
    )
    .bind(&key_id.as_bytes()[..])
    .fetch_optional(&mut *tx)
    .await?;
    if owner.as_deref() != Some(&account.as_bytes()[..]) {
        // Section 9.1: record nothing, not even a time.
        return Err(Failure::refuse(
            Code::WrongAccount,
            Place::Content,
            "The revoked key id is not a device key of this account.",
        ));
    }
    let clock = hub_clock(&mut tx, system).await?;
    let inserted = sqlx::query(
        "INSERT INTO identity.revocations (key_id, kind, envelope, recorded_at)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (key_id) DO NOTHING",
    )
    .bind(&key_id.as_bytes()[..])
    .bind(kind.as_str())
    .bind(envelope)
    .bind(to_db(clock.as_secs())?)
    .execute(&mut *tx)
    .await?
    .rows_affected();
    if inserted == 1 {
        // The key never acts again, so its replay records have no use. The
        // deletion holds the key's lock, as section 11 requires.
        sqlx::query("DELETE FROM identity.replay_records WHERE key_id = $1")
            .bind(&key_id.as_bytes()[..])
            .execute(&mut *tx)
            .await?;
    }
    let device = load_device(&mut tx, key_id).await?;
    tx.commit().await?;
    Ok((device, inserted == 1))
}

/// The atomic acceptance step of section 11 for a request that passed
/// steps 1 to 7 of section 10.6.
///
/// In one transaction: lock the key, read the hub clock, refuse with
/// `expired` if the clock is after the request's expiry, refuse with
/// `wrong_signer` if the key no longer acts for the account, delete the
/// key's expired replay records, and insert the replay record or refuse
/// with `replayed`. The transaction commits also when it refuses, so the
/// clock reading it acted on is stored.
pub(crate) async fn accept_request(
    pool: &PgPool,
    request: &VerifiedRequest,
    system: &dyn Clock,
) -> Result<(), Failure> {
    let key = request.key_id();
    let key_id = &key.as_bytes()[..];
    let mut tx = pool.begin().await?;
    let owner: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT account FROM identity.device_keys WHERE key_id = $1 FOR NO KEY UPDATE",
    )
    .bind(key_id)
    .fetch_optional(&mut *tx)
    .await?;
    let clock = hub_clock(&mut tx, system).await?;

    let refusal = if request.check_not_expired(clock).is_err() {
        Some(Failure::refuse(
            Code::Expired,
            Place::Signature,
            "The request is older than the allowed clock skew.",
        ))
    } else if !still_acts(&mut tx, owner.as_deref(), request).await? {
        Some(Failure::refuse(
            Code::WrongSigner,
            Place::Signature,
            "The signing key no longer acts for the account.",
        ))
    } else {
        sqlx::query("DELETE FROM identity.replay_records WHERE key_id = $1 AND expires_at < $2")
            .bind(key_id)
            .bind(to_db(clock.as_secs())?)
            .execute(&mut *tx)
            .await?;
        let inserted = sqlx::query(
            "INSERT INTO identity.replay_records (key_id, nonce, expires_at) VALUES ($1, $2, $3)
             ON CONFLICT DO NOTHING",
        )
        .bind(key_id)
        .bind(&request.nonce().as_bytes()[..])
        .bind(to_db(request.replay_record_expires_at().as_secs())?)
        .execute(&mut *tx)
        .await?
        .rows_affected();
        (inserted == 0).then(|| {
            Failure::refuse(
                Code::Replayed,
                Place::Signature,
                "The hub has already accepted a request with this nonce.",
            )
        })
    };
    tx.commit().await?;
    refusal.map_or(Ok(()), Err)
}

/// Whether the key of `request`, whose `device_keys` row names `owner`,
/// still acts for the request's account: certified for it and not revoked.
///
/// Every certificate the hub records was verified with the account's root
/// key, and root keys do not change yet. Once root key rotation exists,
/// this check must also compare the certifying root key with the current
/// one.
async fn still_acts(
    conn: &mut PgConnection,
    owner: Option<&[u8]>,
    request: &VerifiedRequest,
) -> Result<bool, Failure> {
    if owner != Some(&request.account().as_bytes()[..]) {
        return Ok(false);
    }
    let revoked: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM identity.revocations WHERE key_id = $1)")
            .bind(&request.key_id().as_bytes()[..])
            .fetch_one(&mut *conn)
            .await?;
    Ok(!revoked)
}

type DeviceRow = (
    Vec<u8>,
    Vec<u8>,
    i64,
    Option<String>,
    Option<Vec<u8>>,
    Option<i64>,
);

/// A query for devices with their revocations, followed by `$where`.
macro_rules! select_devices {
    ($where:literal) => {
        concat!(
            "SELECT d.key_id, d.certificate, d.recorded_at, r.kind, r.envelope, r.recorded_at
             FROM identity.device_keys d LEFT JOIN identity.revocations r ON r.key_id = d.key_id ",
            $where
        )
    };
}

fn device_from_row(row: DeviceRow) -> Result<Device, Failure> {
    let (id, certificate, recorded_at, kind, envelope, revoked_at) = row;
    let revocation = match (kind, envelope, revoked_at) {
        (Some(kind), Some(envelope), Some(recorded_at)) => Some(Revocation {
            kind: RevocationKind::parse(&kind)?,
            envelope,
            recorded_at: from_db(recorded_at)?,
        }),
        _ => None,
    };
    Ok(Device {
        key_id: key_id(&id)?,
        certificate,
        recorded_at: from_db(recorded_at)?,
        revocation,
    })
}

async fn load_device(conn: &mut PgConnection, key_id: &KeyId) -> Result<Device, Failure> {
    let row: DeviceRow = sqlx::query_as(select_devices!("WHERE d.key_id = $1"))
        .bind(&key_id.as_bytes()[..])
        .fetch_one(&mut *conn)
        .await?;
    device_from_row(row)
}

/// The root key, device keys and revocations of `account`, or `None` if it
/// does not exist. Devices come in the order the hub recorded them.
pub(crate) async fn account_keys(
    pool: &PgPool,
    account: &AccountId,
) -> Result<Option<AccountKeys>, Failure> {
    // One snapshot for both queries.
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let Some((root_key, recorded_at)): Option<(Vec<u8>, i64)> =
        sqlx::query_as("SELECT root_key, recorded_at FROM identity.accounts WHERE account = $1")
            .bind(&account.as_bytes()[..])
            .fetch_optional(&mut *tx)
            .await?
    else {
        return Ok(None);
    };
    let rows: Vec<DeviceRow> = sqlx::query_as(select_devices!(
        "WHERE d.account = $1 ORDER BY d.recorded_at, d.key_id"
    ))
    .bind(&account.as_bytes()[..])
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Some(AccountKeys {
        root_key,
        root_key_recorded_at: from_db(recorded_at)?,
        devices: rows
            .into_iter()
            .map(device_from_row)
            .collect::<Result<_, _>>()?,
    }))
}
