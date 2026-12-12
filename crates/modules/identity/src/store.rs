//! The hub's records: accounts, device keys, revocations, replay records
//! and the hub clock. Every query of the module lives here.
//!
//! # Isolation
//!
//! Every transaction that writes runs at `READ COMMITTED`, set explicitly
//! by [`begin`], whatever the database's default is. The locking below
//! relies on it: after a statement waited for a row lock, the next
//! statement must see what the lock holder committed. At `REPEATABLE READ`
//! a transaction keeps the snapshot it took before it waited, so it could
//! miss a revocation recorded while it waited for the key's lock.
//!
//! # Locking
//!
//! Section 11 of `docs/protocol/identity.md` asks for one atomic step per
//! request, ordered against the recording of a revocation and the deletion
//! of replay records of the same key. Here the lock on a key is a row lock
//! on its `device_keys` row, taken with `SELECT ... FOR NO KEY UPDATE` as
//! the first statement of the transaction, or held because the transaction
//! inserted the row.
//!
//! A statement that waits for a row lock reads nothing else. At `READ
//! COMMITTED` a statement takes its snapshot when it starts. If it then
//! waits for a lock, Postgres reads the newest version of the locked row
//! once the wait ends, but it does not read joined rows, subqueries or
//! other rows again. So the state that a lock protects, such as the
//! revocation of a key, is read in a later statement, which takes a new
//! snapshot after the lock is held.
//!
//! Every transaction takes the row locks it needs first and reads the hub
//! clock after it holds them, because a reading taken before a wait is
//! stale once the wait ends. It then decides, with that reading, whether to
//! create, change or delete rows. Locks are taken in one order:
//! reservation rows, then device key rows, then the clock row, which
//! [`hub_clock`] locks when it moves the clock forward. Another module that
//! reads a key's standing through [`lock_key_standing`] and then the hub
//! clock, in its own transaction, takes the same two in the same order, and
//! so does one that reads a key's envelopes through [`lock_recorded_device`].
//! So no two transactions of this module wait for each other in a cycle.
//!
//! [`peek_hub_clock`] reads the clock without the row lock, for a caller
//! that must take a time before it waits for a lock of its own and must
//! not hold the clock row while it waits. It stores the reading later with
//! [`hub_clock_at_least`]. This module never peeks.

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_protocol::limits::MAX_CLOCK_SKEW_SECS;
use ws_protocol::{AccountId, KeyId, UnixTime, identity::VerifiedRequest};

use crate::env::Env;
use crate::error::{Code, Failure, Place};
use crate::hooks::hook;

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

    /// The statement, as a refusal names it.
    const fn what(self) -> &'static str {
        match self {
            Self::DeviceRevocation => "revocation",
            Self::SignOut => "sign-out",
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
    /// The certificate's issued at, which [`check_dated`] checks against
    /// the hub clock reading that records the certificate.
    pub(crate) issued_at: UnixTime,
}

/// Refuses with `not_yet_valid` an inner time, the issued at of a device
/// certificate or the signed at of a revocation or sign-out, that is more
/// than the clock skew after `clock`, the hub clock reading that records
/// it. A verifier refuses such a record in a key standing (sections 11.3
/// steps 7 and 8 of `docs/protocol/directory.md`), so the hub records no
/// new one. Records from before this check keep their times, see the
/// crate docs. The routes check the same rule with the system time
/// before the transaction, but only this check, in the transaction that
/// records the reading, holds when the clock moved in between.
fn check_dated(inner: UnixTime, clock: UnixTime, what: &str) -> Result<(), Failure> {
    if inner.as_secs() > clock.as_secs().saturating_add(MAX_CLOCK_SKEW_SECS) {
        return Err(Failure::refuse(
            Code::NotYetValid,
            Place::Content,
            format!(
                "The {what} is dated more than {MAX_CLOCK_SKEW_SECS} seconds after the hub \
                 clock that would record it."
            ),
        ));
    }
    Ok(())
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

/// Begins a transaction at `READ COMMITTED`, see the module docs.
async fn begin(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// Reads the hub clock: the larger of the system time from `env` and the
/// largest value stored so far. The system time is read here, so a caller
/// that holds a lock reads it after taking the lock. The reading is stored
/// in the same transaction, so it is durable as soon as anything that acted
/// on it is.
///
/// The update only writes when the system time is ahead, so most readings
/// within one second do not contend for the row. A transaction that does
/// write holds the row until it commits. Another transaction whose update
/// would also match waits for it and then, at `READ COMMITTED`, sees the
/// new value, and the second statement reads the latest committed value.
/// So a reading is never below a value that was committed before it was
/// taken.
pub(crate) async fn hub_clock(conn: &mut PgConnection, env: &Env) -> Result<UnixTime, Failure> {
    hub_clock_at_least(conn, env, UnixTime::from_secs(0)).await
}

/// Reads the hub clock as [`hub_clock`] does, with `floor` as the earliest
/// reading, and stores the reading. `floor` comes from [`peek_hub_clock`]
/// in the same transaction, so it is a system time this module read or a
/// value it stored: the stored value never gets ahead of a time the system
/// clock showed.
pub(crate) async fn hub_clock_at_least(
    conn: &mut PgConnection,
    env: &Env,
    floor: UnixTime,
) -> Result<UnixTime, Failure> {
    let system = to_db(env.now().max(floor).as_secs())?;
    sqlx::query("UPDATE identity.clock SET value = $1 WHERE value < $1")
        .bind(system)
        .execute(&mut *conn)
        .await?;
    let value: i64 = sqlx::query_scalar("SELECT value FROM identity.clock")
        .fetch_one(&mut *conn)
        .await?;
    Ok(UnixTime::from_secs(from_db(value)?))
}

/// The hub clock as [`hub_clock`] would read it now, without storing it.
/// A plain `SELECT` at `READ COMMITTED` reads the latest committed value,
/// takes no row lock and waits for none, also while another transaction
/// holds the clock row. So the reading is never below a value committed
/// before it was taken, as for [`hub_clock`]. The caller stores a reading at
/// least as late, with [`hub_clock_at_least`], before it commits anything
/// that acted on this one.
pub(crate) async fn peek_hub_clock(
    conn: &mut PgConnection,
    env: &Env,
) -> Result<UnixTime, Failure> {
    let system = to_db(env.now().as_secs())?;
    let value: i64 = sqlx::query_scalar("SELECT GREATEST($1, value) FROM identity.clock")
        .bind(system)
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
    env: &Env,
) -> Result<(AccountId, UnixTime), Failure> {
    let mut tx = begin(pool).await?;
    // Cleanup takes its locks first, like account creation, which locks a
    // reservation and then reads the clock. It locks only reservations that
    // expired before the stored clock value, which no later reading is
    // below, and skips any that a creation holds.
    let expired: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT account FROM identity.reservations
         WHERE expires_at < (SELECT value FROM identity.clock)
         ORDER BY expires_at LIMIT $1
         FOR UPDATE SKIP LOCKED",
    )
    .bind(RESERVATION_CLEANUP_BATCH)
    .fetch_all(&mut *tx)
    .await?;
    let clock = hub_clock(&mut tx, env).await?;
    sqlx::query("DELETE FROM identity.reservations WHERE account = ANY($1)")
        .bind(&expired)
        .execute(&mut *tx)
        .await?;

    let expires_at = clock.saturating_add(RESERVATION_LIFETIME_SECS);
    // 128 random bits do not collide in practice. The loop makes the
    // uniqueness of section 5.1 a property of the records, not of luck.
    // The new rows are the only rows this part locks, and no other
    // transaction knows their ids, so it waits for no lock after the clock
    // reading.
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

/// Inserts a device key with a placeholder time, or says why it exists
/// already. An inserted row is the key's lock for the rest of the
/// transaction. A key that exists is locked before its standing is read.
///
/// `ON CONFLICT DO NOTHING` waits for a concurrent insert of the same key
/// id to finish, so of two racing inserts exactly one wins and the other
/// sees the winner's row.
async fn insert_device(
    conn: &mut PgConnection,
    account: &AccountId,
    device: &NewDevice<'_>,
) -> Result<Result<(), Conflict>, Failure> {
    let inserted = sqlx::query(
        "INSERT INTO identity.device_keys (key_id, account, device_key, certificate, recorded_at)
         VALUES ($1, $2, $3, $4, 0)
         ON CONFLICT (key_id) DO NOTHING",
    )
    .bind(&device.key_id.as_bytes()[..])
    .bind(&account.as_bytes()[..])
    .bind(device.device_key)
    .bind(device.certificate)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if inserted == 1 {
        return Ok(Ok(()));
    }
    // Lock first, read the standing after, in two statements. A statement
    // that waits for a row lock keeps the snapshot it took before the wait.
    // After the wait, Postgres reads the newest version of the locked row
    // only, not of joined rows or other tables. So a join with the
    // revocations here could miss a revocation that the lock holder
    // committed while this statement waited.
    let owner: Vec<u8> = sqlx::query_scalar(
        "SELECT account FROM identity.device_keys WHERE key_id = $1 FOR NO KEY UPDATE",
    )
    .bind(&device.key_id.as_bytes()[..])
    .fetch_one(&mut *conn)
    .await?;
    let revoked = is_revoked(conn, &device.key_id).await?;
    Ok(Err(if revoked {
        Conflict::Revoked
    } else if owner == account.as_bytes() {
        Conflict::SameAccount
    } else {
        Conflict::OtherAccount
    }))
}

/// Whether a revocation or sign-out of `key` is recorded. A caller that
/// holds the key's lock calls this in a statement of its own after the
/// statement that took the lock, so it sees every revocation committed
/// before it got the lock.
async fn is_revoked(conn: &mut PgConnection, key: &KeyId) -> Result<bool, Failure> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM identity.revocations WHERE key_id = $1)")
            .bind(&key.as_bytes()[..])
            .fetch_one(&mut *conn)
            .await?,
    )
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

/// Sets the recorded time of a device key this transaction inserted.
async fn stamp_device(
    conn: &mut PgConnection,
    key: &KeyId,
    clock: UnixTime,
) -> Result<(), Failure> {
    sqlx::query("UPDATE identity.device_keys SET recorded_at = $2 WHERE key_id = $1")
        .bind(&key.as_bytes()[..])
        .bind(to_db(clock.as_secs())?)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Deletes a device key this transaction inserted, because the request
/// that brought it was refused after the clock reading. The transaction
/// then commits, so the reading it acted on is stored.
async fn unstage_device(conn: &mut PgConnection, key: &KeyId) -> Result<(), Failure> {
    sqlx::query("DELETE FROM identity.device_keys WHERE key_id = $1")
        .bind(&key.as_bytes()[..])
        .execute(&mut *conn)
        .await?;
    Ok(())
}

fn expired() -> Failure {
    Failure::refuse(
        Code::Expired,
        Place::Signature,
        "The request is older than the allowed clock skew.",
    )
}

/// Step 2 of the atomic step of section 11: `expired` if the hub clock is
/// after the request's expiry.
fn check_fresh(request: &VerifiedRequest, clock: UnixTime) -> Result<(), Failure> {
    request.check_not_expired(clock).map_err(|_| expired())
}

/// Step 4 of the atomic step of section 11, with the key's lock held and
/// `clock` read after it was taken: deletes the key's expired replay
/// records and records the request's nonce, or refuses with `replayed`.
async fn record_nonce(
    conn: &mut PgConnection,
    request: &VerifiedRequest,
    clock: UnixTime,
) -> Result<Result<(), Failure>, Failure> {
    let key = request.key_id();
    let key_id = &key.as_bytes()[..];
    sqlx::query("DELETE FROM identity.replay_records WHERE key_id = $1 AND expires_at < $2")
        .bind(key_id)
        .bind(to_db(clock.as_secs())?)
        .execute(&mut *conn)
        .await?;
    let inserted = sqlx::query(
        "INSERT INTO identity.replay_records (key_id, nonce, expires_at) VALUES ($1, $2, $3)
         ON CONFLICT DO NOTHING",
    )
    .bind(key_id)
    .bind(&request.nonce().as_bytes()[..])
    .bind(to_db(request.replay_record_expires_at().as_secs())?)
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if inserted == 0 {
        return Ok(Err(Failure::refuse(
            Code::Replayed,
            Place::Signature,
            "The hub has already accepted a request with this nonce.",
        )));
    }
    Ok(Ok(()))
}

/// A revocation or sign-out to record: its kind, the envelope as
/// received, and its signed at.
#[derive(Clone, Copy)]
pub(crate) struct NewRevocationRecord<'a> {
    pub(crate) kind: RevocationKind,
    pub(crate) envelope: &'a [u8],
    pub(crate) signed_at: UnixTime,
}

/// The result of [`create_account`].
pub(crate) enum Creation {
    /// The account and its first device key were recorded.
    Created,
    /// There is no open reservation of this id for this root key.
    NoReservation,
}

/// Creates `account` with `root_key` and its first device key, closes the
/// reservation and accepts `request`, the enrolment request of section
/// 10.8 signed by that device key, all in one transaction. A refusal
/// leaves no account, device key or replay record of the request. A
/// refusal after the hub clock reading commits that reading, as section
/// 11 asks.
///
/// Locks the reservation, then inserts the account and the device key,
/// then reads the hub clock and checks the reservation's expiry and the
/// request's freshness against it.
pub(crate) async fn create_account(
    pool: &PgPool,
    account: &AccountId,
    root_key: &[u8],
    device: &NewDevice<'_>,
    request: &VerifiedRequest,
    env: &Env,
) -> Result<Creation, Failure> {
    hook!(env, RequestVerified);
    let mut tx = begin(pool).await?;
    let reservation: Option<i64> = sqlx::query_scalar(
        "SELECT expires_at FROM identity.reservations
         WHERE account = $1 AND root_key = $2
         FOR UPDATE",
    )
    .bind(&account.as_bytes()[..])
    .bind(root_key)
    .fetch_optional(&mut *tx)
    .await?;
    let Some(expires_at) = reservation else {
        return Ok(Creation::NoReservation);
    };
    let expires_at = UnixTime::from_secs(from_db(expires_at)?);

    sqlx::query(
        "INSERT INTO identity.accounts (account, root_key, recorded_at, creation_key_id)
         VALUES ($1, $2, 0, $3)",
    )
    .bind(&account.as_bytes()[..])
    .bind(root_key)
    .bind(&device.key_id.as_bytes()[..])
    .execute(&mut *tx)
    .await?;
    if let Err(conflict) = insert_device(&mut tx, account, device).await? {
        // Dropping the transaction rolls it back: no account, and the
        // reservation stays open for another device key.
        return Err(conflict_refusal(&conflict));
    }

    let clock = hub_clock(&mut tx, env).await?;
    let refusal = if clock > expires_at {
        Some(Ok(Creation::NoReservation))
    } else {
        check_dated(device.issued_at, clock, "certificate")
            .and_then(|()| check_fresh(request, clock))
            .err()
            .map(Err)
    };
    if let Some(answer) = refusal {
        unstage_device(&mut tx, &device.key_id).await?;
        sqlx::query("DELETE FROM identity.accounts WHERE account = $1")
            .bind(&account.as_bytes()[..])
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return answer;
    }

    sqlx::query("UPDATE identity.accounts SET recorded_at = $2 WHERE account = $1")
        .bind(&account.as_bytes()[..])
        .bind(to_db(clock.as_secs())?)
        .execute(&mut *tx)
        .await?;
    stamp_device(&mut tx, &device.key_id, clock).await?;
    sqlx::query("DELETE FROM identity.reservations WHERE account = $1")
        .bind(&account.as_bytes()[..])
        .execute(&mut *tx)
        .await?;
    // The key is new, so its first nonce cannot be a replay.
    record_nonce(&mut tx, request, clock).await??;
    tx.commit().await?;
    Ok(Creation::Created)
}

/// The account's creation: its root key, the certificate that created it,
/// the key id that certificate certifies, and when the hub recorded it.
pub(crate) struct AccountCreation {
    pub(crate) root_key: Vec<u8>,
    pub(crate) certificate: Vec<u8>,
    pub(crate) key_id: KeyId,
    pub(crate) recorded_at: u64,
}

/// A row of [`account_creation`]: root key, certificate, key id and time.
type CreationRow = (Vec<u8>, Vec<u8>, Vec<u8>, i64);

/// How `account` was created, if it exists.
pub(crate) async fn account_creation(
    pool: &PgPool,
    account: &AccountId,
) -> Result<Option<AccountCreation>, Failure> {
    let row: Option<CreationRow> = sqlx::query_as(
        "SELECT a.root_key, d.certificate, d.key_id, a.recorded_at
         FROM identity.accounts a JOIN identity.device_keys d ON d.key_id = a.creation_key_id
         WHERE a.account = $1",
    )
    .bind(&account.as_bytes()[..])
    .fetch_optional(pool)
    .await?;
    row.map(|(root_key, certificate, id, recorded_at)| {
        Ok(AccountCreation {
            root_key,
            certificate,
            key_id: key_id(&id)?,
            recorded_at: from_db(recorded_at)?,
        })
    })
    .transpose()
}

/// Records a device key for an existing account and accepts `request`, the
/// enrolment request of section 10.8 signed by that key. Returns the
/// recorded device and whether this call recorded it.
///
/// A key that already acts for this account keeps the certificate recorded
/// first. Then `request` is a retry, and it is accepted like any signed
/// request of the key: under the key's lock, against the hub clock and the
/// key's replay records.
pub(crate) async fn add_device(
    pool: &PgPool,
    account: &AccountId,
    device: &NewDevice<'_>,
    request: &VerifiedRequest,
    env: &Env,
) -> Result<(Device, bool), Failure> {
    hook!(env, RequestVerified);
    let mut tx = begin(pool).await?;
    let created = match insert_device(&mut tx, account, device).await? {
        Ok(()) => true,
        Err(Conflict::SameAccount) => false,
        Err(conflict) => return Err(conflict_refusal(&conflict)),
    };
    // The key's lock is held either way: by the insert, or by the lookup
    // of the conflicting row.
    let clock = hub_clock(&mut tx, env).await?;
    // A retry records no certificate, so only a new key's is checked.
    let dated = if created {
        check_dated(device.issued_at, clock, "certificate")
    } else {
        Ok(())
    };
    if let Err(refusal) = dated.and_then(|()| check_fresh(request, clock)) {
        if created {
            unstage_device(&mut tx, &device.key_id).await?;
        }
        tx.commit().await?;
        return Err(refusal);
    }
    if created {
        stamp_device(&mut tx, &device.key_id, clock).await?;
    }
    if let Err(refusal) = record_nonce(&mut tx, request, clock).await? {
        // Only a retry can get here: a new key has no records.
        tx.commit().await?;
        return Err(refusal);
    }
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

/// What the hub records about one device key, for another module: the
/// account, the encoded verifying key and R, if a revocation is recorded.
pub(crate) type KeyStanding = (AccountId, Vec<u8>, Option<UnixTime>);

/// The standing of `key_id`, locked against the recording of a revocation
/// until the caller's transaction ends. `FOR SHARE` conflicts with the
/// `FOR NO KEY UPDATE` that [`record_revocation`] takes first, and not with
/// another `FOR SHARE`. The statement that waits for the lock reads only
/// the key's row, and the revocation is read in a second statement, after
/// the lock is held, as the module docs explain.
pub(crate) async fn lock_key_standing(
    conn: &mut PgConnection,
    key_id: &KeyId,
) -> Result<Option<KeyStanding>, Failure> {
    let row: Option<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT account, device_key FROM identity.device_keys WHERE key_id = $1 FOR SHARE",
    )
    .bind(&key_id.as_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    let Some((account, device_key)) = row else {
        return Ok(None);
    };
    let revoked_at: Option<i64> =
        sqlx::query_scalar("SELECT recorded_at FROM identity.revocations WHERE key_id = $1")
            .bind(&key_id.as_bytes()[..])
            .fetch_optional(&mut *conn)
            .await?;
    Ok(Some((
        account_id(&account)?,
        device_key,
        revoked_at
            .map(from_db)
            .transpose()?
            .map(UnixTime::from_secs),
    )))
}

/// The standing of each key of `key_ids` that the hub has a record of,
/// without locking.
pub(crate) async fn key_standings(
    conn: &mut PgConnection,
    key_ids: &[KeyId],
) -> Result<Vec<(KeyId, KeyStanding)>, Failure> {
    let ids: Vec<Vec<u8>> = key_ids.iter().map(|id| id.as_bytes().to_vec()).collect();
    // Key id, account, device key and the time of the revocation, if any.
    type Row = (Vec<u8>, Vec<u8>, Vec<u8>, Option<i64>);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT d.key_id, d.account, d.device_key, r.recorded_at
         FROM identity.device_keys d LEFT JOIN identity.revocations r ON r.key_id = d.key_id
         WHERE d.key_id = ANY($1)",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    rows.into_iter()
        .map(|(id, account, device_key, revoked_at)| {
            Ok((
                key_id(&id)?,
                (
                    account_id(&account)?,
                    device_key,
                    revoked_at
                        .map(from_db)
                        .transpose()?
                        .map(UnixTime::from_secs),
                ),
            ))
        })
        .collect()
}

/// What the hub records for one device key, with the envelopes: the
/// account, the certificate as received, when the hub recorded it, and
/// the revocation or sign-out as received with R, if one is recorded.
pub(crate) struct RecordedDevice {
    pub(crate) account: AccountId,
    pub(crate) certificate: Vec<u8>,
    pub(crate) certified_at: UnixTime,
    pub(crate) revocation: Option<(Vec<u8>, UnixTime)>,
}

/// The records of `key_id` with their envelopes, locked against the
/// recording of a revocation as [`lock_key_standing`] locks them: `FOR
/// SHARE` on the key's row in the first statement, which reads only that
/// row, and the revocation in a second statement, after the lock is held.
pub(crate) async fn lock_recorded_device(
    conn: &mut PgConnection,
    key_id: &KeyId,
) -> Result<Option<RecordedDevice>, Failure> {
    let row: Option<(Vec<u8>, Vec<u8>, i64)> = sqlx::query_as(
        "SELECT account, certificate, recorded_at FROM identity.device_keys
         WHERE key_id = $1 FOR SHARE",
    )
    .bind(&key_id.as_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    let Some((account, certificate, recorded_at)) = row else {
        return Ok(None);
    };
    let revocation: Option<(Vec<u8>, i64)> =
        sqlx::query_as("SELECT envelope, recorded_at FROM identity.revocations WHERE key_id = $1")
            .bind(&key_id.as_bytes()[..])
            .fetch_optional(&mut *conn)
            .await?;
    Ok(Some(RecordedDevice {
        account: account_id(&account)?,
        certificate,
        certified_at: UnixTime::from_secs(from_db(recorded_at)?),
        revocation: revocation
            .map(|(envelope, at)| Ok::<_, Failure>((envelope, UnixTime::from_secs(from_db(at)?))))
            .transpose()?,
    }))
}

/// The key ids of every device key of `account`, revoked ones included,
/// in ascending order, or `None` if the account does not exist. Accounts
/// are never deleted, so the two statements agree on whether it exists.
pub(crate) async fn account_device_keys(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<Vec<KeyId>>, Failure> {
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM identity.accounts WHERE account = $1)")
            .bind(&account.as_bytes()[..])
            .fetch_one(&mut *conn)
            .await?;
    if !exists {
        return Ok(None);
    }
    let ids: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT key_id FROM identity.device_keys WHERE account = $1 ORDER BY key_id",
    )
    .bind(&account.as_bytes()[..])
    .fetch_all(&mut *conn)
    .await?;
    ids.iter()
        .map(|id| key_id(id))
        .collect::<Result<_, _>>()
        .map(Some)
}

/// The root key of `account` and when the hub recorded it, if the
/// account exists.
pub(crate) async fn recorded_root_key(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<(Vec<u8>, UnixTime)>, Failure> {
    let row: Option<(Vec<u8>, i64)> =
        sqlx::query_as("SELECT root_key, recorded_at FROM identity.accounts WHERE account = $1")
            .bind(&account.as_bytes()[..])
            .fetch_optional(&mut *conn)
            .await?;
    row.map(|(root_key, at)| Ok((root_key, UnixTime::from_secs(from_db(at)?))))
        .transpose()
}

fn account_id(bytes: &[u8]) -> Result<AccountId, Failure> {
    <[u8; 16]>::try_from(bytes)
        .map(AccountId::from_bytes)
        .map_err(|_| Failure::Internal("account id of the wrong length in the database"))
}

/// Records the revocation or sign-out of `key_id`, which must be a device
/// key of `account`. Returns the device and whether this call recorded the
/// revocation. If the key is revoked already, the first record stands and
/// R does not change.
///
/// Takes the key's lock first, then reads the hub clock for R. A request of
/// the key is therefore accepted before R is recorded, or sees the
/// revocation and is refused. A new record whose `signed_at` is more than
/// the clock skew after R is refused with `not_yet_valid`, and the
/// refusal commits the clock reading.
pub(crate) async fn record_revocation(
    pool: &PgPool,
    account: &AccountId,
    key_id: &KeyId,
    revocation: &NewRevocationRecord<'_>,
    env: &Env,
) -> Result<(Device, bool), Failure> {
    let NewRevocationRecord {
        kind,
        envelope,
        signed_at,
    } = *revocation;
    hook!(env, RevocationVerified);
    let mut tx = begin(pool).await?;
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
    let clock = hub_clock(&mut tx, env).await?;
    // A key revoked before keeps its first record, so nothing new is
    // recorded and nothing is checked.
    let dated = if is_revoked(&mut tx, key_id).await? {
        Ok(())
    } else {
        check_dated(signed_at, clock, kind.what())
    };
    if let Err(refusal) = dated {
        tx.commit().await?;
        return Err(refusal);
    }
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
    hook!(env, RevocationRecorded);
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
    env: &Env,
) -> Result<(), Failure> {
    hook!(env, RequestVerified);
    let mut tx = begin(pool).await?;
    let owner: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT account FROM identity.device_keys WHERE key_id = $1 FOR NO KEY UPDATE",
    )
    .bind(&request.key_id().as_bytes()[..])
    .fetch_optional(&mut *tx)
    .await?;
    let clock = hub_clock(&mut tx, env).await?;

    let outcome = if let Err(refusal) = check_fresh(request, clock) {
        Err(refusal)
    } else if !still_acts(&mut tx, owner.as_deref(), request).await? {
        Err(Failure::refuse(
            Code::WrongSigner,
            Place::Signature,
            "The signing key no longer acts for the account.",
        ))
    } else {
        record_nonce(&mut tx, request, clock).await?
    };
    if outcome.is_ok() {
        hook!(env, RequestAccepted);
    }
    tx.commit().await?;
    outcome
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
    Ok(!is_revoked(conn, &request.key_id()).await?)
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
