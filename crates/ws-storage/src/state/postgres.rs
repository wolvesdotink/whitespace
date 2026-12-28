//! The state store on Postgres.
//!
//! # Transactions and locks
//!
//! Serving an object that is served is one statement without a
//! transaction or a lock, see [`PgStateStore::served_now`]. Every
//! transaction but a usage read starts with `SET TRANSACTION
//! ISOLATION LEVEL READ COMMITTED` and `SET LOCAL synchronous_commit TO
//! on`, whatever the server or pool defaults are. Read committed is the
//! level the lock rule of section 10.3 needs: each statement sees what
//! other transactions committed before it started, so a statement that
//! runs after a lock was granted sees every change the previous holder of
//! the lock made, including its provider clock reading. Synchronous commit
//! makes each step durable before it returns, as section 10.3 requires
//! before the next step.
//!
//! A usage read ([`StateStore::account_usage`],
//! [`StateStore::upload_usage`]) starts with `SET TRANSACTION ISOLATION
//! LEVEL REPEATABLE READ` instead, so that its clock reading and its count
//! come from one snapshot. It changes nothing. Every transaction, usage
//! reads included, takes the ownership fence first: the owner row of a
//! claimed store or the shared-mode lock of a shared one, see below. For a
//! usage read in shared mode the fence is weaker than for a step: the
//! transaction fixes its snapshot when it asks for the shared-mode lock,
//! so a read that waits there behind a first claim can get the lock after
//! the claim commits and still see no owner row, and return the usage
//! from before the claim. No step that changes state has this gap,
//! because each one checks ownership at read committed.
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
//!   decide its generation once. The reservation inserts the record of
//!   its grant id in its last statement, after the clock row; the insert
//!   of a new row waits only for an insert of the same grant id, and every
//!   such insert holds the grant id lock, so it waits for nothing.
//!
//! - The account lock is a transaction-scoped advisory lock keyed by the
//!   account, see [`lock_account`], taken in exclusive or in shared mode.
//!   The three steps that admit bytes for an account take it: the
//!   reservation step, after the grant id lock; lease acceptance, after
//!   its content id locks; and step 2 ([`StateStore::make_servable`]),
//!   after its content id lock. With a limit that the step checks, each
//!   takes it exclusive, step 2 for the uploader and every account with a
//!   hold without a size on the object, in ascending order of their keys.
//!   Without one, the reservation and the lease take their account's lock
//!   shared, so that each is ordered against the ending of the account
//!   (rule 6), which takes it exclusive for its insert into the list of
//!   ended accounts and takes no other lock then. Step 2 takes no account
//!   lock without a limit: the revocation orders it against the ending.
//!   Each step takes it before the grant record row and the provider
//!   clock row. While it holds it, a step waits for no other lock but the
//!   grant record row it names and the clock row.
//!
//! - The owner row and the shared-mode lock, together the ownership
//!   fence. A store that holds a claim
//!   (see [`PgStateStore::claim`]) locks the row of `provider_owner` in
//!   share mode in the first statement of every transaction, before any
//!   lock below. A store in shared mode takes the shared-mode lock, a
//!   transaction-scoped advisory lock, shared in its first statement and
//!   then checks that no owner row exists. Only a claim locks either
//!   exclusively, in a transaction that takes no other lock, so they
//!   order nothing else.
//!
//! The order is: the owner row of a claimed store or the shared-mode lock
//! of a shared one, then the grant id lock, then content id locks in
//! ascending order, then account locks in ascending order of their keys,
//! then the grant record row, then the provider clock row. No step holds a
//! grant id lock and a content id lock together, and a grant id lock is
//! always the first lock of its transaction after the owner row or the
//! shared-mode lock, which only a claim waits for, so two grant ids whose
//! advisory keys collide only wait for each other. No step that holds an
//! account lock waits for a content id lock: the reservation takes none,
//! and lease acceptance and step 2 take all of their content id locks
//! first. A step that takes several account locks takes them in ascending
//! order of their keys, and two accounts whose keys collide share one
//! lock. No step that holds a grant record row waits for a content id lock
//! or an account lock: the steps that hold the grant id lock take no
//! content id lock at all, and step 2 and the discard take the record row
//! after their other locks. And no step waits for a grant record row while
//! it holds the clock row: each step that locks an existing record row
//! locks it before the clock row, and after the clock read it changes only
//! that row; the one insert after the clock row, the reservation's, waits
//! for nothing, see above.
//!
//! The paths, checked against that order:
//!
//! Every path that takes a lock starts with the ownership fence. After it:
//!
//! - reservation: grant id, a plain read that no record exists and one
//!   of the revocation list, account (exclusive with a limit, shared
//!   otherwise), a plain read of the list of ended accounts, clock, then
//!   the insert of the record;
//! - release, staging, step 1, record removal: grant id, record row, and
//!   for step 1 and record removal the clock;
//! - step 2: content id, the file check of another attached generation,
//!   accounts (with a byte limit), record row, plain reads of the list of
//!   ended accounts and the revocation list, clock;
//! - discard of a staged generation: content id, record row;
//! - lease acceptance, ordinary or conditional: content ids ascending,
//!   the file check of each attached generation, account (exclusive with
//!   a byte limit, shared otherwise), clock, then a plain read of the
//!   list of ended accounts;
//! - removal of passed holds, deletion decision: content id, clock;
//! - reconciliation of missing bytes: content id, then the generation's
//!   fence and its file check;
//! - delisting: content id;
//! - serving, only if one statement without a lock finds no object to
//!   serve: content id row in share mode, then the clock row if the object
//!   is attached and not delisted;
//! - restart recovery: grant record rows, no advisory lock;
//! - usage reads: no other lock;
//! - the ending of an account ([`end_account`]), which takes the
//!   ownership fence in its own form, see there: first the account lock
//!   exclusive and the row of the list of ended accounts it inserts; then
//!   for each grant, the grant id lock, the revocation row it inserts,
//!   then the record row; then for each content id, the content id lock,
//!   then the clock row, where it reads the stored provider clock under
//!   its row and never stores a reading. Each in a transaction of its
//!   own, so it never holds two content id locks, a grant id lock and a
//!   content id lock, or an account lock and any other lock together;
//! - removal of passed revocations: clock, then the revocation rows it
//!   deletes. Only the ending writes a revocation row, and it never waits
//!   for the clock row, so this adds no edge that comes back;
//! - removal of passed endings: clock, then the rows of the list of ended
//!   accounts it notes or deletes. Only the ending inserts such a row,
//!   holding no clock row and waiting for no lock after its insert, so
//!   this adds no edge that comes back either.
//!
//! A file check reads only metadata: whether a regular file exists under
//! the generation's final name, and its length. It never reads the bytes,
//! and waits for no lock. Step 2 makes it holding the ownership fence and
//! one content id lock; lease acceptance holding the ownership fence and
//! the content id locks of the lease; neither holds an account lock, a
//! record row or the clock row then, and neither takes the generation's
//! fence. The fence is not needed there: no step of the provider creates
//! or deletes the file of an attached generation (the creation ends
//! before step 1, and a deletion needs the generation detached and
//! listed, which only a step that holds its content id lock does), so
//! while the step holds that lock only a loss outside the provider
//! changes the answer. The reconciliation of missing bytes waits for the
//! fence after its content id lock, as before. So no file check adds an
//! edge to the lock order.
//!
//! # Accounting
//!
//! An account's usage at a provider clock reading is the sum of the sizes
//! of its live holds that have a size, plus the size of each of its
//! pending uploads (reserved, or completed and waiting for step 2) whose
//! content id and size no such hold covers, each content id and size
//! counted once. [`usage_in`] computes it in one statement. The rules:
//!
//! 1. An expired hold is no hold. A hold whose retain until has passed at
//!    a step's reading counts for nothing, and a step that raises it
//!    overwrites its size and retain until as for a new hold
//!    ([`raise_hold`]). The sweep deletes such rows under the content id
//!    lock ([`StateStore::reclaim_holds`]).
//! 2. One clock reading per decision. Every admission (reservation, lease,
//!    step 2) reads the provider clock once, under the clock row lock, and
//!    uses that reading for the quota and for every other check of the
//!    step. The check before a grant reads it once without the lock,
//!    since it writes nothing, and counts in the same snapshot.
//! 3. A hold is sized only on a file that exists. A hold gains a size, or
//!    a size that had passed is renewed, only in a step that finds the
//!    object attached and its file present at its recorded length,
//!    checked under the content id lock before the admission. A lease on
//!    an attached live object whose file is present records the size. A
//!    lease on any other object records a hold without a size; that
//!    includes an attached object whose file is missing or of another
//!    length, which counts as absent: a live hold of the account with a
//!    size keeps it, a new hold has none, and an applied lease detaches
//!    the dead generation in the same step, as the reconciliation of
//!    missing bytes does; a refused lease changes nothing.
//! 4. Step 2 admits everything it attaches: under the locks of the
//!    uploader and of every account with a hold without a size on the
//!    object, it admits the uploader's charge and the charge of every
//!    live hold without a size together. If one does not fit, it attaches
//!    nothing and changes no hold. Step 2 keeps another attached
//!    generation, and discards the upload as a copy, only if that
//!    generation's file is present at its recorded length under the
//!    content id lock. Otherwise it detaches that generation in the same
//!    step, as the reconciliation does, and admits the upload's
//!    attachment by this rule.
//! 5. So every attached generation of a live object has a live hold with
//!    a size: each raise of a retain until raises a hold of an account to
//!    the same value, a hold is removed only once it passed or its object
//!    ended, and a live hold on an attached object has a size. Objects
//!    from before the accounting are the exception. A retain-until
//!    recorded before per-account holds can keep an attached generation
//!    live without a charge, including a generation attached later under
//!    that deadline. A newer per-account hold charges the object while
//!    that hold is live. A pending upload stored before accounts were
//!    noted counts for no account. See
//!    [`AccountUsage`](crate::AccountUsage).
//! 6. Ending an account removes its holds and its name, and never extends
//!    anything. [`end_account`] runs when the hub deleted the account,
//!    in steps over the state, each under the locks of the order above.
//!
//!    First it puts the account on the list of ended accounts, in a step
//!    under the account's lock in exclusive mode. Every lease and
//!    reservation of the account holds that lock, shared or exclusive,
//!    and reads the list under it: a lease after its clock reading, a
//!    reservation before its. So each either commits before the insert,
//!    and the steps below find what it wrote, or reads the entry and
//!    changes nothing: the lease or the reservation is refused with
//!    `account_not_served`. This holds also for a lease that the hub
//!    signed before the deletion and that reaches the provider after the
//!    ending, such as one whose delivery went on after the hub dropped the
//!    request. Step 2 of an upload of the account reads the list too and
//!    then attaches nothing and starts no hold, but it holds the account's
//!    lock only with a limit; the revocations below order it.
//!
//!    Then it puts the grant ids of the account's grants on the
//!    revocation list, each in a step under its grant id lock that also
//!    clears the account of the grant's record, so the record's pending
//!    upload counts for no account. A reservation of a revoked grant id is
//!    refused, and step 2 of an upload under one attaches nothing and
//!    starts no hold.
//!
//!    Then, for each content id that a hold of the account or the account
//!    of the attached generation names, in a step under the content id
//!    lock and the clock row, it removes the account's hold and clears the
//!    object's account. If the removed hold had the object's retain until,
//!    it lowers the retain until to the latest retain until of the holds
//!    that remain, or, if none remains, to the latest time that has passed
//!    with the skew at the stored provider clock, never later than it was.
//!    Every other hold keeps its retain until and its size. So the
//!    account's usage is zero from then on; an object that a live hold of
//!    another account keeps stays live as long as that hold and is charged
//!    to that account only; and an object that only the account's holds
//!    kept is no longer live at once, and the sweep decides it and deletes
//!    its bytes. Rules 1 to 5 still hold: no hold gains a size or a later
//!    retain until, and a retain until goes down only to that of a hold
//!    that remains, so no hold outlasts its object and every live object
//!    with an attached generation keeps a live hold with a size. A retain
//!    until recorded before per-account holds stays only while it is later
//!    than every hold of the account; once a hold of the account raised
//!    it, the rows no longer show it and it ends with that hold.
//!
//!    The ending runs in any process, such as the worker, and reads no
//!    system time: it reads the stored provider clock under its row and
//!    never stores a reading. Every later reading of the provider is at
//!    least the stored value, so an object lowered to the stored value
//!    less the skew is not live at any of them. A state whose clock was
//!    never read stores the earliest time, and then the earliest time is
//!    the bound. Serving stops at once, not after the clock skew. The skew
//!    covers a hub and a provider whose clocks differ, so that a provider
//!    never ends an object before the time a lease promised by the hub's
//!    clock. Here the hub's own provider ends holds that the hub itself
//!    gives up, and nobody relies on them any more, so that reason does
//!    not apply.
//!
//!    The list of ended accounts names the account, on purpose, for a
//!    bounded time. The first sweep that reads the entry notes its own
//!    reading as R: a sweep reads the unseen entries before it reads the
//!    clock, so R is taken after the insert committed. An entry that
//!    commits after a sweep's read waits for the next sweep. The sweep
//!    removes the entry at its first reading at or after R plus
//!    [`ENDING_KEPT_SECS`](rules::ENDING_KEPT_SECS), 4200 seconds. The hub
//!    signs a lease of an account only before it deletes the account, so
//!    before R is taken, and the hub's clock is at most the skew, 300
//!    seconds, ahead of the provider's, so the lease's issued at is at
//!    most R plus 300. Check 3 of section 10.4 refuses the lease
//!    once the provider clock reaches its issued at plus 3900 seconds, so
//!    at R plus 4200 at the latest. The removal and a lease's read of the
//!    list both hold the clock row, so a lease that no longer finds the
//!    entry reads a clock at or after the removal's and is refused as
//!    expired. The same bound covers every grant of the account: its
//!    expires at is at most its issued at plus 3600, so its completion
//!    deadline is at most R plus 4200 as well. So, while the entry lasts,
//!    the list refuses every reservation of the account, and the
//!    revocations order step 2 against the ending.
//!
//!    [`limit_hold`] is the last of these steps alone, for an account that
//!    goes on: the hub calls it for an object of a manifest it deleted, or
//!    keeps for its moderators alone. It removes the account's hold or lowers
//!    it to a time the hub still promised for another manifest.
//!
//! 7. The store of a provider that runs in the hub's process can ask which
//!    objects the hub still renews a lease for or keeps for its moderators
//!    ([`PgStateStore::renewed_by`]). It never offers such an object for
//!    deletion, however long ago its retain until passed, for example
//!    because the hub was away. The object is not live, so nobody is
//!    served it and rule 1 holds for its holds. It waits: a late lease
//!    keeps it, and so does an upload of the same bytes, as if it had not
//!    ended. To a conditional lease it is absent, so no registration
//!    takes it up. The upload and the deletion decision ask for their
//!    object again under its content id lock. In such a store the byte
//!    limit refuses only conditional leases, which registrations and
//!    derivations send. Any other lease is a renewal: its objects were
//!    admitted at the registration, and a refusal would leave them stored
//!    and served to nobody.
//!
//! The provider clock row is the last lock. Every step that acts on a
//! clock reading locks it after its other locks, with `SELECT ... FOR
//! UPDATE`, and samples the system time only once it holds it. The one
//! exception is the ending of an account, which reads the stored value
//! under the row and samples nothing (rule 6). So no step acts on a
//! system time sampled before a lock wait. The clock row is the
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
//! lock. It runs at most plain reads, which lock nothing, statements on
//! rows it locked before it took the fence, and a commit. A sequence that
//! waits for a fence while it holds database locks is the staging step, a
//! release, or the reconciliation of a generation without bytes, and no
//! fence holder waits for any of those locks. So no cycle exists: every
//! fence holder goes on without a database lock and releases the fence.
//! The sequences that hold a fence:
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
//! - the reconciliation of an attached generation whose bytes the backend
//!   does not have ([`StateStore::detach_missing`]), from its check of the
//!   bytes to its commit. It holds the content id lock, so it changes only
//!   that object's row and lists a generation that is attached, which no
//!   other step lists while the lock is held;
//! - the deletion of a listed generation, around the unlink only: it
//!   checks that the generation is not attached before it waits for the
//!   fence, and forgets the generation after it released it;
//! - restart recovery, around its check that nothing names a generation
//!   and the unlink. The check needs a pool connection. Staging steps hold
//!   their connections while they wait for a fence, so a pool that they
//!   fill would stall this check; recovery runs while no upload runs,
//!   so none waits then.

mod meter;

use std::future::Future;
use std::path::{Path, PathBuf};
use std::pin::Pin;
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
    CandidatePage, CompleteOutcome, Decision, DelistFeed, Fencer, LeaseOutcome, LeaseRequest,
    MissingCheck, MissingOutcome, RemovalOutcome, Reservation, ReserveOutcome, ServableOutcome,
    Served, StagedObject, StateStore, TryFencer,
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
    Migration::new(
        6,
        "account_ending",
        include_str!("../../migrations/0006_account_ending.sql"),
    ),
    Migration::new(
        7,
        "ended_accounts",
        include_str!("../../migrations/0007_ended_accounts.sql"),
    ),
    Migration::new(
        8,
        "metering",
        include_str!("../../migrations/0008_metering.sql"),
    ),
];

/// Returns those of the content ids that the hub still renews a lease for,
/// or keeps for its moderators, at the provider when its clock reads the
/// given time, see [`PgStateStore::renewed_by`]. It reads the hub's
/// records on the store's own connection, inside a step, and takes no lock.
pub type RenewedObjects =
    for<'c> fn(&'c mut PgConnection, ProviderId, UnixTime, &'c [ContentId]) -> RenewedFuture<'c>;

/// Returns those of the content ids that the hub knows as attachments of
/// private messages, see [`PgStateStore::attached_by`]. It reads the hub's
/// records on the store's own connection, inside a step, and takes no lock.
pub type AttachedObjects = for<'c> fn(&'c mut PgConnection, &'c [ContentId]) -> RenewedFuture<'c>;

/// The future of a [`RenewedObjects`] and of an [`AttachedObjects`].
pub type RenewedFuture<'c> =
    Pin<Box<dyn Future<Output = Result<Vec<ContentId>, sqlx::Error>> + Send + 'c>>;

/// Whether the hub lets nobody download the object for now, see
/// [`PgStateStore::withheld_by`].
pub type WithheldObject = for<'c> fn(&'c mut PgConnection, ContentId) -> WithheldFuture<'c>;

/// The future of a [`WithheldObject`].
pub type WithheldFuture<'c> = Pin<Box<dyn Future<Output = Result<bool, sqlx::Error>> + Send + 'c>>;

/// A [`StateStore`] in the `storage` schema of a Postgres database.
///
/// A store runs in one of two ownership modes:
///
/// - Shared mode, the store that [`new`](Self::new) returns. Several
///   processes of one provider can share one database: the locks and the
///   provider clock live in the database. A shared store refuses every
///   step with [`StorageError::StateOwned`] once the database has an owner
///   row, so it never changes state that a claimed process owns.
/// - Claimed mode, the store that [`claim`](Self::claim) returns. A
///   deployment that runs one process per state and directory, as the
///   hosted provider does, claims the state first, and every later step
///   of the claimed store checks that the claim still holds.
///
/// So an operation on a database that has an owner row fails unless the
/// store holds the claim.
#[derive(Debug, Clone)]
pub struct PgStateStore {
    pool: PgPool,
    claim: Option<Arc<ClaimState>>,
    renewed: Option<(ProviderId, RenewedObjects)>,
    withheld: Option<WithheldObject>,
    attached: Option<AttachedObjects>,
    #[cfg(test)]
    hooks: Hooks,
}

impl PgStateStore {
    /// A store on `pool` in shared mode, see the type docs. Call
    /// [`migrate`](Self::migrate) once before first use.
    pub fn new(pool: PgPool) -> Self {
        Self {
            pool,
            claim: None,
            renewed: None,
            withheld: None,
            attached: None,
            #[cfg(test)]
            hooks: Hooks::new(),
        }
    }

    /// Keeps an object whose retain until has passed while `renewed` names
    /// it for `provider`, the id of this store's provider, and lets a late
    /// lease take it up again, see rule 7 of the module docs. Only for the
    /// provider in the hub's own process: any other provider deletes by
    /// section 10.4 alone.
    #[must_use]
    pub fn renewed_by(mut self, provider: ProviderId, renewed: RenewedObjects) -> Self {
        self.renewed = Some((provider, renewed));
        self
    }

    /// Answers a download of an object that `withheld` names as one of an
    /// object the provider does not have, until it names it no longer. Nothing
    /// else changes: its holds, its bytes and what the hub itself reads. A
    /// download that runs goes on. Only for the provider in the hub's own
    /// process.
    #[must_use]
    pub fn withheld_by(mut self, withheld: WithheldObject) -> Self {
        self.withheld = Some(withheld);
        self
    }

    /// Counts the bytes served of an object that `attached` names for the
    /// platform alone, see `crate::meter`. Only for the provider in the hub's
    /// own process: no other one knows what an attachment is.
    #[must_use]
    pub fn attached_by(mut self, attached: AttachedObjects) -> Self {
        self.attached = Some(attached);
        self
    }

    /// Those of `ids` that wait for a renewal once they ended, see rule 7
    /// of the module docs.
    async fn still_renewed(
        &self,
        tx: &mut Transaction<'static, Postgres>,
        clock: UnixTime,
        ids: &[ContentId],
    ) -> Result<Vec<ContentId>, StorageError> {
        match self.renewed {
            Some((provider, renewed)) if !ids.is_empty() => {
                Ok(renewed(tx, provider, clock, ids).await?)
            }
            _ => Ok(Vec::new()),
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
        self.begin_with(
            "SET TRANSACTION ISOLATION LEVEL READ COMMITTED; SET LOCAL synchronous_commit TO on",
        )
        .await
    }

    /// What is served for `content_id`, in one statement and so of one
    /// moment: the owner of the state, the object, the list of delisted
    /// content ids and the stored clock. `None` for everything else, a
    /// refusal and a claim another process took included: only the step
    /// under the locks decides that.
    ///
    /// It takes no lock, because it changes nothing: a step that detaches or
    /// delists the object and commits before this statement starts is seen,
    /// so a download that starts after a takedown gets nothing. One that
    /// commits later ends the download at its next piece. The lock would only
    /// make a download wait for a step that has not committed.
    async fn served_now(
        &self,
        content_id: ContentId,
        system: &dyn SystemClock,
    ) -> Result<Option<Served>, StorageError> {
        if let Some(claim) = &self.claim {
            claim.check()?;
        }
        // The system time first, then the stored clock, as `peek_clock` says.
        let now = system.now();
        hook!(self.hooks, ClockSampled);
        type Row = (i64, Option<Vec<u8>>, Option<i64>, Option<i32>, i64);
        let row: Option<Row> = sqlx::query_as(
            "SELECT o.retain_until, o.generation, o.size, o.media_type, c.value
             FROM storage.objects o CROSS JOIN storage.provider_clock c
             WHERE o.content_id = $1
               AND NOT EXISTS (SELECT 1 FROM storage.delisted d WHERE d.content_id = $1)
               AND CASE WHEN $2::bigint IS NULL
                   THEN NOT EXISTS (SELECT 1 FROM storage.provider_owner)
                   ELSE EXISTS (SELECT 1 FROM storage.provider_owner
                                WHERE epoch = $2 AND state = 'bound') END",
        )
        .bind(content_id.to_bytes().to_vec())
        .bind(self.claim.as_ref().map(|claim| claim.epoch))
        .fetch_optional(&self.pool)
        .await?;
        let Some((retain_until, generation, size, media_type, stored)) = row else {
            return Ok(None);
        };
        let clock = decode_time(stored).max(now);
        let live = rules::is_live(decode_time(retain_until), clock);
        let object = object_row((retain_until, generation, size, media_type))?;
        Ok(object.attached.filter(|_| live))
    }

    /// Begins a reading transaction whose statements all see one snapshot,
    /// for a usage read: its clock reading and its count come from the
    /// same state.
    async fn begin_snapshot(&self) -> Result<Transaction<'static, Postgres>, StorageError> {
        self.begin_with("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ")
            .await
    }

    async fn begin_with(
        &self,
        settings: &'static str,
    ) -> Result<Transaction<'static, Postgres>, StorageError> {
        if let Some(claim) = &self.claim {
            claim.check()?;
        }
        let mut tx = self.pool.begin().await?;
        sqlx::raw_sql(settings).execute(&mut *tx).await?;
        match &self.claim {
            Some(claim) => {
                // A claim by another process raises the epoch under an
                // exclusive lock of this row, so it waits for this step,
                // and every step that starts after it fails here.
                let epoch: Option<(i64, String)> =
                    sqlx::query_as("SELECT epoch, state FROM storage.provider_owner FOR SHARE")
                        .fetch_optional(&mut *tx)
                        .await?;
                if !matches!(&epoch, Some((epoch, state)) if *epoch == claim.epoch && state == "bound")
                {
                    claim.mark_lost();
                    return Err(StorageError::StateLost);
                }
            }
            None => {
                // In shared mode, a first claim takes this lock
                // exclusively before writing the owner row. A Read
                // Committed transaction checks for the row in a fresh
                // snapshot after acquiring the lock. A Repeatable Read
                // usage transaction can retain the snapshot it took
                // before waiting for the lock.
                sqlx::query("SELECT pg_advisory_xact_lock_shared($1, $2)")
                    .bind(CLAIM_LOCK_SPACE)
                    .bind(SHARED_MODE_KEY)
                    .execute(&mut *tx)
                    .await?;
                let owned: bool =
                    sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM storage.provider_owner)")
                        .fetch_one(&mut *tx)
                        .await?;
                if owned {
                    return Err(StorageError::StateOwned);
                }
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
/// when the transaction ends. See the module documentation for the steps
/// that take it and where it sits in the lock order. Two accounts whose
/// keys fold to the same value only wait for each other.
async fn lock_account(
    tx: &mut Transaction<'static, Postgres>,
    account: AccountId,
) -> Result<(), StorageError> {
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(ACCOUNT_LOCK_SPACE)
        .bind(account_key(&account))
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// Takes the lock of an account shared: a step that admits nothing
/// against a limit but must not interleave with the ending of the account
/// (rule 6 of the module docs). It waits only for a holder of the lock in
/// exclusive mode: a step that admits bytes against a limit, or the
/// ending's insert into the list of ended accounts.
async fn lock_account_shared(
    tx: &mut Transaction<'static, Postgres>,
    account: AccountId,
) -> Result<(), StorageError> {
    sqlx::query("SELECT pg_advisory_xact_lock_shared($1, $2)")
        .bind(ACCOUNT_LOCK_SPACE)
        .bind(account_key(&account))
        .execute(&mut **tx)
        .await?;
    Ok(())
}

/// The second key of the lock of `account`: its 16 bytes folded into 4. A
/// step that takes several account locks takes them in ascending order of
/// this key.
fn account_key(account: &AccountId) -> i32 {
    let mut folded = [0u8; 4];
    for (i, byte) in account.as_bytes().iter().enumerate() {
        folded[i % 4] ^= byte;
    }
    i32::from_be_bytes(folded)
}

/// The usage of an account at the provider clock reading `clock`, read
/// inside `tx` in one statement, as it would be with the charges a step
/// proposes. See "Accounting" in the module docs for what counts.
///
/// - `except` is a grant id whose record is left out, such as the record
///   of the reservation being admitted or of the upload being attached.
/// - `holds` are holds the step would give a size: each content id and the
///   object's size. One that a live hold of the account with a size covers
///   already adds nothing.
/// - `upload` is an upload the step would add as pending: its content id
///   and the grant's size. It adds nothing if a live hold with a size of
///   that content id and size, a hold of `holds`, or another pending
///   upload of the account with the same content id and size covers it.
///
/// Whether a hold is live is decided at `clock` alone. The returned
/// `uploads` counts the account's reserved records apart from `except`,
/// and `added` is what `holds` add to the stored bytes.
///
/// One statement reads the holds and the pending uploads, so both come
/// from one snapshot. Read apart, under READ COMMITTED, an upload that
/// attaches its object and clears its pending mark between the two reads
/// would count in neither, and an upload over the limit would pass.
async fn usage_in(
    tx: &mut Transaction<'static, Postgres>,
    account: AccountId,
    except: Option<GrantId>,
    clock: UnixTime,
    holds: &[(ContentId, u64)],
    upload: Option<(ContentId, u64)>,
    #[cfg(test)] hooks: &Hooks,
) -> Result<Usage, StorageError> {
    let key = account.as_bytes().to_vec();
    let except = except.map_or_else(Vec::new, |g| g.as_bytes().to_vec());
    // A hold whose retain until is at or before this bound has passed.
    let passed = rules::passed_bound(clock).map(encode_time);
    let new_ids: Vec<Vec<u8>> = holds.iter().map(|(id, _)| id.to_bytes().to_vec()).collect();
    let new_sizes = holds
        .iter()
        .map(|(_, size)| encode_size(*size))
        .collect::<Result<Vec<_>, _>>()?;
    let upload_id = upload.map(|(id, _)| id.to_bytes().to_vec());
    let upload_size = upload.map(|(_, size)| encode_size(size)).transpose()?;
    let (stored, added, pending, uploads): (i64, i64, i64, i64) = sqlx::query_as(
        "WITH live AS ( \
             SELECT content_id, size FROM storage.account_holds \
             WHERE account = $1 AND size IS NOT NULL \
               AND (retain_until = $4 OR $3::bigint IS NULL OR retain_until > $3)), \
         added AS ( \
             SELECT DISTINCT n.content_id, n.size \
             FROM unnest($5::bytea[], $6::bigint[]) AS n(content_id, size) \
             WHERE NOT EXISTS (SELECT 1 FROM live l WHERE l.content_id = n.content_id)), \
         held AS (SELECT content_id, size FROM live UNION ALL SELECT content_id, size FROM added), \
         uploads AS ( \
             SELECT COALESCE(r.upload_content_id, r.grant_id) AS content_id, \
                    r.upload_size AS size \
             FROM storage.grant_records r \
             WHERE r.account = $1 AND (r.state = 'reserved' OR r.pending) AND r.grant_id <> $2 \
             UNION ALL SELECT $7::bytea, $8::bigint WHERE $7::bytea IS NOT NULL), \
         pending AS ( \
             SELECT DISTINCT u.content_id, u.size FROM uploads u \
             WHERE NOT EXISTS (SELECT 1 FROM held h \
                               WHERE h.content_id = u.content_id AND h.size = u.size)) \
         SELECT \
             (SELECT COALESCE(SUM(size), 0)::bigint FROM held), \
             (SELECT COALESCE(SUM(size), 0)::bigint FROM added), \
             (SELECT COALESCE(SUM(size), 0)::bigint FROM pending), \
             (SELECT count(*) FROM storage.grant_records r \
              WHERE r.account = $1 AND r.state = 'reserved' AND r.grant_id <> $2)",
    )
    .bind(&key)
    .bind(&except)
    .bind(passed)
    .bind(encode_time(UnixTime::NEVER))
    .bind(&new_ids)
    .bind(&new_sizes)
    .bind(upload_id)
    .bind(upload_size)
    .fetch_one(&mut **tx)
    .await?;
    hook!(hooks, UsageRead);
    Ok(Usage {
        usage: AccountUsage {
            stored_bytes: decode_size(stored)?,
            pending_bytes: decode_size(pending)?,
            uploads: u32::try_from(uploads).unwrap_or(u32::MAX),
        },
        added: decode_size(added)?,
    })
}

/// What [`usage_in`] counted.
#[derive(Debug, Clone, Copy)]
struct Usage {
    /// The usage with the proposed charges.
    usage: AccountUsage,
    /// The bytes the proposed holds add to the stored bytes.
    added: u64,
}

impl Usage {
    /// Whether the usage passes a limit of `limits`, with one more upload
    /// counted if `upload`.
    fn exceeds(&self, limits: &AccountLimits, upload: bool) -> bool {
        let uploads = upload
            && limits
                .max_uploads
                .is_some_and(|max| self.usage.uploads >= max);
        let bytes = limits.max_bytes.is_some_and(|max| {
            self.usage
                .stored_bytes
                .saturating_add(self.usage.pending_bytes)
                > max
        });
        uploads || bytes
    }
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

/// The stored provider clock, read under its row lock, without sampling
/// the system time and without storing anything. For a step that runs
/// outside the provider process, see [`end_account`]. The row holds the
/// earliest time until a step first stores a reading.
async fn stored_clock(tx: &mut Transaction<'static, Postgres>) -> Result<UnixTime, StorageError> {
    let stored: i64 = sqlx::query_scalar("SELECT value FROM storage.provider_clock FOR UPDATE")
        .fetch_one(&mut **tx)
        .await?;
    Ok(decode_time(stored))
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
/// a step that holds the content id lock, has admitted the hold at the
/// provider clock reading `clock`, and raises the object's retain until
/// at least as far, so a hold never outlasts its object. `size` is what
/// the hold charges once admitted.
///
/// A hold that is live at `clock` keeps its size if `size` is `None`, and
/// its retain until only moves later. A hold that has passed at `clock`
/// is no hold (rule 1 of the module docs): it is overwritten as a new
/// hold would be written, with `size` and `retain_until`, so no expired
/// size or retain until is carried into the new hold.
async fn raise_hold(
    tx: &mut Transaction<'static, Postgres>,
    content_id: ContentId,
    account: AccountId,
    retain_until: UnixTime,
    size: Option<u64>,
    clock: UnixTime,
) -> Result<(), StorageError> {
    let passed = rules::passed_bound(clock).map(encode_time);
    // Every expression of the update reads the row as it was before it.
    sqlx::query(
        "INSERT INTO storage.account_holds AS h (content_id, account, retain_until, size) \
         VALUES ($1, $2, $3, $4) ON CONFLICT (content_id, account) \
         DO UPDATE SET \
             retain_until = CASE \
                 WHEN h.retain_until = $6 OR $5::bigint IS NULL OR h.retain_until > $5 \
                 THEN GREATEST(h.retain_until, $3) ELSE $3 END, \
             size = CASE \
                 WHEN h.retain_until = $6 OR $5::bigint IS NULL OR h.retain_until > $5 \
                 THEN COALESCE($4, h.size) ELSE $4 END",
    )
    .bind(content_id.to_bytes().to_vec())
    .bind(account.as_bytes().to_vec())
    .bind(encode_time(retain_until))
    .bind(size.map(encode_size).transpose()?)
    .bind(passed)
    .bind(encode_time(UnixTime::NEVER))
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

/// Detaches `generation` from `content_id` and lists it for deletion,
/// inside a step that holds the content id lock and found the generation
/// attached and its file missing or of another length than the recorded
/// size. The retain until and the holds stay, as in
/// [`StateStore::detach_missing`].
async fn detach(
    tx: &mut Transaction<'static, Postgres>,
    content_id: ContentId,
    generation: GenerationId,
) -> Result<(), StorageError> {
    sqlx::query(
        "UPDATE storage.objects SET generation = NULL, size = NULL, media_type = NULL \
         WHERE content_id = $1",
    )
    .bind(content_id.to_bytes().to_vec())
    .execute(&mut **tx)
    .await?;
    list_for_deletion(tx, generation).await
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

/// Whether `grant_id` is on the revocation list. Read inside a step that
/// holds the grant id lock or the grant record row, see rule 6 of the
/// module docs.
async fn revoked_in(
    tx: &mut Transaction<'static, Postgres>,
    grant_id: GrantId,
) -> Result<bool, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM storage.revoked_grants WHERE grant_id = $1)",
    )
    .bind(grant_id.as_bytes().to_vec())
    .fetch_one(&mut **tx)
    .await?)
}

/// Whether `account` is on the list of ended accounts. A plain read that
/// waits for no lock. Read inside a step that holds the account's lock,
/// shared or exclusive, which orders it against the ending's insert, see
/// rule 6 of the module docs.
async fn ended_in(
    tx: &mut Transaction<'static, Postgres>,
    account: AccountId,
) -> Result<bool, StorageError> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM storage.ended_accounts WHERE account = $1)",
    )
    .bind(account.as_bytes().to_vec())
    .fetch_one(&mut **tx)
    .await?)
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

/// The accounts with a hold without a size on `content_id`, live or not.
/// Read inside a step that holds the content id lock, under which every
/// hold of the content id changes, so the set stays true until it commits.
async fn sizeless_holders(
    tx: &mut Transaction<'static, Postgres>,
    content_id: ContentId,
) -> Result<Vec<AccountId>, StorageError> {
    let accounts: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT account FROM storage.account_holds WHERE content_id = $1 AND size IS NULL",
    )
    .bind(content_id.to_bytes().to_vec())
    .fetch_all(&mut **tx)
    .await?;
    accounts.iter().map(|a| decode_account(a)).collect()
}

impl PgStateStore {
    /// Rule 4 of the module docs, inside step 2, which holds the content id
    /// lock of `staged`, the locks of the uploader and of every account
    /// with a hold without a size on the object, and the clock row, and is
    /// about to attach `staged`. Returns whether every charge that the
    /// attachment makes fits its account's byte limit at `clock`: the
    /// uploader's upload hold, which replaces its pending upload, and the
    /// size of every hold without a size that is live at `clock`. Nothing
    /// changes here.
    async fn attach_fits(
        &self,
        tx: &mut Transaction<'static, Postgres>,
        staged: &StagedObject,
        limits: &AccountLimits,
        clock: UnixTime,
    ) -> Result<bool, StorageError> {
        if limits.max_bytes.is_none() {
            return Ok(true);
        }
        let passed = rules::passed_bound(clock).map(encode_time);
        let live: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT account FROM storage.account_holds \
             WHERE content_id = $1 AND size IS NULL \
               AND (retain_until = $3 OR $2::bigint IS NULL OR retain_until > $2)",
        )
        .bind(staged.content_id.to_bytes().to_vec())
        .bind(passed)
        .bind(encode_time(UnixTime::NEVER))
        .fetch_all(&mut **tx)
        .await?;
        let mut accounts = live
            .iter()
            .map(|a| decode_account(a))
            .collect::<Result<Vec<_>, _>>()?;
        accounts.extend(staged.account);
        accounts.sort_by_key(account_key);
        accounts.dedup();
        for account in accounts {
            // The uploader's pending upload becomes its upload hold, so its
            // record is left out and the hold counted instead.
            let except = (Some(account) == staged.account).then_some(staged.grant_id);
            let usage = usage_in(
                tx,
                account,
                except,
                clock,
                &[(staged.content_id, staged.size)],
                None,
                #[cfg(test)]
                &self.hooks,
            )
            .await?;
            if usage.added > 0 && usage.exceeds(limits, false) {
                return Ok(false);
            }
        }
        Ok(true)
    }
}

/// Gives the size of the object `staged` just attached to every hold
/// without a size on it that is live at `clock`, inside step 2 after
/// [`PgStateStore::attach_fits`] admitted them.
async fn size_holds(
    tx: &mut Transaction<'static, Postgres>,
    staged: &StagedObject,
    clock: UnixTime,
) -> Result<(), StorageError> {
    let passed = rules::passed_bound(clock).map(encode_time);
    sqlx::query(
        "UPDATE storage.account_holds SET size = $2 \
         WHERE content_id = $1 AND size IS NULL \
           AND (retain_until = $4 OR $3::bigint IS NULL OR retain_until > $3)",
    )
    .bind(staged.content_id.to_bytes().to_vec())
    .bind(encode_size(staged.size)?)
    .bind(passed)
    .bind(encode_time(UnixTime::NEVER))
    .execute(&mut **tx)
    .await?;
    Ok(())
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
        // section 10.3 step 4. Every step that creates a record of this
        // grant id holds the grant id lock, so none appears before this
        // step commits.
        let exists: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM storage.grant_records WHERE grant_id = $1)",
        )
        .bind(&grant_id)
        .fetch_one(&mut *tx)
        .await?;
        if exists {
            tx.commit().await?;
            return Ok(ReserveOutcome::InUse);
        }
        // A revoked grant id is refused before any clock reading too. The
        // revocation goes on the list under the grant id lock held here,
        // so it either committed before this read or comes after this
        // step, and then finds the record (rule 6 of the module docs).
        if revoked_in(&mut tx, reservation.grant_id).await? {
            tx.commit().await?;
            return Ok(ReserveOutcome::Revoked);
        }
        if reservation.limits.any() {
            // Every reservation of this account, in every process, waits
            // here for the one before it to commit, and then counts it.
            lock_account(&mut tx, reservation.account).await?;
            hook!(self.hooks, AccountLocked);
        } else {
            lock_account_shared(&mut tx, reservation.account).await?;
        }
        // An ended account reserves nothing (rule 6 of the module docs).
        // The ending inserts the account under its lock in exclusive mode,
        // so the insert committed before this read or waits for this step.
        if ended_in(&mut tx, reservation.account).await? {
            tx.commit().await?;
            return Ok(ReserveOutcome::Revoked);
        }
        hook!(self.hooks, ReserveLocked);
        // One reading, under the clock row lock, for the grant's checks
        // and for the quota (rule 2 of the module docs).
        let clock = read_clock(&mut tx, system).await?;
        // The grant's checks come first, section 10.3 step 4: a grant that
        // is no longer valid at the reading is refused as such, whatever
        // the account uses. The refusal keeps the clock reading it acted
        // on.
        let refusal = if !signer_eligible(clock) {
            Some(ReserveOutcome::KeyRetired)
        } else if !rules::before_deadline(reservation.grant_expires_at, clock) {
            Some(ReserveOutcome::Expired)
        } else {
            None
        };
        if let Some(refusal) = refusal {
            tx.commit().await?;
            return Ok(refusal);
        }
        if reservation.limits.any() {
            // An upload of an object that a live hold of the account with
            // the same size charges already adds no bytes: the hold
            // reserved them.
            let usage = usage_in(
                &mut tx,
                reservation.account,
                Some(reservation.grant_id),
                clock,
                &[],
                Some((reservation.content_id, reservation.size)),
                #[cfg(test)]
                &self.hooks,
            )
            .await?;
            if usage.exceeds(&reservation.limits, true) {
                // Nothing changed. The reading is not stored: a later
                // reading that is lower counts more holds as live, which
                // refuses more, never less.
                tx.rollback().await?;
                return Ok(ReserveOutcome::Limited);
            }
        }
        // The record goes in last, after the admission. The insert of a
        // new row waits only for another insert of the same grant id, and
        // every such insert holds the grant id lock that this step holds,
        // so it waits for nothing while this step holds the clock row.
        sqlx::query(
            "INSERT INTO storage.grant_records \
             (grant_id, state, grant_expires_at, upload_id, generation, account, upload_size, \
              upload_content_id) \
             VALUES ($1, 'reserved', $2, $3, $4, $5, $6, $7)",
        )
        .bind(&grant_id)
        .bind(encode_time(reservation.grant_expires_at))
        .bind(reservation.upload_id.as_bytes().to_vec())
        .bind(reservation.generation.as_bytes().to_vec())
        .bind(reservation.account.as_bytes().to_vec())
        .bind(encode_size(reservation.size)?)
        .bind(reservation.content_id.to_bytes().to_vec())
        .execute(&mut *tx)
        .await?;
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
        limits: &AccountLimits,
        missing: &MissingCheck,
        system: &dyn SystemClock,
    ) -> Result<ServableOutcome, StorageError> {
        let mut tx = self.begin().await?;
        let Some((row, inserted)) = lock_object(&mut tx, staged.content_id, true).await? else {
            return Err(StorageError::Corrupt("content id lock not taken"));
        };
        // Rule 4 of the module docs: whether another attached generation
        // still has its file, checked under the content id lock and before
        // any other lock, by a metadata read. No step detaches or deletes
        // it while this step holds the lock, so only a loss outside the
        // provider changes the answer before the commit. A generation
        // without its file never keeps this upload out.
        let lost = match row.attached {
            Some(attached)
                if attached.generation != staged.generation
                    && missing(vec![(attached.generation, attached.size)]).await? == [true] =>
            {
                Some(attached.generation)
            }
            _ => None,
        };
        // The accounts whose charges an attachment makes (rule 4 of the
        // module docs): the uploader and every account with a hold without
        // a size. Their locks come after the content id lock and before the
        // grant record row, in ascending order of their keys. Holds of a
        // content id change only under its lock, so this set stays true.
        if limits.max_bytes.is_some() {
            let mut accounts = sizeless_holders(&mut tx, staged.content_id).await?;
            accounts.extend(staged.account);
            accounts.sort_by_key(account_key);
            accounts.dedup();
            for account in &accounts {
                lock_account(&mut tx, *account).await?;
            }
        }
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
        // A revoked grant, or an upload of an ended account, attaches
        // nothing and starts no hold (rule 6 of the module docs). The
        // revocation clears the account of the record under its row lock,
        // which this step holds now, so a revocation either committed
        // before this read or waits for this step to commit, and the
        // ending of the account then removes the upload hold this step
        // starts. The list of ended accounts only refuses earlier: this
        // step takes the uploader's lock only with a limit, so the
        // revocation is what orders it against the ending.
        let ended = match staged.account {
            Some(account) => ended_in(&mut tx, account).await?,
            None => false,
        };
        if ended || revoked_in(&mut tx, staged.grant_id).await? {
            if inserted {
                delete_object_row(&mut tx, staged.content_id).await?;
            }
            list_for_deletion(&mut tx, staged.generation).await?;
            settle(&mut tx, staged).await?;
            tx.commit().await?;
            return Ok(ServableOutcome::Revoked);
        }
        hook!(self.hooks, ServableChecked);
        // One reading for every check of this step and for the admission.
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

        // An attached generation without its file is detached first, as
        // the reconciliation of missing bytes does: the retain until and
        // the holds stay, so a hold that charged the dead generation
        // charges the replacement, and the attachment below is admitted
        // as any attachment of an absent object.
        let row = match lost {
            Some(generation) => {
                detach(&mut tx, staged.content_id, generation).await?;
                ObjectRow {
                    attached: None,
                    ..row
                }
            }
            None => row,
        };
        // An attached generation that is this upload's own was attached by
        // an earlier run of this step, at a clock before the deadline, so
        // its upload hold still runs. Any other object that ended is
        // deleted first and never brought back, unless the hub still
        // renews it (rule 7 of the module docs).
        let id = [staged.content_id];
        let kept = ours
            || (row.attached.is_some()
                && !self.still_renewed(&mut tx, clock, &id).await?.is_empty());
        let (row, ended) = if kept {
            (row, None)
        } else {
            end_if_not_live(&mut tx, staged.content_id, row, clock).await?
        };
        // At most one of the two is set: a lost generation is detached
        // before the deletion decision looks at the object.
        let detached = lost.or(ended);
        if row.attached.is_none() && !self.attach_fits(&mut tx, staged, limits, clock).await? {
            // A charge the attachment would make does not fit. Attach
            // nothing and change no hold and no retain until: the object
            // stays absent. A generation detached above stays detached.
            if inserted {
                delete_object_row(&mut tx, staged.content_id).await?;
            }
            list_for_deletion(&mut tx, staged.generation).await?;
            settle(&mut tx, staged).await?;
            tx.commit().await?;
            return Ok(ServableOutcome::Limited { detached });
        }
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
                // Every live hold without a size now charges the size; the
                // admission above found that each fits.
                size_holds(&mut tx, staged, clock).await?;
                ServableOutcome::Attached { detached }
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
        // them, also when another upload attached them first. Its pending
        // upload counted the same content id and size until now.
        if let Some(account) = staged.account {
            raise_hold(
                &mut tx,
                staged.content_id,
                account,
                hold_end,
                Some(staged.size),
                clock,
            )
            .await?;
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
        let mut tx = self.begin().await?;
        let rows: Vec<RecordTuple> = sqlx::query_as(
            "SELECT grant_id, generation, content_id, size, media_type, grant_expires_at, account \
             FROM storage.grant_records WHERE pending ORDER BY grant_id",
        )
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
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
        let mut tx = self.begin().await?;
        let referenced = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM storage.objects WHERE generation = $1) \
             OR EXISTS (SELECT 1 FROM storage.generations_to_delete WHERE generation = $1) \
             OR EXISTS (SELECT 1 FROM storage.grant_records \
                        WHERE generation = $1 AND (state = 'reserved' OR pending))",
        )
        .bind(generation.as_bytes().to_vec())
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(referenced)
    }

    async fn accept_lease(
        &self,
        lease: &LeaseRequest<'_>,
        signer_eligible: &(dyn Fn(UnixTime) -> bool + Sync),
        missing: &MissingCheck,
        system: &dyn SystemClock,
    ) -> Result<LeaseOutcome, StorageError> {
        let objects = lease.objects;
        let mut order: Vec<usize> = (0..objects.len()).collect();
        order.sort_by_key(|&i| objects[i]);
        let mut tx = self.begin().await?;
        let mut rows: Vec<Option<(ObjectRow, bool)>> = vec![None; objects.len()];
        for &i in &order {
            rows[i] = lock_object(&mut tx, objects[i], true).await?;
        }
        let rows = rows
            .into_iter()
            .map(|row| row.ok_or(StorageError::Corrupt("content id lock not taken")))
            .collect::<Result<Vec<_>, _>>()?;
        // Rule 3 of the module docs: whether each attached generation
        // still has its file at its recorded length, checked under the
        // content id locks and before the account lock and the clock row,
        // by a metadata read. No step can detach a generation while this
        // step holds its content id lock, so only a loss outside the
        // provider can remove a file between this check and the commit.
        // An object whose file is missing counts as absent for everything
        // below: the admission, the conditional check and the state.
        let mut lost = vec![false; objects.len()];
        let (checked, files): (Vec<_>, Vec<_>) = rows
            .iter()
            .enumerate()
            .filter_map(|(i, (row, _))| row.attached.map(|a| (i, (a.generation, a.size))))
            .unzip();
        for (i, missing) in checked.into_iter().zip(missing(files).await?) {
            lost[i] = missing;
        }
        if lease.limits.max_bytes.is_some() {
            // After the content id locks: every step that admits a hold of
            // this account, here and in a reservation, runs one at a time.
            lock_account(&mut tx, lease.account).await?;
        } else {
            // Shared: leases do not wait for each other, but the ending of
            // the account waits for this step, and this step for it.
            lock_account_shared(&mut tx, lease.account).await?;
        }
        hook!(self.hooks, LeaseLocked);
        let clock = read_clock(&mut tx, system).await?;
        // Rule 6 of the module docs: the ending inserts the account into
        // the list under its lock in exclusive mode, and reads the holds
        // to end only after that commit. So either this step commits
        // first and the ending finds its hold, or the insert committed
        // before this read and the lease is refused. The sweep removes the
        // entry under the clock row, at a reading from which on check 3
        // refuses the lease anyway.
        let ended = ended_in(&mut tx, lease.account).await?;
        let delivery_end = lease
            .issued_at
            .saturating_add(MAX_LEASE_DELIVERY_SECS + MAX_CLOCK_SKEW_SECS);
        let refusal = if !signer_eligible(clock) {
            Some(LeaseOutcome::KeyRetired)
        } else if clock >= delivery_end || !rules::is_live(lease.retain_until, clock) {
            Some(LeaseOutcome::Expired)
        } else if ended {
            Some(LeaseOutcome::AccountEnded)
        } else {
            None
        };
        let keys: Vec<Vec<u8>> = objects.iter().map(|id| id.to_bytes().to_vec()).collect();
        let delisted: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT content_id FROM storage.delisted WHERE content_id = ANY($1)",
        )
        .bind(&keys)
        .fetch_all(&mut *tx)
        .await?;
        // The generation a state of present would rest on: attached to an
        // object that is live at the reading and not delisted.
        let candidates: Vec<Option<Served>> = rows
            .iter()
            .enumerate()
            .map(|(i, (row, _))| {
                let live = row
                    .retain_until
                    .is_some_and(|retain_until| rules::is_live(retain_until, clock));
                row.attached
                    .filter(|_| live && !delisted.contains(&keys[i]))
            })
            .collect();

        // A lease that applies only if every object is present, its file
        // included, changes nothing otherwise.
        let mut absent = Vec::new();
        let mut gone = Vec::new();
        if refusal.is_none() && lease.require_present {
            for (i, candidate) in candidates.iter().enumerate() {
                match candidate {
                    None => absent.push(i),
                    Some(served) if lost[i] => {
                        absent.push(i);
                        gone.push((i, served.generation));
                    }
                    Some(_) => {}
                }
            }
        }
        let refusal = refusal.or_else(|| {
            (!absent.is_empty()).then(|| LeaseOutcome::NotAllPresent {
                absent: absent.clone(),
                missing: gone.clone(),
            })
        });
        if let Some(refusal) = refusal {
            for (i, (_, inserted)) in rows.iter().enumerate() {
                if *inserted {
                    delete_object_row(&mut tx, objects[i]).await?;
                }
            }
            tx.commit().await?;
            return Ok(refusal);
        }

        // Admission, before anything changes, at the step's one reading.
        // An object attached and live at the reading, whose file is
        // present at its recorded length, has a known size, and the
        // account's hold on it charges that size; a hold on any other
        // object records no size (rule 3 of the module docs). A hold of
        // the account that is live and has a size already adds nothing,
        // and a hold that has passed is no hold (rule 1). The new charges
        // are counted against the same snapshot as the account's other
        // holds and pending uploads, so a pending upload of an object that
        // a new hold will charge is not counted twice.
        //
        // An object that ended and that this lease takes up again charges
        // its size too, and a renewal needs no admission (rule 7). A
        // conditional lease gets here only with objects that are live.
        let takes_up = self.renewed.is_some();
        let is_live = |row: &ObjectRow| {
            row.retain_until
                .is_some_and(|retain_until| rules::is_live(retain_until, clock))
        };
        let sizes: Vec<Option<u64>> = rows
            .iter()
            .map(|(row, _)| {
                row.attached
                    .filter(|_| takes_up || is_live(row))
                    .map(|attached| attached.size)
            })
            .zip(lost.iter().zip(&keys))
            // What the provider keeps of a delisted object charges nobody.
            .map(|(size, (lost, key))| size.filter(|_| !*lost && !delisted.contains(key)))
            .collect();
        if lease.limits.max_bytes.is_some() && (lease.require_present || !takes_up) {
            let charges: Vec<(ContentId, u64)> = objects
                .iter()
                .zip(&sizes)
                .filter_map(|(id, size)| size.map(|size| (*id, size)))
                .collect();
            let usage = usage_in(
                &mut tx,
                lease.account,
                None,
                clock,
                &charges,
                None,
                #[cfg(test)]
                &self.hooks,
            )
            .await?;
            if usage.added > 0 && usage.exceeds(lease.limits, false) {
                // Nothing changed. The reading is not stored: a later
                // reading that is lower counts more holds as live, which
                // refuses more, never less.
                tx.rollback().await?;
                return Ok(LeaseOutcome::Limited);
            }
        }

        let mut states = Vec::with_capacity(objects.len());
        let mut attached = Vec::with_capacity(objects.len());
        let mut ended = Vec::new();
        for (i, (row, _)) in rows.iter().enumerate() {
            // A generation without its file is detached here, as the
            // reconciliation of missing bytes does, and its object is
            // absent. A conditional lease that got this far found no such
            // generation on a live object.
            let row = match row.attached {
                Some(attached) if lost[i] => {
                    detach(&mut tx, objects[i], attached.generation).await?;
                    ended.push(attached.generation);
                    ObjectRow {
                        attached: None,
                        ..*row
                    }
                }
                _ => *row,
            };
            // The state is decided after the raise. An object that ended
            // before this step is deleted here and reported absent, unless
            // the lease takes it up again.
            let (row, detached) = if takes_up {
                (row, None)
            } else {
                end_if_not_live(&mut tx, objects[i], row, clock).await?
            };
            ended.extend(detached);
            let raised = rules::raise(row.retain_until, lease.retain_until);
            sqlx::query("UPDATE storage.objects SET retain_until = $2 WHERE content_id = $1")
                .bind(&keys[i])
                .bind(encode_time(raised))
                .execute(&mut *tx)
                .await?;
            // The lease's account pays for the bytes while the lease keeps
            // them, whoever uploaded them.
            raise_hold(
                &mut tx,
                objects[i],
                lease.account,
                lease.retain_until,
                sizes[i],
                clock,
            )
            .await?;
            let present = row.attached.filter(|_| !delisted.contains(&keys[i]));
            states.push(if present.is_some() {
                ObjectState::Present
            } else {
                ObjectState::Absent
            });
            attached.push(present.map(|served| (served.generation, served.size)));
        }
        tx.commit().await?;
        Ok(LeaseOutcome::Accepted {
            states,
            attached,
            ended,
        })
    }

    async fn attached_generation(
        &self,
        content_id: ContentId,
    ) -> Result<Option<(GenerationId, u64)>, StorageError> {
        let mut tx = self.begin().await?;
        let row: Option<(Option<Vec<u8>>, Option<i64>)> =
            sqlx::query_as("SELECT generation, size FROM storage.objects WHERE content_id = $1")
                .bind(content_id.to_bytes().to_vec())
                .fetch_optional(&mut *tx)
                .await?;
        tx.commit().await?;
        match row {
            Some((Some(generation), Some(size))) => Ok(Some((
                GenerationId::from_slice(&generation)?,
                decode_size(size)?,
            ))),
            _ => Ok(None),
        }
    }

    async fn detach_missing(
        &self,
        content_id: ContentId,
        generation: GenerationId,
        fence: &Fencer,
        missing: &MissingCheck,
    ) -> Result<MissingOutcome, StorageError> {
        let mut tx = self.begin().await?;
        let Some((row, _)) = lock_object(&mut tx, content_id, false).await? else {
            tx.commit().await?;
            return Ok(MissingOutcome::NotAttached);
        };
        let Some(attached) = row.attached.filter(|a| a.generation == generation) else {
            tx.commit().await?;
            return Ok(MissingOutcome::NotAttached);
        };
        hook!(self.hooks, MissingLocked);
        // After the database lock, as in a release: no holder of a fence
        // waits for a database lock. While it holds the fence, this step
        // changes only the row it locked and lists a generation that no
        // other step lists while this one holds the content id lock.
        let fence = fence(generation).await?;
        if missing(vec![(generation, attached.size)]).await? != [true] {
            tx.commit().await?;
            drop(fence);
            return Ok(MissingOutcome::Present);
        }
        detach(&mut tx, content_id, generation).await?;
        tx.commit().await?;
        drop(fence);
        Ok(MissingOutcome::Detached)
    }

    async fn expired_holds(
        &self,
        clock: UnixTime,
        limit: u32,
    ) -> Result<Vec<ContentId>, StorageError> {
        let Some(bound) = rules::passed_bound(clock) else {
            return Ok(Vec::new());
        };
        let mut tx = self.begin().await?;
        let rows: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT content_id FROM storage.account_holds \
             WHERE retain_until <= $1 AND retain_until <> $2 \
             GROUP BY content_id ORDER BY min(retain_until) LIMIT $3",
        )
        .bind(encode_time(bound))
        .bind(encode_time(UnixTime::NEVER))
        .bind(i64::from(limit))
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        rows.iter().map(|b| decode_content_id(b)).collect()
    }

    async fn reclaim_holds(
        &self,
        content_id: ContentId,
        system: &dyn SystemClock,
    ) -> Result<u64, StorageError> {
        let mut tx = self.begin().await?;
        let Some(_) = lock_object(&mut tx, content_id, false).await? else {
            // No object, so no holds: they go with the object's row.
            tx.commit().await?;
            return Ok(0);
        };
        hook!(self.hooks, HoldsLocked);
        let clock = read_clock(&mut tx, system).await?;
        let Some(bound) = rules::passed_bound(clock) else {
            tx.commit().await?;
            return Ok(0);
        };
        // Every step that raises a hold on this content id holds the lock
        // taken above, so the retain untils read here are final.
        let removed = sqlx::query(
            "DELETE FROM storage.account_holds \
             WHERE content_id = $1 AND retain_until <= $2 AND retain_until <> $3",
        )
        .bind(content_id.to_bytes().to_vec())
        .bind(encode_time(bound))
        .bind(encode_time(UnixTime::NEVER))
        .execute(&mut *tx)
        .await?
        .rows_affected();
        tx.commit().await?;
        Ok(removed)
    }

    async fn serving(
        &self,
        content_id: ContentId,
        system: &dyn SystemClock,
    ) -> Result<Option<Served>, StorageError> {
        if let Some(served) = self.served_now(content_id, system).await? {
            return Ok(Some(served));
        }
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
        if delisted_in(&mut tx, content_id).await? {
            tx.commit().await?;
            return Ok(None);
        }
        // A refusal because the object ended acts on a reading, so it reads
        // the clock as every acting step does, under the clock row lock and
        // with a fresh system time, and stores it, so that a system clock set
        // back never serves the object again. An object that a step attached
        // since the statement above is live here.
        let clock = read_clock(&mut tx, system).await?;
        tx.commit().await?;
        let live = row
            .retain_until
            .is_some_and(|retain_until| rules::is_live(retain_until, clock));
        Ok(live.then_some(attached))
    }

    async fn remove_revocations(&self, system: &dyn SystemClock) -> Result<u64, StorageError> {
        let mut tx = self.begin().await?;
        // The clock row first: the removal acts on the reading, and a
        // reservation or step 2 that reads the list after this commit
        // reads a clock at or after this reading and refuses the grant as
        // expired. A revocation row is locked only by the insert of an
        // ending, which never waits for the clock row.
        let clock = read_clock(&mut tx, system).await?;
        let Some(bound) = rules::passed_bound(clock) else {
            tx.commit().await?;
            return Ok(0);
        };
        let removed =
            sqlx::query("DELETE FROM storage.revoked_grants WHERE grant_expires_at <= $1")
                .bind(encode_time(bound))
                .execute(&mut *tx)
                .await?
                .rows_affected();
        hook!(self.hooks, RevocationsDeleted);
        tx.commit().await?;
        Ok(removed)
    }

    async fn remove_endings(&self, system: &dyn SystemClock) -> Result<u64, StorageError> {
        let mut tx = self.begin().await?;
        // The entries no sweep has seen, read before the clock. The read
        // takes no lock. Each statement of this transaction sees what was
        // committed when it starts, and an ending's insert takes no clock
        // row, so an entry can commit after the reading below is taken.
        // Stamping only the entries read here keeps the reading later
        // than the commit of every entry it stamps; an entry that commits
        // after this read stays unseen until the next sweep. So this read
        // must stay before the clock reading: after it, the stamp could
        // be a reading taken before the entry committed, and rule 6
        // counts on a reading taken after.
        let unseen: Vec<Vec<u8>> =
            sqlx::query_scalar("SELECT account FROM storage.ended_accounts WHERE seen_at IS NULL")
                .fetch_all(&mut *tx)
                .await?;
        // The clock row before any write, as in the removal of
        // revocations: a lease that reads the list after this commit holds
        // the clock row after it, so it reads a clock at or after this
        // reading. An ended account's row is locked only by the ending's
        // insert, which never waits for the clock row.
        let clock = read_clock(&mut tx, system).await?;
        hook!(self.hooks, EndingsRead);
        sqlx::query(
            "UPDATE storage.ended_accounts SET seen_at = $1
             WHERE account = ANY($2) AND seen_at IS NULL",
        )
        .bind(encode_time(clock))
        .bind(&unseen)
        .execute(&mut *tx)
        .await?;
        let removed = match rules::ending_bound(clock) {
            Some(bound) => sqlx::query("DELETE FROM storage.ended_accounts WHERE seen_at <= $1")
                .bind(encode_time(bound))
                .execute(&mut *tx)
                .await?
                .rows_affected(),
            None => 0,
        };
        tx.commit().await?;
        Ok(removed)
    }

    async fn deletion_candidates(
        &self,
        clock: UnixTime,
        after: Option<(UnixTime, ContentId)>,
        limit: u32,
    ) -> Result<CandidatePage, StorageError> {
        let Some(bound) = rules::passed_bound(clock) else {
            return Ok(CandidatePage::default());
        };
        // Every content id has bytes, so the empty string sorts before it.
        let (after, after_id) = after.map_or((i64::MIN, Vec::new()), |(at, id)| {
            (encode_time(at), id.to_bytes().to_vec())
        });
        let mut tx = self.begin().await?;
        let rows: Vec<(i64, Vec<u8>)> = sqlx::query_as(
            "SELECT retain_until, content_id FROM storage.objects \
             WHERE retain_until <= $1 AND retain_until <> $2 \
               AND (retain_until, content_id) > ($3, $4) \
             ORDER BY retain_until, content_id LIMIT $5",
        )
        .bind(encode_time(bound))
        .bind(encode_time(UnixTime::NEVER))
        .bind(after)
        .bind(after_id)
        .bind(i64::from(limit))
        .fetch_all(&mut *tx)
        .await?;
        let mut ended = rows
            .iter()
            .map(|(_, id)| decode_content_id(id))
            .collect::<Result<Vec<_>, _>>()?;
        let next = match (rows.last(), ended.last()) {
            (Some((at, _)), Some(id)) if rows.len() >= limit as usize => {
                Some((decode_time(*at), *id))
            }
            _ => None,
        };
        let waiting = self.still_renewed(&mut tx, clock, &ended).await?;
        tx.commit().await?;
        ended.retain(|id| !waiting.contains(id));
        Ok(CandidatePage {
            ended,
            waiting: waiting.len(),
            next,
        })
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
        if live
            || !self
                .still_renewed(&mut tx, clock, &[content_id])
                .await?
                .is_empty()
        {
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
        let mut tx = self.begin().await?;
        let rows: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT generation FROM storage.generations_to_delete WHERE generation > $1 \
             ORDER BY generation LIMIT $2",
        )
        .bind(after)
        .bind(i64::from(limit))
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
        rows.iter().map(|g| GenerationId::from_slice(g)).collect()
    }

    async fn generation_attached(&self, generation: GenerationId) -> Result<bool, StorageError> {
        let mut tx = self.begin().await?;
        let attached = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM storage.objects WHERE generation = $1)",
        )
        .bind(generation.as_bytes().to_vec())
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(attached)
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
        let mut tx = self.begin().await?;
        let rows: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT grant_id FROM storage.grant_records WHERE grant_expires_at <= $1 \
             ORDER BY grant_expires_at LIMIT $2",
        )
        .bind(encode_time(bound))
        .bind(i64::from(limit))
        .fetch_all(&mut *tx)
        .await?;
        tx.commit().await?;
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
        let detached = row.attached.map(|a| a.generation);
        delist_locked(&mut tx, content_id, detached).await?;
        tx.commit().await?;
        Ok(detached)
    }

    async fn delist_feed(&self, system: &dyn SystemClock) -> Result<DelistFeed, StorageError> {
        let row: Option<(i64, i64)> = {
            let mut tx = self.begin().await?;
            let row = sqlx::query_as("SELECT next_cursor, fresh_since FROM storage.delist_feed")
                .fetch_optional(&mut *tx)
                .await?;
            tx.commit().await?;
            row
        };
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
        let mut tx = self.begin_snapshot().await?;
        let clock = peek_clock(&mut tx, system.now()).await?;
        let usage = usage_in(
            &mut tx,
            account,
            None,
            clock,
            &[],
            None,
            #[cfg(test)]
            &self.hooks,
        )
        .await?;
        tx.commit().await?;
        Ok(usage.usage)
    }

    async fn upload_usage(
        &self,
        account: AccountId,
        content_id: ContentId,
        size: u64,
        system: &dyn SystemClock,
    ) -> Result<AccountUsage, StorageError> {
        // One clock reading and one snapshot for the reading and the count.
        let mut tx = self.begin_snapshot().await?;
        let clock = peek_clock(&mut tx, system.now()).await?;
        let usage = usage_in(
            &mut tx,
            account,
            None,
            clock,
            &[],
            Some((content_id, size)),
            #[cfg(test)]
            &self.hooks,
        )
        .await?;
        tx.commit().await?;
        Ok(usage.usage)
    }

    async fn holds(
        &self,
        account: AccountId,
        content_id: ContentId,
        system: &dyn SystemClock,
    ) -> Result<bool, StorageError> {
        let mut tx = self.begin().await?;
        let clock = peek_clock(&mut tx, system.now()).await?;
        let held = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM storage.account_holds \
             WHERE content_id = $1 AND account = $2 \
               AND (retain_until = $4 OR $3::bigint IS NULL OR retain_until > $3))",
        )
        .bind(content_id.to_bytes().to_vec())
        .bind(account.as_bytes().to_vec())
        .bind(rules::passed_bound(clock).map(encode_time))
        .bind(encode_time(UnixTime::NEVER))
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(held)
    }

    async fn is_delisted(&self, content_id: ContentId) -> Result<bool, StorageError> {
        let mut tx = self.begin().await?;
        let delisted = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM storage.delisted WHERE content_id = $1)",
        )
        .bind(content_id.to_bytes().to_vec())
        .fetch_one(&mut *tx)
        .await?;
        tx.commit().await?;
        Ok(delisted)
    }

    async fn is_withheld(&self, content_id: ContentId) -> Result<bool, StorageError> {
        match self.withheld {
            Some(withheld) => Ok(withheld(&mut *self.pool.acquire().await?, content_id).await?),
            None => Ok(false),
        }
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

/// A grant of an account to revoke when the account ends: its id and its
/// expires at, as the hub issued it.
pub type EndedGrant = (GrantId, UnixTime);

/// What [`end_account`] did.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AccountEnded {
    /// Whether the database holds provider state at all. Without it there
    /// was nothing to end, and nothing else below counts.
    pub state: bool,
    /// Grant ids now on the revocation list, counting those that were on
    /// it before.
    pub grants_revoked: u64,
    /// Holds of the account removed.
    pub holds_ended: u64,
    /// Objects whose retain until the ending lowered. Each is served for
    /// as long as a hold of another account keeps it, or no longer.
    pub objects_lowered: u64,
}

/// How often [`end_account`] goes over the account's rows before it gives
/// up and reports that rows keep appearing.
const END_ROUNDS: usize = 4;

/// Ends every hold of `account` at the provider whose state is in the
/// `storage` schema of `pool`, and removes the account from every row of
/// it: rule 6 of the module docs. `grants` are the grants the hub issued
/// to the account that a provider may still accept. The hub calls it when
/// it deleted the account, after it stopped delivering leases for it.
///
/// It needs no claim, and runs in any process that can reach the
/// database, such as the worker, while the claimed provider serves. It
/// reads no system time: it acts on the stored provider clock and never
/// stores a reading. It changes no file and no generation, and lists
/// nothing for deletion: it lowers retain untils, and the sweep of the
/// claimed process then decides the objects that ended and deletes their
/// bytes. It puts the account on the list of ended accounts, which the
/// sweep of the claimed process clears 4200 seconds after it first saw
/// the entry. Each of its
/// transactions takes the ownership fence in a form that waits for a
/// claim and that a claim waits for, without checking an epoch: the
/// shared-mode lock shared, then the owner row in share mode if one
/// exists.
///
/// It is idempotent. A second call finds nothing left to do, apart from
/// the list entry and the revocations, which it adds again without
/// effect. An entry still on the list keeps the time the sweep first saw
/// it.
///
/// Returns [`AccountEnded::state`] false, and changes nothing, if the
/// database has no provider state, which is so when hosted storage never
/// ran on it. Otherwise it first applies the migrations of the `storage`
/// schema, so that a provider state from an earlier release can take the
/// revocations.
///
/// # Errors
///
/// [`StorageError::Database`] if the database fails, and
/// [`StorageError::Corrupt`] if rows of the account keep appearing while
/// it runs, which the list of ended accounts rules out. What finished
/// stays done, and a later call finishes the rest.
pub async fn end_account(
    pool: &PgPool,
    account: AccountId,
    grants: &[EndedGrant],
) -> Result<AccountEnded, StorageError> {
    if !has_state(pool).await? {
        return Ok(AccountEnded::default());
    }
    let mut ended = AccountEnded {
        state: true,
        ..AccountEnded::default()
    };
    let key = account.as_bytes().to_vec();
    // The account goes on the list of ended accounts first: from this
    // commit on, no lease, reservation or step 2 adds anything for it, so
    // the rows read below are all there will be.
    mark_ended(pool, account).await?;
    for round in 0..END_ROUNDS {
        // First the grants, so that no upload admits a pending upload or an
        // upload hold for the account once they are revoked. Then the
        // holds and objects that name the account, read after every
        // revocation committed.
        let mut revoke: Vec<EndedGrant> = if round == 0 {
            grants.to_vec()
        } else {
            Vec::new()
        };
        let records: Vec<(Vec<u8>, i64)> = sqlx::query_as(
            "SELECT grant_id, grant_expires_at FROM storage.grant_records WHERE account = $1",
        )
        .bind(&key)
        .fetch_all(pool)
        .await?;
        for (grant_id, expires_at) in records {
            revoke.push((decode_grant_id(&grant_id)?, decode_time(expires_at)));
        }
        // A grant the caller names and whose record names the account is
        // revoked once.
        revoke.sort_by_key(|(grant_id, _)| *grant_id.as_bytes());
        revoke.dedup_by_key(|(grant_id, _)| *grant_id.as_bytes());
        for (grant_id, expires_at) in &revoke {
            revoke_grant(pool, account, *grant_id, *expires_at).await?;
            ended.grants_revoked += 1;
        }
        let content_ids: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT content_id FROM storage.account_holds WHERE account = $1 \
             UNION SELECT content_id FROM storage.objects WHERE account = $1",
        )
        .bind(&key)
        .fetch_all(pool)
        .await?;
        for content_id in &content_ids {
            let mut tx = begin_ending(pool).await?;
            let (holds, lowered) =
                limit_locked(&mut tx, account, decode_content_id(content_id)?, None).await?;
            tx.commit().await?;
            ended.holds_ended += holds;
            ended.objects_lowered += u64::from(lowered);
        }
        let left: bool = sqlx::query_scalar(
            "SELECT EXISTS (SELECT 1 FROM storage.account_holds WHERE account = $1) \
             OR EXISTS (SELECT 1 FROM storage.grant_records WHERE account = $1) \
             OR EXISTS (SELECT 1 FROM storage.objects WHERE account = $1)",
        )
        .bind(&key)
        .fetch_one(pool)
        .await?;
        if !left {
            return Ok(ended);
        }
    }
    Err(StorageError::Corrupt(
        "rows of an ended account keep appearing",
    ))
}

/// The atomic step of section 16 on `tx`, which holds the lock of
/// `content_id`: puts the content id on the delist list, lists the
/// generation `detached` that was attached under it for deletion, and
/// removes the object's row.
async fn delist_locked(
    tx: &mut Transaction<'static, Postgres>,
    content_id: ContentId,
    detached: Option<GenerationId>,
) -> Result<(), StorageError> {
    sqlx::query(
        "INSERT INTO storage.delisted (content_id) VALUES ($1) ON CONFLICT (content_id) DO NOTHING",
    )
    .bind(content_id.to_bytes().to_vec())
    .execute(&mut **tx)
    .await?;
    if let Some(generation) = detached {
        list_for_deletion(tx, generation).await?;
    }
    delete_object_row(tx, content_id).await
}

/// Delists `content_id` at the provider whose state is in the `storage`
/// schema of `pool`, for the hub, which learns its own delistings from
/// inside (section 16): the atomic step of
/// [`Provider::delist`](crate::Provider::delist), in one transaction
/// under the content id's lock. From its commit on, the provider serves
/// no new download of the object, refuses every upload of it and reports
/// it absent to every lease, whatever its leases; the sweep of the
/// claimed process deletes its bytes.
///
/// It needs no claim, and runs in any process that can reach the
/// database, such as the worker, while the claimed provider serves. It
/// takes the ownership fence as [`end_account`] does. It cannot end the
/// claimed process's open downloads at once, as
/// [`Provider::delist`](crate::Provider::delist) does: a download that
/// started before the commit stops at its next chunk, when it asks the
/// state store again, so at most the chunk it is reading and what the
/// transport has buffered still go out.
///
/// With `keep`, the object ends for every account but its bytes stay, served
/// to nobody, for as long as [`PgStateStore::renewed_by`] names the content id;
/// a later call without it deletes them.
///
/// It is idempotent: a second call finds the content id on the list and
/// nothing attached, or with `keep` nobody's hold.
///
/// Returns false, and changes nothing, if the database has no provider
/// state, which is so when hosted storage never ran on it. Otherwise it
/// first applies the migrations of the `storage` schema.
///
/// # Errors
///
/// [`StorageError::Database`] if the database fails.
pub async fn delist_content(
    pool: &PgPool,
    content_id: ContentId,
    keep: bool,
) -> Result<bool, StorageError> {
    if !has_state(pool).await? {
        return Ok(false);
    }
    let mut tx = begin_ending(pool).await?;
    let Some((row, _)) = lock_object(&mut tx, content_id, true).await? else {
        return Err(StorageError::Corrupt("content id lock not taken"));
    };
    if keep && row.attached.is_some() {
        sqlx::query(
            "WITH listed AS (INSERT INTO storage.delisted (content_id) VALUES ($1)
                             ON CONFLICT (content_id) DO NOTHING),
                  ended AS (DELETE FROM storage.account_holds WHERE content_id = $1)
             UPDATE storage.objects SET account = NULL, retain_until = $2 WHERE content_id = $1",
        )
        .bind(content_id.to_bytes().to_vec())
        .bind(encode_time(UnixTime::from_secs(0)))
        .execute(&mut *tx)
        .await?;
    } else {
        let detached = row.attached.map(|a| a.generation);
        delist_locked(&mut tx, content_id, detached).await?;
    }
    tx.commit().await?;
    Ok(true)
}

/// The file with the bytes the provider holds of the object `content_id`,
/// also when it serves them to nobody, under the directory `root` of an
/// [`FsBackend`](crate::FsBackend). `None` if it holds none.
///
/// For a command on the provider's own server: it needs no claim, so it runs
/// while the provider does. The name of the file promises nothing: the caller
/// checks the bytes against the content id.
///
/// # Errors
///
/// [`StorageError::Database`] if the database fails.
pub async fn object_file(
    pool: &PgPool,
    root: &Path,
    content_id: ContentId,
) -> Result<Option<PathBuf>, StorageError> {
    if !has_state(pool).await? {
        return Ok(None);
    }
    let generation: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT generation FROM storage.objects WHERE content_id = $1 AND generation IS NOT NULL",
    )
    .bind(content_id.to_bytes().to_vec())
    .fetch_optional(pool)
    .await?;
    let generation = generation.as_deref().map(GenerationId::from_slice);
    Ok(generation
        .transpose()?
        .map(|generation| root.join("objects").join(generation.to_text())))
}

/// Whether the database of `pool` holds a provider's state, which is so
/// once hosted storage ran on it. If so, it first applies the migrations of
/// the `storage` schema.
///
/// # Errors
///
/// [`StorageError::Database`] if the database fails.
pub async fn has_state(pool: &PgPool) -> Result<bool, StorageError> {
    let exists: bool =
        sqlx::query_scalar("SELECT to_regclass('storage.provider_clock') IS NOT NULL")
            .fetch_one(pool)
            .await?;
    if exists {
        ws_core::migrate(pool, SCHEMA, MIGRATIONS).await?;
    }
    Ok(exists)
}

/// Begins a transaction of [`end_account`] with the ownership fence it
/// takes: the shared-mode lock shared, then the owner row in share mode if
/// one exists. A claim takes the shared-mode lock exclusively and then the
/// owner row, in a transaction that takes no other lock, so the two wait
/// for each other in one order and for nothing else.
async fn begin_ending(pool: &PgPool) -> Result<Transaction<'static, Postgres>, StorageError> {
    let mut tx = pool.begin().await?;
    sqlx::raw_sql(
        "SET TRANSACTION ISOLATION LEVEL READ COMMITTED; SET LOCAL synchronous_commit TO on",
    )
    .execute(&mut *tx)
    .await?;
    fence_ending(&mut tx).await?;
    Ok(tx)
}

/// The ownership fence of [`begin_ending`], on `tx`.
async fn fence_ending(tx: &mut Transaction<'static, Postgres>) -> Result<(), StorageError> {
    sqlx::query("SELECT pg_advisory_xact_lock_shared($1, $2)")
        .bind(CLAIM_LOCK_SPACE)
        .bind(SHARED_MODE_KEY)
        .execute(&mut **tx)
        .await?;
    let _: Option<i64> = sqlx::query_scalar("SELECT epoch FROM storage.provider_owner FOR SHARE")
        .fetch_optional(&mut **tx)
        .await?;
    Ok(())
}

/// Puts `account` on the list of ended accounts, under the account's lock
/// in exclusive mode, in a step that takes no other lock. A lease, a
/// reservation or step 2 of the account that holds the lock, shared or
/// exclusive, commits before this insert, and one that takes it after
/// reads the entry and refuses. An entry already on the list keeps the
/// time the sweep first saw it. Stores no clock reading.
async fn mark_ended(pool: &PgPool, account: AccountId) -> Result<(), StorageError> {
    let mut tx = begin_ending(pool).await?;
    lock_account(&mut tx, account).await?;
    sqlx::query(
        "INSERT INTO storage.ended_accounts (account) VALUES ($1) \
         ON CONFLICT (account) DO NOTHING",
    )
    .bind(account.as_bytes().to_vec())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Puts `grant_id` on the revocation list and clears the account of its
/// record, if the record names `account`, in one step under the grant id
/// lock and then the record's row. Takes no other lock.
async fn revoke_grant(
    pool: &PgPool,
    account: AccountId,
    grant_id: GrantId,
    expires_at: UnixTime,
) -> Result<(), StorageError> {
    let mut tx = begin_ending(pool).await?;
    lock_grant(&mut tx, grant_id).await?;
    sqlx::query(
        "INSERT INTO storage.revoked_grants (grant_id, grant_expires_at) VALUES ($1, $2) \
         ON CONFLICT (grant_id) DO NOTHING",
    )
    .bind(grant_id.as_bytes().to_vec())
    .bind(encode_time(expires_at))
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "UPDATE storage.grant_records SET account = NULL WHERE grant_id = $1 AND account = $2",
    )
    .bind(grant_id.as_bytes().to_vec())
    .bind(account.as_bytes().to_vec())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// The objects that a hold of `account` keeps at the provider whose state
/// [`has_state`] found, each with the code of its media type if its bytes are
/// there. Also those of holds that ended and were not swept yet.
///
/// # Errors
///
/// [`StorageError::Database`] if the database fails.
pub async fn held_by(
    pool: &PgPool,
    account: AccountId,
) -> Result<Vec<(ContentId, Option<i32>)>, StorageError> {
    let held: Vec<(Vec<u8>, Option<i32>)> = sqlx::query_as(
        "SELECT content_id, o.media_type FROM storage.account_holds h \
         JOIN storage.objects o USING (content_id) WHERE h.account = $1",
    )
    .bind(account.as_bytes().to_vec())
    .fetch_all(pool)
    .await?;
    let held = held
        .iter()
        .map(|(id, kind)| Ok((decode_content_id(id)?, *kind)));
    held.collect()
}

/// When the hold of `account` on `content_id` ends or ended at the provider
/// whose state [`has_state`] found, or `None` without one.
///
/// # Errors
///
/// [`StorageError::Database`] if the database fails.
pub async fn hold_end(
    conn: &mut PgConnection,
    account: AccountId,
    content_id: ContentId,
) -> Result<Option<UnixTime>, StorageError> {
    let end: Option<i64> = sqlx::query_scalar(
        "SELECT retain_until FROM storage.account_holds WHERE content_id = $1 AND account = $2",
    )
    .bind(content_id.to_bytes().to_vec())
    .bind(account.as_bytes().to_vec())
    .fetch_optional(conn)
    .await?;
    Ok(end.map(decode_time))
}

/// Ends the hold of `account` on `content_id` at the provider whose state
/// [`has_state`] found, or lowers it to `until` if that is earlier: the last
/// step of rule 6 of the module docs, for an account that goes on. An object
/// that no hold keeps any longer is served to nobody from the commit on, and
/// the account has its place back.
///
/// It runs on the caller's `READ COMMITTED` transaction, after every lock
/// the caller takes, for one content id in a transaction. It is idempotent.
///
/// # Errors
///
/// [`StorageError::Database`] if the database fails.
pub async fn limit_hold(
    tx: &mut Transaction<'static, Postgres>,
    account: AccountId,
    content_id: ContentId,
    until: Option<UnixTime>,
) -> Result<(), StorageError> {
    fence_ending(tx).await?;
    limit_locked(tx, account, content_id, until).await.map(drop)
}

/// The part of rule 6 for one content id: under its lock and then the
/// clock row, removes the hold of `account` and the account from the
/// object, or lowers the hold to `until`, and lowers the retain until if
/// the account's hold had it. Returns how many holds it changed and whether
/// it lowered the retain until.
///
/// It reads the stored provider clock under its row and never stores a
/// reading: it runs in any process, whose system time may differ from the
/// provider's, and the clock row holds only what the provider process
/// sampled.
async fn limit_locked(
    tx: &mut Transaction<'static, Postgres>,
    account: AccountId,
    content_id: ContentId,
    until: Option<UnixTime>,
) -> Result<(u64, bool), StorageError> {
    let Some((row, _)) = lock_object(tx, content_id, false).await? else {
        // No object, so no holds: they went with the object's row.
        return Ok((0, false));
    };
    // The clock row last, as every acting step takes it, so that the
    // steps that act on a reading stay ordered against this one. Every
    // reading after this commit is at least the stored value.
    let stored = stored_clock(tx).await?;
    let key = content_id.to_bytes().to_vec();
    let own: Option<i64> = sqlx::query_scalar(
        "SELECT retain_until FROM storage.account_holds WHERE content_id = $1 AND account = $2",
    )
    .bind(&key)
    .bind(account.as_bytes().to_vec())
    .fetch_optional(&mut **tx)
    .await?;
    if let Some(until) = until {
        sqlx::query(
            "UPDATE storage.account_holds SET retain_until = LEAST(retain_until, $3) \
             WHERE content_id = $1 AND account = $2",
        )
        .bind(&key)
        .bind(account.as_bytes().to_vec())
        .bind(encode_time(until))
        .execute(&mut **tx)
        .await?;
    } else {
        for sql in [
            "DELETE FROM storage.account_holds WHERE content_id = $1 AND account = $2",
            "UPDATE storage.objects SET account = NULL WHERE content_id = $1 AND account = $2",
        ] {
            sqlx::query(sql)
                .bind(&key)
                .bind(account.as_bytes().to_vec())
                .execute(&mut **tx)
                .await?;
        }
    }
    let lowered = match (own, row.retain_until) {
        // The account's hold had the object's retain until: no other hold
        // keeps it later. The holds of the content id change only under
        // its lock, which this step holds.
        (Some(own), Some(current)) if own >= encode_time(current) => {
            let rest: Option<i64> = sqlx::query_scalar(
                "SELECT max(retain_until) FROM storage.account_holds WHERE content_id = $1",
            )
            .bind(&key)
            .fetch_one(&mut **tx)
            .await?;
            // A time that has passed with the skew at the stored value,
            // so at every later reading: the stored value less the skew.
            // A state whose clock was never read stores the earliest time,
            // and then the earliest time is the bound; every real reading
            // lies far past it.
            let ended = encode_time(
                rules::passed_bound(stored)
                    .unwrap_or(UnixTime::from_secs(0))
                    .min(current),
            );
            let to = rest.unwrap_or(ended);
            sqlx::query("UPDATE storage.objects SET retain_until = $2 WHERE content_id = $1")
                .bind(&key)
                .bind(to)
                .execute(&mut **tx)
                .await?;
            to < encode_time(current)
        }
        _ => false,
    };
    Ok((u64::from(own.is_some()), lowered))
}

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

    /// The owner transitions of a claim commit synchronously also on a
    /// session whose default is `synchronous_commit = off`, so an owner
    /// row a claim committed is durable before the directory changes that
    /// follow it. A crash itself cannot be simulated here; this checks the
    /// setting every owner transaction runs with.
    #[sqlx::test(migrations = false)]
    async fn owner_transactions_commit_synchronously(pool: PgPool) {
        let options = (*pool.connect_options())
            .clone()
            .options([("synchronous_commit", "off")]);
        let mut conn = PgConnection::connect_with(&options).await.unwrap();
        let setting: String = sqlx::query_scalar("SHOW synchronous_commit")
            .fetch_one(&mut conn)
            .await
            .unwrap();
        assert_eq!(setting, "off");
        let mut tx = begin_owner_tx(&mut conn).await.unwrap();
        let setting: String = sqlx::query_scalar("SHOW synchronous_commit")
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        assert_eq!(setting, "on");
        tx.rollback().await.unwrap();
    }
}

/// The first key of the claim lock, a session advisory lock with two
/// `int4` keys, apart from the grant id locks and the account locks. The
/// claim lock has the second key 0. The second key [`SHARED_MODE_KEY`]
/// orders shared-mode steps against a first claim.
const CLAIM_LOCK_SPACE: i32 = 0x5753_4f31;

/// The second key of the lock that every step of a shared-mode store takes
/// shared, and that the transaction of a claim takes exclusively before it
/// writes the owner row.
const SHARED_MODE_KEY: i32 = 1;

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
    /// Wakes the waiters of [`StateClaim::lost`] when `lost` is set.
    notify: tokio::sync::Notify,
}

impl ClaimState {
    fn check(&self) -> Result<(), StorageError> {
        if self.lost.load(Ordering::Acquire) {
            Err(StorageError::StateLost)
        } else {
            Ok(())
        }
    }

    fn mark_lost(&self) {
        self.lost.store(true, Ordering::Release);
        self.notify.notify_waiters();
    }

    async fn wait_lost(&self) {
        loop {
            let notified = self.notify.notified();
            tokio::pin!(notified);
            notified.as_mut().enable();
            if self.lost.load(Ordering::Acquire) {
                return;
            }
            notified.await;
        }
    }
}

/// The claim of one process on a provider state, from
/// [`PgStateStore::claim`]. Keep it for as long as the provider runs.
///
/// A connection of its own holds the claim lock and proves every few
/// seconds that it still holds it. If the connection fails, the store
/// stops at its next step, and [`lost`](Self::lost) completes, so that the
/// process can stop admitting requests and exit for a supervisor to start
/// a replacement. Dropping the claim ends the connection, and the store
/// stops; [`release`](Self::release) also waits until the database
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

    /// Completes once the claim is lost: its connection failed, a step
    /// found that another process claimed the state, or
    /// [`mark_lost`](Self::mark_lost) or [`release`](Self::release) ran.
    /// The future does not borrow the claim.
    pub fn lost(&self) -> impl Future<Output = ()> + Send + 'static {
        let state = Arc::clone(&self.state);
        async move { state.wait_lost().await }
    }

    /// Marks the claim lost now, as a failed claim connection does: the
    /// store refuses every later step and [`lost`](Self::lost) completes.
    /// The claim lock stays held until the claim is released or dropped,
    /// so no other process takes the state while this one drains.
    pub fn mark_lost(&self) {
        self.state.mark_lost();
    }

    /// Releases the claim: stops the store, releases the claim lock and
    /// closes its connection. Close the provider first.
    pub async fn release(mut self) {
        self.state.mark_lost();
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
        self.state.mark_lost();
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

/// A row of `storage.provider_owner`: provider id, backend id, epoch,
/// state and whether the binding adopts existing storage.
type OwnerRow = (Vec<u8>, Vec<u8>, i64, String, bool);

/// How a claim may bind provider state and a backend directory that no
/// owner row binds yet. A claim of bound state ignores it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ClaimMode {
    /// Bind only an empty state to an empty directory: the state has no
    /// object, no grant record and no generation to delete, and the
    /// directory has no generation file. Anything else fails with
    /// [`StorageError::StateMismatch`].
    Bind,
    /// Adopt existing unbound state and files after validating them: every
    /// attached generation of the state has a published regular file of
    /// its recorded size in the directory, checked without following a
    /// link, and every published file name of the directory is attached,
    /// listed for deletion or named by a reserved or pending grant record.
    /// A mismatch fails with [`StorageError::AdoptionRefused`] and binds
    /// nothing. Staged files that nothing names are left to restart
    /// recovery, which deletes them as it deletes any interrupted upload.
    Adopt,
}

/// What a backend directory holds, for [`ClaimMode::Adopt`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Inventory {
    /// Generations published under their final name.
    pub published: Vec<GenerationId>,
    /// Generations that only have a staged copy.
    pub staged: Vec<GenerationId>,
}

/// The side of a backend that [`PgStateStore::claim`] binds to the state:
/// its instance id, its binding intent and what it holds.
pub trait BackendBinding: Send + Sync {
    /// The instance id of the backend, or `None` if it has none.
    fn instance_id(&self) -> impl Future<Output = Result<Option<BackendId>, StorageError>> + Send;

    /// The binding intent of the backend, or `None` if it has none.
    fn binding_intent(
        &self,
    ) -> impl Future<Output = Result<Option<BackendId>, StorageError>> + Send;

    /// Writes `id` as the backend's binding intent, durably, replacing
    /// an earlier intent. Fails if the backend has an instance id.
    fn write_binding_intent(
        &self,
        id: BackendId,
    ) -> impl Future<Output = Result<(), StorageError>> + Send;

    /// Makes `id` the backend's instance id, durably: from the intent
    /// `id` if the backend has no instance id, or by confirming an instance
    /// id `id` that is already there. Returns only once the instance id is
    /// durable. Fails if the backend has another instance id, or neither
    /// the instance id nor the intent `id`.
    fn install_instance_id(
        &self,
        id: BackendId,
    ) -> impl Future<Output = Result<(), StorageError>> + Send;

    /// The generations the backend holds, by name.
    fn inventory(&self) -> impl Future<Output = Result<Inventory, StorageError>> + Send;

    /// The length of the published bytes of `generation`, or
    /// `None` if there is none.
    fn published_len(
        &self,
        generation: GenerationId,
    ) -> impl Future<Output = Result<Option<u64>, StorageError>> + Send;
}

impl PgStateStore {
    /// Claims this provider state for this process, before restart
    /// recovery, and returns the store that checks the claim in every step
    /// along with the claim. Migrate first.
    ///
    /// 1. On a connection of its own, takes the claim lock without
    ///    waiting. If another process holds it, fails with
    ///    [`StorageError::StateClaimed`] and changes nothing.
    /// 2. In one transaction, takes the shared-mode lock exclusively, so
    ///    that no step of a shared-mode store runs next to it, and reads
    ///    the owner row.
    /// 3. A bound owner row must name `provider` and the instance id of
    ///    `backend`, or the claim fails with
    ///    [`StorageError::StateMismatch`]. The claim raises the epoch, so
    ///    that a process that held the claim before and lost its
    ///    connection changes nothing more.
    /// 4. Without an owner row, a directory that has an instance id
    ///    belongs to other state, and the claim fails. Otherwise `mode`
    ///    decides whether the state and the directory may be bound, see
    ///    [`ClaimMode`]. The claim then picks a new random instance id and
    ///    writes it durably into this directory as its binding intent,
    ///    replacing any intent an earlier attempt left. Only then it
    ///    commits an owner row in state `binding` that names the id,
    ///    installs the intent as the directory's instance id, and sets the
    ///    row to `bound`.
    /// 5. An owner row in state `binding` is a binding that stopped
    ///    between its writes. It resumes only with the directory that
    ///    holds its id: as the instance id, after a crash between the
    ///    install and the row update, or as the binding intent, after a
    ///    crash before the install, in which case the claim validates the
    ///    state and the directory again as the interrupted binding did. In
    ///    both cases it installs the instance id, which syncs the root, and
    ///    only then sets the row to `bound`. Any other directory fails the
    ///    claim, also an empty one, so two directories never get the same
    ///    instance id.
    ///
    /// Every transaction of the claim commits with `synchronous_commit` on,
    /// whatever the server and session defaults, so the owner row is
    /// durable before the directory changes that depend on it.
    ///
    /// So startup automatically binds an empty database to an empty
    /// backend, and existing unbound storage requires validated adoption
    /// before recovery.
    ///
    /// # Errors
    ///
    /// [`StorageError::StateClaimed`], [`StorageError::StateMismatch`],
    /// [`StorageError::AdoptionRefused`], the errors of `backend`, and
    /// [`StorageError::Database`].
    pub async fn claim<T: BackendBinding>(
        self,
        provider: ProviderId,
        backend: &T,
        mode: ClaimMode,
    ) -> Result<(Self, StateClaim), StorageError> {
        let mut conn = PgConnection::connect_with(&self.pool.connect_options()).await?;
        let locked: bool = sqlx::query_scalar("SELECT pg_try_advisory_lock($1, 0)")
            .bind(CLAIM_LOCK_SPACE)
            .fetch_one(&mut conn)
            .await?;
        if !locked {
            let _ = conn.close().await;
            return Err(StorageError::StateClaimed);
        }
        let epoch = match claim_owner(&mut conn, provider, backend, mode).await {
            Ok(epoch) => epoch,
            Err(err) => {
                give_back_claim(conn).await;
                return Err(err);
            }
        };
        let state = Arc::new(ClaimState {
            epoch,
            lost: AtomicBool::new(false),
            notify: tokio::sync::Notify::new(),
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

/// Begins a transaction of the claim on `conn`, with `synchronous_commit`
/// on, so its commit is durable when it returns.
async fn begin_owner_tx(
    conn: &mut PgConnection,
) -> Result<Transaction<'_, Postgres>, StorageError> {
    let mut tx = conn.begin().await?;
    sqlx::raw_sql(
        "SET TRANSACTION ISOLATION LEVEL READ COMMITTED; SET LOCAL synchronous_commit TO on",
    )
    .execute(&mut *tx)
    .await?;
    Ok(tx)
}

/// Steps 2 to 5 of [`PgStateStore::claim`], on the claim connection, which
/// holds the claim lock. Returns the new epoch.
async fn claim_owner<T: BackendBinding>(
    conn: &mut PgConnection,
    provider: ProviderId,
    backend: &T,
    mode: ClaimMode,
) -> Result<i64, StorageError> {
    let mut tx = begin_owner_tx(conn).await?;
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(CLAIM_LOCK_SPACE)
        .bind(SHARED_MODE_KEY)
        .execute(&mut *tx)
        .await?;
    let row: Option<OwnerRow> = sqlx::query_as(
        "SELECT provider_id, backend_id, epoch, state, adopted \
         FROM storage.provider_owner FOR UPDATE",
    )
    .fetch_optional(&mut *tx)
    .await?;
    let instance = backend.instance_id().await?;
    let Some((owner, bound_id, epoch, state, adopted)) = row else {
        if instance.is_some() {
            return Err(StorageError::StateMismatch(
                "the backend directory belongs to other provider state: \
                 it has an instance id, and this state notes none",
            ));
        }
        let adopted = check_unbound(&mut tx, backend, mode).await?;
        let id = BackendId::random()?;
        // The intent is durable in this directory before the state names
        // the id, so a resumed binding can tell this directory from any
        // other.
        backend.write_binding_intent(id).await?;
        sqlx::query(
            "INSERT INTO storage.provider_owner (provider_id, backend_id, epoch, state, adopted) \
             VALUES ($1, $2, 1, 'binding', $3)",
        )
        .bind(provider.as_bytes().to_vec())
        .bind(id.as_bytes().to_vec())
        .bind(adopted)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
        backend.install_instance_id(id).await?;
        let mut tx = begin_owner_tx(conn).await?;
        sqlx::query("UPDATE storage.provider_owner SET state = 'bound'")
            .execute(&mut *tx)
            .await?;
        tx.commit().await?;
        return Ok(1);
    };
    if owner != provider.as_bytes() {
        return Err(StorageError::StateMismatch(
            "the provider state belongs to another provider id",
        ));
    }
    let bound_id = BackendId::from_slice(&bound_id)?;
    match (state.as_str(), instance) {
        (_, Some(found)) if found != bound_id => {
            return Err(StorageError::StateMismatch(
                "the provider state belongs to another backend directory",
            ));
        }
        ("bound", None) => {
            return Err(StorageError::StateMismatch(
                "the provider state belongs to another backend directory: \
                 this directory has no instance id",
            ));
        }
        ("binding", Some(_)) => {
            // The binding stopped after the install. The instance id may
            // not be durable yet: sync it before the row says bound.
            backend.install_instance_id(bound_id).await?;
        }
        ("binding", None) => {
            // The binding stopped before the install. Only the directory
            // that holds its intent may finish it.
            if backend.binding_intent().await? != Some(bound_id) {
                return Err(StorageError::StateMismatch(
                    "the provider state belongs to another backend directory: \
                     an interrupted binding names an id this directory holds no intent for",
                ));
            }
            let mode = if adopted {
                ClaimMode::Adopt
            } else {
                ClaimMode::Bind
            };
            check_unbound(&mut tx, backend, mode).await?;
            backend.install_instance_id(bound_id).await?;
        }
        _ => {}
    }
    let epoch = epoch.checked_add(1).ok_or(StorageError::Corrupt("epoch"))?;
    sqlx::query("UPDATE storage.provider_owner SET epoch = $1, state = 'bound'")
        .bind(epoch)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    Ok(epoch)
}

/// Decides whether unbound state and the directory of `backend` may be
/// bound in `mode`, see [`ClaimMode`]. Returns whether this is an adoption
/// of existing state or files.
async fn check_unbound<T: BackendBinding>(
    tx: &mut Transaction<'_, Postgres>,
    backend: &T,
    mode: ClaimMode,
) -> Result<bool, StorageError> {
    let state_empty: bool = sqlx::query_scalar(
        "SELECT NOT EXISTS (SELECT 1 FROM storage.objects) \
         AND NOT EXISTS (SELECT 1 FROM storage.grant_records) \
         AND NOT EXISTS (SELECT 1 FROM storage.generations_to_delete)",
    )
    .fetch_one(&mut **tx)
    .await?;
    let inventory = backend.inventory().await?;
    let directory_empty = inventory.published.is_empty() && inventory.staged.is_empty();
    if state_empty && directory_empty {
        return Ok(false);
    }
    if mode != ClaimMode::Adopt {
        return Err(StorageError::StateMismatch(
            "existing unbound storage requires validated adoption: the provider state or the \
             backend directory is not empty",
        ));
    }
    let attached: Vec<(Vec<u8>, i64)> =
        sqlx::query_as("SELECT generation, size FROM storage.objects WHERE generation IS NOT NULL")
            .fetch_all(&mut **tx)
            .await?;
    let named: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT generation FROM storage.objects WHERE generation IS NOT NULL \
         UNION SELECT generation FROM storage.generations_to_delete \
         UNION SELECT generation FROM storage.grant_records WHERE state = 'reserved' OR pending",
    )
    .fetch_all(&mut **tx)
    .await?;
    let named = named
        .iter()
        .map(|g| GenerationId::from_slice(g))
        .collect::<Result<std::collections::BTreeSet<_>, _>>()?;
    let mut missing = 0;
    for (generation, size) in &attached {
        let generation = GenerationId::from_slice(generation)?;
        // A link, a directory or a file of another length is no usable
        // copy of the attached object: a download would treat it as
        // missing.
        if backend.published_len(generation).await? != Some(decode_size(*size)?) {
            missing += 1;
        }
    }
    let unnamed = inventory
        .published
        .iter()
        .filter(|generation| !named.contains(generation))
        .count();
    if missing > 0 || unnamed > 0 {
        return Err(StorageError::AdoptionRefused { missing, unnamed });
    }
    Ok(true)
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
            state.mark_lost();
            tracing::error!("the provider state claim connection failed; the provider stops");
            return;
        }
    }
    state.mark_lost();
    give_back_claim(conn).await;
}

/// Gives the claim lock back and closes `conn`, which holds it. A closed
/// connection alone keeps the lock until Postgres notices, and a claim made
/// before that fails with [`StorageError::StateClaimed`]. A transaction that an
/// error left open on `conn` is rolled back first.
async fn give_back_claim(mut conn: PgConnection) {
    let _ = sqlx::query("SELECT pg_advisory_unlock($1, 0)")
        .bind(CLAIM_LOCK_SPACE)
        .execute(&mut conn)
        .await;
    let _ = conn.close().await;
}
