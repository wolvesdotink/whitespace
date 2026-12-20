//! Every query of the staff module.
//!
//! Locks, in the order a transaction takes them: the log's table lock,
//! then a key's row in `keys`, then its member's row in `members`, then
//! the clock row. Accepting a request locks the key row (`FOR NO KEY
//! UPDATE`) and shares the member row; revoking a key updates its row,
//! revoking a member or setting their roles updates the member row. So
//! every request is accepted either before such a change or not at all
//! (section 11 of `docs/protocol/identity.md`).
//!
//! Every change of staff takes the log's lock first, so changes run one at
//! a time: the check that a current owner remains sees every change
//! committed before it, also when two owners act at the same moment.

use std::time::{SystemTime, UNIX_EPOCH};

use std::collections::{BTreeMap, BTreeSet};

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{Permission, StaffAction, StaffCaller, StaffId, StaffLogEntry, StaffResource};
use ws_crypto::VerifyingKey;
use ws_protocol::identity::VerifiedRequest;
use ws_protocol::{KeyId, UnixTime};

use crate::Role;
use crate::error::{Code, Failure};
use crate::log;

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

pub(crate) fn to_db(time: UnixTime) -> i64 {
    i64::try_from(time.as_secs()).unwrap_or(i64::MAX)
}

/// Reads the staff clock and stores the reading: the larger of the system
/// time and the largest reading stored so far.
pub(crate) async fn clock(conn: &mut PgConnection) -> Result<UnixTime, Failure> {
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
pub(crate) async fn holds(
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

pub(crate) fn database(failure: Failure) -> sqlx::Error {
    match failure {
        Failure::Database(err) => err,
        Failure::Internal(what) => sqlx::Error::Protocol(what.to_owned()),
        Failure::Refused(code) => sqlx::Error::Protocol(code.as_str().to_owned()),
    }
}

/// A new staff id, drawn from a secure random source.
fn new_staff_id() -> Result<StaffId, Failure> {
    ws_crypto::random_bytes()
        .map(StaffId::from_bytes)
        .map_err(|_| Failure::Internal("no random bytes"))
}

/// The member of the staff key `key_id`, and whether the key and the
/// member are current, if the key was ever enrolled.
async fn recorded_key(
    conn: &mut PgConnection,
    key_id: &KeyId,
) -> Result<Option<(StaffId, bool)>, Failure> {
    let row: Option<(Vec<u8>, bool)> = sqlx::query_as(
        "SELECT k.staff, k.revoked_at IS NULL AND m.revoked_at IS NULL
         FROM staff.keys k JOIN staff.members m USING (staff) WHERE k.key_id = $1",
    )
    .bind(&key_id.as_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    row.map(|(staff, current)| Ok((staff_id(staff)?, current)))
        .transpose()
}

async fn insert_member(
    conn: &mut PgConnection,
    staff: StaffId,
    roles: &BTreeSet<Role>,
    key: &VerifyingKey,
) -> Result<(), Failure> {
    let now = to_db(clock(conn).await?);
    sqlx::query("INSERT INTO staff.members (staff, enrolled_at) VALUES ($1, $2)")
        .bind(&staff.as_bytes()[..])
        .bind(now)
        .execute(&mut *conn)
        .await?;
    insert_roles(conn, staff, roles).await?;
    insert_key(conn, staff, key).await
}

async fn insert_roles(
    conn: &mut PgConnection,
    staff: StaffId,
    roles: &BTreeSet<Role>,
) -> Result<(), Failure> {
    let names: Vec<&str> = roles.iter().map(|role| role.as_str()).collect();
    sqlx::query("INSERT INTO staff.roles (staff, role) SELECT $1, unnest($2::text[])")
        .bind(&staff.as_bytes()[..])
        .bind(names)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

async fn insert_key(
    conn: &mut PgConnection,
    staff: StaffId,
    key: &VerifyingKey,
) -> Result<(), Failure> {
    let now = to_db(clock(conn).await?);
    sqlx::query(
        "INSERT INTO staff.keys (key_id, staff, verifying_key, enrolled_at)
         VALUES ($1, $2, $3, $4)",
    )
    .bind(&KeyId::of(key).as_bytes()[..])
    .bind(&staff.as_bytes()[..])
    .bind(key.as_bytes())
    .bind(now)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// Appends the entry of a change by `actor`, `None` for the hub itself,
/// and commits it, after checking that a current owner with a current key
/// remains.
async fn commit_change(
    mut tx: Transaction<'static, Postgres>,
    actor: Option<StaffId>,
    entry: StaffLogEntry,
) -> Result<(), Failure> {
    let owner: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM staff.roles r
             JOIN staff.members m USING (staff) JOIN staff.keys k USING (staff)
             WHERE r.role = 'owner' AND m.revoked_at IS NULL AND k.revoked_at IS NULL)",
    )
    .fetch_one(&mut *tx)
    .await?;
    if !owner {
        return Err(Failure::Refused(Code::LastOwner));
    }
    log::write(&mut tx, actor, entry).await?;
    tx.commit().await?;
    Ok(())
}

pub(crate) async fn enrol_first_owner(
    pool: &PgPool,
    key: &VerifyingKey,
) -> Result<FirstOwner, Failure> {
    // Two hubs that start at once take turns, so only one enrols.
    let mut tx = pool.begin().await?;
    log::lock(&mut tx).await?;
    if let Some((staff, _)) = recorded_key(&mut tx, &KeyId::of(key)).await? {
        return Ok(FirstOwner::Recorded(staff));
    }
    let any: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM staff.members)")
        .fetch_one(&mut *tx)
        .await?;
    if any {
        return Ok(FirstOwner::StaffExist);
    }
    let staff = new_staff_id()?;
    insert_member(&mut tx, staff, &BTreeSet::from([Role::Owner]), key).await?;
    let entry = StaffLogEntry {
        action: StaffAction::EnrolFirstOwner,
        resource: StaffResource::Staff(staff),
    };
    commit_change(tx, None, entry).await?;
    Ok(FirstOwner::Enrolled(staff))
}

/// A change of staff by the signer of a request that requires
/// `manage_staff`.
pub(crate) struct Change(pub(crate) StaffCaller);

impl Change {
    /// A transaction for the change, holding the log's lock, once the
    /// signer's key and the signer are still current and still hold
    /// `manage_staff`. The check runs before the change's own writes, so
    /// an owner may revoke their own key or themselves.
    async fn begin(&self, pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
        let mut tx = pool.begin().await?;
        log::lock_as(&mut tx, self.0, Permission::ManageStaff).await?;
        Ok(tx)
    }

    /// Appends the entry of the change and commits it.
    async fn commit(
        &self,
        tx: Transaction<'static, Postgres>,
        action: StaffAction,
        resource: StaffResource,
    ) -> Result<(), Failure> {
        commit_change(tx, Some(self.0.staff()), StaffLogEntry { action, resource }).await
    }

    /// Enrols the holder of `key` with `roles`, or finds the member whose
    /// current key it is.
    pub(crate) async fn enrol(
        &self,
        pool: &PgPool,
        key: &VerifyingKey,
        roles: &BTreeSet<Role>,
    ) -> Result<StaffId, Failure> {
        let mut tx = self.begin(pool).await?;
        match recorded_key(&mut tx, &KeyId::of(key)).await? {
            Some((staff, true)) => return Ok(staff),
            Some((_, false)) => return Err(Failure::Refused(Code::KeyUnavailable)),
            None => {}
        }
        let staff = new_staff_id()?;
        insert_member(&mut tx, staff, roles, key).await?;
        self.commit(tx, StaffAction::EnrolMember, StaffResource::Staff(staff))
            .await?;
        Ok(staff)
    }

    /// Adds `key` to the current member `staff`. Adding a key they hold
    /// already changes nothing.
    pub(crate) async fn add_key(
        &self,
        pool: &PgPool,
        staff: StaffId,
        key: &VerifyingKey,
    ) -> Result<KeyId, Failure> {
        let mut tx = self.begin(pool).await?;
        lock_current_member(&mut tx, staff).await?;
        let key_id = KeyId::of(key);
        match recorded_key(&mut tx, &key_id).await? {
            Some((holder, true)) if holder == staff => return Ok(key_id),
            Some(_) => return Err(Failure::Refused(Code::KeyUnavailable)),
            None => {}
        }
        insert_key(&mut tx, staff, key).await?;
        self.commit(tx, StaffAction::AddKey, StaffResource::Key(key_id))
            .await?;
        Ok(key_id)
    }

    /// Gives the current member `staff` exactly `roles`.
    pub(crate) async fn set_roles(
        &self,
        pool: &PgPool,
        staff: StaffId,
        roles: &BTreeSet<Role>,
    ) -> Result<(), Failure> {
        let mut tx = self.begin(pool).await?;
        lock_current_member(&mut tx, staff).await?;
        if roles_in(&mut tx, staff)
            .await?
            .into_iter()
            .eq(roles.iter().copied())
        {
            return Ok(());
        }
        sqlx::query("DELETE FROM staff.roles WHERE staff = $1")
            .bind(&staff.as_bytes()[..])
            .execute(&mut *tx)
            .await?;
        insert_roles(&mut tx, staff, roles).await?;
        self.commit(tx, StaffAction::SetRoles, StaffResource::Staff(staff))
            .await
    }

    /// Revokes the staff key `key_id`. Revoking it again changes nothing.
    pub(crate) async fn revoke_key(&self, pool: &PgPool, key_id: &KeyId) -> Result<(), Failure> {
        let mut tx = self.begin(pool).await?;
        let current: Option<bool> = sqlx::query_scalar(
            "SELECT revoked_at IS NULL FROM staff.keys WHERE key_id = $1 FOR UPDATE",
        )
        .bind(&key_id.as_bytes()[..])
        .fetch_optional(&mut *tx)
        .await?;
        match current {
            None => return Err(Failure::Refused(Code::NotFound)),
            Some(false) => return Ok(()),
            Some(true) => {}
        }
        let now = to_db(clock(&mut tx).await?);
        sqlx::query("UPDATE staff.keys SET revoked_at = $2 WHERE key_id = $1")
            .bind(&key_id.as_bytes()[..])
            .bind(now)
            .execute(&mut *tx)
            .await?;
        self.commit(tx, StaffAction::RevokeKey, StaffResource::Key(*key_id))
            .await
    }

    /// Revokes the member `staff` with all their keys. Revoking them again
    /// changes nothing.
    pub(crate) async fn revoke_member(&self, pool: &PgPool, staff: StaffId) -> Result<(), Failure> {
        let mut tx = self.begin(pool).await?;
        match lock_current_member(&mut tx, staff).await {
            Err(Failure::Refused(Code::MemberRevoked)) => return Ok(()),
            other => other?,
        }
        let now = to_db(clock(&mut tx).await?);
        sqlx::query("UPDATE staff.members SET revoked_at = $2 WHERE staff = $1")
            .bind(&staff.as_bytes()[..])
            .bind(now)
            .execute(&mut *tx)
            .await?;
        self.commit(tx, StaffAction::RevokeMember, StaffResource::Staff(staff))
            .await
    }
}

/// Locks the row of the member `staff`, so requests they sign are ordered
/// against the change, and refuses an unknown or revoked member.
async fn lock_current_member(conn: &mut PgConnection, staff: StaffId) -> Result<(), Failure> {
    let current: Option<bool> = sqlx::query_scalar(
        "SELECT revoked_at IS NULL FROM staff.members WHERE staff = $1 FOR UPDATE",
    )
    .bind(&staff.as_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    match current {
        None => Err(Failure::Refused(Code::NotFound)),
        Some(false) => Err(Failure::Refused(Code::MemberRevoked)),
        Some(true) => Ok(()),
    }
}

/// A staff key as the list of members shows it.
#[derive(Debug)]
pub(crate) struct ListedKey {
    pub(crate) key_id: Vec<u8>,
    pub(crate) enrolled_at: i64,
    pub(crate) revoked_at: Option<i64>,
}

/// A staff key's member, key id, enrolment and revocation.
type KeyRow = (Vec<u8>, Vec<u8>, i64, Option<i64>);

/// A staff member as the list of members shows it.
#[derive(Debug)]
pub(crate) struct ListedMember {
    pub(crate) staff: StaffId,
    pub(crate) enrolled_at: i64,
    pub(crate) revoked_at: Option<i64>,
    pub(crate) roles: Vec<Role>,
    pub(crate) keys: Vec<ListedKey>,
}

/// Every staff member, revoked ones too, in the order they were enrolled.
pub(crate) async fn members(pool: &PgPool) -> Result<Vec<ListedMember>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let rows: Vec<(Vec<u8>, i64, Option<i64>)> = sqlx::query_as(
        "SELECT staff, enrolled_at, revoked_at FROM staff.members ORDER BY enrolled_at, staff",
    )
    .fetch_all(&mut *tx)
    .await?;
    let roles: Vec<(Vec<u8>, String)> = sqlx::query_as("SELECT staff, role FROM staff.roles")
        .fetch_all(&mut *tx)
        .await?;
    let keys: Vec<KeyRow> = sqlx::query_as(
        "SELECT staff, key_id, enrolled_at, revoked_at FROM staff.keys
         ORDER BY enrolled_at, key_id",
    )
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let mut roles_of: BTreeMap<Vec<u8>, Vec<Role>> = BTreeMap::new();
    for (staff, name) in roles {
        let role = Role::parse(&name).ok_or(Failure::Internal("a stored role is unknown"))?;
        roles_of.entry(staff).or_default().push(role);
    }
    let mut keys_of: BTreeMap<Vec<u8>, Vec<ListedKey>> = BTreeMap::new();
    for (staff, key_id, enrolled_at, revoked_at) in keys {
        keys_of.entry(staff).or_default().push(ListedKey {
            key_id,
            enrolled_at,
            revoked_at,
        });
    }
    rows.into_iter()
        .map(|(staff, enrolled_at, revoked_at)| {
            let mut roles = roles_of.remove(&staff).unwrap_or_default();
            roles.sort_unstable();
            let keys = keys_of.remove(&staff).unwrap_or_default();
            Ok(ListedMember {
                staff: staff_id(staff)?,
                enrolled_at,
                revoked_at,
                roles,
                keys,
            })
        })
        .collect()
}
