//! The staff log: one entry per staff action in `staff.log`, each with
//! the hash of the entry before it. The README says what an entry holds
//! and how its hash is computed.

use sqlx::{PgConnection, PgPool};
use ws_core::{
    LookupFuture, Permission, Problem, StaffAction, StaffCaller, StaffId, StaffLog, StaffLogEntry,
    StaffLogFuture,
};
use ws_crypto::ContentHasher;

use crate::Role;
use crate::error::{Code, Failure};
use crate::store::{clock, holds, to_db};

/// The prefix of every entry's hashed encoding.
const CONTEXT: &[u8] = b"whitespace/staff/v1/log-entry";

/// The `previous` of the first entry.
const START: [u8; 32] = [0; 32];

/// The staff module's [`StaffLog`]. Put it into the app state with
/// [`AppState::with_staff_log`](ws_core::AppState::with_staff_log).
#[derive(Debug, Clone, Copy, Default)]
pub struct Log;

impl StaffLog for Log {
    fn append<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        caller: StaffCaller,
        entry: StaffLogEntry,
    ) -> StaffLogFuture<'a> {
        Box::pin(async move {
            lock_as(conn, caller, entry.action.permission()).await?;
            write(conn, Some(caller.staff()), entry).await?;
            Ok::<_, Problem>(())
        })
    }

    fn last_by_other<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        reader: StaffId,
        entry: StaffLogEntry,
        since: StaffAction,
        within_secs: i64,
    ) -> LookupFuture<'a, Option<(StaffId, i64)>> {
        Box::pin(async move {
            // The staff clock never goes back, so `at` grows with `seq`: the
            // inner read walks back to the newest entry that is too old or
            // `since`, and the outer one reads the entries after it alone.
            let last: Option<([u8; 16], i64)> = sqlx::query_as(
                "SELECT l.actor, l.at
                 FROM staff.clock c, staff.log l JOIN staff.members m ON m.staff = l.actor
                 WHERE l.seq > coalesce((SELECT o.seq FROM staff.log o WHERE o.at < c.value - $1
                                            OR (o.action = $5 AND o.resource = $3)
                                         ORDER BY o.seq DESC LIMIT 1), 0)
                   AND l.action = $2 AND l.resource = $3 AND l.actor <> $4
                   AND m.revoked_at IS NULL
                 ORDER BY l.seq DESC LIMIT 1",
            )
            .bind(within_secs)
            .bind(entry.action.as_str())
            .bind(entry.resource.as_bytes())
            .bind(&reader.as_bytes()[..])
            .bind(since.as_str())
            .fetch_optional(conn)
            .await?;
            Ok(last.map(|(actor, at)| (StaffId::from_bytes(actor), at)))
        })
    }

    fn others_with<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        staff: StaffId,
        permission: Permission,
    ) -> LookupFuture<'a, Vec<StaffId>> {
        Box::pin(async move {
            let roles: Vec<&str> = Role::ALL
                .into_iter()
                .filter(|role| role.permissions().contains(&permission))
                .map(Role::as_str)
                .collect();
            let others: Vec<[u8; 16]> = sqlx::query_scalar(
                "SELECT m.staff FROM staff.members m
                 WHERE m.staff <> $1 AND m.revoked_at IS NULL
                   AND EXISTS (SELECT FROM staff.keys k
                               WHERE k.staff = m.staff AND k.revoked_at IS NULL)
                   AND EXISTS (SELECT FROM staff.roles r
                               WHERE r.staff = m.staff AND r.role = ANY($2))
                 ORDER BY m.staff",
            )
            .bind(&staff.as_bytes()[..])
            .bind(roles)
            .fetch_all(conn)
            .await?;
            Ok(others.into_iter().map(StaffId::from_bytes).collect())
        })
    }
}

/// An entry as stored.
#[derive(Debug)]
pub(crate) struct Stored {
    pub(crate) seq: i64,
    pub(crate) at: i64,
    pub(crate) actor: Option<Vec<u8>>,
    pub(crate) action: String,
    pub(crate) resource: Vec<u8>,
    pub(crate) previous: Vec<u8>,
    pub(crate) hash: Vec<u8>,
}

/// The columns of an entry: seq, at, actor, action, resource, previous
/// and hash.
type Row = (i64, i64, Option<Vec<u8>>, String, Vec<u8>, Vec<u8>, Vec<u8>);

impl From<Row> for Stored {
    fn from((seq, at, actor, action, resource, previous, hash): Row) -> Self {
        Self {
            seq,
            at,
            actor,
            action,
            resource,
            previous,
            hash,
        }
    }
}

/// The hash of an entry: BLAKE3 over the context, then `seq` and `at` as
/// 8 bytes big endian, `previous`, a 0 byte without an actor or a 1 byte
/// and the 16 bytes of the actor's staff id, then the action's name and
/// the resource's id, each after one byte that holds its length. `None`
/// if a length does not fit in that byte.
fn hash(
    seq: i64,
    at: i64,
    previous: &[u8],
    actor: Option<&[u8]>,
    action: &str,
    resource: &[u8],
) -> Option<[u8; 32]> {
    let mut hasher = ContentHasher::new();
    hasher
        .update(CONTEXT)
        .update(&seq.to_be_bytes())
        .update(&at.to_be_bytes())
        .update(previous);
    match actor {
        None => hasher.update(&[0]),
        Some(actor) => hasher.update(&[1]).update(actor),
    };
    for field in [action.as_bytes(), resource] {
        hasher
            .update(&[u8::try_from(field.len()).ok()?])
            .update(field);
    }
    Some(*hasher.finalize().as_bytes())
}

/// Takes the log's lock, so that appends, and every change of staff that
/// takes it first, run one at a time.
pub(crate) async fn lock(conn: &mut PgConnection) -> Result<(), sqlx::Error> {
    sqlx::query("LOCK TABLE staff.log IN EXCLUSIVE MODE")
        .execute(&mut *conn)
        .await
        .map(drop)
}

/// Takes the log's lock, then refuses with `not_staff` unless the key of
/// `caller` and their member are current and the member holds
/// `permission`. Every change of staff holds the lock, so the check sees
/// every change committed before it and none commits until this
/// transaction ends.
pub(crate) async fn lock_as(
    conn: &mut PgConnection,
    caller: StaffCaller,
    permission: Permission,
) -> Result<(), Failure> {
    lock(conn).await?;
    let current: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM staff.keys k JOIN staff.members m USING (staff)
             WHERE k.key_id = $1 AND k.staff = $2
             AND k.revoked_at IS NULL AND m.revoked_at IS NULL)",
    )
    .bind(&caller.key_id().as_bytes()[..])
    .bind(&caller.staff().as_bytes()[..])
    .fetch_one(&mut *conn)
    .await?;
    if current && holds(conn, caller.staff(), Some(permission)).await? {
        Ok(())
    } else {
        Err(Failure::Refused(Code::NotStaff))
    }
}

/// Writes `entry` to the staff log for a command on the hub's server, on
/// the transaction of its change, and returns the entry's seq. `owner` is
/// who the command was told runs it: nothing proves it, and the actions
/// logged this way are their own, so no reader takes the actor for a signer.
/// `None` without writing if `owner` is no current member with a current key
/// who holds the action's permission. It holds the log's lock as
/// [`ws_core::StaffLog::append`] does.
///
/// # Errors
///
/// The database error.
pub async fn log_on_server(
    conn: &mut PgConnection,
    owner: StaffId,
    entry: StaffLogEntry,
) -> Result<Option<i64>, sqlx::Error> {
    let written = async {
        lock(conn).await?;
        let current: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM staff.members m JOIN staff.keys k USING (staff)
                            WHERE staff = $1 AND m.revoked_at IS NULL AND k.revoked_at IS NULL)",
        )
        .bind(&owner.as_bytes()[..])
        .fetch_one(&mut *conn)
        .await?;
        if !current || !holds(conn, owner, Some(entry.action.permission())).await? {
            return Ok(None);
        }
        write(conn, Some(owner), entry).await.map(Some)
    };
    written.await.map_err(crate::store::database)
}

/// Writes `entry` with `actor`, `None` for the hub itself, after the
/// newest entry, and returns its seq.
pub(crate) async fn write(
    conn: &mut PgConnection,
    actor: Option<StaffId>,
    entry: StaffLogEntry,
) -> Result<i64, Failure> {
    lock(conn).await?;
    let last: Option<(i64, Vec<u8>)> =
        sqlx::query_as("SELECT seq, hash FROM staff.log ORDER BY seq DESC LIMIT 1")
            .fetch_optional(&mut *conn)
            .await?;
    let (seq, previous) = match last {
        None => (1, START.to_vec()),
        Some((seq, hash)) => (
            seq.checked_add(1)
                .ok_or(Failure::Internal("the staff log is full"))?,
            hash,
        ),
    };
    let at = to_db(clock(conn).await?);
    let actor = actor.map(|staff| staff.as_bytes().to_vec());
    let action = entry.action.as_str();
    let resource = entry.resource.as_bytes();
    let hash = hash(seq, at, &previous, actor.as_deref(), action, resource)
        .ok_or(Failure::Internal("a staff log entry is too long"))?;
    sqlx::query(
        "INSERT INTO staff.log (seq, at, actor, action, resource, previous, hash)
         VALUES ($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(seq)
    .bind(at)
    .bind(actor)
    .bind(action)
    .bind(resource)
    .bind(previous)
    .bind(&hash[..])
    .execute(&mut *conn)
    .await?;
    Ok(seq)
}

/// What [`check_log`](crate::check_log) found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Chain {
    /// Every entry fits the one before it. `head` is the hash of the
    /// newest entry, `None` for an empty log.
    Intact {
        /// The hash of the newest entry.
        head: Option<[u8; 32]>,
    },
    /// The entry with this seq is the first that does not fit: its seq
    /// does not follow, its previous is not the hash before it, or its
    /// hash is not the hash of its fields.
    Broken {
        /// The seq of the entry.
        seq: i64,
    },
}

/// Entries read at a time while checking the chain.
const CHECK_PAGE: i64 = 1000;

pub(crate) async fn check(pool: &PgPool) -> Result<Chain, sqlx::Error> {
    let (mut seq, mut previous) = (0_i64, START);
    loop {
        let page: Vec<Row> = sqlx::query_as(
            "SELECT seq, at, actor, action, resource, previous, hash FROM staff.log
             WHERE seq > $1 ORDER BY seq LIMIT $2",
        )
        .bind(seq)
        .bind(CHECK_PAGE)
        .fetch_all(pool)
        .await?;
        if page.is_empty() {
            return Ok(Chain::Intact {
                head: (seq > 0).then_some(previous),
            });
        }
        for entry in page.into_iter().map(Stored::from) {
            let computed = hash(
                entry.seq,
                entry.at,
                &entry.previous,
                entry.actor.as_deref(),
                &entry.action,
                &entry.resource,
            );
            let follows = Some(entry.seq) == seq.checked_add(1) && entry.previous == previous;
            match computed {
                Some(computed) if follows && computed[..] == entry.hash => {
                    (seq, previous) = (entry.seq, computed);
                }
                _ => return Ok(Chain::Broken { seq: entry.seq }),
            }
        }
    }
}

/// Entries a page of the log route holds.
const PAGE: i64 = 100;

/// The newest entries before `before`, newest first, and the hash of the
/// newest entry of the log.
pub(crate) async fn page(
    pool: &PgPool,
    before: Option<i64>,
) -> Result<(Vec<Stored>, Option<Vec<u8>>), Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    let head: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT hash FROM staff.log ORDER BY seq DESC LIMIT 1")
            .fetch_optional(&mut *tx)
            .await?;
    let entries: Vec<Row> = sqlx::query_as(
        "SELECT seq, at, actor, action, resource, previous, hash FROM staff.log
         WHERE seq < $1 ORDER BY seq DESC LIMIT $2",
    )
    .bind(before.unwrap_or(i64::MAX))
    .bind(PAGE)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok((entries.into_iter().map(Stored::from).collect(), head))
}

/// The action stored as `name`.
pub(crate) fn action(name: &str) -> Result<StaffAction, Failure> {
    StaffAction::ALL
        .iter()
        .copied()
        .find(|action| action.as_str() == name)
        .ok_or(Failure::Internal("a stored staff action is unknown"))
}
