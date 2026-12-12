//! The state store on Postgres.
//!
//! # Transactions and locks
//!
//! Every transaction starts with `SET TRANSACTION ISOLATION LEVEL READ
//! COMMITTED` and `SET LOCAL synchronous_commit TO on`, whatever the
//! server or pool defaults are. Read committed is the level the lock rule
//! of section 10.3 needs: each statement sees what other transactions
//! committed before it started, so a statement that runs after a lock was
//! granted sees every change the previous holder of the lock made,
//! including its provider clock reading. Synchronous commit makes each
//! step durable before it returns, as section 10.3 requires before the
//! next step.
//!
//! The locks:
//!
//! - The grant id lock is a transaction-scoped advisory lock keyed by the
//!   grant id, see [`lock_grant`]. It exists before the record does, so a
//!   reservation and a release of the same grant id are ordered even while
//!   the reserving transaction has not committed its insert. Every step
//!   that section 10.3 says takes the grant id lock takes it in its first
//!   statement, before any statement that reads or writes the record. Each
//!   of those steps then also locks the record's row, if it exists, by the
//!   statement that reads or changes it.
//! - Restart recovery deletes every reserved record in one statement. It
//!   takes no advisory lock: it takes the row locks, and every other step
//!   that touches an existing record holds that row's lock until it
//!   commits, so the two are ordered by the row.
//! - The content id lock is the row of `objects`. A step that may create
//!   a retain until inserts the row if it is missing and then locks it
//!   with `SELECT ... FOR UPDATE`. A step that only removes locks the
//!   existing row.
//! - The grant record row. Besides the steps that hold the grant id lock,
//!   step 2 ([`StateStore::make_servable`]) and the discard of a staged
//!   generation ([`StateStore::discard_generation`]) lock the row of the
//!   completed record, after the content id lock, with a statement that
//!   reads only that row. Its `pending` flag is the durable disposition
//!   of the staged generation: both steps change it in the same
//!   transaction as the attach or the listing, and change nothing once
//!   it is false. So two sequences that handle the same pending record
//!   decide its generation once.
//!
//! - The account lock is a transaction-scoped advisory lock keyed by the
//!   account, see [`lock_account`]. Only the reservation step takes it,
//!   after the grant id lock and before the provider clock row, when the
//!   account has limits. While it holds it, the step runs only plain
//!   reads, so no holder of an account lock waits for another lock but
//!   the clock row.
//!
//! - The owner row. A store that holds a claim (see
//!   [`PgStateStore::claim`]) locks the row of `provider_owner` in share
//!   mode in the first statement of every transaction, before any lock
//!   below. Only a claim locks it exclusively, in a transaction that takes
//!   no other lock, so it orders nothing else.
//!
//! The order is: the owner row of a claimed store, then the grant id lock,
//! then the account lock, then content id locks in ascending order, then
//! the grant record row, then the provider clock row. No step
//! holds a grant id lock and a content id lock together, and a grant id
//! lock is always the first lock of its transaction after the owner row,
//! which only a claim waits for, so two grant ids
//! whose advisory keys collide only wait for each other. No step that
//! holds a grant record row waits for a content id lock: the steps that
//! hold the grant id lock take no content id lock at all. And no step
//! waits for a grant record row while it holds the clock row: each step
//! that locks a record row locks it before the clock row, and after the
//! clock read it changes only that row.
//!
//! The provider clock row is the last lock. Every step that acts on a
//! clock reading locks it after its other locks, with `SELECT ... FOR
//! UPDATE`, and samples the system time only once it holds it. So no step
//! acts on a system time sampled before a lock wait. The clock row is the
//! last row any transaction locks, content id locks are taken in
//! ascending order, and no step that holds the clock row waits for a row
//! another step may hold while it waits for the clock row, so the locks
//! cannot deadlock. The cost: steps that act on a reading run one at a
//! time while they hold the clock row, from the clock read to their
//! commit.
//!
//! A statement takes its snapshot before it waits for a row lock, and
//! after the wait Postgres checks again only the row it locked. So every
//! statement that can wait for a lock (`FOR UPDATE`, `FOR SHARE`,
//! `UPDATE`, `DELETE`, `INSERT ... ON CONFLICT`) reads only the row it
//! locks: no join, no subquery, no other row. Everything else a step
//! needs, it reads in a later statement, once the lock is held.
//!
//! # The backend fence
//!
//! Postgres releases every lock of a session when the session ends, also
//! in the middle of a step. A step that does work outside the database
//! while it holds a lock, such as creating a staged file, can then go on
//! after another step took the lock. The backend fence of a generation
//! (see [`StorageBackend`](crate::StorageBackend)) does not depend on the
//! session, and the staging step uses it: it takes the grant id lock and
//! the record's row lock, waits for the fence, confirms with a read that
//! waits for no lock that its session is still there, and creates the
//! file while it holds the fence. Every deletion of a generation's bytes
//! waits for the fence first.
//!
//! The confirming read alone leaves a gap: the session can end after
//! the read and before the creation ran, and a removal could then list
//! the generation before the file exists. So the two steps that list the
//! staged generation of a reserved record while uploads run, the release
//! and record removal, take the fence after their database locks and
//! hold it until they committed. A creation then ends before the listing
//! commits, and none starts after it: a staging step that gets the fence
//! later finds the record gone in its confirming read, or its session
//! gone. A release waits for the fence. Record removal never does, see
//! below. Restart recovery deletes reserved records without the fence; it
//! runs before the provider takes uploads and while no other process
//! does (see `Provider::recover`), so no creation runs then.
//!
//! The rule: while a sequence holds a fence, it waits for no database
//! lock. It runs at most plain reads, which lock nothing, and a commit. A
//! sequence that waits for a fence while it holds database locks is the
//! staging step or a release, and no fence holder waits for any of those
//! locks. So no cycle exists: every fence holder goes on
//! without a database lock and releases the fence. The sequences that
//! hold a fence:
//!
//! - the staging step, from its confirming read to the end of the
//!   creation; the read runs on the step's own connection;
//! - a release or a record removal of a reserved record, from the listing
//!   to the commit, on the step's own connection.
//!
//!   Record removal holds the clock row, and every step that acts on a
//!   reading waits for that row. Fences are striped, so the fence can be
//!   held by the unlink or the directory sync of another generation. So
//!   record removal never waits for the fence: it takes it only if it is
//!   free, and otherwise rolls back and reports the record busy. The
//!   sweep then waits for the fence outside any transaction, releases it,
//!   and tries the removal once more with fresh checks; a record that is
//!   busy again stays for the next sweep.
//!
//!   A release waits for the fence. A release can wait for the current
//!   fence holder and any waiters ahead of it on the same fence stripe.
//!   During that wait, it holds the grant id lock and the grant record
//!   row, leaving the provider clock available to other steps.
//! - the deletion of a listed generation, around the unlink only: it
//!   checks that the generation is not attached before it waits for the
//!   fence, and forgets the generation after it released it;
//! - restart recovery, around its check that nothing names a generation
//!   and the unlink. The check needs a pool connection. Staging steps hold
//!   their connections while they wait for a fence, so a pool that they
//!   fill would stall this check; recovery runs while no upload runs,
//!   so none waits then.

use std::future::Future;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use sqlx::{Connection, PgConnection, PgPool, Postgres, Transaction};
use ws_core::Migration;
use ws_protocol::limits::{MAX_CLOCK_SKEW_SECS, MAX_LEASE_DELIVERY_SECS};
use ws_protocol::{AccountId, ContentId, GrantId, MediaType, ObjectState, ProviderId, UnixTime};

#[cfg(test)]
use crate::hooks::Hooks;
use crate::hooks::hook;
use crate::rules;
use crate::state::{
    CompleteOutcome, Decision, DelistFeed, Fencer, LeaseOutcome, RemovalOutcome, Reservation,
    ReserveOutcome, ServableOutcome, Served, StagedObject, StateStore, TryFencer,
};
use crate::{
    AccountLimits, AccountUsage, BackendId, GenerationId, StorageError, SystemClock, UploadId,
};

/// The schema that holds the provider's tables.
pub const SCHEMA: &str = "storage";

/// The migrations of the `storage` schema, in order.
pub const MIGRATIONS: &[Migration] = &[
    Migration::new(
        1,
        "provider_state",
        include_str!("../../migrations/0001_provider_state.sql"),
    ),
    Migration::new(
        2,
        "delist_feed",
        include_str!("../../migrations/0002_delist_feed.sql"),
    ),
    Migration::new(
        3,
        "account_accounting",
        include_str!("../../migrations/0003_account_accounting.sql"),
    ),
    Migration::new(
        4,
        "account_holds",
        include_str!("../../migrations/0004_account_holds.sql"),
    ),
    Migration::new(
        5,
        "provider_owner",
        include_str!("../../migrations/0005_provider_owner.sql"),
    ),
];

/// A [`StateStore`] in the `storage` schema of a Postgres database.
///
/// Several processes of one provider can share one database: the locks
/// and the provider clock live in the database. A deployment that runs one
/// process per state and directory, as the hosted provider does, claims
/// the state with [`claim`](Self::claim) first, and every later step of
/// the claimed store checks that the claim still holds.
#[derive(Debug, Clone)]
pub struct PgStateStore {
    pool: PgPool,
    claim: Option<Arc<ClaimState>>,
    #[cfg(test)]
    hooks: Hooks,
}

impl PgStateStore {
    /// A store on `pool`. Call [`migrate`](Self::migrate) once before
    /// first use.
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            claim: None,
            #[cfg(test)]
            hooks: Hooks::new(),
        }
    }

    /// Uses `hooks` to pause or stop steps inside their transactions.
    #[cfg(test)]
    #[must_use]
    pub(crate) fn with_hooks(mut self, hooks: Hooks) -> Self {
        self.hooks = hooks;
        self
    }

    /// Applies the migrations of the `storage` schema with the workspace's
    /// migration runner.
    ///
    /// # Errors
    ///
    /// [`StorageError::Migration`] if a migration fails.
    pub async fn migrate(&self) -> Result<(), StorageError> {
        ws_core::migrate(&self.pool, SCHEMA, MIGRATIONS).await?;
        Ok(())
    }

    /// The pool, for tests and operational queries.
    pub fn pool(&self) -> &PgPool {
        &self.pool
    }

    async fn begin(&self) -> Result<Transaction<'static, Postgres>, StorageError> {
        if let Some(claim) = &self.claim {
            claim.check()?;
        }
        let mut tx = self.pool.begin().await?;
        sqlx::raw_sql(
            "SET TRANSACTION ISOLATION LEVEL READ COMMITTED; SET LOCAL synchronous_commit TO on",
        )
        .execute(&mut *tx)
        .await?;
        if let Some(claim) = &self.claim {
            // A claim by another process raises the epoch under an
            // exclusive lock of this row, so it waits for this step, and
            // every step that starts after it fails here.
            let epoch: Option<i64> =
                sqlx::query_scalar("SELECT epoch FROM storage.provider_owner FOR SHARE")
                    .fetch_optional(&mut *tx)
                    .await?;
            if epoch != Some(claim.epoch) {
                claim.lost.store(true, Ordering::Release);
                return Err(StorageError::StateLost);
            }
        }
        Ok(tx)
    }
}

/// The first key of every grant id lock. Postgres keeps advisory locks
/// with two `int4` keys apart from those with one `bigint` key, such as
/// the lock of the migration runner, and this first key keeps the grant
/// id locks apart from any other two-key lock.
const GRANT_LOCK_SPACE: i32 = 0x5753_4731;

/// Takes the grant id lock of section 10.3: an advisory lock that Postgres
/// releases when the transaction ends. It must be the first lock the
/// transaction takes, apart from the owner row of a claimed store. The second key folds the 16 bytes of the grant id
/// into 4. Two grant ids that fold to the same key only wait for each
/// other.
async fn lock_grant(
    tx: &mut Transaction<'static, Postgres>,
    grant_id: GrantId,
) -> Result<(), StorageError> {
    let mut folded = [0u8; 4];
    for (i, byte) in grant_id.as_bytes().iter().enumerate() {
        folded[i % 4] ^= byte;
    }
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(GRANT_LOCK_SPACE)
        .bind(i32::from_be_bytes(folded))
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// The first key of every account lock, apart from the grant id locks.
const ACCOUNT_LOCK_SPACE: i32 = 0x5753_4132;

/// Takes the lock of an account: an advisory lock that Postgres releases
/// when the transaction ends. Only the reservation step takes it, after
/// the grant id lock and before the provider clock row, and it waits for
/// no other lock while it holds it. Two accounts whose keys fold to the
/// same value only wait for each other.
async fn lock_account(
    tx: &mut Transaction<'static, Postgres>,
    account: AccountId,
) -> Result<(), StorageError> {
    let mut folded = [0u8; 4];
    for (i, byte) in account.as_bytes().iter().enumerate() {
        folded[i % 4] ^= byte;
    }
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(ACCOUNT_LOCK_SPACE)
        .bind(i32::from_be_bytes(folded))
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// The usage of an account, read inside `tx`. `except` is a grant id
/// whose record is left out.
///
/// Stored bytes count the attached objects that a live hold of the
/// account keeps: the upload hold of an upload under its grant, or a lease
/// that names it. Whether a hold is live is decided at the provider clock
/// read without storing it, from `now`, the system time the caller
/// sampled, and the stored value. A clock that goes back later can only
/// count a hold again, which refuses more, never less.
///
/// One statement reads the stored bytes and the pending bytes, so both
/// come from one snapshot. Read apart, under READ COMMITTED, an upload
/// that attaches its object and clears its pending mark between the two
/// reads would count in neither, and an upload over the limit would pass.
async fn usage_in(
    tx: &mut Transaction<'static, Postgres>,
    account: AccountId,
    except: Option<GrantId>,
    now: UnixTime,
    #[cfg(test)] hooks: &Hooks,
) -> Result<AccountUsage, StorageError> {
    let key = account.as_bytes().to_vec();
    let except = except.map_or_else(Vec::new, |g| g.as_bytes().to_vec());
    let clock = peek_clock(tx, now).await?;
    // A hold whose retain until is at or before this bound has passed.
    let passed = rules::passed_bound(clock).map(encode_time);
    let (stored, pending, uploads): (i64, i64, i64) = sqlx::query_as(
        "SELECT \
            (SELECT COALESCE(SUM(o.size), 0)::bigint \
             FROM storage.objects o JOIN storage.account_holds h USING (content_id) \
             WHERE h.account = $1 AND o.generation IS NOT NULL \
               AND (h.retain_until = $4 OR $3::bigint IS NULL OR h.retain_until > $3)), \
            COALESCE(SUM(upload_size), 0)::bigint, \
            count(*) FILTER (WHERE state = 'reserved') \
         FROM storage.grant_records \
         WHERE account = $1 AND (state = 'reserved' OR pending) AND grant_id <> $2",
    )
    .bind(&key)
    .bind(&except)
    .bind(passed)
    .bind(encode_time(UnixTime::NEVER))
    .fetch_one(&mut **tx)
    .await?;
    hook!(hooks, UsageRead);
    Ok(AccountUsage {
        stored_bytes: decode_size(stored)?,
        pending_bytes: decode_size(pending)?,
        uploads: u32::try_from(uploads).unwrap_or(u32::MAX),
    })
}

/// Whether a new upload of `size` bytes passes a limit, with `usage` that
/// leaves it out.
fn passes_limit(limits: &AccountLimits, usage: &AccountUsage, size: u64) -> bool {
    let uploads = limits.max_uploads.is_some_and(|max| usage.uploads >= max);
    let bytes = limits.max_bytes.is_some_and(|max| {
        usage
            .stored_bytes
            .saturating_add(usage.pending_bytes)
            .saturating_add(size)
            > max
    });
    uploads || bytes
}

/// The row of a content id, locked.
#[derive(Debug, Clone, Copy)]
struct ObjectRow {
    /// `None` if this transaction created the row as a lock and it has no
    /// retain until yet.
    retain_until: Option<UnixTime>,
    attached: Option<Served>,
}

type ObjectTuple = (i64, Option<Vec<u8>>, Option<i64>, Option<i32>);

fn object_row(tuple: ObjectTuple) -> Result<ObjectRow, StorageError> {
    let (retain_until, generation, size, media_type) = tuple;
    let attached = match (generation, size, media_type) {
        (Some(generation), Some(size), Some(media_type)) => Some(Served {
            generation: GenerationId::from_slice(&generation)?,
            size: decode_size(size)?,
            media_type: decode_media_type(media_type)?,
            live_until: rules::live_until(decode_time(retain_until)),
        }),
        (None, None, None) => None,
        _ => return Err(StorageError::Corrupt("partly attached object")),
    };
    Ok(ObjectRow {
        retain_until: Some(decode_time(retain_until)),
        attached,
    })
}

/// Takes the content id lock. With `create`, inserts the row first if it
/// is missing; the second value says whether this transaction inserted
/// it. The caller must give an inserted row a retain until or delete it
/// before it commits.
async fn lock_object(
    tx: &mut Transaction<'static, Postgres>,
    content_id: ContentId,
    create: bool,
) -> Result<Option<(ObjectRow, bool)>, StorageError> {
    let key = content_id.to_bytes().to_vec();
    loop {
        if create {
            let inserted: Option<bool> = sqlx::query_scalar(
                "INSERT INTO storage.objects (content_id, retain_until) VALUES ($1, $2) \
                 ON CONFLICT (content_id) DO NOTHING RETURNING true",
            )
            .bind(&key)
            .bind(encode_time(UnixTime::from_secs(0)))
            .fetch_optional(&mut **tx)
            .await?;
            if inserted.is_some() {
                let row = ObjectRow {
                    retain_until: None,
                    attached: None,
                };
                return Ok(Some((row, true)));
            }
        }
        let row: Option<ObjectTuple> = sqlx::query_as(
            "SELECT retain_until, generation, size, media_type FROM storage.objects \
             WHERE content_id = $1 FOR UPDATE",
        )
        .bind(&key)
        .fetch_optional(&mut **tx)
        .await?;
        match row {
            Some(tuple) => return Ok(Some((object_row(tuple)?, false))),
            // A deletion removed the row between the insert and the lock.
            // Insert it again.
            None if create => continue,
            None => return Ok(None),
        }
    }
}

/// Reads the provider clock inside a transaction that already holds its
/// locks, without storing the reading and without the clock row lock.
/// Only a step that serves an object that is live by the reading may stop
/// here, see [`StateStore`].
///
/// The caller samples the system time first, under the step's locks, and
/// this reads the stored value after it. The stored value never goes down, so
/// the value read is at least the one stored when the system time was
/// sampled, and the reading is at least the provider clock at that
/// moment. If a step stored a later reading before this read, the read
/// sees it. If a step stores one after this read, this step comes first.
/// So a reading that finds the object live never undoes a refusal that
/// was durable before it, also when the system time went back in
/// between. The other order is not safe: a plain read can see an old
/// stored value, another step can then store a later reading, and the
/// system time can go back before it is sampled.
///
/// `now` is the system time the caller sampled, under its locks, right
/// before this call.
async fn peek_clock(
    tx: &mut Transaction<'static, Postgres>,
    now: UnixTime,
) -> Result<UnixTime, StorageError> {
    let stored: i64 = sqlx::query_scalar("SELECT value FROM storage.provider_clock")
        .fetch_one(&mut **tx)
        .await?;
    Ok(decode_time(stored).max(now))
}

/// Stores a provider clock reading in the transaction that acts on it.
/// Returns the stored value, which is never earlier than `reading`.
async fn store_clock(
    tx: &mut Transaction<'static, Postgres>,
    reading: UnixTime,
) -> Result<UnixTime, StorageError> {
    let value: i64 = sqlx::query_scalar(
        "UPDATE storage.provider_clock SET value = GREATEST(value, $1) RETURNING value",
    )
    .bind(encode_time(reading))
    .fetch_one(&mut **tx)
    .await?;
    Ok(decode_time(value))
}

/// Reads the provider clock inside a transaction that already holds its
/// locks, and stores the reading in the same transaction.
///
/// It first takes the clock row lock and only then samples the system
/// time. A sample taken before a wait for that lock would be stale when
/// the step acts on it: the system time can pass a deadline during the
/// wait. Every step that acts on a reading comes here, after its own
/// locks, so the readings that steps act on follow the order in which
/// they hold the clock row, and each is at least the system time at the
/// moment its step holds every lock it needs.
async fn read_clock(
    tx: &mut Transaction<'static, Postgres>,
    system: &dyn SystemClock,
) -> Result<UnixTime, StorageError> {
    let stored: i64 = sqlx::query_scalar("SELECT value FROM storage.provider_clock FOR UPDATE")
        .fetch_one(&mut **tx)
        .await?;
    let stored = decode_time(stored);
    // The system time is read here, under the step's locks and the clock
    // row lock, never before.
    let system = system.now();
    if system <= stored {
        // The reading equals the stored value, which is durable already.
        return Ok(stored);
    }
    store_clock(tx, system).await
}

/// The deletion decision of section 10.4, taken inside a step that holds
/// the content id lock and is about to raise the retain until. If the
/// object is not live at `clock`, it detaches the attached generation and
/// lists it for deletion, and returns a row without a retain until, so
/// that the raise starts a new one. An object that ended is never brought
/// back by a lease or an upload, whether or not a sweep decided it yet.
/// Deletes the object of `content_id` as the deletion decision does, if
/// it is no longer live at `clock`. Returns the row as it is then, and the
/// generation it detached, if any.
async fn end_if_not_live(
    tx: &mut Transaction<'static, Postgres>,
    content_id: ContentId,
    row: ObjectRow,
    clock: UnixTime,
) -> Result<(ObjectRow, Option<GenerationId>), StorageError> {
    let Some(retain_until) = row.retain_until else {
        return Ok((row, None));
    };
    if rules::is_live(retain_until, clock) {
        return Ok((row, None));
    }
    // The holds ended with the object. The raise that follows starts the
    // holds of the new retain until.
    sqlx::query("DELETE FROM storage.account_holds WHERE content_id = $1")
        .bind(content_id.to_bytes().to_vec())
        .execute(&mut **tx)
        .await?;
    let detached = row.attached.map(|attached| attached.generation);
    if let Some(attached) = row.attached {
        list_for_deletion(tx, attached.generation).await?;
        sqlx::query(
            "UPDATE storage.objects SET generation = NULL, size = NULL, media_type = NULL \
             WHERE content_id = $1",
        )
        .bind(content_id.to_bytes().to_vec())
        .execute(&mut **tx)
        .await?;
    }
    Ok((
        ObjectRow {
            retain_until: None,
            attached: None,
        },
        detached,
    ))
}

/// Raises the hold of `account` on `content_id` to `retain_until`, inside
/// a step that holds the content id lock and raises the object's retain
/// until at least as far, so a hold never outlasts its object.
async fn raise_hold(
    tx: &mut Transaction<'static, Postgres>,
    content_id: ContentId,
    account: AccountId,
    retain_until: UnixTime,
) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO storage.account_holds (content_id, account, retain_until) \
         VALUES ($1, $2, $3) ON CONFLICT (content_id, account) \
         DO UPDATE SET retain_until = GREATEST(storage.account_holds.retain_until, $3)",
    )
    .bind(content_id.to_bytes().to_vec())
    .bind(account.as_bytes().to_vec())
    .bind(encode_time(retain_until))
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn delete_object_row(
    tx: &mut Transaction<'static, Postgres>,
    content_id: ContentId,
) -> Result<(), StorageError> {
    sqlx::query("DELETE FROM storage.objects WHERE content_id = $1")
        .bind(content_id.to_bytes().to_vec())
        .execute(&mut **tx)
        .await?;
    Ok(())
}

async fn list_for_deletion(
    tx: &mut Transaction<'static, Postgres>,
    generation: GenerationId,
) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO storage.generations_to_delete (generation) VALUES ($1) \
         ON CONFLICT (generation) DO NOTHING",
    )
    .bind(generation.as_bytes().to_vec())
    .execute(&mut **tx)
    .await?;
    Ok(())
}

/// Locks the row of the grant record of `staged` and says whether the
/// record still holds its staged generation as pending: completed, naming
/// `staged.generation`, neither attached nor discarded. Called after the
/// content id lock and before the clock row. The statement reads only the
/// row it locks.
async fn lock_pending(
    tx: &mut Transaction<'static, Postgres>,
    staged: &StagedObject,
) -> Result<bool, StorageError> {
    let row: Option<(String, Vec<u8>, bool)> = sqlx::query_as(
        "SELECT state, generation, pending FROM storage.grant_records \
         WHERE grant_id = $1 FOR UPDATE",
    )
    .bind(staged.grant_id.as_bytes().to_vec())
    .fetch_optional(&mut **tx)
    .await?;
    Ok(row.is_some_and(|(state, generation, pending)| {
        state == "completed" && generation == staged.generation.as_bytes() && pending
    }))
}

/// Notes in the record that `lock_pending` locked that its staged
/// generation is attached or discarded.
async fn settle(
    tx: &mut Transaction<'static, Postgres>,
    staged: &StagedObject,
) -> Result<(), StorageError> {
    sqlx::query("UPDATE storage.grant_records SET pending = false WHERE grant_id = $1")
        .bind(staged.grant_id.as_bytes().to_vec())
        .execute(&mut **tx)
        .await?;
    Ok(())
}

async fn delisted_in(
    tx: &mut Transaction<'static, Postgres>,
    content_id: ContentId,
) -> Result<bool, StorageError> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM storage.delisted WHERE content_id = $1)")
            .bind(content_id.to_bytes().to_vec())
            .fetch_one(&mut **tx)
            .await?,
    )
}

impl StateStore for PgStateStore {
    async fn clock(&self, system: &dyn SystemClock) -> Result<UnixTime, StorageError> {
        let mut tx = self.begin().await?;
        let clock = read_clock(&mut tx, system).await?;
        tx.commit().await?;
        Ok(clock)
    }

    async fn reserve(
        &self,
        reservation: &Reservation,
        signer_eligible: &(dyn Fn(UnixTime) -> bool + Sync),
        system: &dyn SystemClock,
    ) -> Result<ReserveOutcome, StorageError> {
        let mut tx = self.begin().await?;
        lock_grant(&mut tx, reservation.grant_id).await?;
        let grant_id = reservation.grant_id.as_bytes().to_vec();
        // A record that exists refuses the grant before any clock reading,
        // section 10.3 step 4.
        let inserted: Option<bool> = sqlx::query_scalar(
            "INSERT INTO storage.grant_records \
             (grant_id, state, grant_expires_at, upload_id, generation, account, upload_size) \
             VALUES ($1, 'reserved', $2, $3, $4, $5, $6) \
             ON CONFLICT (grant_id) DO NOTHING RETURNING true",
        )
        .bind(&grant_id)
        .bind(encode_time(reservation.grant_expires_at))
        .bind(reservation.upload_id.as_bytes().to_vec())
        .bind(reservation.generation.as_bytes().to_vec())
        .bind(reservation.account.as_bytes().to_vec())
        .bind(encode_size(reservation.size)?)
        .fetch_optional(&mut *tx)
        .await?;
        if inserted.is_none() {
            tx.commit().await?;
            return Ok(ReserveOutcome::InUse);
        }
        if reservation.limits.any() {
            // Every reservation of this account, in every process, waits
            // here for the one before it to commit, and then counts it.
            lock_account(&mut tx, reservation.account).await?;
            hook!(self.hooks, AccountLocked);
            let usage = usage_in(
                &mut tx,
                reservation.account,
                Some(reservation.grant_id),
                system.now(),
                #[cfg(test)]
                &self.hooks,
            )
            .await?;
            if passes_limit(&reservation.limits, &usage, reservation.size) {
                tx.rollback().await?;
                return Ok(ReserveOutcome::Limited);
            }
        }
        hook!(self.hooks, ReserveLocked);
        let clock = read_clock(&mut tx, system).await?;
        let refusal = if !signer_eligible(clock) {
            Some(ReserveOutcome::KeyRetired)
        } else if !rules::before_deadline(reservation.grant_expires_at, clock) {
            Some(ReserveOutcome::Expired)
        } else {
            None
        };
        if let Some(refusal) = refusal {
            // Keep the clock reading the refusal acted on, drop the record.
            sqlx::query("DELETE FROM storage.grant_records WHERE grant_id = $1")
                .bind(&grant_id)
                .execute(&mut *tx)
                .await?;
            tx.commit().await?;
            return Ok(refusal);
        }
        tx.commit().await?;
        Ok(ReserveOutcome::Reserved)
    }

    async fn release_reservation(
        &self,
        grant_id: GrantId,
        upload_id: UploadId,
        fence: &Fencer,
    ) -> Result<bool, StorageError> {
        let mut tx = self.begin().await?;
        lock_grant(&mut tx, grant_id).await?;
        let generation: Option<Vec<u8>> = sqlx::query_scalar(
            "DELETE FROM storage.grant_records \
             WHERE grant_id = $1 AND state = 'reserved' AND upload_id = $2 RETURNING generation",
        )
        .bind(grant_id.as_bytes().to_vec())
        .bind(upload_id.as_bytes().to_vec())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(generation) = generation else {
            tx.commit().await?;
            return Ok(false);
        };
        let generation = GenerationId::from_slice(&generation)?;
        list_for_deletion(&mut tx, generation).await?;
        // A creation of the staged generation that still runs, after the
        // session of its staging step ended, ends before the listing
        // commits. See the module documentation.
        let fence = fence(generation).await?;
        tx.commit().await?;
        drop(fence);
        Ok(true)
    }

    async fn stage<G, T, FF, FFut, CF, CFut>(
        &self,
        grant_id: GrantId,
        upload_id: UploadId,
        fence: FF,
        create: CF,
    ) -> Result<Option<T>, StorageError>
    where
        G: Send,
        T: Send,
        FF: FnOnce() -> FFut + Send,
        FFut: Future<Output = Result<G, StorageError>> + Send,
        CF: FnOnce(G) -> CFut + Send,
        CFut: Future<Output = Result<T, StorageError>> + Send,
    {
        let mut tx = self.begin().await?;
        lock_grant(&mut tx, grant_id).await?;
        let key = grant_id.as_bytes().to_vec();
        let upload = upload_id.as_bytes().to_vec();
        // The row lock orders this step against restart recovery, which
        // deletes reserved records without the advisory lock.
        let held: Option<bool> = sqlx::query_scalar(
            "SELECT true FROM storage.grant_records \
             WHERE grant_id = $1 AND state = 'reserved' AND upload_id = $2 FOR SHARE",
        )
        .bind(&key)
        .bind(&upload)
        .fetch_optional(&mut *tx)
        .await?;
        if held.is_none() {
            tx.commit().await?;
            return Ok(None);
        }
        hook!(self.hooks, StagingLocked);
        // The fence comes after the database locks: a holder of a fence
        // waits for no database lock, see the module documentation.
        let fence = fence().await?;
        hook!(self.hooks, StagingFenced);
        // The database releases the locks when the session ends, also
        // while this step waited for the fence, and a removal may then
        // have listed, deleted and forgotten the generation. This read
        // waits for no lock and fails if the session is gone. If it
        // succeeds, the session held the locks until now, and every
        // deletion of the generation waits for the fence held here.
        let still: Option<bool> = sqlx::query_scalar(
            "SELECT true FROM storage.grant_records \
             WHERE grant_id = $1 AND state = 'reserved' AND upload_id = $2",
        )
        .bind(&key)
        .bind(&upload)
        .fetch_optional(&mut *tx)
        .await?;
        if still.is_none() {
            return Err(StorageError::Corrupt("a locked reservation vanished"));
        }
        // The generation is created while this step holds the fence. If
        // the creation fails, the transaction rolls back when it is
        // dropped.
        let created = create(fence).await?;
        tx.commit().await?;
        Ok(Some(created))
    }

    async fn complete_reservation(
        &self,
        staged: &StagedObject,
        upload_id: UploadId,
        system: &dyn SystemClock,
    ) -> Result<CompleteOutcome, StorageError> {
        let mut tx = self.begin().await?;
        lock_grant(&mut tx, staged.grant_id).await?;
        let grant_id = staged.grant_id.as_bytes().to_vec();
        let row: Option<(String, Vec<u8>, Vec<u8>)> = sqlx::query_as(
            "SELECT state, upload_id, generation FROM storage.grant_records \
             WHERE grant_id = $1 FOR UPDATE",
        )
        .bind(&grant_id)
        .fetch_optional(&mut *tx)
        .await?;
        hook!(self.hooks, CompleteLocked);
        // The record is checked first: a record removed for expiry, or by
        // restart recovery, reports `reservation_lost`, whatever the clock.
        let holds_ours = row.is_some_and(|(state, held, generation)| {
            state == "reserved"
                && held == upload_id.as_bytes()
                && generation == staged.generation.as_bytes()
        });
        if !holds_ours {
            tx.commit().await?;
            return Ok(CompleteOutcome::NoReservation);
        }
        let clock = read_clock(&mut tx, system).await?;
        if !rules::before_deadline(staged.grant_expires_at, clock) {
            tx.commit().await?;
            return Ok(CompleteOutcome::DeadlinePassed);
        }
        sqlx::query(
            "UPDATE storage.grant_records \
             SET state = 'completed', content_id = $2, size = $3, media_type = $4, pending = true \
             WHERE grant_id = $1",
        )
        .bind(&grant_id)
        .bind(staged.content_id.to_bytes().to_vec())
        .bind(encode_size(staged.size)?)
        .bind(i32::from(staged.media_type.code()))
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(CompleteOutcome::Completed)
    }

    async fn make_servable(
        &self,
        staged: &StagedObject,
        system: &dyn SystemClock,
    ) -> Result<ServableOutcome, StorageError> {
        let mut tx = self.begin().await?;
        let Some((row, inserted)) = lock_object(&mut tx, staged.content_id, true).await? else {
            return Err(StorageError::Corrupt("content id lock not taken"));
        };
        hook!(self.hooks, ServableLocked);
        let ours = row
            .attached
            .is_some_and(|a| a.generation == staged.generation);
        if !lock_pending(&mut tx, staged).await? {
            // Another step decided the staged generation, or the record is
            // gone. Its bytes may be deleted already: change nothing.
            if inserted {
                delete_object_row(&mut tx, staged.content_id).await?;
            }
            tx.commit().await?;
            return Ok(if ours {
                ServableOutcome::AttachedBefore
            } else {
                ServableOutcome::Discarded
            });
        }
        let clock = read_clock(&mut tx, system).await?;

        let listed: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM storage.generations_to_delete WHERE generation = $1)",
        )
        .bind(staged.generation.as_bytes().to_vec())
        .fetch_one(&mut *tx)
        .await?;
        let refusal = if listed {
            Some(ServableOutcome::Discarded)
        } else if !rules::before_deadline(staged.grant_expires_at, clock) {
            Some(ServableOutcome::DeadlinePassed)
        } else if delisted_in(&mut tx, staged.content_id).await? {
            Some(ServableOutcome::Delisted)
        } else {
            None
        };
        if let Some(outcome) = refusal {
            // Attach nothing and change no retain until.
            if inserted {
                delete_object_row(&mut tx, staged.content_id).await?;
            }
            if outcome != ServableOutcome::Discarded {
                list_for_deletion(&mut tx, staged.generation).await?;
            }
            settle(&mut tx, staged).await?;
            tx.commit().await?;
            return Ok(outcome);
        }

        // An attached generation that is this upload's own was attached by
        // an earlier run of this step, at a clock before the deadline, so
        // its upload hold still runs. Any other object that ended is
        // deleted first and never brought back.
        let (row, ended) = if ours {
            (row, None)
        } else {
            end_if_not_live(&mut tx, staged.content_id, row, clock).await?
        };
        let hold_end = rules::upload_hold_end(clock);
        let retain_until = rules::raise(row.retain_until, hold_end);
        let key = staged.content_id.to_bytes().to_vec();
        let outcome = match row.attached {
            None => {
                sqlx::query(
                    "UPDATE storage.objects \
                     SET retain_until = $2, generation = $3, size = $4, media_type = $5, \
                         account = $6 \
                     WHERE content_id = $1",
                )
                .bind(&key)
                .bind(encode_time(retain_until))
                .bind(staged.generation.as_bytes().to_vec())
                .bind(encode_size(staged.size)?)
                .bind(i32::from(staged.media_type.code()))
                .bind(staged.account.map(|a| a.as_bytes().to_vec()))
                .execute(&mut *tx)
                .await?;
                ServableOutcome::Attached { ended }
            }
            Some(attached) => {
                sqlx::query("UPDATE storage.objects SET retain_until = $2 WHERE content_id = $1")
                    .bind(&key)
                    .bind(encode_time(retain_until))
                    .execute(&mut *tx)
                    .await?;
                if attached.generation == staged.generation {
                    ServableOutcome::AttachedBefore
                } else {
                    list_for_deletion(&mut tx, staged.generation).await?;
                    ServableOutcome::AlreadyAttached
                }
            }
        };
        // The uploader pays for the bytes while its upload hold keeps
        // them, also when another upload attached them first.
        if let Some(account) = staged.account {
            raise_hold(&mut tx, staged.content_id, account, hold_end).await?;
        }
        settle(&mut tx, staged).await?;
        tx.commit().await?;
        Ok(outcome)
    }

    async fn take_reserved_records(&self) -> Result<Vec<GenerationId>, StorageError> {
        let mut tx = self.begin().await?;
        // No grant id lock: the delete waits for the row lock of each
        // record that another step holds, see the module documentation.
        let rows: Vec<Vec<u8>> = sqlx::query_scalar(
            "DELETE FROM storage.grant_records WHERE state = 'reserved' RETURNING generation",
        )
        .fetch_all(&mut *tx)
        .await?;
        let generations = rows
            .iter()
            .map(|g| GenerationId::from_slice(g))
            .collect::<Result<Vec<_>, _>>()?;
        for generation in &generations {
            list_for_deletion(&mut tx, *generation).await?;
        }
        tx.commit().await?;
        Ok(generations)
    }

    async fn pending_records(&self) -> Result<Vec<StagedObject>, StorageError> {
        let rows: Vec<RecordTuple> = sqlx::query_as(
            "SELECT grant_id, generation, content_id, size, media_type, grant_expires_at, account \
             FROM storage.grant_records WHERE pending ORDER BY grant_id",
        )
        .fetch_all(&self.pool)
        .await?;
        rows.into_iter().map(staged_object).collect()
    }

    async fn discard_generation(
        &self,
        staged: &StagedObject,
    ) -> Result<ServableOutcome, StorageError> {
        let mut tx = self.begin().await?;
        let Some((row, inserted)) = lock_object(&mut tx, staged.content_id, true).await? else {
            return Err(StorageError::Corrupt("content id lock not taken"));
        };
        if inserted {
            delete_object_row(&mut tx, staged.content_id).await?;
        }
        let ours = row
            .attached
            .is_some_and(|a| a.generation == staged.generation);
        let pending = lock_pending(&mut tx, staged).await?;
        if pending {
            if !ours {
                list_for_deletion(&mut tx, staged.generation).await?;
            }
            settle(&mut tx, staged).await?;
        }
        tx.commit().await?;
        Ok(if ours {
            ServableOutcome::AttachedBefore
        } else {
            ServableOutcome::Discarded
        })
    }

    async fn generation_referenced(&self, generation: GenerationId) -> Result<bool, StorageError> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM storage.objects WHERE generation = $1) \
             OR EXISTS (SELECT 1 FROM storage.generations_to_delete WHERE generation = $1) \
             OR EXISTS (SELECT 1 FROM storage.grant_records \
                        WHERE generation = $1 AND (state = 'reserved' OR pending))",
        )
        .bind(generation.as_bytes().to_vec())
        .fetch_one(&self.pool)
        .await?)
    }

    async fn accept_lease(
        &self,
        account: AccountId,
        objects: &[ContentId],
        issued_at: UnixTime,
        retain_until: UnixTime,
        signer_eligible: &(dyn Fn(UnixTime) -> bool + Sync),
        system: &dyn SystemClock,
    ) -> Result<LeaseOutcome, StorageError> {
        let mut order: Vec<usize> = (0..objects.len()).collect();
        order.sort_by_key(|&i| objects[i]);
        let mut tx = self.begin().await?;
        let mut rows: Vec<Option<(ObjectRow, bool)>> = vec![None; objects.len()];
        for &i in &order {
            rows[i] = lock_object(&mut tx, objects[i], true).await?;
        }
        hook!(self.hooks, LeaseLocked);
        let clock = read_clock(&mut tx, system).await?;
        let delivery_end = issued_at.saturating_add(MAX_LEASE_DELIVERY_SECS + MAX_CLOCK_SKEW_SECS);
        let refusal = if !signer_eligible(clock) {
            Some(LeaseOutcome::KeyRetired)
        } else if clock >= delivery_end || !rules::is_live(retain_until, clock) {
            Some(LeaseOutcome::Expired)
        } else {
            None
        };
        if let Some(refusal) = refusal {
            for (i, row) in rows.iter().enumerate() {
                if matches!(row, Some((_, true))) {
                    delete_object_row(&mut tx, objects[i]).await?;
                }
            }
            tx.commit().await?;
            return Ok(refusal);
        }
        let keys: Vec<Vec<u8>> = objects.iter().map(|id| id.to_bytes().to_vec()).collect();
        let delisted: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT content_id FROM storage.delisted WHERE content_id = ANY($1)",
        )
        .bind(&keys)
        .fetch_all(&mut *tx)
        .await?;
        let mut states = Vec::with_capacity(objects.len());
        let mut ended = Vec::new();
        for (i, row) in rows.iter().enumerate() {
            let Some((row, _)) = *row else {
                return Err(StorageError::Corrupt("content id lock not taken"));
            };
            // The state is decided after the raise. An object that ended
            // before this step is deleted here and reported absent.
            let (row, detached) = end_if_not_live(&mut tx, objects[i], row, clock).await?;
            ended.extend(detached);
            let raised = rules::raise(row.retain_until, retain_until);
            sqlx::query("UPDATE storage.objects SET retain_until = $2 WHERE content_id = $1")
                .bind(&keys[i])
                .bind(encode_time(raised))
                .execute(&mut *tx)
                .await?;
            // The lease's account pays for the bytes while the lease keeps
            // them, whoever uploaded them.
            raise_hold(&mut tx, objects[i], account, retain_until).await?;
            let present = row.attached.is_some() && !delisted.contains(&keys[i]);
            states.push(if present {
                ObjectState::Present
            } else {
                ObjectState::Absent
            });
        }
        tx.commit().await?;
        Ok(LeaseOutcome::Accepted { states, ended })
    }

    async fn serving(
        &self,
        content_id: ContentId,
        system: &dyn SystemClock,
    ) -> Result<Option<Served>, StorageError> {
        let mut tx = self.begin().await?;
        let row: Option<ObjectTuple> = sqlx::query_as(
            "SELECT retain_until, generation, size, media_type FROM storage.objects \
             WHERE content_id = $1 FOR SHARE",
        )
        .bind(content_id.to_bytes().to_vec())
        .fetch_optional(&mut *tx)
        .await?;
        let Some(row) = row.map(object_row).transpose()? else {
            tx.commit().await?;
            return Ok(None);
        };
        let Some(attached) = row.attached else {
            tx.commit().await?;
            return Ok(None);
        };
        // Serving a live object changes nothing, so the reading is not
        // stored: every earlier reading serves it too. Nor does it take
        // the clock row lock, so downloads do not wait for each other. A
        // refusal because the object ended acts on a reading, so it reads
        // the clock again as every acting step does, under the clock row
        // lock and with a fresh system time, decides on that reading and
        // stores it, so that a system clock set back never serves the
        // object again.
        let live_at = |clock| {
            row.retain_until
                .is_some_and(|retain_until| rules::is_live(retain_until, clock))
        };
        let now = system.now();
        hook!(self.hooks, ClockSampled);
        if !live_at(peek_clock(&mut tx, now).await?) && !live_at(read_clock(&mut tx, system).await?)
        {
            tx.commit().await?;
            return Ok(None);
        }
        let served = (!delisted_in(&mut tx, content_id).await?).then_some(attached);
        tx.commit().await?;
        Ok(served)
    }

    async fn deletion_candidates(
        &self,
        clock: UnixTime,
        limit: u32,
    ) -> Result<Vec<ContentId>, StorageError> {
        let Some(bound) = rules::passed_bound(clock) else {
            return Ok(Vec::new());
        };
        let rows: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT content_id FROM storage.objects \
             WHERE retain_until <= $1 AND retain_until <> $2 ORDER BY retain_until LIMIT $3",
        )
        .bind(encode_time(bound))
        .bind(encode_time(UnixTime::NEVER))
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(|b| decode_content_id(b)).collect()
    }

    async fn decide_deletion(
        &self,
        content_id: ContentId,
        system: &dyn SystemClock,
    ) -> Result<Decision, StorageError> {
        let mut tx = self.begin().await?;
        let Some((row, _)) = lock_object(&mut tx, content_id, false).await? else {
            tx.commit().await?;
            return Ok(Decision::NoObject);
        };
        hook!(self.hooks, DecisionLocked);
        let clock = read_clock(&mut tx, system).await?;
        let live = row
            .retain_until
            .is_some_and(|retain_until| rules::is_live(retain_until, clock));
        if live {
            tx.commit().await?;
            return Ok(Decision::Live);
        }
        let detached = row.attached.map(|a| a.generation);
        if let Some(generation) = detached {
            list_for_deletion(&mut tx, generation).await?;
        }
        delete_object_row(&mut tx, content_id).await?;
        tx.commit().await?;
        Ok(Decision::Removed { detached })
    }

    async fn generations_to_delete(
        &self,
        after: Option<GenerationId>,
        limit: u32,
    ) -> Result<Vec<GenerationId>, StorageError> {
        // Every generation id has 16 bytes, so the empty string sorts
        // before all of them.
        let after = after.map_or_else(Vec::new, |g| g.as_bytes().to_vec());
        let rows: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT generation FROM storage.generations_to_delete WHERE generation > $1 \
             ORDER BY generation LIMIT $2",
        )
        .bind(after)
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(|g| GenerationId::from_slice(g)).collect()
    }

    async fn generation_attached(&self, generation: GenerationId) -> Result<bool, StorageError> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM storage.objects WHERE generation = $1)",
        )
        .bind(generation.as_bytes().to_vec())
        .fetch_one(&self.pool)
        .await?)
    }

    async fn forget_generation(&self, generation: GenerationId) -> Result<(), StorageError> {
        let mut tx = self.begin().await?;
        sqlx::query("DELETE FROM storage.generations_to_delete WHERE generation = $1")
            .bind(generation.as_bytes().to_vec())
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn removable_records(
        &self,
        clock: UnixTime,
        limit: u32,
    ) -> Result<Vec<GrantId>, StorageError> {
        let Some(bound) = rules::passed_bound(clock) else {
            return Ok(Vec::new());
        };
        let rows: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT grant_id FROM storage.grant_records WHERE grant_expires_at <= $1 \
             ORDER BY grant_expires_at LIMIT $2",
        )
        .bind(encode_time(bound))
        .bind(i64::from(limit))
        .fetch_all(&self.pool)
        .await?;
        rows.iter().map(|g| decode_grant_id(g)).collect()
    }

    async fn remove_record(
        &self,
        grant_id: GrantId,
        system: &dyn SystemClock,
        try_fence: &TryFencer,
    ) -> Result<RemovalOutcome, StorageError> {
        let mut tx = self.begin().await?;
        lock_grant(&mut tx, grant_id).await?;
        let key = grant_id.as_bytes().to_vec();
        let row: Option<(String, bool, i64, Vec<u8>)> = sqlx::query_as(
            "SELECT state, pending, grant_expires_at, generation \
             FROM storage.grant_records WHERE grant_id = $1 FOR UPDATE",
        )
        .bind(&key)
        .fetch_optional(&mut *tx)
        .await?;
        let Some((state, pending, expires_at, generation)) = row else {
            tx.commit().await?;
            return Ok(RemovalOutcome::Gone);
        };
        hook!(self.hooks, RemovalLocked);
        let clock = read_clock(&mut tx, system).await?;
        if !rules::record_removable(decode_time(expires_at), clock) {
            tx.commit().await?;
            return Ok(RemovalOutcome::Kept);
        }
        if pending {
            let record: RecordTuple = sqlx::query_as(
                "SELECT grant_id, generation, content_id, size, media_type, grant_expires_at, \
                        account \
                 FROM storage.grant_records WHERE grant_id = $1",
            )
            .bind(&key)
            .fetch_one(&mut *tx)
            .await?;
            tx.commit().await?;
            return Ok(RemovalOutcome::Pending(staged_object(record)?));
        }
        sqlx::query("DELETE FROM storage.grant_records WHERE grant_id = $1")
            .bind(&key)
            .execute(&mut *tx)
            .await?;
        // The staged generation of a reserved record goes on the list in
        // this step, so that it is deleted even if this process stops or
        // the unlink fails before the caller deletes it.
        let (listed, fence) = if state == "reserved" {
            let generation = GenerationId::from_slice(&generation)?;
            list_for_deletion(&mut tx, generation).await?;
            // As in a release: a creation that still runs ends before the
            // listing commits. This step holds the clock row, so it never
            // waits for the fence; the caller does, outside any step.
            let Some(fence) = try_fence(generation)? else {
                tx.rollback().await?;
                return Ok(RemovalOutcome::Busy(generation));
            };
            (Some(generation), Some(fence))
        } else {
            (None, None)
        };
        tx.commit().await?;
        drop(fence);
        Ok(RemovalOutcome::Removed { listed })
    }

    async fn delist(&self, content_id: ContentId) -> Result<Option<GenerationId>, StorageError> {
        let mut tx = self.begin().await?;
        // Insert-or-lock, so a concurrent step 2 that is creating the row
        // finishes first and this step sees what it attached.
        let Some((row, _)) = lock_object(&mut tx, content_id, true).await? else {
            return Err(StorageError::Corrupt("content id lock not taken"));
        };
        hook!(self.hooks, DelistLocked);
        sqlx::query(
            "INSERT INTO storage.delisted (content_id) VALUES ($1) ON CONFLICT (content_id) DO NOTHING",
        )
        .bind(content_id.to_bytes().to_vec())
        .execute(&mut *tx)
        .await?;
        let detached = row.attached.map(|a| a.generation);
        if let Some(generation) = detached {
            list_for_deletion(&mut tx, generation).await?;
        }
        delete_object_row(&mut tx, content_id).await?;
        tx.commit().await?;
        Ok(detached)
    }

    async fn delist_feed(&self, system: &dyn SystemClock) -> Result<DelistFeed, StorageError> {
        let row: Option<(i64, i64)> =
            sqlx::query_as("SELECT next_cursor, fresh_since FROM storage.delist_feed")
                .fetch_optional(&self.pool)
                .await?;
        let (cursor, fresh_since) = match row {
            Some(row) => row,
            None => {
                // The cursor is lost or was never stored: start at 0, and
                // count the alert time from now. The clock reading is
                // stored in a step of its own first, so that this step
                // locks no row after the clock row.
                let clock = self.clock(system).await?;
                let mut tx = self.begin().await?;
                let row: (i64, i64) = sqlx::query_as(
                    "INSERT INTO storage.delist_feed (next_cursor, fresh_since) VALUES ($1, $2) \
                     ON CONFLICT (id) DO UPDATE SET next_cursor = storage.delist_feed.next_cursor \
                     RETURNING next_cursor, fresh_since",
                )
                .bind(encode_time(UnixTime::from_secs(0)))
                .bind(encode_time(clock))
                .fetch_one(&mut *tx)
                .await?;
                tx.commit().await?;
                row
            }
        };
        Ok(DelistFeed {
            cursor: decode_time(cursor).as_secs(),
            fresh_since: decode_time(fresh_since),
        })
    }

    async fn advance_delist_cursor(
        &self,
        after: u64,
        next: u64,
        fresh_at: UnixTime,
    ) -> Result<bool, StorageError> {
        let mut tx = self.begin().await?;
        let moved: Option<bool> = sqlx::query_scalar(
            "UPDATE storage.delist_feed \
             SET fresh_since = GREATEST(fresh_since, $3), \
                 next_cursor = CASE WHEN next_cursor = $1 THEN $2 ELSE next_cursor END \
             RETURNING next_cursor = $2",
        )
        .bind(encode_time(UnixTime::from_secs(after)))
        .bind(encode_time(UnixTime::from_secs(next)))
        .bind(encode_time(fresh_at))
        .fetch_optional(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(moved.unwrap_or(false))
    }

    async fn reset_delist_cursor(&self) -> Result<(), StorageError> {
        let mut tx = self.begin().await?;
        sqlx::query("UPDATE storage.delist_feed SET next_cursor = $1")
            .bind(encode_time(UnixTime::from_secs(0)))
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        Ok(())
    }

    async fn account_usage(
        &self,
        account: AccountId,
        system: &dyn SystemClock,
    ) -> Result<AccountUsage, StorageError> {
        let mut tx = self.begin().await?;
        let usage = usage_in(
            &mut tx,
            account,
            None,
            system.now(),
            #[cfg(test)]
            &self.hooks,
        )
        .await?;
        tx.commit().await?;
        Ok(usage)
    }

    async fn is_delisted(&self, content_id: ContentId) -> Result<bool, StorageError> {
        Ok(sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM storage.delisted WHERE content_id = $1)",
        )
        .bind(content_id.to_bytes().to_vec())
        .fetch_one(&self.pool)
        .await?)
    }
}

type RecordTuple = (
    Vec<u8>,
    Vec<u8>,
    Option<Vec<u8>>,
    Option<i64>,
    Option<i32>,
    i64,
    Option<Vec<u8>>,
);

fn staged_object(tuple: RecordTuple) -> Result<StagedObject, StorageError> {
    let (grant_id, generation, content_id, size, media_type, expires_at, account) = tuple;
    let (Some(content_id), Some(size), Some(media_type)) = (content_id, size, media_type) else {
        return Err(StorageError::Corrupt("completed record without its object"));
    };
    Ok(StagedObject {
        grant_id: decode_grant_id(&grant_id)?,
        generation: GenerationId::from_slice(&generation)?,
        content_id: decode_content_id(&content_id)?,
        size: decode_size(size)?,
        media_type: decode_media_type(media_type)?,
        grant_expires_at: decode_time(expires_at),
        account: account.map(|a| decode_account(&a)).transpose()?,
    })
}

fn decode_account(bytes: &[u8]) -> Result<AccountId, StorageError> {
    <[u8; 16]>::try_from(bytes)
        .map(AccountId::from_bytes)
        .map_err(|_| StorageError::Corrupt("account"))
}

/// Maps a u64 time to a bigint with the same order: `secs - 2^63`.
fn encode_time(time: UnixTime) -> i64 {
    i64::from_ne_bytes((time.as_secs() ^ (1 << 63)).to_ne_bytes())
}

fn decode_time(value: i64) -> UnixTime {
    UnixTime::from_secs(u64::from_ne_bytes(value.to_ne_bytes()) ^ (1 << 63))
}

fn encode_size(size: u64) -> Result<i64, StorageError> {
    i64::try_from(size).map_err(|_| StorageError::Corrupt("size above the bigint range"))
}

fn decode_size(size: i64) -> Result<u64, StorageError> {
    u64::try_from(size).map_err(|_| StorageError::Corrupt("negative size"))
}

fn decode_media_type(code: i32) -> Result<MediaType, StorageError> {
    u16::try_from(code)
        .ok()
        .and_then(|code| MediaType::from_code(code).ok())
        .ok_or(StorageError::Corrupt("media type"))
}

fn decode_content_id(bytes: &[u8]) -> Result<ContentId, StorageError> {
    ContentId::from_bytes(bytes).map_err(|_| StorageError::Corrupt("content id"))
}

fn decode_grant_id(bytes: &[u8]) -> Result<GrantId, StorageError> {
    <[u8; 16]>::try_from(bytes)
        .map(GrantId::from_bytes)
        .map_err(|_| StorageError::Corrupt("grant id"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn time_encoding_keeps_order_and_round_trips() {
        let times = [
            0,
            1,
            299,
            1_800_000_000,
            i64::MAX as u64,
            (i64::MAX as u64) + 1,
            u64::MAX - 1,
            u64::MAX,
        ];
        for pair in times.windows(2) {
            let (a, b) = (UnixTime::from_secs(pair[0]), UnixTime::from_secs(pair[1]));
            assert!(encode_time(a) < encode_time(b));
        }
        for t in times {
            assert_eq!(
                decode_time(encode_time(UnixTime::from_secs(t))).as_secs(),
                t
            );
        }
        assert_eq!(encode_time(UnixTime::from_secs(0)), i64::MIN);
        assert_eq!(encode_time(UnixTime::NEVER), i64::MAX);
    }
}

/// The first key of the claim lock, a session advisory lock with two
/// `int4` keys, apart from the grant id locks and the account locks.
const CLAIM_LOCK_SPACE: i32 = 0x5753_4f31;

/// How often the claim connection proves that it still holds the claim.
const CLAIM_PING: Duration = Duration::from_secs(2);

/// How long one proof may take before the claim counts as lost.
const CLAIM_PING_LIMIT: Duration = Duration::from_secs(10);

/// What a claimed store knows of its claim.
#[derive(Debug)]
struct ClaimState {
    /// The epoch this claim wrote.
    epoch: i64,
    /// Set once the claim connection failed, or a step found another
    /// epoch, or the claim was released. Never cleared.
    lost: AtomicBool,
}

impl ClaimState {
    fn check(&self) -> Result<(), StorageError> {
        if self.lost.load(Ordering::Acquire) {
            Err(StorageError::StateLost)
        } else {
            Ok(())
        }
    }
}

/// The claim of one process on a provider state, from
/// [`PgStateStore::claim`]. Keep it for as long as the provider runs.
///
/// A connection of its own holds the claim lock and proves every few
/// seconds that it still holds it. If the connection fails, the store
/// stops at its next step. Dropping the claim ends the connection, and the
/// store stops; [`release`](Self::release) also waits until the database
/// released the lock, so that a restart in the same process can claim
/// again at once.
#[derive(Debug)]
pub struct StateClaim {
    state: Arc<ClaimState>,
    stop: Option<tokio::sync::oneshot::Sender<()>>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl StateClaim {
    /// Whether the claim still holds, as far as this process knows.
    pub fn holds(&self) -> bool {
        !self.state.lost.load(Ordering::Acquire)
    }

    /// Releases the claim: stops the store, releases the claim lock and
    /// closes its connection. Close the provider first.
    pub async fn release(mut self) {
        self.state.lost.store(true, Ordering::Release);
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
    }
}

impl Drop for StateClaim {
    fn drop(&mut self) {
        self.state.lost.store(true, Ordering::Release);
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

impl PgStateStore {
    /// Claims this provider state for this process, before restart
    /// recovery, and returns the store that checks the claim in every step
    /// along with the claim. Migrate first.
    ///
    /// 1. On a connection of its own, takes the claim lock without
    ///    waiting. If another process holds it, fails with
    ///    [`StorageError::StateClaimed`] and changes nothing.
    /// 2. Reads the owner row. If there is none, the state is new or comes
    ///    from before claims: if `instance` is `None`, it calls `create`,
    ///    which gives the backend directory a new instance id, and notes
    ///    that id and `provider` in a new owner row. If the directory has
    ///    an instance id but the state has no owner, the directory belongs
    ///    to other state, and the claim fails.
    /// 3. If there is an owner row, `provider` and `instance` must match
    ///    it, or the claim fails with [`StorageError::StateMismatch`].
    /// 4. Raises the epoch, so that a process that held the claim before
    ///    and lost its connection changes nothing more.
    ///
    /// # Errors
    ///
    /// [`StorageError::StateClaimed`], [`StorageError::StateMismatch`],
    /// the errors of `create`, and [`StorageError::Database`].
    pub async fn claim<F, Fut>(
        self,
        provider: ProviderId,
        instance: Option<BackendId>,
        create: F,
    ) -> Result<(Self, StateClaim), StorageError>
    where
        F: FnOnce() -> Fut + Send,
        Fut: Future<Output = Result<BackendId, StorageError>> + Send,
    {
        let mut conn = PgConnection::connect_with(&self.pool.connect_options()).await?;
        let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1, 0)")
            .bind(CLAIM_LOCK_SPACE)
            .fetch_one(&mut conn)
            .await?;
        if !locked {
            let _ = conn.close().await;
            return Err(StorageError::StateClaimed);
        }
        let epoch = match claim_owner(&mut conn, provider, instance, create).await {
            Ok(epoch) => epoch,
            Err(err) => {
                let _ = conn.close().await;
                return Err(err);
            }
        };
        let state = Arc::new(ClaimState {
            epoch,
            lost: AtomicBool::new(false),
        });
        let (stop, stopped) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(watch_claim(conn, Arc::clone(&state), stopped));
        Ok((
            Self {
                claim: Some(Arc::clone(&state)),
                ..self
            },
            StateClaim {
                state,
                stop: Some(stop),
                task: Some(task),
            },
        ))
    }
}

/// Steps 2 to 4 of [`PgStateStore::claim`], on the claim connection, which
/// holds the claim lock. Returns the new epoch.
async fn claim_owner<F, Fut>(
    conn: &mut PgConnection,
    provider: ProviderId,
    instance: Option<BackendId>,
    create: F,
) -> Result<i64, StorageError>
where
    F: FnOnce() -> Fut + Send,
    Fut: Future<Output = Result<BackendId, StorageError>> + Send,
{
    let mut tx = conn.begin().await?;
    let row: Option<(Vec<u8>, Vec<u8>, i64)> = sqlx::query_as(
        "SELECT provider_id, backend_id, epoch FROM storage.provider_owner FOR UPDATE",
    )
    .fetch_optional(&mut *tx)
    .await?;
    let epoch = match row {
        None => {
            if instance.is_some() {
                return Err(StorageError::StateMismatch(
                    "the backend directory belongs to other provider state: \
                     it has an instance id, and this state notes none",
                ));
            }
            let created = create().await?;
            sqlx::query(
                "INSERT INTO storage.provider_owner (provider_id, backend_id, epoch) \
                 VALUES ($1, $2, 1)",
            )
            .bind(provider.as_bytes().to_vec())
            .bind(created.as_bytes().to_vec())
            .execute(&mut *tx)
            .await?;
            1
        }
        Some((owner, backend, epoch)) => {
            if owner != provider.as_bytes() {
                return Err(StorageError::StateMismatch(
                    "the provider state belongs to another provider id",
                ));
            }
            if instance.map(|id| id.as_bytes().to_vec()) != Some(backend) {
                return Err(StorageError::StateMismatch(
                    "the provider state belongs to another backend directory",
                ));
            }
            let epoch = epoch.checked_add(1).ok_or(StorageError::Corrupt("epoch"))?;
            sqlx::query("UPDATE storage.provider_owner SET epoch = $1")
                .bind(epoch)
                .execute(&mut *tx)
                .await?;
            epoch
        }
    };
    tx.commit().await?;
    Ok(epoch)
}

/// Keeps the claim connection, and with it the claim lock, until `stop`
/// fires or the connection fails, proving every [`CLAIM_PING`] that it
/// still holds the lock.
async fn watch_claim(
    mut conn: PgConnection,
    state: Arc<ClaimState>,
    mut stop: tokio::sync::oneshot::Receiver<()>,
) {
    loop {
        tokio::select! {
            _ = &mut stop => break,
            () = tokio::time::sleep(CLAIM_PING) => {}
        }
        let ping = tokio::time::timeout(CLAIM_PING_LIMIT, conn.ping()).await;
        if !matches!(ping, Ok(Ok(()))) {
            state.lost.store(true, Ordering::Release);
            tracing::error!("the provider state claim connection failed; the provider stops");
            return;
        }
    }
    state.lost.store(true, Ordering::Release);
    let _ = sqlx::query("SELECT pg_advisory_unlock($1, 0)")
        .bind(CLAIM_LOCK_SPACE)
        .execute(&mut conn)
        .await;
    let _ = conn.close().await;
}
