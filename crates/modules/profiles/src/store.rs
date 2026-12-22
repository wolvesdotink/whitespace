//! The module's records: profiles, handles, the accounts that own them and
//! the module clock. Every query of the module lives here.
//!
//! # Isolation
//!
//! Every transaction that writes runs at `READ COMMITTED`, set explicitly
//! by [`begin`], whatever the database's default is. The locking below
//! relies on it: after a statement waited for a row lock, the next
//! statement must see what the lock holder committed. At `REPEATABLE READ`
//! a transaction keeps the snapshot it took before it waited, so a second
//! change of the same account could miss the first.
//!
//! # Locking
//!
//! A statement that waits for a row lock reads nothing but that row. At
//! `READ COMMITTED` a statement takes its snapshot when it starts. If it
//! then waits for a lock, Postgres reads the newest version of the locked
//! row once the wait ends, but it does not read joined rows, subqueries or
//! other rows again. So the state a lock protects, such as the account's
//! profile, is read in a later statement, which takes a new snapshot after
//! the lock is held.
//!
//! Every write takes its locks in one order:
//!
//! 0. The account's standing, through [`ws_core::AccountStanding`]: a
//!    shared lock on the identity module's row of the account, which the
//!    deletion of the account locks first. A write by a deleted account is
//!    refused with `account_deleted`.
//! 1. The account's row in `accounts`, inserted first if it is missing.
//!    So the writes of one account happen one after the other.
//! 2. The handle locks: a transaction-scoped advisory lock for each handle
//!    whose row it may create, release or delete, in the order of their
//!    keys, see [`lock_handles`]. So one handle has one writer at a time.
//!    A row that a writer saw stays as it was until that writer ends, and
//!    no other writer inserts a row for the handle meanwhile. Two handles
//!    whose keys collide only wait for each other.
//! 3. The rows in `handles` it will change, in the sorted order of their
//!    handles: the profile's current handle, and the handle it takes. A
//!    handle that has no row yet is inserted, and the inserted row is the
//!    lock. Under the handle lock the insert either inserts or finds a row
//!    that stays, so claiming a handle needs no retry.
//! 4. Rows of ended holds, for cleanup. The cleanup locks their rows with
//!    `SKIP LOCKED` and then only tries their handle locks, so it never
//!    waits. It deletes the rows whose handle lock it got, and keeps the
//!    other rows locked until it ends, see [`clean_up`].
//! 5. The clock row, which [`module_clock`] locks before it samples the
//!    system time.
//!
//! The handler of an account deletion, [`erase`], takes steps 1 to 5 in
//! the same order. It takes no step 0: the deletion committed before the
//! handler ran, so the identity row is gone.
//!
//! So no two transactions of this module wait for each other in a cycle,
//! and none waits for the deletion of an account in the identity module
//! while it holds a lock of this module: step 0 comes first, and the
//! deletion takes no lock of this module.
//!
//! # Account deletion
//!
//! Nothing lands after a deletion: a write either took the standing lock
//! before the deletion, and the deletion waited until the write committed,
//! so [`erase`] sees and removes what it wrote; or it came after, saw the
//! account deleted and wrote nothing. A public read asks whether the
//! account was deleted and finds nothing for a deleted one, also before
//! [`erase`] ran.
//! Each waits only for a lock that comes after every lock it holds in
//! this order, with one exception: a write in step 2 or 3 may wait for a
//! handle lock or a row that a cleanup took in step 4. In step 2 it waits
//! for the handle lock of a row the cleanup deletes. In step 3 a claim
//! waits for the row of an ended hold that the cleanup locked and then
//! skipped, because the claim holds its handle lock. That wait ends: the
//! cleanup only tries locks, after its cleanup it waits for nothing but
//! the clock row, and a transaction that holds the clock row waits for
//! nothing more.
//! The clock is read after every lock is held, because a reading taken
//! before a wait is stale once the wait ends. Every time check then
//! compares that one reading with what the locked rows hold.
//!
//! # Time
//!
//! The module clock is the larger of the system time and the largest value
//! stored so far, so it never goes back. If the system clock goes back, a
//! hold or the change limit lasts longer by that much, never shorter, and
//! no recorded time is earlier than one recorded before it.
//!
//! A write takes one reading and uses it for every decision and for its
//! answer. A read, such as `GET /profiles/me`, takes the larger of the
//! system time and the stored value without storing it, see
//! [`read_clock`].

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{AccountStanding, Standing, publish};
use ws_protocol::AccountId;

use crate::env::Env;
use crate::error::{Code, Failure};
use crate::events::{ProfileCreated, ProfileDeleted, ProfileField, ProfileUpdated};
use crate::fields::{Bio, DisplayName, Field, Handle};
use crate::hooks::hook;
use crate::reserved::is_reserved;
use crate::text;

/// How long a handle stays held for its account after the account gave it
/// up: 30 days.
pub const HOLD_SECS: u64 = 30 * 86_400;

/// How long an account waits after a handle change before the next one:
/// 14 days.
pub const HANDLE_CHANGE_INTERVAL_SECS: u64 = 14 * 86_400;

/// How many rows of ended holds one write deletes at most.
const CLEANUP_BATCH: i64 = 100;

/// How many pages of ended holds one cleanup looks at at most, when it
/// skipped rows whose handle another write holds. See [`clean_up`].
const CLEANUP_PAGES: usize = 4;

/// The first key of every advisory lock of this module. The second key is
/// [`handle_key`] of a handle. Other code that uses two-key advisory locks
/// picks another first key. Locks with one 64-bit key never meet these.
pub(crate) const HANDLE_LOCK_CLASS: i32 = 0x7072_6f66;

/// A stored profile.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Profile {
    pub(crate) account: AccountId,
    pub(crate) handle: String,
    pub(crate) display_name: String,
    pub(crate) bio: Option<String>,
    pub(crate) created_at: u64,
    pub(crate) updated_at: u64,
}

/// A handle held for its account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Held {
    pub(crate) handle: String,
    pub(crate) held_until: u64,
}

/// A profile with what only its account sees.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct OwnProfile {
    pub(crate) profile: Profile,
    /// When the account may change its handle again, if that is later
    /// than now.
    pub(crate) next_handle_change_at: Option<u64>,
    /// The handles held for the account, by the end of their hold.
    pub(crate) held: Vec<Held>,
}

/// A profile to store, valid in every field.
#[derive(Debug, Clone)]
pub(crate) struct NewProfile {
    pub(crate) handle: Handle,
    pub(crate) display_name: DisplayName,
    pub(crate) bio: Option<Bio>,
}

/// What [`put`] did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Saved {
    /// The account had no profile, and now has one.
    Created,
    /// The profile changed.
    Updated,
    /// The profile already was exactly this.
    Unchanged,
}

fn lookup_failure(error: ws_core::LookupError) -> Failure {
    match error {
        ws_core::LookupError::Database(err) => Failure::Database(err),
        ws_core::LookupError::Internal(what) => Failure::Internal(what),
        // The account standing signs nothing and has no work limit.
        ws_core::LookupError::HubKeyUnusable(_) => {
            Failure::Internal("an account standing lookup found a hub key unusable")
        }
        ws_core::LookupError::Busy => Failure::Internal("an account standing lookup was busy"),
    }
}

/// Step 0 of the lock order: locks the account's standing, and refuses a
/// deleted account.
async fn lock_standing(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    account: &AccountId,
) -> Result<(), Failure> {
    let standings = standing
        .lock_standing(conn, std::slice::from_ref(account))
        .await
        .map_err(lookup_failure)?;
    if standings.contains(&Standing::Deleted) {
        return Err(Failure::refuse(
            Code::AccountDeleted,
            "The hub deleted this account.",
        ));
    }
    Ok(())
}

/// Whether the hub deleted `account`, without locking.
async fn is_deleted(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    account: &AccountId,
) -> Result<bool, Failure> {
    let deleted = standing
        .deleted(conn, std::slice::from_ref(account))
        .await
        .map_err(lookup_failure)?;
    Ok(!deleted.is_empty())
}

fn to_db(secs: u64) -> Result<i64, Failure> {
    i64::try_from(secs).map_err(|_| Failure::Internal("time beyond the range of the database"))
}

fn from_db(secs: i64) -> Result<u64, Failure> {
    u64::try_from(secs).map_err(|_| Failure::Internal("negative time in the database"))
}

/// Begins a writing transaction at `READ COMMITTED`, see the module docs.
async fn begin(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// Begins a reading transaction: one snapshot for every query in it.
async fn begin_read(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// Reads the module clock: the larger of the system time from `env` and
/// the largest value stored so far. A caller that holds locks calls this
/// after it took them all. The reading is stored in the same transaction.
///
/// It locks the clock row first, with a `SELECT ... FOR UPDATE` that reads
/// only that row, and samples the system time only once it holds the lock.
/// A sample taken before a wait would be stale when the wait ends: another
/// writer may hold the row for a while, and a hold or the change limit may
/// end in the meantime. Then it stores the reading if the system time is
/// ahead. The row stays locked until the transaction ends, so writes pass
/// the clock one after the other, and a reading is never below a value
/// that was committed before it was taken.
pub(crate) async fn module_clock(conn: &mut PgConnection, env: &Env) -> Result<u64, Failure> {
    let stored: i64 = sqlx::query_scalar("SELECT value FROM profiles.clock FOR UPDATE")
        .fetch_one(&mut *conn)
        .await?;
    let system = to_db(env.now().as_secs())?;
    if system <= stored {
        return from_db(stored);
    }
    sqlx::query("UPDATE profiles.clock SET value = $1")
        .bind(system)
        .execute(&mut *conn)
        .await?;
    from_db(system)
}

/// The module clock for a read: the larger of the system time and the
/// stored value, and nothing is stored. A read acts on nothing, so it need
/// not be durable.
///
/// It is never below the stored value, so a read never shows a hold or the
/// change limit as still running when the stored clock already says it
/// ended. That would contradict the next write, which reads at least the
/// stored value. When the system time is ahead of the stored value, the
/// read may show a hold or the limit as ended a little earlier than a
/// write would see it, if the system time then goes back before that
/// write. Only storing every read would close that gap, and a read must
/// not write.
async fn read_clock(conn: &mut PgConnection, env: &Env) -> Result<u64, Failure> {
    let system = to_db(env.now().as_secs())?;
    let value: i64 = sqlx::query_scalar("SELECT GREATEST(value, $1) FROM profiles.clock")
        .bind(system)
        .fetch_one(&mut *conn)
        .await?;
    from_db(value)
}

type ProfileRow = (Vec<u8>, String, String, Option<String>, i64, i64);

/// A query for profiles, followed by `$where`.
macro_rules! select_profile {
    ($where:literal) => {
        concat!(
            "SELECT account, handle, display_name, bio, created_at, updated_at
             FROM profiles.profiles ",
            $where
        )
    };
}

fn profile_from_row(row: ProfileRow) -> Result<Profile, Failure> {
    let (account, handle, display_name, bio, created_at, updated_at) = row;
    Ok(Profile {
        account: text::account_from_db(&account)?,
        handle,
        display_name,
        bio,
        created_at: from_db(created_at)?,
        updated_at: from_db(updated_at)?,
    })
}

async fn load_profile(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<Profile>, Failure> {
    let row: Option<ProfileRow> = sqlx::query_as(select_profile!("WHERE account = $1"))
        .bind(&account.as_bytes()[..])
        .fetch_optional(&mut *conn)
        .await?;
    row.map(profile_from_row).transpose()
}

/// The profile whose handle is `handle`, or `None`. A held handle belongs
/// to no profile, so it finds nothing, exactly like a handle never used.
/// Neither does the handle of a deleted account, also before [`erase`]
/// removed its profile.
pub(crate) async fn by_handle(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    handle: &Handle,
) -> Result<Option<Profile>, Failure> {
    let mut conn = pool.acquire().await?;
    let row: Option<ProfileRow> = sqlx::query_as(select_profile!("WHERE handle = $1"))
        .bind(handle.as_str())
        .fetch_optional(&mut *conn)
        .await?;
    let Some(profile) = row.map(profile_from_row).transpose()? else {
        return Ok(None);
    };
    if is_deleted(&mut conn, standing, &profile.account).await? {
        return Ok(None);
    }
    Ok(Some(profile))
}

/// The profile of `account`, or `None`, also for a deleted account.
pub(crate) async fn by_account(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    account: &AccountId,
) -> Result<Option<Profile>, Failure> {
    let mut conn = pool.acquire().await?;
    if is_deleted(&mut conn, standing, account).await? {
        return Ok(None);
    }
    load_profile(&mut conn, account).await
}

/// The profile of `account` with what only the account sees, or `None`.
pub(crate) async fn own(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    account: &AccountId,
    env: &Env,
) -> Result<Option<OwnProfile>, Failure> {
    let mut tx = begin_read(pool).await?;
    if is_deleted(&mut tx, standing, account).await? {
        return Ok(None);
    }
    let now = read_clock(&mut tx, env).await?;
    let own = load_own(&mut tx, account, now).await?;
    tx.commit().await?;
    Ok(own)
}

/// [`own`] inside a transaction that already runs, with the clock reading
/// `now`. A write passes the reading it decided with, so its answer shows
/// the state its decision saw, never one from a later reading.
async fn load_own(
    conn: &mut PgConnection,
    account: &AccountId,
    now: u64,
) -> Result<Option<OwnProfile>, Failure> {
    let Some(profile) = load_profile(conn, account).await? else {
        return Ok(None);
    };
    let changed_at: Option<i64> =
        sqlx::query_scalar("SELECT handle_changed_at FROM profiles.accounts WHERE account = $1")
            .bind(&account.as_bytes()[..])
            .fetch_one(&mut *conn)
            .await?;
    let next_handle_change_at = changed_at
        .map(from_db)
        .transpose()?
        .map(|at| at.saturating_add(HANDLE_CHANGE_INTERVAL_SECS))
        .filter(|&next| next > now);
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT handle, held_until FROM profiles.handles
         WHERE account = $1 AND held_until > $2
         ORDER BY held_until, handle",
    )
    .bind(&account.as_bytes()[..])
    .bind(to_db(now)?)
    .fetch_all(&mut *conn)
    .await?;
    let held = rows
        .into_iter()
        .map(|(handle, held_until)| {
            Ok(Held {
                handle,
                held_until: from_db(held_until)?,
            })
        })
        .collect::<Result<_, Failure>>()?;
    Ok(Some(OwnProfile {
        profile,
        next_handle_change_at,
        held,
    }))
}

/// Locks the account's row, inserting it first if it is missing. Returns
/// whether this call inserted it, and the account's last handle change.
///
/// The `SELECT ... FOR UPDATE` reads only the row it locks.
async fn lock_account(
    conn: &mut PgConnection,
    account: &AccountId,
    insert: bool,
) -> Result<Option<(bool, Option<i64>)>, Failure> {
    let id = &account.as_bytes()[..];
    let inserted = if insert {
        sqlx::query("INSERT INTO profiles.accounts (account) VALUES ($1) ON CONFLICT DO NOTHING")
            .bind(id)
            .execute(&mut *conn)
            .await?
            .rows_affected()
            == 1
    } else {
        false
    };
    let row: Option<Option<i64>> = sqlx::query_scalar(
        "SELECT handle_changed_at FROM profiles.accounts WHERE account = $1 FOR UPDATE",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(row.map(|changed_at| (inserted, changed_at)))
}

/// The second key of the advisory lock of `handle`: its 32-bit FNV-1a hash.
/// The key only has to be the same for the same handle. When two handles
/// share a key, their writers wait for each other, which is safe.
pub(crate) fn handle_key(handle: &str) -> i32 {
    let hash = handle.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    });
    i32::from_ne_bytes(hash.to_ne_bytes())
}

/// Takes the advisory locks of `handles` for the rest of the transaction,
/// in the order of their keys, so two writers that need the same two
/// handles never wait for each other in a cycle. Every path that creates,
/// releases or deletes a handle row takes the lock of that handle first,
/// except the cleanup, which only tries it, see [`clean_up`].
async fn lock_handles(conn: &mut PgConnection, handles: &[&str]) -> Result<(), Failure> {
    let mut keys: Vec<i32> = handles.iter().map(|handle| handle_key(handle)).collect();
    keys.sort_unstable();
    keys.dedup();
    for key in keys {
        sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
            .bind(HANDLE_LOCK_CLASS)
            .bind(key)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

/// Locks the row of a handle that the account holds or uses.
async fn lock_handle(conn: &mut PgConnection, handle: &str) -> Result<(), Failure> {
    let locked: Option<i32> =
        sqlx::query_scalar("SELECT 1 FROM profiles.handles WHERE handle = $1 FOR UPDATE")
            .bind(handle)
            .fetch_optional(&mut *conn)
            .await?;
    locked
        .map(|_| ())
        .ok_or(Failure::Internal("the profile's handle has no row"))
}

/// The row of a handle a write wants to take, locked.
enum Claim {
    /// The handle had no row. This transaction inserted one for the
    /// account, and the inserted row is the lock.
    Inserted,
    /// The handle has a row, now locked: who owns it, and until when it is
    /// held, or `None` if it is in use.
    Existing {
        owner: Option<Vec<u8>>,
        held_until: Option<i64>,
    },
}

/// Inserts the row of `handle` for `account`, or locks the row that
/// exists. The caller holds the handle's advisory lock, see
/// [`lock_handles`], so no other write inserts or deletes the row between
/// the two statements. The lock statement reads only the row it locks.
async fn claim_handle(
    conn: &mut PgConnection,
    handle: &str,
    account: &AccountId,
    env: &Env,
) -> Result<Claim, Failure> {
    let inserted = sqlx::query(
        "INSERT INTO profiles.handles (handle, account, held_until) VALUES ($1, $2, NULL)
         ON CONFLICT (handle) DO NOTHING",
    )
    .bind(handle)
    .bind(&account.as_bytes()[..])
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if inserted == 1 {
        return Ok(Claim::Inserted);
    }
    hook!(env, ClaimConflicted);
    let row: Option<(Option<Vec<u8>>, Option<i64>)> = sqlx::query_as(
        "SELECT account, held_until FROM profiles.handles WHERE handle = $1 FOR UPDATE",
    )
    .bind(handle)
    .fetch_optional(&mut *conn)
    .await?;
    row.map(|(owner, held_until)| Claim::Existing { owner, held_until })
        .ok_or(Failure::Internal("a handle row vanished under its lock"))
}

/// Deletes up to [`CLEANUP_BATCH`] rows of holds that ended by the stored
/// clock value, except the rows of `keep`, which this transaction locked.
/// An ended hold still links an old handle to its account, so it does not
/// stay longer than it has to.
///
/// The stored value is read before the write samples its own reading in
/// [`module_clock`], so a hold that ends between the two is left for a
/// later write.
///
/// It never waits. It locks the rows of ended holds in the order of their
/// end and handle with `SKIP LOCKED`, so rows that another transaction
/// locked, such as rows another cleanup is deleting, do not fill the
/// batch. Then it tries the advisory lock of each handle. It skips a
/// handle whose lock another write holds, since that write may have seen
/// the row and count on it, and keeps that row locked until it ends. If it
/// skipped rows of a full page, it pages on after the last row, at most
/// [`CLEANUP_PAGES`] pages in all. If other writes hold the handle lock of
/// every row on all of these pages, this cleanup deletes nothing and the
/// next one starts at the same rows. This requires other transactions to
/// hold the advisory lock keys for all rows on those pages, and those
/// locks are released when the transactions end.
///
/// A row it locked stays as it was: every write that changes a handle row
/// locks it first. When Postgres locks a row that changed after the
/// statement began, it checks the conditions again on the new version, so
/// a hold that was taken over in the meantime is not deleted.
async fn clean_up(conn: &mut PgConnection, keep: &[&str]) -> Result<(), Failure> {
    let keep: Vec<String> = keep.iter().map(|&handle| handle.to_owned()).collect();
    let stored: i64 = sqlx::query_scalar("SELECT value FROM profiles.clock")
        .fetch_one(&mut *conn)
        .await?;
    let mut after: Option<(i64, String)> = None;
    let mut left = CLEANUP_BATCH;
    for _ in 0..CLEANUP_PAGES {
        let rows: Vec<(String, i64)> = sqlx::query_as(
            "SELECT handle, held_until FROM profiles.handles
             WHERE held_until <= $1 AND NOT (handle = ANY($2))
               AND ($3::bigint IS NULL OR (held_until, handle) > ($3, $4::text))
             ORDER BY held_until, handle
             LIMIT $5
             FOR UPDATE SKIP LOCKED",
        )
        .bind(stored)
        .bind(&keep)
        .bind(after.as_ref().map(|(until, _)| *until))
        .bind(after.as_ref().map(|(_, handle)| handle.as_str()))
        .bind(left)
        .fetch_all(&mut *conn)
        .await?;
        let Some((last, until)) = rows.last() else {
            return Ok(());
        };
        let full = i64::try_from(rows.len()).is_ok_and(|n| n == left);
        after = Some((*until, last.clone()));
        let handles: Vec<String> = rows.into_iter().map(|(handle, _)| handle).collect();
        let keys: Vec<i32> = handles.iter().map(|handle| handle_key(handle)).collect();
        let free: Vec<String> = sqlx::query_scalar(
            "SELECT c.handle FROM unnest($1::text[], $2::int4[]) AS c (handle, key)
             WHERE pg_try_advisory_xact_lock($3, c.key)",
        )
        .bind(&handles)
        .bind(&keys)
        .bind(HANDLE_LOCK_CLASS)
        .fetch_all(&mut *conn)
        .await?;
        if !free.is_empty() {
            sqlx::query("DELETE FROM profiles.handles WHERE handle = ANY($1)")
                .bind(&free)
                .execute(&mut *conn)
                .await?;
        }
        let skipped = free.len() < handles.len();
        left -= i64::try_from(free.len())
            .map_err(|_| Failure::Internal("a cleanup page beyond the range of i64"))?;
        if !full || !skipped || left <= 0 {
            return Ok(());
        }
    }
    Ok(())
}

fn too_soon(next: u64) -> Failure {
    let mut failure = Failure::refuse(
        Code::HandleChangeTooSoon,
        format!(
            "The handle changed less than 14 days ago. It can change again at {next} seconds \
             since the Unix epoch, see Retry-After."
        ),
    )
    .at(Field::Handle.pointer());
    if let Failure::Refused(refusal) = &mut failure {
        refusal.retry_at = Some(next);
    }
    failure
}

/// Creates or replaces the profile of `account`. Returns what changed and
/// the profile as its account sees it.
///
/// A handle other than the profile's current one is a handle change. It
/// is refused if the handle is reserved, in use by another account, or
/// held for another account, or if the account changed its handle less
/// than [`HANDLE_CHANGE_INTERVAL_SECS`] ago. The first handle an account
/// ever takes is not a change. A change holds the old handle for the
/// account for [`HOLD_SECS`].
///
/// Publishes `profiles.profile_created` or `profiles.profile_updated` in
/// the same transaction. A refusal rolls everything back, so it leaves
/// nothing behind, no event either.
pub(crate) async fn put(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    account: &AccountId,
    new: &NewProfile,
    env: &Env,
) -> Result<(Saved, OwnProfile), Failure> {
    let mut tx = begin(pool).await?;
    lock_standing(&mut tx, standing, account).await?;
    let (first, changed_at) = lock_account(&mut tx, account, true)
        .await?
        .ok_or(Failure::Internal("an inserted account row is missing"))?;
    hook!(env, AccountLocked);
    let current = load_profile(&mut tx, account).await?;
    let target = new.handle.as_str();
    let current_handle = current.as_ref().map(|profile| profile.handle.as_str());
    let is_change = current_handle != Some(target);
    if is_change && is_reserved(target) {
        return Err(Failure::refuse(
            Code::HandleReserved,
            "This handle is reserved. Nobody can take it.",
        )
        .at(Field::Handle.pointer()));
    }

    // Lock the handles by key, then their rows in sorted order, see the
    // module docs.
    let mut rows: Vec<&str> = [Some(target), current_handle.filter(|&h| h != target)]
        .into_iter()
        .flatten()
        .collect();
    lock_handles(&mut tx, &rows).await?;
    rows.sort_unstable();
    let mut claim = None;
    for &handle in &rows {
        if handle == target {
            claim = Some(claim_handle(&mut tx, handle, account, env).await?);
        } else {
            lock_handle(&mut tx, handle).await?;
        }
    }
    let claim = claim.ok_or(Failure::Internal("the target handle was not claimed"))?;
    clean_up(&mut tx, &rows).await?;
    let now = module_clock(&mut tx, env).await?;
    hook!(env, ClockRead);

    if is_change
        && !first
        && let Some(at) = changed_at
    {
        let next = from_db(at)?.saturating_add(HANDLE_CHANGE_INTERVAL_SECS);
        if now < next {
            return Err(too_soon(next));
        }
    }
    if let Claim::Existing { owner, held_until } = &claim {
        // A hold whose account the hub deleted has no owner, and counts as
        // another account's hold.
        if owner.as_deref() == Some(&account.as_bytes()[..]) {
            if !is_change && held_until.is_some() {
                return Err(Failure::Internal("the profile's handle is marked held"));
            }
        } else {
            match held_until {
                None => {
                    return Err(Failure::refuse(
                        Code::HandleTaken,
                        "Another profile uses this handle.",
                    )
                    .at(Field::Handle.pointer()));
                }
                Some(until) if now < from_db(*until)? => {
                    return Err(Failure::refuse(
                        Code::HandleHeld,
                        "This handle was given up recently and is held for its former \
                         account. Try another one.",
                    )
                    .at(Field::Handle.pointer()));
                }
                Some(_) => {}
            }
        }
    }

    let id = &account.as_bytes()[..];
    let at = to_db(now)?;
    if is_change {
        // Take the handle: a new row, an ended hold of another account, or
        // a hold of this account.
        sqlx::query(
            "UPDATE profiles.handles SET account = $2, held_until = NULL WHERE handle = $1",
        )
        .bind(target)
        .bind(id)
        .execute(&mut *tx)
        .await?;
        if !first {
            sqlx::query("UPDATE profiles.accounts SET handle_changed_at = $2 WHERE account = $1")
                .bind(id)
                .bind(at)
                .execute(&mut *tx)
                .await?;
        }
    }
    let bio = new.bio.as_ref().map(Bio::as_str);
    let saved = match &current {
        None => {
            sqlx::query(
                "INSERT INTO profiles.profiles
                     (account, handle, display_name, bio, created_at, updated_at)
                 VALUES ($1, $2, $3, $4, $5, $5)",
            )
            .bind(id)
            .bind(target)
            .bind(new.display_name.as_str())
            .bind(bio)
            .bind(at)
            .execute(&mut *tx)
            .await?;
            let mut changed = vec![ProfileField::Handle, ProfileField::DisplayName];
            if bio.is_some() {
                changed.push(ProfileField::Bio);
            }
            publish(
                &mut tx,
                &ProfileCreated {
                    account: text::hex(account.as_bytes()),
                    handle: target.to_owned(),
                    changed,
                },
            )
            .await
            .map_err(publish_failed)?;
            Saved::Created
        }
        Some(old) => {
            let mut changed = Vec::new();
            if is_change {
                changed.push(ProfileField::Handle);
            }
            if old.display_name != new.display_name.as_str() {
                changed.push(ProfileField::DisplayName);
            }
            if old.bio.as_deref() != bio {
                changed.push(ProfileField::Bio);
            }
            if changed.is_empty() {
                Saved::Unchanged
            } else {
                sqlx::query(
                    "UPDATE profiles.profiles
                     SET handle = $2, display_name = $3, bio = $4, updated_at = $5
                     WHERE account = $1",
                )
                .bind(id)
                .bind(target)
                .bind(new.display_name.as_str())
                .bind(bio)
                .bind(at)
                .execute(&mut *tx)
                .await?;
                if is_change {
                    hold(&mut tx, &old.handle, now).await?;
                }
                publish(
                    &mut tx,
                    &ProfileUpdated {
                        account: text::hex(account.as_bytes()),
                        handle: target.to_owned(),
                        changed,
                    },
                )
                .await
                .map_err(publish_failed)?;
                Saved::Updated
            }
        }
    };
    let own = load_own(&mut tx, account, now)
        .await?
        .ok_or(Failure::Internal("a saved profile is missing"))?;
    if saved != Saved::Unchanged {
        hook!(env, ChangeRecorded);
    }
    tx.commit().await?;
    Ok((saved, own))
}

/// Marks `handle` held for its account until `now` plus [`HOLD_SECS`].
async fn hold(conn: &mut PgConnection, handle: &str, now: u64) -> Result<(), Failure> {
    sqlx::query("UPDATE profiles.handles SET held_until = $2 WHERE handle = $1")
        .bind(handle)
        .bind(to_db(now.saturating_add(HOLD_SECS))?)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

fn publish_failed(error: ws_core::Error) -> Failure {
    match error {
        ws_core::Error::Database(err) => Failure::Database(err),
        _ => Failure::Internal("an event could not be published"),
    }
}

/// Deletes the profile of `account` and holds its handle for the account
/// for [`HOLD_SECS`], as a handle change would. Publishes
/// `profiles.profile_deleted` in the same transaction. Returns `false` if
/// the account has no profile.
pub(crate) async fn delete(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    account: &AccountId,
    env: &Env,
) -> Result<bool, Failure> {
    let mut tx = begin(pool).await?;
    lock_standing(&mut tx, standing, account).await?;
    if lock_account(&mut tx, account, false).await?.is_none() {
        return Ok(false);
    }
    hook!(env, AccountLocked);
    let Some(profile) = load_profile(&mut tx, account).await? else {
        return Ok(false);
    };
    lock_handles(&mut tx, &[profile.handle.as_str()]).await?;
    lock_handle(&mut tx, &profile.handle).await?;
    clean_up(&mut tx, &[profile.handle.as_str()]).await?;
    let now = module_clock(&mut tx, env).await?;
    sqlx::query("DELETE FROM profiles.profiles WHERE account = $1")
        .bind(&account.as_bytes()[..])
        .execute(&mut *tx)
        .await?;
    hold(&mut tx, &profile.handle, now).await?;
    publish(
        &mut tx,
        &ProfileDeleted {
            account: text::hex(account.as_bytes()),
        },
    )
    .await
    .map_err(publish_failed)?;
    hook!(env, ChangeRecorded);
    tx.commit().await?;
    Ok(true)
}

/// Removes what the module keeps about a deleted account: its profile, its
/// row in `accounts`, and its link to every handle. Each handle it used or
/// held becomes a hold for no account: the profile's handle for
/// [`HOLD_SECS`] from now, a held handle until its hold ends. A hold that
/// ended goes. Publishes nothing.
///
/// Idempotent: once the account's row is gone, it finds nothing to do.
/// Takes the locks of the module's order, steps 1 to 5.
pub(crate) async fn erase(pool: &PgPool, account: &AccountId, env: &Env) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    if lock_account(&mut tx, account, false).await?.is_none() {
        return Ok(());
    }
    let id = &account.as_bytes()[..];
    let handles: Vec<String> =
        sqlx::query_scalar("SELECT handle FROM profiles.handles WHERE account = $1")
            .bind(id)
            .fetch_all(&mut *tx)
            .await?;
    let mut rows: Vec<&str> = handles.iter().map(String::as_str).collect();
    lock_handles(&mut tx, &rows).await?;
    rows.sort_unstable();
    for &handle in &rows {
        lock_handle(&mut tx, handle).await?;
    }
    clean_up(&mut tx, &rows).await?;
    let now = to_db(module_clock(&mut tx, env).await?)?;
    let hold_until = to_db(from_db(now)?.saturating_add(HOLD_SECS))?;
    sqlx::query("DELETE FROM profiles.profiles WHERE account = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    sqlx::query("DELETE FROM profiles.handles WHERE account = $1 AND held_until <= $2")
        .bind(id)
        .bind(now)
        .execute(&mut *tx)
        .await?;
    sqlx::query(
        "UPDATE profiles.handles SET account = NULL, held_until = coalesce(held_until, $2)
         WHERE account = $1",
    )
    .bind(id)
    .bind(hold_until)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM profiles.accounts WHERE account = $1")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(())
}

// Search.

/// The sort orders a search caller may choose.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchSort {
    /// Newest profile first, by `created_at` descending then `account`
    /// descending.
    Newest,
    /// By handle from a to z.
    HandleAsc,
}

/// A cursor into a search result, one variant per sort order. Each
/// variant holds only values that are valid for their position: a
/// non-negative time, an account id or a handle that passes the field
/// rules. Any other byte sequence is refused at decode time.
#[derive(Debug, Clone)]
pub(crate) enum SearchCursor {
    /// After this `(created_at, account)` pair, newest first.
    Newest { created_at: u64, account: AccountId },
    /// After this handle, A to Z.
    HandleAsc { handle: Handle },
}

impl SearchCursor {
    /// Encodes the cursor as lowercase hex.
    pub(crate) fn encode(&self) -> String {
        let mut bytes = Vec::with_capacity(48);
        match self {
            Self::Newest {
                created_at,
                account,
            } => {
                bytes.push(0x01);
                let db = i64::try_from(*created_at).unwrap_or(i64::MAX);
                bytes.extend_from_slice(&db.to_be_bytes());
                bytes.extend_from_slice(account.as_bytes());
            }
            Self::HandleAsc { handle } => {
                let h = handle.as_str().as_bytes();
                bytes.push(0x02);
                bytes.push(u8::try_from(h.len()).unwrap_or(30));
                bytes.extend_from_slice(h);
            }
        }
        text::hex(&bytes)
    }

    /// Decodes a hex cursor of `sort`. Returns `None` for any value
    /// that cannot be a cursor: wrong kind byte, negative time, bytes
    /// that are not a valid handle, or a truncated input.
    pub(crate) fn decode(hex: &[u8], sort: SearchSort) -> Option<Self> {
        let bytes = text::parse_hex_vec(hex)?;
        match sort {
            SearchSort::Newest => {
                if bytes.len() != 25 || bytes[0] != 0x01 {
                    return None;
                }
                let raw = i64::from_be_bytes(bytes[1..9].try_into().ok()?);
                let created_at = u64::try_from(raw).ok()?;
                let account: [u8; 16] = bytes[9..25].try_into().ok()?;
                Some(Self::Newest {
                    created_at,
                    account: AccountId::from_bytes(account),
                })
            }
            SearchSort::HandleAsc => {
                if bytes.len() < 3 || bytes[0] != 0x02 {
                    return None;
                }
                let handle_len = bytes[1];
                if usize::from(handle_len) != bytes.len().checked_sub(2)? || handle_len > 30 {
                    return None;
                }
                let text = std::str::from_utf8(&bytes[2..]).ok()?;
                let handle = Handle::parse(text).ok()?;
                Some(Self::HandleAsc { handle })
            }
        }
    }
}

/// A page of search results.
pub(crate) struct SearchPage {
    pub(crate) profiles: Vec<Profile>,
    pub(crate) next: Option<SearchCursor>,
}

/// The largest page a search returns.
pub(crate) const MAX_SEARCH_PAGE: u32 = 50;

/// The default page size.
pub(crate) const DEFAULT_SEARCH_PAGE: u32 = 20;

/// The shortest query the search accepts, in characters.
pub(crate) const MIN_QUERY_LEN: usize = 2;

/// The longest query the search accepts, in characters.
pub(crate) const MAX_QUERY_LEN: usize = 100;

/// How many fetch rounds the search runs before it stops. Each round
/// reads at most `limit + 1` rows and one batch standing call. With the
/// maximum limit of 50 and 10 rounds the bound is 510 rows and 10
/// batch calls per request.
const MAX_SEARCH_ROUNDS: usize = 10;

/// Whether `query` can start a handle: ASCII only, starts with a
/// letter or digit, and every character is in the handle alphabet.
fn can_be_handle_prefix(query: &str) -> bool {
    let bytes = query.as_bytes();
    bytes.first().is_some_and(u8::is_ascii_alphanumeric)
        && bytes
            .iter()
            .all(|&b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'.')
}

/// Searches profiles whose handle starts with `query` or whose display
/// name contains every word of `query` as a word prefix, without regard
/// to case. Deleted accounts are excluded in a bounded loop of at most
/// [`MAX_SEARCH_ROUNDS`] fetches.
pub(crate) async fn search(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    query: &str,
    sort: SearchSort,
    after: Option<SearchCursor>,
    limit: u32,
) -> Result<SearchPage, Failure> {
    let handle_prefix = query.to_ascii_lowercase();
    let run_handle = can_be_handle_prefix(&handle_prefix);
    let mut conn = pool.acquire().await?;

    let (name_tsquery, lexemes) = build_name_tsquery(&mut conn, query).await?;
    if lexemes > MAX_LEXEMES {
        return Err(Failure::refuse(
            Code::Malformed,
            format!("The query must have at most {MAX_LEXEMES} terms."),
        ));
    }

    let limit_usize = usize::try_from(limit).unwrap_or(usize::MAX);
    let target = limit_usize.saturating_add(1);
    let min_fetch = i64::try_from(target).unwrap_or(i64::MAX);
    let mut live: Vec<Profile> = Vec::new();
    let mut cursor = after;
    let mut exhausted = false;

    for _ in 0..MAX_SEARCH_ROUNDS {
        let need = i64::try_from(target.saturating_sub(live.len())).unwrap_or(i64::MAX);
        if need <= 0 {
            break;
        }
        let fetch = need.max(min_fetch);

        let rows: Vec<ProfileRow> = fetch_search_page(
            &mut conn,
            if run_handle { &handle_prefix } else { "" },
            &name_tsquery,
            sort,
            cursor.as_ref(),
            fetch,
        )
        .await?;

        let fetched = rows.len();

        if let Some(last) = rows.last() {
            cursor = Some(cursor_of_row(last, sort)?);
        }

        let accounts: Vec<AccountId> = rows
            .iter()
            .map(|r| text::account_from_db(&r.0))
            .collect::<Result<_, _>>()?;
        let deleted = standing
            .deleted(&mut conn, &accounts)
            .await
            .map_err(lookup_failure)?;

        for row in rows {
            let profile = profile_from_row(row)?;
            if !deleted.contains(&profile.account) {
                live.push(profile);
            }
        }

        if i64::try_from(fetched).unwrap_or(0) < fetch {
            exhausted = true;
            break;
        }
    }

    let has_more = live.len() > limit_usize;
    if has_more {
        live.truncate(limit_usize);
    }

    // A full page comes first: the rows cut off above must be read
    // again, also when the last fetch reached the end of the matches.
    let next = if has_more {
        live.last()
            .map(|p| cursor_of_row_from_profile(p, sort))
            .transpose()?
    } else if exhausted {
        None
    } else {
        cursor
    };

    Ok(SearchPage {
        profiles: live,
        next,
    })
}

/// Fetches one page of raw rows for a search, using a UNION of the
/// handle-prefix branch and the display-name branch so each can use
/// its own index. Planned per call so that the planner sees the actual
/// parameter values and picks the right index.
async fn fetch_search_page(
    conn: &mut sqlx::pool::PoolConnection<Postgres>,
    handle_prefix: &str,
    name_tsquery: &str,
    sort: SearchSort,
    after: Option<&SearchCursor>,
    limit: i64,
) -> Result<Vec<ProfileRow>, Failure> {
    match sort {
        SearchSort::Newest => {
            let (after_created, after_account) = match after {
                Some(SearchCursor::Newest {
                    created_at,
                    account,
                }) => (Some(to_db(*created_at)?), Some(account.as_bytes().to_vec())),
                _ => (None, None),
            };
            Ok(sqlx::query_as(
                "(SELECT p.account, p.handle, p.display_name, p.bio, \
                         p.created_at, p.updated_at \
                  FROM profiles.profiles p \
                  WHERE $1 <> '' AND p.handle ^@ $1 \
                    AND ($3::bigint IS NULL \
                         OR (p.created_at, p.account) < ($3, $4::bytea)) \
                  ORDER BY p.created_at DESC, p.account DESC \
                  LIMIT $5) \
                 UNION \
                 (SELECT p.account, p.handle, p.display_name, p.bio, \
                         p.created_at, p.updated_at \
                  FROM profiles.profiles p \
                  WHERE $2 <> '' \
                    AND to_tsvector('simple', p.display_name) @@ $2::tsquery \
                    AND ($3::bigint IS NULL \
                         OR (p.created_at, p.account) < ($3, $4::bytea)) \
                  ORDER BY p.created_at DESC, p.account DESC \
                  LIMIT $5) \
                 ORDER BY created_at DESC, account DESC \
                 LIMIT $5",
            )
            .bind(handle_prefix)
            .bind(name_tsquery)
            .bind(after_created)
            .bind(after_account)
            .bind(limit)
            .persistent(false)
            .fetch_all(&mut **conn)
            .await?)
        }
        SearchSort::HandleAsc => {
            let after_handle = match after {
                Some(SearchCursor::HandleAsc { handle }) => Some(handle.as_str().to_owned()),
                _ => None,
            };
            Ok(sqlx::query_as(
                "(SELECT p.account, p.handle, p.display_name, p.bio, \
                         p.created_at, p.updated_at \
                  FROM profiles.profiles p \
                  WHERE $1 <> '' AND p.handle ^@ $1 \
                    AND ($3::text IS NULL OR p.handle > $3) \
                  ORDER BY p.handle ASC \
                  LIMIT $4) \
                 UNION \
                 (SELECT p.account, p.handle, p.display_name, p.bio, \
                         p.created_at, p.updated_at \
                  FROM profiles.profiles p \
                  WHERE $2 <> '' \
                    AND to_tsvector('simple', p.display_name) @@ $2::tsquery \
                    AND ($3::text IS NULL OR p.handle > $3) \
                  ORDER BY p.handle ASC \
                  LIMIT $4) \
                 ORDER BY handle ASC \
                 LIMIT $4",
            )
            .bind(handle_prefix)
            .bind(name_tsquery)
            .bind(after_handle)
            .bind(limit)
            .persistent(false)
            .fetch_all(&mut **conn)
            .await?)
        }
    }
}

/// Builds the cursor from a live profile, for the answer's next cursor.
fn cursor_of_row_from_profile(p: &Profile, sort: SearchSort) -> Result<SearchCursor, Failure> {
    Ok(match sort {
        SearchSort::Newest => SearchCursor::Newest {
            created_at: p.created_at,
            account: p.account,
        },
        SearchSort::HandleAsc => SearchCursor::HandleAsc {
            handle: Handle::parse(&p.handle)
                .map_err(|_| Failure::Internal("a stored handle does not parse"))?,
        },
    })
}

/// Builds the cursor from a raw database row, for advancing through
/// pages in the deletion-filtering loop.
fn cursor_of_row(row: &ProfileRow, sort: SearchSort) -> Result<SearchCursor, Failure> {
    let (account_bytes, handle, _, _, created_at, _) = row;
    Ok(match sort {
        SearchSort::Newest => SearchCursor::Newest {
            created_at: from_db(*created_at)?,
            account: text::account_from_db(account_bytes)?,
        },
        SearchSort::HandleAsc => SearchCursor::HandleAsc {
            handle: Handle::parse(handle)
                .map_err(|_| Failure::Internal("a stored handle does not parse"))?,
        },
    })
}

/// The most lexemes the search accepts. A single word without spaces
/// can produce many lexemes (a URL, for example), so the word count
/// alone does not bound the tsquery size.
pub(crate) const MAX_LEXEMES: usize = 8;

/// Builds a tsquery from the lexemes Postgres's `simple` parser finds
/// in `query`. Each lexeme is quoted with `quote_literal` so that no
/// character inside it is read as tsquery syntax. Lexemes of one
/// character are left out of the name search. Returns the tsquery for
/// the name branch (empty when no lexeme of two or more characters
/// remains) and how many lexemes the parser found.
async fn build_name_tsquery(
    conn: &mut sqlx::pool::PoolConnection<Postgres>,
    query: &str,
) -> Result<(String, usize), Failure> {
    let row: Option<(Option<String>, i64)> = sqlx::query_as(
        // internal count: how many lexemes the parser found, to bound the
        // tsquery size; never leaves the module.
        "SELECT string_agg(quote_literal(lexeme) || ':*', ' & ' \
                ORDER BY lexeme) \
                FILTER (WHERE length(lexeme) >= 2), \
                count(*) \
         FROM unnest(to_tsvector('simple', $1))",
    )
    .bind(query)
    .persistent(false)
    .fetch_optional(&mut **conn)
    .await?;

    match row {
        Some((tsq, n)) => Ok((tsq.unwrap_or_default(), usize::try_from(n).unwrap_or(0))),
        None => Ok((String::new(), 0)),
    }
}

// The account export.

/// How many held handles one export query reads at most.
const EXPORT_PAGE: i64 = 100;

/// The account's row in `accounts`: when it last changed its handle.
pub(crate) async fn export_account(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<Option<u64>>, Failure> {
    let row: Option<Option<i64>> =
        sqlx::query_scalar("SELECT handle_changed_at FROM profiles.accounts WHERE account = $1")
            .bind(&account.as_bytes()[..])
            .fetch_optional(&mut *conn)
            .await?;
    row.map(|at| at.map(from_db).transpose()).transpose()
}

/// The account's profile, if it has one.
pub(crate) async fn export_profile(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<Profile>, Failure> {
    load_profile(conn, account).await
}

/// One page of the handles held for the account, ended or not, after the
/// handle `after`, in handle order.
pub(crate) async fn export_holds(
    conn: &mut PgConnection,
    account: &AccountId,
    after: &str,
) -> Result<Vec<Held>, Failure> {
    let rows: Vec<(String, i64)> = sqlx::query_as(
        "SELECT handle, held_until FROM profiles.handles
         WHERE account = $1 AND held_until IS NOT NULL AND handle > $2
         ORDER BY handle LIMIT $3",
    )
    .bind(&account.as_bytes()[..])
    .bind(after)
    .bind(EXPORT_PAGE)
    .fetch_all(&mut *conn)
    .await?;
    rows.into_iter()
        .map(|(handle, held_until)| {
            Ok(Held {
                handle,
                held_until: from_db(held_until)?,
            })
        })
        .collect()
}

/// [`EXPORT_PAGE`] as a length.
pub(crate) fn export_page_len() -> usize {
    usize::try_from(EXPORT_PAGE).unwrap_or(usize::MAX)
}
