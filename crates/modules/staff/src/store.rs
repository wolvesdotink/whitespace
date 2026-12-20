//! Every query of the staff module.
//!
//! Locks, in the order a transaction takes them: a key's row in `keys`,
//! then its member's row in `members`, then the clock row. Accepting a
//! request locks the key row (`FOR NO KEY UPDATE`) and shares the member
//! row; revoking a key updates its row, revoking a member updates the
//! member row. So every request is accepted either before a revocation or
//! not at all (section 11 of `docs/protocol/identity.md`).

use std::time::{SystemTime, UNIX_EPOCH};

use sqlx::{PgConnection, PgPool};
use ws_core::{Permission, StaffId};
use ws_crypto::VerifyingKey;
use ws_protocol::identity::VerifiedRequest;
use ws_protocol::{KeyId, UnixTime};

use crate::Role;
use crate::error::{Code, Failure};

/// What [`enrol_first_owner`](crate::enrol_first_owner) found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FirstOwner {
    /// The key had no record and the hub no staff member: the key's holder
    /// is now the first owner.
    Enrolled(StaffId),
    /// The key is a staff key already, of this staff member, and nothing
    /// changed. A revoked key stays revoked.
    Recorded(StaffId),
    /// Other staff exist, so the setting enrols nobody.
    StaffExist,
}

/// The system time, in whole seconds since the Unix epoch. A clock before
/// 1970 reads as 0, and the staff clock then keeps its stored value.
pub(crate) fn system_time() -> UnixTime {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    UnixTime::from_secs(secs)
}

fn to_db(time: UnixTime) -> i64 {
    i64::try_from(time.as_secs()).unwrap_or(i64::MAX)
}

/// Reads the staff clock and stores the reading: the larger of the system
/// time and the largest reading stored so far.
async fn clock(conn: &mut PgConnection) -> Result<UnixTime, Failure> {
    sqlx::query("UPDATE staff.clock SET value = $1 WHERE value < $1")
        .bind(to_db(system_time()))
        .execute(&mut *conn)
        .await?;
    let value: i64 = sqlx::query_scalar("SELECT value FROM staff.clock")
        .fetch_one(&mut *conn)
        .await?;
    u64::try_from(value)
        .map(UnixTime::from_secs)
        .map_err(|_| Failure::Internal("the staff clock is negative"))
}

/// The member and the verifying key of the staff key `key_id`, if the key
/// and its member are not revoked.
pub(crate) async fn current_key(
    pool: &PgPool,
    key_id: &KeyId,
) -> Result<Option<(StaffId, Vec<u8>)>, Failure> {
    let row: Option<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT k.staff, k.verifying_key FROM staff.keys k JOIN staff.members m USING (staff)
         WHERE k.key_id = $1 AND k.revoked_at IS NULL AND m.revoked_at IS NULL",
    )
    .bind(&key_id.as_bytes()[..])
    .fetch_optional(pool)
    .await?;
    row.map(|(staff, key)| Ok((staff_id(staff)?, key)))
        .transpose()
}

fn staff_id(bytes: Vec<u8>) -> Result<StaffId, Failure> {
    <[u8; 16]>::try_from(bytes)
        .map(StaffId::from_bytes)
        .map_err(|_| Failure::Internal("a stored staff id is not 16 bytes"))
}

/// The atomic acceptance step of section 11 of `docs/protocol/identity.md`
/// for a staff request of `staff`, with the check that `staff` holds
/// `permission` inside it.
pub(crate) async fn accept(
    pool: &PgPool,
    request: &VerifiedRequest,
    staff: StaffId,
    permission: Option<Permission>,
) -> Result<(), Failure> {
    let key_id = request.key_id();
    let key_id = &key_id.as_bytes()[..];
    let mut tx = pool.begin().await?;
    let current: Option<bool> = sqlx::query_scalar(
        "SELECT k.staff = $2 AND k.revoked_at IS NULL AND m.revoked_at IS NULL
         FROM staff.keys k JOIN staff.members m USING (staff)
         WHERE k.key_id = $1 FOR NO KEY UPDATE OF k FOR SHARE OF m",
    )
    .bind(key_id)
    .bind(&staff.as_bytes()[..])
    .fetch_optional(&mut *tx)
    .await?;
    let now = clock(&mut tx).await?;
    let outcome = if request.check_not_expired(now).is_err() {
        Err(Code::Expired)
    } else if current != Some(true) {
        Err(Code::NotStaff)
    } else if !holds(&mut tx, staff, permission).await? {
        Err(Code::MissingPermission)
    } else {
        record_nonce(&mut tx, request, now).await?
    };
    // Committed also on a refusal: the clock reading it acted on stays.
    tx.commit().await?;
    outcome.map_err(Failure::Refused)
}

/// Whether `staff` holds `permission` through one of their roles. Any
/// staff member meets no permission.
async fn holds(
    conn: &mut PgConnection,
    staff: StaffId,
    permission: Option<Permission>,
) -> Result<bool, Failure> {
    let Some(permission) = permission else {
        return Ok(true);
    };
    Ok(roles_in(conn, staff)
        .await?
        .iter()
        .any(|role| role.permissions().contains(&permission)))
}

/// Deletes the key's expired replay records and records the request's
/// nonce, or refuses a nonce recorded already.
async fn record_nonce(
    conn: &mut PgConnection,
    request: &VerifiedRequest,
    now: UnixTime,
) -> Result<Result<(), Code>, Failure> {
    let key_id = request.key_id();
    let key_id = &key_id.as_bytes()[..];
    sqlx::query("DELETE FROM staff.replay_records WHERE key_id = $1 AND expires_at < $2")
        .bind(key_id)
        .bind(to_db(now))
        .execute(&mut *conn)
        .await?;
    let inserted = sqlx::query(
        "INSERT INTO staff.replay_records (key_id, nonce, expires_at) VALUES ($1, $2, $3)
         ON CONFLICT DO NOTHING",
    )
    .bind(key_id)
    .bind(&request.nonce().as_bytes()[..])
    .bind(to_db(request.replay_record_expires_at()))
    .execute(&mut *conn)
    .await?
    .rows_affected();
    Ok(if inserted == 0 {
        Err(Code::Replayed)
    } else {
        Ok(())
    })
}

/// The roles of `staff`, in role order.
pub(crate) async fn roles(pool: &PgPool, staff: StaffId) -> Result<Vec<Role>, Failure> {
    let mut conn = pool.acquire().await?;
    roles_in(&mut conn, staff).await
}

async fn roles_in(conn: &mut PgConnection, staff: StaffId) -> Result<Vec<Role>, Failure> {
    let names: Vec<String> = sqlx::query_scalar("SELECT role FROM staff.roles WHERE staff = $1")
        .bind(&staff.as_bytes()[..])
        .fetch_all(&mut *conn)
        .await?;
    let mut roles = names
        .iter()
        .map(|name| Role::parse(name).ok_or(Failure::Internal("a stored role is unknown")))
        .collect::<Result<Vec<_>, _>>()?;
    roles.sort_unstable();
    Ok(roles)
}

fn database(failure: Failure) -> sqlx::Error {
    match failure {
        Failure::Database(err) => err,
        Failure::Internal(what) => sqlx::Error::Protocol(what.to_owned()),
        Failure::Refused(code) => sqlx::Error::Protocol(code.as_str().to_owned()),
    }
}

pub(crate) async fn enrol_first_owner(
    pool: &PgPool,
    key: &VerifyingKey,
) -> Result<FirstOwner, sqlx::Error> {
    let key_id = KeyId::of(key);
    let mut tx = pool.begin().await?;
    // Two hubs that start at once take turns, so only one enrols.
    sqlx::query("LOCK TABLE staff.members IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *tx)
        .await?;
    let recorded: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT staff FROM staff.keys WHERE key_id = $1")
            .bind(&key_id.as_bytes()[..])
            .fetch_optional(&mut *tx)
            .await?;
    if let Some(staff) = recorded {
        return staff_id(staff).map(FirstOwner::Recorded).map_err(database);
    }
    let any: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM staff.members)")
        .fetch_one(&mut *tx)
        .await?;
    if any {
        return Ok(FirstOwner::StaffExist);
    }
    let staff = StaffId::from_bytes(
        ws_crypto::random_bytes().map_err(|_| sqlx::Error::Protocol("no random bytes".into()))?,
    );
    let now = to_db(clock(&mut tx).await.map_err(database)?);
    sqlx::query("INSERT INTO staff.members (staff, enrolled_at) VALUES ($1, $2)")
        .bind(&staff.as_bytes()[..])
        .bind(now)
        .execute(&mut *tx)
        .await?;
    sqlx::query("INSERT INTO staff.roles (staff, role) VALUES ($1, $2)")
        .bind(&staff.as_bytes()[..])
        .bind(Role::Owner.as_str())
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "INSERT INTO staff.keys (key_id, staff, verifying_key, enrolled_at)
         VALUES ($1, $2, $3, $4)",
    )
    .bind(&key_id.as_bytes()[..])
    .bind(&staff.as_bytes()[..])
    .bind(key.as_bytes())
    .bind(now)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(FirstOwner::Enrolled(staff))
}

pub(crate) async fn revoke_key(pool: &PgPool, key_id: &KeyId) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT 1 FROM staff.keys WHERE key_id = $1 FOR UPDATE")
        .bind(&key_id.as_bytes()[..])
        .execute(&mut *tx)
        .await?;
    let now = to_db(clock(&mut tx).await.map_err(database)?);
    sqlx::query("UPDATE staff.keys SET revoked_at = $2 WHERE key_id = $1 AND revoked_at IS NULL")
        .bind(&key_id.as_bytes()[..])
        .bind(now)
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}

pub(crate) async fn revoke_member(pool: &PgPool, staff: StaffId) -> Result<(), sqlx::Error> {
    let mut tx = pool.begin().await?;
    sqlx::query("SELECT 1 FROM staff.members WHERE staff = $1 FOR UPDATE")
        .bind(&staff.as_bytes()[..])
        .execute(&mut *tx)
        .await?;
    let now = to_db(clock(&mut tx).await.map_err(database)?);
    sqlx::query("UPDATE staff.members SET revoked_at = $2 WHERE staff = $1 AND revoked_at IS NULL")
        .bind(&staff.as_bytes()[..])
        .bind(now)
        .execute(&mut *tx)
        .await?;
    tx.commit().await
}
