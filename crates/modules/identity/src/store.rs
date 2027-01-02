//! The hub's records: accounts, device keys, revocations, replay records
//! and the hub clock. Every query of the module lives here, but for those on
//! the table of [`invitations`].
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
//! For a request that step is the database function `identity.accept_request`.
//! Called outside a transaction it is one by itself, at the database's default
//! level, so it does nothing at a level other than `READ COMMITTED`. There each
//! statement of a `VOLATILE` function takes its own snapshot, so what it reads
//! after the key's lock is as new as with a statement of our own. It tries the
//! lock and does not wait for it, because the system time is an argument and
//! would be stale after a wait: [`accept_request`] then waits in a transaction
//! and calls it again. Its decisions are those of [`key_state`],
//! [`record_nonce`], [`hub_clock`] and [`suspended`]: change them together.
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
//! reservation rows, then account rows, then device key rows, then the lock of
//! [`lock_root_key`], then the clock row, which [`hub_clock`] locks when it
//! moves the clock forward. An organisation's owner holds the row of their own
//! account while they change its root key, so whoever took that lock before an
//! account row could wait for them in a cycle. A creation inserts its account
//! and key rows after it, and nobody holds a row that is not there yet.
//! A creation then takes the row of its invitation, and last inserts the text
//! of the accepted terms. It waits for either at most until another creation
//! ends, which holds no lock that this one took before.
//! Another module that reads a key's standing through [`lock_key_standing`]
//! and then the hub clock, in its own transaction, takes the same two in
//! the same order, and so does one that reads the envelopes of several keys
//! through [`lock_recorded_devices`]. So no two transactions of this module
//! wait for each other in a cycle.
//!
//! # Waiting revocations
//!
//! A revocation that waits (section 9.7) counts from the second it is due, by
//! the clock reading of the step that asks, whether or not
//! [`write_due_revocations`] ran. [`key_state`] compares the two for a
//! request, an enrolment and the key that asks for a revocation or a deletion.
//! A revocation, a sign-out and a root key change first write down the due ones
//! among the keys they lock, with [`write_due`]. The last step of the way back
//! by mail ends every key, and writes down those that are not due yet too.
//!
//! Another module that takes content asks with [`lock_key_standing`] about
//! the key that signed it, which need not be the one that signs the request.
//! It gets the due time as R once that has come, so nothing is received from
//! the key afterwards. Until then a paused key counts as one that acts: the
//! device that sends the content could sign the same with its own key, so to
//! refuse it would stop nobody. Lookups without a lock go by what is
//! written.
//!
//! # Account deletion
//!
//! [`delete_account`] first reads the root key and peeks at the hub clock
//! without any lock, and verifies the deletion. A deletion that does not
//! verify takes no lock, so it neither waits behind an export nor queues
//! ahead of a valid deletion. A verified deletion that expired stores the
//! peeked reading with [`hub_clock_at_least`] and ends. Otherwise it takes,
//! in this order: the account row `FOR UPDATE`, where it confirms the root
//! key it verified with, every device key row of the account `FOR UPDATE`
//! in key id order, the clock row, and last its row of `account_ids`,
//! which it updates. Who else takes these locks, and in which order:
//!
//! | Transaction | Export slot or organisation | Account row | Device key rows | Clock row | `account_ids` row |
//! |---|---|---|---|---|---|
//! | [`create_account`] | | inserts it | inserts one | last | |
//! | [`add_device`] | | `FOR SHARE` first | inserts one, or one `FOR NO KEY UPDATE` | last | |
//! | [`accept_request`] | | | one `FOR NO KEY UPDATE`, with `SKIP LOCKED` first and then, in a new transaction, with a wait | last | |
//! | [`record_revocation`] of a sign-out, each key of [`write_due_revocations`] | | | one `FOR NO KEY UPDATE` | last | |
//! | [`sharing::put_receiving_key`] | | | one `FOR NO KEY UPDATE` | | |
//! | [`sharing::put_share`] | | `FOR SHARE`, in id order, then the organisation's row in its module | the recipient's `FOR SHARE` | no; then the share | |
//! | [`record_revocation`] of a device revocation | | `FOR SHARE` first | the revoked one and the one that asks `FOR NO KEY UPDATE`, in key id order | last | |
//! | [`record_root_key_change`] | | `FOR NO KEY UPDATE` first | every one `FOR NO KEY UPDATE`, in key id order | last; then the rows of `openers`, those of `opener_requests` and that of `earlier_backups` | |
//! | [`recovery_finish::finish`] | | `FOR NO KEY UPDATE` first | every one `FOR NO KEY UPDATE`, in key id order, then inserts one | last; then the rows as [`record_root_key_change`] | |
//! | [`openers::put`], and [`opener_requests`], every write but the worker's | | `FOR NO KEY UPDATE` first | the one that asks `FOR SHARE` | last; then the rows of `openers`, then those of `opener_requests` | |
//! | [`earlier_backups::delete`] | | `FOR NO KEY UPDATE` first | the one that asks `FOR SHARE` | last; then the row of `earlier_backups` | |
//! | [`record_backup_key`], then its row of `backup_keys` | | `FOR SHARE` first | | | |
//! | [`lock_key_standing`], [`lock_recorded_devices`], for another module | | | one, or several in key id order, `FOR SHARE` | the caller's, last | |
//! | [`lock_standing`], for another module | | `FOR SHARE`, in id order, before any lock of the caller | | the caller's, last | |
//! | [`lock_to_suspend`], and so [`suspend`], for another module | | `FOR KEY SHARE`, after the caller's locks | every one `FOR NO KEY UPDATE`, in key id order | the caller's, last; a closing takes it with [`lock_hub_clock`], then the shares | |
//! | [`lock_recorded_root_keys`], for the directory module | | `FOR SHARE`, in id order, before any lock of the caller but the configuration row | | the caller's, last | |
//! | [`delete_account`] | | `FOR UPDATE` | `FOR UPDATE`, in key id order | yes | updates it, last |
//! | [`organisations`], every one | first, an advisory lock on the organisation's id | `FOR UPDATE`, then the owner's `FOR SHARE` for an enrolment; for a change of the root key the caller has it before | every one `FOR NO KEY UPDATE`, in key id order, before the owner's rows; then the one that approved, or that asks for a change of the root key, `FOR SHARE` | yes, an end with [`lock_hub_clock`]; then its row of `voice_approvals` | inserts it for a reservation, an approval or an end, before the approval; an end also updates it, last |
//! | [`lock_for_export`] | first, an advisory lock | `FOR KEY SHARE` | | | `FOR NO KEY UPDATE NOWAIT`, then the directory's configuration row shared, until the header is signed. For an authority nothing but the advisory lock |
//!
//! Every transaction takes these locks in the order of the columns, so no
//! two wait for each other in a cycle. Another module takes its own locks
//! after [`lock_standing`] and before the clock, and never waits for an
//! account or device key row while it holds one of its own that the
//! deletion needs: the deletion needs none. [`lock_to_suspend`] comes after a
//! moderation decision's locks of content and case: who holds a key's row
//! waits for none of these. Rows of `suspensions` come after the keys: the
//! end of one takes [`lock_to_suspend`] first. Rows of `voice_approvals` come
//! after the clock: an organisation's transaction locks its own, and a deletion
//! those of the account and those its owner gave, in the order of their
//! organisations. Rows of `key_shares` come last, after the clock wherever a
//! transaction takes both, in the order [`sharing::delete_shares`] states, and
//! rows of `voice_losses` after those.
//! [`hub_clock`] takes no lock when the stored value is current, so a
//! transaction that may read the clock again after it took such rows takes the
//! clock with [`lock_hub_clock`] before them. One that closes several
//! organisations deletes the shares of one after those of another. Where that
//! crosses the order of a device's end, Postgres ends one of the two. So it is
//! with `voice_losses`: a root key change writes losses in two steps, for the
//! revocations that were due and then for the keys it ends, each in the order of
//! the organisations, and the last step of the way back by mail in three, with
//! the revocations that were not due yet between the two. Where a later step of
//! one crosses another transaction's losses, Postgres ends one of the two.
//! Rows of `opener_requests` come after the clock and after those of `openers`.
//! Whoever takes several holds the account's row, and the end of a device takes
//! its one alone. The row of `earlier_backups` is one for each account, and
//! whoever takes it holds the account's row.
//! The row of `recovery_consents` is one for each account too, and whoever
//! takes it holds the account's row.
//! Rows of `recoveries`, `emails`, `mails`, `email_codes` and `mail_days` come
//! last, in this order, and whoever takes one of the first holds the account's
//! row. The worker takes a mail with `SKIP LOCKED`, holds it for no longer than
//! a claim takes, and asks for no row of the others before it.
//! The tasks that delete expired approvals and expired requests hold neither, so
//! they skip a locked row and wait for none. A reversal, which lifts without
//! it, waits for neither an account, a key nor the clock afterwards. After its account row, an
//! export waits only for the directory's configuration row, and only
//! while a start that activates holds it, which takes none of these rows
//! (see [`lock_for_export`]): its `account_ids` lock is `NOWAIT`, and it
//! takes its time with [`peek_hub_clock`] instead of the clock row. It
//! holds the configuration row from its check until the header is signed,
//! and no longer.
//!
//! `FOR KEY SHARE` on the account row waits for a deletion and not for a root
//! key change. An export holds it for as long as a download takes, and reads
//! one snapshot, which a change does not touch. A thief who exports the
//! account does not hold up the owner who replaces the root key.
//!
//! The export slots are transaction advisory locks `(EXPORT_SLOT_CLASS,
//! n)` for `n` below [`MAX_EXPORTS`], tried without waiting. Every process
//! of the hub shares the database, so the bound holds across processes,
//! and the lock ends with the export's transaction or connection.
//!
//! Why nothing that a replaced root key signed lands after the root key
//! change (section 9.6): an enrolment, a device revocation and a deletion
//! are verified before their transaction, and each compares the root key
//! again under its lock of the account row, which a change updates.
//!
//! Why nothing lands after a deletion:
//!
//! - A signed request is accepted under the lock of its key. Once the
//!   deletion holds that lock, the acceptance step finds no row and refuses
//!   with `wrong_signer`. One accepted before goes on to the handler of its
//!   module, which takes [`lock_standing`] before it writes and finds the
//!   account deleted.
//! - An enrolment takes the account lock first and finds the account gone.
//!   A certificate for a retired key id is refused with `revoked`, because
//!   [`insert_device`] reads `retired_keys` after its insert.
//! - A post is published under [`lock_key_standing`] of its key, so it
//!   commits before the deletion takes the key's lock, or finds no key.
//! - A suspension finds no account row, and records nothing.
//! - What committed before the deletion, the deletion event's handlers see
//!   and remove, because they start after the deletion committed.
//!
//! The deletion sets `lock_timeout` (5 seconds by default, or a shorter
//! value the session inherits), so a lock held for long, by an export in
//! particular, gives `account_busy` instead of a wait without end. A
//! serialization failure and a statement, idle or transaction timeout the
//! session inherits map to `account_busy` too.
//!
//! [`peek_hub_clock`] reads the clock without the row lock, for a caller
//! that must take a time before it waits for a lock of its own and must
//! not hold the clock row while it waits. It stores the reading later with
//! [`hub_clock_at_least`]. The deletion peeks to verify before it locks,
//! and the export peeks for the time of its header.

use std::collections::HashMap;
use std::sync::Arc;

use sqlx::{Connection, PgConnection, PgPool, Postgres, Transaction};
use ws_core::{
    ActingRole, ExportHeaderSigner, LookupError, Problem, RecordedDevice, RecordedRevocation,
    RecordedRootKey, Suspended,
};
use ws_crypto::{ContentHash, VerifyingKey};
use ws_protocol::directory::RootKeyStep;
use ws_protocol::identity::{
    Audience, DeviceState, EarlierBackups, RootKeyChangeFields, SignedBackupKey, VerifiedBackupKey,
    VerifiedRequest,
};
use ws_protocol::limits::{
    MAX_CLOCK_SKEW_SECS, MAX_PLANNED_ROOT_KEY_CHANGES, MAX_ROOT_KEY_CHANGE_AGE_SECS,
    NEW_DEVICE_SECS,
};
use ws_protocol::{AccountId, KeyId, UnixTime};

use crate::clock::SystemClock;
use crate::env::Env;
use crate::error::{Code, Failure, Place};
use crate::hooks::hook;
use crate::invitations;
use crate::terms::Accepted;

use crate::email_key::EmailKey;
use emails::Notice;
use sharing::BOTH;

pub(crate) mod earlier_backups;
pub(crate) mod emails;
pub(crate) mod opener_requests;
pub(crate) mod openers;
pub(crate) mod organisations;
pub(crate) mod recoveries;
pub(crate) mod recovery_finish;
pub(crate) mod sharing;

/// How long a reserved account id waits for its first device certificate, and
/// an approved voice key for its enrolment.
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
    /// A root key change that did not keep the key.
    RootKeyChange,
}

impl RevocationKind {
    pub(crate) const fn as_str(self) -> &'static str {
        match self {
            Self::DeviceRevocation => "device_revocation",
            Self::SignOut => "sign_out",
            Self::RootKeyChange => "root_key_change",
        }
    }

    /// The statement, as a refusal names it.
    const fn what(self) -> &'static str {
        match self {
            Self::DeviceRevocation => "revocation",
            Self::SignOut => "sign-out",
            Self::RootKeyChange => "root key change",
        }
    }

    fn parse(text: &str) -> Result<Self, Failure> {
        match text {
            "device_revocation" => Ok(Self::DeviceRevocation),
            "sign_out" => Ok(Self::SignOut),
            "root_key_change" => Ok(Self::RootKeyChange),
            _ => Err(Failure::Internal("unknown revocation kind in the database")),
        }
    }
}

/// What revoked a device key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Revocation {
    pub(crate) kind: RevocationKind,
    /// The revocation or sign-out, or `None` for a root key change.
    pub(crate) envelope: Option<Vec<u8>>,
    /// The number of the root key change, if one revoked the key.
    pub(crate) change_number: Option<i32>,
    pub(crate) recorded_at: u64,
}

/// A recorded device key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Device {
    pub(crate) key_id: KeyId,
    pub(crate) certificate: Vec<u8>,
    pub(crate) recorded_at: u64,
    pub(crate) revocation: Option<Revocation>,
    /// The envelope of the revocation that waits, and when it is due.
    pub(crate) waiting: Option<(Vec<u8>, u64)>,
    /// The envelope of the receiving key it named.
    pub(crate) receiving_key: Option<Vec<u8>>,
}

/// A device key as the list of section 9.7 shows it.
pub(crate) struct ListedKey {
    pub(crate) key_id: KeyId,
    pub(crate) recorded_at: u64,
    /// Until when the key is new, if it still is.
    pub(crate) new_until: Option<u64>,
    pub(crate) revoked_at: Option<u64>,
    /// When the revocation that pauses the key is due.
    pub(crate) due_at: Option<u64>,
}

/// How many keys one page of the list holds. An entry has under 180 bytes, so
/// a page stays below the 200 KB of section 9.7.
const LIST_PAGE: usize = 1024;

/// Until when a device key recorded at `recorded_at` is new (section 9.7).
/// `None` if it no longer is at `clock`, or if it `created` the account.
fn new_until(recorded_at: u64, created: bool, clock: UnixTime) -> Option<u64> {
    let until = recorded_at.saturating_add(NEW_DEVICE_SECS);
    (!created && clock.as_secs() < until).then_some(until)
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

pub(crate) fn to_db(secs: u64) -> Result<i64, Failure> {
    i64::try_from(secs).map_err(|_| Failure::Internal("time beyond the range of the database"))
}

pub(crate) fn from_db(secs: i64) -> Result<u64, Failure> {
    u64::try_from(secs).map_err(|_| Failure::Internal("negative time in the database"))
}

fn key_id(bytes: &[u8]) -> Result<KeyId, Failure> {
    <[u8; 32]>::try_from(bytes)
        .map(KeyId::from_bytes)
        .map_err(|_| Failure::Internal("key id of the wrong length in the database"))
}

/// Begins a transaction at `READ COMMITTED`, whatever the database's default,
/// in one round trip.
const BEGIN: &str = "BEGIN ISOLATION LEVEL READ COMMITTED";

/// Begins a transaction at `READ COMMITTED`, see the module docs.
pub(crate) async fn begin(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    Ok(pool.begin_with(BEGIN).await?)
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
///
/// `identity.accept_request` in the database does the same: change both.
pub(crate) async fn hub_clock(conn: &mut PgConnection, env: &Env) -> Result<UnixTime, Failure> {
    hub_clock_at_least(conn, env, UnixTime::from_secs(0)).await
}

/// [`hub_clock`], with the clock row locked whatever its value. For a
/// transaction that takes rows which others take after the clock, and may read
/// the clock again: that reading could move the clock, and then wait for
/// somebody who holds it and waits for these rows.
pub(crate) async fn lock_hub_clock(
    conn: &mut PgConnection,
    env: &Env,
) -> Result<UnixTime, Failure> {
    sqlx::query("SELECT 1 FROM identity.clock FOR NO KEY UPDATE")
        .execute(&mut *conn)
        .await?;
    hub_clock(conn, env).await
}

/// Reads the hub clock as [`hub_clock`] does, with `floor` as the earliest
/// reading, and stores the reading. `floor` comes from [`peek_hub_clock`],
/// in the same transaction or one before it, so it is a system time this
/// module read or a value it stored: the stored value never gets ahead of a
/// time the system clock showed.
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

/// Hands out a fresh account id for `root_key`, which came with this
/// `invitation` if it needed one, and keeps it open until the returned
/// expiry. Also deletes a batch of expired reservations, and the invitations
/// that ended long ago. The ids stay issued, so they are never handed out again.
pub(crate) async fn reserve(
    pool: &PgPool,
    root_key: &[u8],
    invitation: Option<Vec<u8>>,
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
    invitations::clean_up(&mut tx, clock).await?;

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
                "INSERT INTO identity.reservations (account, root_key, expires_at, invitation)
                 VALUES ($1, $2, $3, $4)",
            )
            .bind(&bytes[..])
            .bind(root_key)
            .bind(to_db(expires_at.as_secs())?)
            .bind(invitation)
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

/// The current root key of the person's account `account`, if there is one,
/// read with `executor`: the pool, or a connection the caller already holds.
pub(crate) async fn root_key<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    account: &AccountId,
) -> Result<Option<Vec<u8>>, Failure> {
    Ok(sqlx::query_scalar(
        "SELECT root_key FROM identity.accounts WHERE account = $1 AND voice_key IS NULL",
    )
    .bind(&account.as_bytes()[..])
    .fetch_optional(executor)
    .await?)
}

/// The account whose root key is `root_key`, or was until a change replaced
/// it, and whether it is a person's. There is one at most: the hub refuses a
/// replaced root key as a new one.
pub(crate) async fn account_of_root_key<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    root_key: &[u8],
) -> Result<Option<(AccountId, bool)>, Failure> {
    let account: Option<(Vec<u8>, bool)> = sqlx::query_as(
        "SELECT account, voice_key IS NULL FROM identity.accounts
         WHERE sha256(root_key) = sha256($1)
         UNION ALL
         SELECT account, voice_key IS NULL
         FROM identity.root_key_changes JOIN identity.accounts USING (account)
         WHERE replaced_root_key = sha256($1)",
    )
    .bind(root_key)
    .fetch_optional(executor)
    .await?;
    account
        .map(|(bytes, person)| Ok((account_id(&bytes)?, person)))
        .transpose()
}

/// The advisory lock class of a root key that becomes an account's.
const ROOT_KEY_LOCK_CLASS: i32 = 0x6964_726b;

/// Takes the lock on `root_key` becoming the root key of an account, for the
/// rest of the transaction. Without it a change could wait for a creation at
/// the index `accounts_root_key` while it holds the clock row, which the
/// creation needs.
pub(crate) async fn lock_root_key(conn: &mut PgConnection, root_key: &[u8]) -> Result<(), Failure> {
    sqlx::query("SELECT pg_advisory_xact_lock($1, hashtext(encode(sha256($2), 'hex')))")
        .bind(ROOT_KEY_LOCK_CLASS)
        .bind(root_key)
        .execute(conn)
        .await?;
    Ok(())
}

/// Whether a recorded change of any account replaced `root_key`.
async fn was_replaced(conn: &mut PgConnection, root_key: &[u8]) -> Result<bool, Failure> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM identity.root_key_changes
                        WHERE replaced_root_key = sha256($1))",
    )
    .bind(root_key)
    .fetch_one(conn)
    .await?)
}

/// What happened to a device key that could not be inserted.
enum Conflict {
    /// The key is certified for this account already, and not revoked.
    SameAccount,
    /// The key is certified for another account.
    OtherAccount,
    /// The key has a recorded revocation or sign-out, or a due revocation.
    Revoked,
    /// A revocation of the key waits.
    Paused,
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
    env: &Env,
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
        // A key of a deleted account has no row any more, so the insert
        // succeeds. Its key id is retired, and the deletion that retired it
        // committed before this statement started, or the insert waited
        // for it as for any conflicting row. So this second statement sees
        // the retirement.
        if is_retired(conn, &device.key_id).await? {
            // The caller commits a refusal too.
            unstage_device(conn, &device.key_id).await?;
            return Ok(Err(Conflict::Revoked));
        }
        return Ok(Ok(()));
    }
    // Lock first, read the standing after, in two statements. A statement
    // that waits for a row lock keeps the snapshot it took before the wait.
    // After the wait, Postgres reads the newest version of the locked row
    // only, not of joined rows or other tables. So a join with the
    // revocations here could miss a revocation that the lock holder
    // committed while this statement waited.
    let owner: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT account FROM identity.device_keys WHERE key_id = $1 FOR NO KEY UPDATE",
    )
    .bind(&device.key_id.as_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    let Some(owner) = owner else {
        // The row went while this statement waited for it: its account was
        // deleted, or the request that staged it was refused.
        return Ok(Err(if is_retired(conn, &device.key_id).await? {
            Conflict::Revoked
        } else {
            Conflict::OtherAccount
        }));
    };
    let clock = hub_clock(conn, env).await?;
    Ok(Err(match key_state(conn, &device.key_id, clock).await? {
        KeyState::Revoked => Conflict::Revoked,
        _ if owner != account.as_bytes() => Conflict::OtherAccount,
        KeyState::Paused => Conflict::Paused,
        KeyState::Acts => Conflict::SameAccount,
    }))
}

/// What the hub does with a request that a device key it knows signs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KeyState {
    Acts,
    /// A revocation waits and is not due.
    Paused,
    /// A revocation or sign-out is recorded, or one that waited is due.
    Revoked,
}

/// The state of `key` at `clock`. A caller that holds the key's lock calls
/// this in a statement of its own after the statement that took the lock, so
/// it sees every revocation committed before it got the lock.
///
/// `identity.accept_request` in the database does the same: change both.
async fn key_state(
    conn: &mut PgConnection,
    key: &KeyId,
    clock: UnixTime,
) -> Result<KeyState, Failure> {
    let (revoked, due): (bool, Option<bool>) = sqlx::query_as(
        "SELECT EXISTS (SELECT 1 FROM identity.revocations WHERE key_id = $1),
                (SELECT due_at <= $2 FROM identity.waiting_revocations WHERE key_id = $1)",
    )
    .bind(&key.as_bytes()[..])
    .bind(to_db(clock.as_secs())?)
    .fetch_one(&mut *conn)
    .await?;
    Ok(match due {
        _ if revoked => KeyState::Revoked,
        Some(true) => KeyState::Revoked,
        Some(false) => KeyState::Paused,
        None => KeyState::Acts,
    })
}

/// Whether `key` was a device key of a deleted account. Read in a
/// statement of its own, as [`key_state`] is.
async fn is_retired(conn: &mut PgConnection, key: &KeyId) -> Result<bool, Failure> {
    Ok(
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM identity.retired_keys WHERE key_id = $1)")
            .bind(&key.as_bytes()[..])
            .fetch_one(&mut *conn)
            .await?,
    )
}

fn conflict_refusal(conflict: &Conflict) -> Failure {
    match conflict {
        Conflict::Paused => device_paused(),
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
/// that brought it was refused. The transaction then commits, so a clock
/// reading it acted on is stored.
async fn unstage_device(conn: &mut PgConnection, key: &KeyId) -> Result<(), Failure> {
    sqlx::query("DELETE FROM identity.device_keys WHERE key_id = $1")
        .bind(&key.as_bytes()[..])
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// The refusal for an account the hub deleted.
pub(crate) fn account_deleted() -> Failure {
    Failure::refuse(
        Code::AccountDeleted,
        Place::Content,
        "The hub deleted this account.",
    )
}

fn expired() -> Failure {
    Failure::refuse(
        Code::Expired,
        Place::Signature,
        "The request is older than the allowed clock skew.",
    )
}

fn replayed() -> Failure {
    Failure::refuse(
        Code::Replayed,
        Place::Signature,
        "The hub has already accepted a request with this nonce.",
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
///
/// `identity.accept_request` in the database does the same: change both.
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
        return Ok(Err(replayed()));
    }
    Ok(Ok(()))
}

/// A revocation or sign-out to record: for a device revocation the root key
/// that signed it and the device key that signed the request, the envelope as
/// received, and its signed at.
#[derive(Clone, Copy)]
pub(crate) struct NewRevocationRecord<'a> {
    pub(crate) asked: Option<(&'a [u8], KeyId)>,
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

/// Creates `account` with `root_key`, its first device key and the terms
/// the person accepted, closes the reservation and accepts `request`, the
/// enrolment request of section 10.8 signed by that device key, all in one
/// transaction. Refuses with `account_exists` if the root key has another
/// account or a change replaced it. A refusal leaves no account, device key or replay record of
/// the request. A refusal after the hub clock reading commits that reading,
/// as section 11 asks. If `accepted` is the refusal of the terms, or if the
/// invitation of the reservation, of which this spends one use, has none
/// left, that closes the reservation too: an earlier copy of the request has
/// finished by then, and a later one creates nothing.
///
/// Locks the reservation, then inserts the account and the device key,
/// then reads the hub clock and checks the reservation's expiry and the
/// request's freshness against it.
pub(crate) async fn create_account(
    pool: &PgPool,
    account: &AccountId,
    root_key: &[u8],
    device: &NewDevice<'_>,
    mut accepted: Result<Option<Accepted<'_>>, Failure>,
    request: &VerifiedRequest,
    env: &Env,
) -> Result<Creation, Failure> {
    hook!(env, RequestVerified);
    let mut tx = begin(pool).await?;
    let reservation: Option<(i64, Option<Vec<u8>>)> = sqlx::query_as(
        "SELECT expires_at, invitation FROM identity.reservations
         WHERE account = $1 AND root_key = $2
         FOR UPDATE",
    )
    .bind(&account.as_bytes()[..])
    .bind(root_key)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((expires_at, invitation)) = reservation else {
        return Ok(Creation::NoReservation);
    };
    let expires_at = UnixTime::from_secs(from_db(expires_at)?);

    insert_account(&mut tx, account, root_key, &device.key_id).await?;
    if let Err(conflict) = insert_device(&mut tx, account, device, env).await? {
        // The reservation stays open for another device key. The clock
        // reading that the refusal acted on is stored.
        unstage_account(&mut tx, account).await?;
        tx.commit().await?;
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
    // Last, so that no other refusal costs a use.
    if refusal.is_none()
        && accepted.is_ok()
        && let Some(hash) = invitation
        && !invitations::spend(&mut tx, &hash, clock).await?
    {
        accepted = Err(invitations::over());
    }
    if refusal.is_some() || accepted.is_err() {
        unstage_device(&mut tx, &device.key_id).await?;
        unstage_account(&mut tx, account).await?;
    }
    if let Some(answer) = refusal {
        tx.commit().await?;
        return answer;
    }
    sqlx::query("DELETE FROM identity.reservations WHERE account = $1")
        .bind(&account.as_bytes()[..])
        .execute(&mut *tx)
        .await?;
    let accepted = match accepted {
        Ok(accepted) => accepted,
        Err(refusal) => {
            tx.commit().await?;
            return Err(refusal);
        }
    };

    sqlx::query("UPDATE identity.accounts SET recorded_at = $2 WHERE account = $1")
        .bind(&account.as_bytes()[..])
        .bind(to_db(clock.as_secs())?)
        .execute(&mut *tx)
        .await?;
    stamp_device(&mut tx, &device.key_id, clock).await?;
    // The key is new, so its first nonce cannot be a replay.
    record_nonce(&mut tx, request, clock).await??;
    if let Some(accepted) = accepted {
        record_acceptance(&mut tx, account, &accepted, clock).await?;
    }
    tx.commit().await?;
    Ok(Creation::Created)
}

/// Inserts the row of `account` with a placeholder time, for the caller that
/// inserts its first key next. Refuses with `account_exists` if the root key
/// has another account or a change replaced it.
async fn insert_account(
    conn: &mut PgConnection,
    account: &AccountId,
    root_key: &[u8],
    creation_key: &KeyId,
) -> Result<(), Failure> {
    lock_root_key(conn, root_key).await?;
    // Waits for a deletion or a root key change of another account with this
    // root key to end. Neither ever needs what is held here.
    let inserted = sqlx::query(
        "INSERT INTO identity.accounts (account, root_key, recorded_at, creation_key_id)
         VALUES ($1, $2, 0, $3)
         ON CONFLICT DO NOTHING",
    )
    .bind(&account.as_bytes()[..])
    .bind(root_key)
    .bind(&creation_key.as_bytes()[..])
    .execute(&mut *conn)
    .await?
    .rows_affected();
    if inserted == 0 || was_replaced(conn, root_key).await? {
        return Err(Failure::refuse(
            Code::AccountExists,
            Place::Content,
            "This root key already has an account, or had one.",
        ));
    }
    Ok(())
}

/// Removes the account row that this transaction inserted.
async fn unstage_account(conn: &mut PgConnection, account: &AccountId) -> Result<(), Failure> {
    sqlx::query("DELETE FROM identity.accounts WHERE account = $1")
        .bind(&account.as_bytes()[..])
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Records what the person behind `account` accepted, and keeps its text.
async fn record_acceptance(
    conn: &mut PgConnection,
    account: &AccountId,
    accepted: &Accepted<'_>,
    clock: UnixTime,
) -> Result<(), Failure> {
    let text = accepted.text.as_bytes();
    sqlx::query(
        "INSERT INTO identity.terms_texts (version, body) VALUES (sha256($1), $1)
         ON CONFLICT DO NOTHING",
    )
    .bind(text)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "INSERT INTO identity.terms_acceptances
             (account, version, minimum_age, accepted_at, request_body, request_signature)
         VALUES ($1, sha256($2), $3, $4, $5, $6)",
    )
    .bind(&account.as_bytes()[..])
    .bind(text)
    .bind(i16::from(accepted.minimum_age))
    .bind(to_db(clock.as_secs())?)
    .bind(accepted.request_body)
    .bind(accepted.request_signature)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

/// The version of the terms `account` accepted, `None` if it accepted none.
pub(crate) async fn accepted_terms(
    pool: &PgPool,
    account: &AccountId,
) -> Result<Option<Vec<u8>>, Failure> {
    Ok(
        sqlx::query_scalar("SELECT version FROM identity.terms_acceptances WHERE account = $1")
            .bind(&account.as_bytes()[..])
            .fetch_optional(pool)
            .await?,
    )
}

/// Version, text, age and time of an acceptance, then the body and the
/// signature header of its request.
pub(crate) type ExportedAcceptance = (Vec<u8>, String, i16, i64, Vec<u8>, Vec<u8>);

/// The terms `account` accepted, `None` if the hub published none then.
pub(crate) async fn exported_acceptance(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<ExportedAcceptance>, Failure> {
    Ok(sqlx::query_as(
        "SELECT a.version, convert_from(t.body, 'UTF8'), a.minimum_age, a.accepted_at,
                a.request_body, a.request_signature
         FROM identity.terms_acceptances a JOIN identity.terms_texts t ON t.version = a.version
         WHERE a.account = $1",
    )
    .bind(&account.as_bytes()[..])
    .fetch_optional(conn)
    .await?)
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
/// enrolment request of section 10.8 signed by that key. `root_key` is the
/// one that signed the certificate. Returns the recorded device and whether
/// this call recorded it, in which case it published
/// [`ws_core::AccountKeysChanged`] too.
///
/// A key that already acts for this account keeps the certificate recorded
/// first. Then `request` is a retry, and it is accepted like any signed
/// request of the key: under the key's lock, against the hub clock and the
/// key's replay records.
pub(crate) async fn add_device(
    pool: &PgPool,
    account: &AccountId,
    root_key: &[u8],
    device: &NewDevice<'_>,
    request: &VerifiedRequest,
    env: &Env,
) -> Result<(Device, bool), Failure> {
    hook!(env, RequestVerified);
    let mut tx = begin(pool).await?;
    // The account first, as every writer does: a deletion either committed
    // before, or waits until this transaction ends.
    lock_current_root_key(&mut tx, account, root_key).await?;
    let created = match insert_device(&mut tx, account, device, env).await? {
        Ok(()) => true,
        Err(Conflict::SameAccount) => false,
        Err(conflict) => {
            // Stores the clock reading that the refusal acted on.
            tx.commit().await?;
            return Err(conflict_refusal(&conflict));
        }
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
        let changed = ws_core::AccountKeysChanged::new(account, &device.key_id);
        ws_core::publish(&mut tx, &changed)
            .await
            .map_err(unpublished)?;
        emails::notify(&mut tx, account, Notice::NewDevice, clock).await?;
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
/// encoded verifying key bytes. `None` for a voice key: those who hold one
/// send nothing for the organisation with it but its enrolment (section 20.1
/// of the identity protocol).
pub(crate) async fn device_key(
    executor: impl sqlx::PgExecutor<'_>,
    account: &AccountId,
    key_id: &KeyId,
) -> Result<Option<(Vec<u8>, bool)>, Failure> {
    Ok(sqlx::query_as(
        "SELECT d.device_key, r.key_id IS NOT NULL
         FROM identity.device_keys d
         JOIN identity.accounts a ON a.account = d.account AND a.voice_key IS NULL
         LEFT JOIN identity.revocations r ON r.key_id = d.key_id
         WHERE d.key_id = $1 AND d.account = $2",
    )
    .bind(&key_id.as_bytes()[..])
    .bind(&account.as_bytes()[..])
    .fetch_optional(executor)
    .await?)
}

/// What the hub records about one device key, for another module: the
/// account, the encoded verifying key and R, if the key is revoked.
pub(crate) type KeyStanding = (AccountId, Vec<u8>, Option<UnixTime>);

/// The standing of `key_id`, locked against the recording of a revocation
/// until the caller's transaction ends. `FOR SHARE` conflicts with the
/// `FOR NO KEY UPDATE` that [`record_revocation`] takes, and not with
/// another `FOR SHARE`. The statement that waits for the lock reads only
/// the key's row, and the revocation is read in a second statement, after
/// the lock is held, as the module docs explain. `None` also for a key that
/// a root key change left out: after a wait Postgres checks the mark again
/// on the newest version of the row.
///
/// A waiting revocation counts from the second it is due, by a reading of
/// the hub clock under the lock, and its R is then the due time. If it falls
/// due between that reading and a later one of the caller, the caller gets
/// no R. What the caller then records is still dated no later than the R
/// that is written down after its transaction.
pub(crate) async fn lock_key_standing(
    conn: &mut PgConnection,
    key_id: &KeyId,
    env: &Env,
) -> Result<Option<KeyStanding>, Failure> {
    let row: Option<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT account, device_key FROM identity.device_keys
         WHERE key_id = $1 AND left_out IS NOT TRUE FOR SHARE",
    )
    .bind(&key_id.as_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    let Some((account, device_key)) = row else {
        return Ok(None);
    };
    let clock = peek_hub_clock(conn, env).await?;
    let revoked_at: Option<i64> = sqlx::query_scalar(
        "SELECT recorded_at FROM identity.revocations WHERE key_id = $1
         UNION ALL
         SELECT due_at FROM identity.waiting_revocations WHERE key_id = $1 AND due_at <= $2",
    )
    .bind(&key_id.as_bytes()[..])
    .bind(to_db(clock.as_secs())?)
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

/// The standing of each key of `key_ids` that the hub has a record of and
/// that no root key change left out, without locking.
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
         WHERE d.key_id = ANY($1) AND d.left_out IS NOT TRUE",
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

/// The records of each key of `key_ids`, with the certificate, and the
/// revocation, sign-out or root key change that revoked it, as received.
/// One statement reads them, so they are of one moment. A key that a root
/// key change left out is missing, as one without a record is.
pub(crate) async fn recorded_devices(
    conn: &mut PgConnection,
    key_ids: &[KeyId],
) -> Result<Vec<(KeyId, RecordedDevice)>, Failure> {
    let ids: Vec<Vec<u8>> = key_ids.iter().map(|id| id.as_bytes().to_vec()).collect();
    // Key id, account, certificate, when the hub recorded it, and the
    // envelope that revoked the key with R, if any.
    type Row = (Vec<u8>, Vec<u8>, Vec<u8>, i64, Option<Vec<u8>>, Option<i64>);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT d.key_id, d.account, d.certificate, d.recorded_at,
                COALESCE(r.envelope, c.envelope), r.recorded_at
         FROM identity.device_keys d
              LEFT JOIN identity.revocations r ON r.key_id = d.key_id
              LEFT JOIN identity.root_key_changes c
              ON c.account = d.account AND c.number = r.change_number
         WHERE d.key_id = ANY($1) AND d.left_out IS NOT TRUE",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    rows.into_iter()
        .map(|(id, account, certificate, certified_at, envelope, at)| {
            let revocation = match (envelope, at) {
                (Some(envelope), Some(at)) => Some(RecordedRevocation {
                    envelope,
                    revoked_at: UnixTime::from_secs(from_db(at)?),
                }),
                (None, None) => None,
                _ => return Err(Failure::Internal("a revocation without its envelope")),
            };
            Ok((
                key_id(&id)?,
                RecordedDevice {
                    account: account_id(&account)?,
                    certificate,
                    certified_at: UnixTime::from_secs(from_db(certified_at)?),
                    revocation,
                },
            ))
        })
        .collect()
}

/// [`recorded_devices`] of the keys it could lock against the recording of
/// a revocation, as [`lock_key_standing`] locks one: `FOR SHARE` on their
/// rows in the first statement, in ascending order of key id, and the
/// records in a second statement, after every lock is held. A key enrolled
/// between the two is not locked, so it is missing.
pub(crate) async fn lock_recorded_devices(
    conn: &mut PgConnection,
    key_ids: &[KeyId],
) -> Result<Vec<(KeyId, RecordedDevice)>, Failure> {
    let ids: Vec<Vec<u8>> = key_ids.iter().map(|id| id.as_bytes().to_vec()).collect();
    let locked: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT key_id FROM identity.device_keys WHERE key_id = ANY($1)
         ORDER BY key_id FOR SHARE",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    let locked: Vec<KeyId> = locked
        .iter()
        .map(|id| key_id(id))
        .collect::<Result<_, _>>()?;
    recorded_devices(conn, &locked).await
}

/// The key ids of every device key of `account`, revoked ones included,
/// in ascending order, or `None` if the account does not exist. A
/// deletion can commit between the two statements, unless the caller's
/// transaction reads one snapshot.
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

/// An account, its root key, when the hub recorded it, and its changes.
type RootKeyRow = (Vec<u8>, Vec<u8>, i64, Vec<Vec<u8>>);

/// The root key of each of `accounts` that exists, when the hub recorded it
/// and the changes that led to it. One statement reads them, so they are of
/// one moment.
pub(crate) async fn recorded_root_keys(
    conn: &mut PgConnection,
    accounts: &[AccountId],
) -> Result<Vec<(AccountId, RecordedRootKey)>, Failure> {
    let ids: Vec<&[u8]> = accounts.iter().map(|id| &id.as_bytes()[..]).collect();
    let rows: Vec<RootKeyRow> = sqlx::query_as(
        "SELECT account, root_key, recorded_at,
                ARRAY(SELECT envelope FROM identity.root_key_changes c
                      WHERE c.account = a.account ORDER BY number)
         FROM identity.accounts a WHERE account = ANY($1)",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    rows.into_iter()
        .map(|(account, root_key, at, changes)| {
            let recorded = RecordedRootKey {
                root_key,
                recorded_at: UnixTime::from_secs(from_db(at)?),
                changes,
            };
            Ok((account_id(&account)?, recorded))
        })
        .collect()
}

/// [`recorded_root_keys`], with the account rows locked shared, as
/// [`lock_standing`] does, so a root key change and the deletion of such an
/// account wait until the caller's transaction ends. A caller that waited
/// for one of them reads what it left, in a statement after the locks. An
/// account without a row to lock has no root key here, also if it is
/// created before that statement.
pub(crate) async fn lock_recorded_root_keys(
    conn: &mut PgConnection,
    accounts: &[AccountId],
) -> Result<Vec<(AccountId, RecordedRootKey)>, Failure> {
    let ids: Vec<&[u8]> = accounts.iter().map(|id| &id.as_bytes()[..]).collect();
    let locked: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT account FROM identity.accounts WHERE account = ANY($1)
         ORDER BY account FOR SHARE",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    let locked: Vec<AccountId> = locked
        .iter()
        .map(|id| account_id(id))
        .collect::<Result<_, _>>()?;
    if locked.is_empty() {
        return Ok(Vec::new());
    }
    recorded_root_keys(conn, &locked).await
}

/// Locks the account row shared and refuses unless `root_key`, which signed
/// what the caller is about to record, is still the account's: a root key
/// change can commit between the caller's verification and this lock, and
/// none commits after it until the caller's transaction ends (section 9.6).
async fn lock_current_root_key(
    conn: &mut PgConnection,
    account: &AccountId,
    root_key: &[u8],
) -> Result<(), Failure> {
    let current: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT root_key FROM identity.accounts WHERE account = $1 FOR SHARE")
            .bind(&account.as_bytes()[..])
            .fetch_optional(&mut *conn)
            .await?;
    match current {
        Some(current) if current == root_key => Ok(()),
        Some(_) => Err(root_key_replaced()),
        None => Err(missing_account(conn, account).await?),
    }
}

/// The refusal for an account the hub has no row for: `account_deleted`
/// if the hub deleted it, `unknown_account` otherwise.
pub(crate) async fn missing_account(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Failure, Failure> {
    Ok(match deleted_at(conn, account).await? {
        Some(_) => account_deleted(),
        None => unknown_account(),
    })
}

/// The refusal for an account id that no account has.
pub(crate) fn unknown_account() -> Failure {
    Failure::refuse(
        Code::UnknownAccount,
        Place::Content,
        "No account has this id.",
    )
}

fn root_key_replaced() -> Failure {
    Failure::refuse(
        Code::WrongSigner,
        Place::Content,
        "The root key that signed this is no longer the root key of the account.",
    )
}

fn account_id(bytes: &[u8]) -> Result<AccountId, Failure> {
    <[u8; 16]>::try_from(bytes)
        .map(AccountId::from_bytes)
        .map_err(|_| Failure::Internal("account id of the wrong length in the database"))
}

fn unpublished(err: ws_core::Error) -> Failure {
    match err {
        ws_core::Error::Database(e) => Failure::Database(e),
        _ => Failure::Internal("the outbox refused an event"),
    }
}

/// Records the revocation or sign-out of `key_id`, which must be a device
/// key of `account`, or keeps a device revocation as waiting (section 9.7).
/// Returns the device as it is then and whether this call recorded a
/// revocation. If the key is revoked already, the first record stands and
/// R does not change. If a revocation waits already and the hub does not
/// record this one, nothing changes.
///
/// Takes the lock of the account first if the root key signed, and checks
/// that key again. Then takes the locks of the revoked key and of the key that
/// asks, in key id order, reads the hub clock for R, and checks the asking key
/// again. A request of either key is therefore accepted before this step, or
/// after it. A new record whose signed at is more than the clock skew after
/// the reading is refused with `not_yet_valid`. A refusal after the reading
/// commits it.
///
/// Publishes [`ws_core::DeviceRevoked`] with a revocation it records, and
/// [`ws_core::AccountKeysChanged`] with one that waits from now on.
pub(crate) async fn record_revocation(
    pool: &PgPool,
    account: &AccountId,
    key_id: &KeyId,
    revocation: &NewRevocationRecord<'_>,
    env: &Env,
) -> Result<(Device, bool), Failure> {
    let NewRevocationRecord {
        asked,
        envelope,
        signed_at,
    } = *revocation;
    hook!(env, RevocationVerified);
    let mut tx = begin(pool).await?;
    let mut keys = vec![key_id.as_bytes().to_vec()];
    let mut kind = RevocationKind::SignOut;
    if let Some((root_key, signer)) = asked {
        lock_current_root_key(&mut tx, account, root_key).await?;
        keys.push(signer.as_bytes().to_vec());
        kind = RevocationKind::DeviceRevocation;
    }
    let rows: Vec<AgeRow> = sqlx::query_as(
        "SELECT d.key_id, d.recorded_at, d.key_id = a.creation_key_id
         FROM identity.device_keys d JOIN identity.accounts a ON a.account = d.account
         WHERE d.key_id = ANY($1) AND d.account = $2
         ORDER BY d.key_id FOR NO KEY UPDATE OF d",
    )
    .bind(&keys)
    .bind(&account.as_bytes()[..])
    .fetch_all(&mut *tx)
    .await?;
    let row = |key: &KeyId| rows.iter().find(|row| row.0 == key.as_bytes());
    let Some(target) = row(key_id) else {
        // Section 9.1: record nothing, not even a time.
        return Err(Failure::refuse(
            Code::WrongAccount,
            Place::Content,
            "The revoked key id is not a device key of this account.",
        ));
    };
    let clock = hub_clock(&mut tx, env).await?;
    write_due(&mut tx, account, &keys, clock).await?;
    let revoked = key_state(&mut tx, key_id, clock).await? == KeyState::Revoked;
    let due = match asked {
        None => Ok(None),
        Some((_, signer)) => match key_state(&mut tx, &signer, clock).await? {
            KeyState::Revoked => Err(signer_ended()),
            KeyState::Paused => Err(device_paused()),
            KeyState::Acts => due_at(row(&signer).ok_or_else(signer_ended)?, target, clock),
        },
    };
    // A key revoked before keeps its first record, so nothing new is
    // recorded and nothing more is checked.
    let dated = if revoked {
        Ok(())
    } else {
        check_dated(signed_at, clock, kind.what())
    };
    let due = match due.and_then(|due| dated.map(|()| due)) {
        Ok(due) => due,
        Err(refusal) => {
            tx.commit().await?;
            return Err(refusal);
        }
    };
    if let (false, Some(due)) = (revoked, due) {
        let waits = sqlx::query(
            "INSERT INTO identity.waiting_revocations (key_id, envelope, due_at)
             VALUES ($1, $2, $3) ON CONFLICT (key_id) DO NOTHING",
        )
        .bind(&key_id.as_bytes()[..])
        .bind(envelope)
        .bind(to_db(due)?)
        .execute(&mut *tx)
        .await?;
        if let (1, Some((_, signer))) = (waits.rows_affected(), asked) {
            let changed = ws_core::AccountKeysChanged::new(account, &signer);
            ws_core::publish(&mut tx, &changed)
                .await
                .map_err(unpublished)?;
        }
    } else if !revoked {
        sqlx::query(
            "INSERT INTO identity.revocations (key_id, kind, envelope, recorded_at)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(&key_id.as_bytes()[..])
        .bind(kind.as_str())
        .bind(envelope)
        .bind(to_db(clock.as_secs())?)
        .execute(&mut *tx)
        .await?;
        end_keys(&mut tx, account, &[key_id.as_bytes().to_vec()], kind, clock).await?;
    }
    let device = load_device(&mut tx, key_id).await?;
    hook!(env, RevocationRecorded);
    tx.commit().await?;
    let created = !revoked && device.revocation.is_some();
    Ok((device, created))
}

/// A device key: its id, when the hub recorded it, and whether it created the
/// account.
type AgeRow = (Vec<u8>, i64, bool);

/// When a revocation of `target` that the device key `signer` asks for is due
/// (section 9.7). `None` if the hub records it at once.
fn due_at(signer: &AgeRow, target: &AgeRow, clock: UnixTime) -> Result<Option<u64>, Failure> {
    let new = |key: &AgeRow| Ok::<_, Failure>(new_until(from_db(key.1)?, key.2, clock));
    let due = new(signer)?;
    let before = (target.1, &target.0) < (signer.1, &signer.0);
    if due.is_some() && before && new(target)?.is_some() {
        return Err(Failure::refuse(
            Code::DeviceTooNew,
            Place::Content,
            "The device that asks is new, and the other one is new too and signed in before it.",
        ));
    }
    Ok(due)
}

/// Writes down the revocations of `keys`, device keys of `account` whose locks
/// the caller holds, that are due at `clock`, with that reading as R. Locks the
/// shares of all `keys` first, because the caller may end others of them next.
async fn write_due(
    tx: &mut Transaction<'_, Postgres>,
    account: &AccountId,
    keys: &[Vec<u8>],
    clock: UnixTime,
) -> Result<(), Failure> {
    write_waiting(tx, account, keys, to_db(clock.as_secs())?, clock).await
}

/// Writes down the revocations of `keys` that wait, also those that are not due
/// yet, as [`write_due`] does.
async fn write_undue(
    tx: &mut Transaction<'_, Postgres>,
    account: &AccountId,
    keys: &[Vec<u8>],
    clock: UnixTime,
) -> Result<(), Failure> {
    write_waiting(tx, account, keys, i64::MAX, clock).await
}

/// Writes down the revocations of `keys` that are due at `last` or before.
async fn write_waiting(
    tx: &mut Transaction<'_, Postgres>,
    account: &AccountId,
    keys: &[Vec<u8>],
    last: i64,
    clock: UnixTime,
) -> Result<(), Failure> {
    sharing::lock_shares(tx, keys).await?;
    let due: Vec<Vec<u8>> = sqlx::query_scalar(
        "INSERT INTO identity.revocations (key_id, kind, envelope, recorded_at)
         SELECT key_id, $3, envelope, $2 FROM identity.waiting_revocations
         WHERE key_id = ANY($1) AND due_at <= $4
         RETURNING key_id",
    )
    .bind(keys)
    .bind(to_db(clock.as_secs())?)
    .bind(RevocationKind::DeviceRevocation.as_str())
    .bind(last)
    .fetch_all(&mut **tx)
    .await?;
    end_keys(tx, account, &due, RevocationKind::DeviceRevocation, clock).await
}

/// What follows when the hub records the revocation of `keys` of `account`:
/// they never act again, so their replay records have no use, no revocation of
/// them waits any more, nobody encrypts for them, what was sealed to them goes,
/// and the other modules hear of it. A sign-out loses no key of an organisation,
/// because the device deletes those itself, unless a revocation of it waits:
/// then whoever signs it out can be the thief. `clock` is the reading of the
/// revocation. The caller holds the keys' locks, as section 11 requires for the
/// replay records.
async fn end_keys(
    tx: &mut Transaction<'_, Postgres>,
    account: &AccountId,
    keys: &[Vec<u8>],
    kind: RevocationKind,
    clock: UnixTime,
) -> Result<(), Failure> {
    if keys.is_empty() {
        return Ok(());
    }
    let signed_out = kind == RevocationKind::SignOut;
    let waits: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM identity.waiting_revocations WHERE key_id = ANY($1))",
    )
    .bind(keys)
    .fetch_one(&mut **tx)
    .await?;
    let lost = (!signed_out || waits).then_some(clock);
    sharing::delete_shares(tx, None, Some(keys), BOTH, lost).await?;
    for statement in [
        "DELETE FROM identity.replay_records WHERE key_id = ANY($1)",
        "DELETE FROM identity.waiting_revocations WHERE key_id = ANY($1)",
        "DELETE FROM identity.receiving_keys WHERE key_id = ANY($1)",
        "DELETE FROM identity.opener_requests WHERE device = ANY($1)",
    ] {
        sqlx::query(statement).bind(keys).execute(&mut **tx).await?;
    }
    let ended = keys.iter().map(|id| {
        Ok(ws_core::DeviceRevoked {
            signed_out,
            ..ws_core::DeviceRevoked::new(account, &key_id(id)?)
        })
    });
    let ended = ended.collect::<Result<Vec<_>, Failure>>()?;
    ws_core::publish_all(tx, &ended)
        .await
        .map_err(unpublished)?;
    Ok(())
}

/// Writes down every waiting revocation that is due by the hub clock. Each
/// already counts, see the module docs: this gives it an R, which the other
/// modules and the key directory go by.
pub(crate) async fn write_due_revocations(pool: &PgPool, env: &Env) -> Result<(), Failure> {
    let clock = peek_hub_clock(&mut *pool.acquire().await?, env).await?;
    let due: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT key_id FROM identity.waiting_revocations WHERE due_at <= $1")
            .bind(to_db(clock.as_secs())?)
            .fetch_all(pool)
            .await?;
    for key in due {
        let mut tx = begin(pool).await?;
        let owner: Option<Vec<u8>> = sqlx::query_scalar(
            "SELECT account FROM identity.device_keys WHERE key_id = $1 FOR NO KEY UPDATE",
        )
        .bind(&key)
        .fetch_optional(&mut *tx)
        .await?;
        // The account may have been deleted since.
        if let Some(owner) = owner {
            let clock = hub_clock(&mut tx, env).await?;
            write_due(&mut tx, &account_id(&owner)?, &[key], clock).await?;
        }
        tx.commit().await?;
    }
    Ok(())
}

fn signer_ended() -> Failure {
    Failure::refuse(
        Code::WrongSigner,
        Place::Signature,
        "The signing key no longer acts for the account.",
    )
}

fn device_paused() -> Failure {
    Failure::refuse(
        Code::DevicePaused,
        Place::Signature,
        "A revocation of the signing key waits. Only a root key change lifts the pause.",
    )
}

/// When the hub recorded the root key change of `account` whose envelope has
/// the hash `hash`, if it did.
pub(crate) async fn recorded_change<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    account: &AccountId,
    hash: &ContentHash,
) -> Result<Option<u64>, Failure> {
    let at: Option<i64> = sqlx::query_scalar(
        "SELECT recorded_at FROM identity.root_key_changes WHERE account = $1 AND hash = $2",
    )
    .bind(&account.as_bytes()[..])
    .bind(&hash.as_bytes()[..])
    .fetch_optional(executor)
    .await?;
    at.map(from_db).transpose()
}

fn signer_too_new() -> Failure {
    Failure::refuse(
        Code::DeviceTooNew,
        Place::Content,
        "The device key that signed the request is new. A new device can neither replace the root \
         key nor delete the account, nor decide about the voice keys, the owners or the end of \
         an organisation, nor hand a project over, nor decide where money goes, nor delete the \
         backup of another device.",
    )
}

/// Whether `signer` is a device key that is new at `clock` (section 9.7).
/// `false` if the hub holds no such key.
async fn is_new(conn: &mut PgConnection, signer: &KeyId, clock: UnixTime) -> Result<bool, Failure> {
    let row: Option<(i64, bool)> = sqlx::query_as(
        "SELECT d.recorded_at, d.key_id = a.creation_key_id
         FROM identity.device_keys d JOIN identity.accounts a ON a.account = d.account
         WHERE d.key_id = $1",
    )
    .bind(&signer.as_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    Ok(match row {
        Some((at, created)) => new_until(from_db(at)?, created, clock).is_some(),
        None => false,
    })
}

/// Refuses with `device_too_new` what the new device key `signer` may not
/// ask for. Takes no lock for a root key change or a deletion: whoever holds
/// the recovery phrase can send many, and [`record_root_key_change`] and
/// [`delete_account`] lock every key of the account before they check the same.
pub(crate) async fn refuse_new_signer(
    conn: &mut PgConnection,
    signer: &KeyId,
    env: &Env,
) -> Result<(), Failure> {
    let clock = peek_hub_clock(conn, env).await?;
    if is_new(conn, signer, clock).await? {
        return Err(signer_too_new());
    }
    Ok(())
}

/// What comes with a root key change, signed by the new root key or sealed for
/// it, as received.
pub(crate) struct TakenAlong {
    pub(crate) openers: Option<openers::NewList>,
    /// The opener of that list that opened its copy, as the device says.
    pub(crate) opened: Option<KeyId>,
    pub(crate) backup_key: Option<SignedBackupKey>,
    pub(crate) earlier_backups: Option<EarlierBackups>,
    pub(crate) email: Option<emails::NewConsent>,
}

/// The checked parts of [`TakenAlong`].
type Checked<'a> = (
    Option<openers::NextOpeners<'a>>,
    Option<VerifiedBackupKey>,
    Option<emails::NextConsent>,
);

impl TakenAlong {
    async fn check(
        &self,
        conn: &mut PgConnection,
        account: &AccountId,
        change: &RootKeyStep,
        (audience, email_key): (&Audience, Option<&EmailKey>),
        signer: &KeyId,
        (number, clock): (i32, UnixTime),
    ) -> Result<Checked<'_>, Failure> {
        let root_keys = (change.old_root_key(), change.new_root_key());
        let openers = (self.openers.as_ref(), self.opened.as_ref());
        let openers =
            openers::check_change(conn, account, root_keys, audience, openers, clock).await?;
        let backup_key = (self.backup_key.as_ref())
            .map(|statement| statement.verify(change.new_root_key(), account, None, clock));
        let backup_key = backup_key
            .transpose()
            .map_err(|err| Failure::protocol(err, Place::Content, "backup key"))?;
        let earlier = self.earlier_backups.as_ref();
        let new = (change.new_root_key(), number);
        earlier_backups::check_change(conn, account, new, earlier).await?;
        let (old, new) = root_keys;
        let (of, email) = ((account, old, audience), self.email.as_ref());
        let email = emails::check_change(conn, of, signer, new, email, email_key, clock).await?;
        Ok((openers, backup_key, email))
    }
}

/// Records `change`, which arrived in a request signed by the device key
/// `signer` of `account` (section 9.6). Returns C and whether this call
/// recorded the change: a copy of it may have come first.
///
/// Locks the account and every device key of it, also those the change does
/// not end: a lookup that holds the key of one that was revoked before must
/// not go on to answer for it once the change left it out. So the enrolments,
/// revocations, deletions, requests and changes of the account each come
/// before all of this or after it. Then reads the hub clock for C. A refusal
/// commits that reading.
///
/// Publishes [`ws_core::DeviceRevoked`] for each key that the change revokes,
/// and [`ws_core::AccountKeysChanged`] once.
pub(crate) async fn record_root_key_change(
    pool: &PgPool,
    account: &AccountId,
    change: &RootKeyStep,
    (audience, along): (&Audience, &TakenAlong),
    signer: &KeyId,
    env: &Env,
) -> Result<(u64, bool), Failure> {
    let bytes = &account.as_bytes()[..];
    let hash = ContentHash::of(change.as_bytes());
    hook!(env, ChangeVerified);
    let mut tx = begin(pool).await?;
    let row: Option<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT root_key, creation_key_id FROM identity.accounts WHERE account = $1
         FOR NO KEY UPDATE",
    )
    .bind(bytes)
    .fetch_optional(&mut *tx)
    .await?;
    let Some((root_key, creation_key)) = row else {
        return Err(missing_account(&mut tx, account).await?);
    };
    let keys = lock_keys(&mut tx, account).await?;
    lock_root_key(&mut tx, change.new_root_key().as_bytes()).await?;
    let clock = hub_clock(&mut tx, env).await?;
    write_due(&mut tx, account, &keys, clock).await?;
    if let Some(at) = recorded_change(&mut *tx, account, &hash).await? {
        tx.commit().await?;
        return Ok((at, false));
    }
    let checked = if root_key == change.old_root_key().as_bytes() {
        let creation_key = key_id(&creation_key)?;
        check_change(&mut tx, account, change, (signer, &creation_key), clock).await?
    } else {
        Err(root_key_replaced())
    };
    let number = match checked {
        Ok(number) => number,
        Err(refusal) => {
            tx.commit().await?;
            return Err(refusal);
        }
    };
    let hub = (audience, env.email_key());
    let (openers, backup_key, email) = match along
        .check(&mut tx, account, change, hub, signer, (number, clock))
        .await
    {
        Ok(checked) => checked,
        Err(refusal) => {
            tx.commit().await?;
            return Err(refusal);
        }
    };

    write_change(&mut tx, account, change, &hash, (number, None), clock, None).await?;
    if let Some(openers) = openers {
        openers.write(&mut tx, signer, clock).await?;
    }
    if let Some(statement) = backup_key {
        write_backup_key(&mut tx, account, &statement).await?;
    }
    if let Some(earlier) = &along.earlier_backups {
        earlier_backups::write(&mut tx, earlier).await?;
    }
    // Each names the root key that this change replaced.
    sqlx::query("DELETE FROM identity.opener_requests WHERE account = $1")
        .bind(bytes)
        .execute(&mut *tx)
        .await?;
    // The change lifts the pause of a key it keeps.
    sqlx::query("DELETE FROM identity.waiting_revocations WHERE key_id = ANY($1)")
        .bind(&keys)
        .execute(&mut *tx)
        .await?;
    let changed = ws_core::AccountKeysChanged::new(account, signer);
    ws_core::publish(&mut tx, &changed)
        .await
        .map_err(unpublished)?;
    emails::write_change(&mut tx, account, email, env.email_key(), clock).await?;
    recoveries::end(&mut tx, account).await?;
    emails::notify(&mut tx, account, Notice::NewRootKey, clock).await?;
    hook!(env, ChangeRecorded);
    tx.commit().await?;
    Ok((clock.as_secs(), true))
}

/// Step 6 of section 9.6: records the checked `change`, whose envelope has the
/// hash `hash`, as the one with this `number` of `account`, in the request of
/// `owner` for an organisation. The caller holds the account, all its device
/// keys and the clock. `joins` is a device key that the caller recorded for the
/// new root key, so the change does not list it and does not end it.
pub(super) async fn write_change(
    tx: &mut Transaction<'_, Postgres>,
    account: &AccountId,
    change: &RootKeyStep,
    hash: &ContentHash,
    (number, owner): (i32, Option<&AccountId>),
    clock: UnixTime,
    joins: Option<&KeyId>,
) -> Result<(), Failure> {
    let bytes = &account.as_bytes()[..];
    let at = to_db(clock.as_secs())?;
    let listed = |state: DeviceState| -> Vec<Vec<u8>> {
        let devices = change.fields().devices.iter();
        let listed = devices.filter(|device| device.1 == state);
        listed.map(|(key, _)| key.as_bytes().to_vec()).collect()
    };
    let mut kept = listed(DeviceState::GoesOn);
    kept.extend(joins.map(|key| key.as_bytes().to_vec()));
    sqlx::query(
        "INSERT INTO identity.root_key_changes
             (account, number, envelope, hash, recorded_at, replaced_root_key, changed_by)
         VALUES ($1, $2, $3, $4, $5, sha256($6), $7)",
    )
    .bind(bytes)
    .bind(number)
    .bind(change.as_bytes())
    .bind(&hash.as_bytes()[..])
    .bind(at)
    .bind(change.old_root_key().as_bytes())
    .bind(owner.map(|id| id.as_bytes().to_vec()))
    .execute(&mut **tx)
    .await?;
    sqlx::query("UPDATE identity.accounts SET root_key = $2, recorded_at = $3 WHERE account = $1")
        .bind(bytes)
        .bind(change.new_root_key().as_bytes())
        .bind(at)
        .execute(&mut **tx)
        .await?;
    // A key that an earlier change ended keeps its mark.
    sqlx::query(
        "UPDATE identity.device_keys SET left_out = (key_id <> ALL($3))
         WHERE account = $1 AND left_out IS NULL AND key_id <> ALL($2)",
    )
    .bind(bytes)
    .bind(&kept)
    .bind(listed(DeviceState::Ended))
    .execute(&mut **tx)
    .await?;
    // A key revoked before keeps its first revocation.
    let revoked: Vec<Vec<u8>> = sqlx::query_scalar(
        "INSERT INTO identity.revocations (key_id, kind, change_number, recorded_at)
         SELECT key_id, $3, $4, $5 FROM identity.device_keys
         WHERE account = $1 AND key_id <> ALL($2)
         ON CONFLICT (key_id) DO NOTHING
         RETURNING key_id",
    )
    .bind(bytes)
    .bind(&kept)
    .bind(RevocationKind::RootKeyChange.as_str())
    .bind(number)
    .bind(at)
    .fetch_all(&mut **tx)
    .await?;
    let kind = RevocationKind::RootKeyChange;
    end_keys(tx, account, &revoked, kind, clock).await
}

/// Steps 2 to 5 of section 9.6, for a change that replaces the account's root
/// key, with the locks of [`record_root_key_change`] held. Returns the number
/// the change gets, or the refusal. `signer` signed the request, and
/// `creation_key` created the account.
async fn check_change(
    conn: &mut PgConnection,
    account: &AccountId,
    change: &RootKeyStep,
    (signer, creation_key): (&KeyId, &KeyId),
    clock: UnixTime,
) -> Result<Result<i32, Failure>, Failure> {
    let refuse = |code, detail: &str| Ok(Err(Failure::refuse(code, Place::Content, detail)));
    let fields = change.fields();
    let number = match check_chain(
        conn,
        account,
        fields,
        change.new_root_key(),
        // A thief cannot use up the places of the way back by mail.
        MAX_PLANNED_ROOT_KEY_CHANGES,
    )
    .await?
    {
        Ok(number) => number,
        Err(refusal) => return Ok(Err(refusal)),
    };

    let rows: Vec<(Vec<u8>, i64, bool)> = sqlx::query_as(
        "SELECT d.key_id, d.recorded_at, r.key_id IS NOT NULL
         FROM identity.device_keys d LEFT JOIN identity.revocations r ON r.key_id = d.key_id
         WHERE d.account = $1",
    )
    .bind(&account.as_bytes()[..])
    .fetch_all(&mut *conn)
    .await?;
    // When the hub recorded each device key, and whether it is revoked.
    let keys: HashMap<KeyId, (u64, bool)> = rows
        .into_iter()
        .map(|(id, at, revoked)| Ok((key_id(&id)?, (from_db(at)?, revoked))))
        .collect::<Result<_, Failure>>()?;
    let recorded_at = match keys.get(signer) {
        Some((recorded_at, false)) => *recorded_at,
        _ => return Ok(Err(signer_ended())),
    };
    if !fields.devices.contains(&(*signer, DeviceState::GoesOn)) {
        return refuse(
            Code::WrongSigner,
            "The change does not keep the device key that signed the request.",
        );
    }
    if new_until(recorded_at, signer == creation_key, clock).is_some() {
        return Ok(Err(signer_too_new()));
    }
    let mut devices = fields.devices.iter();
    if !devices.all(|(key, _)| keys.contains_key(key)) {
        return refuse(
            Code::WrongAccount,
            "The change lists a key id that is not a device key of this account.",
        );
    }
    let revoked = |key: &KeyId| keys.get(key).is_some_and(|(_, revoked)| *revoked);
    let mut devices = fields.devices.iter();
    if devices.any(|(key, state)| *state == DeviceState::GoesOn && revoked(key)) {
        return refuse(
            Code::Revoked,
            "The change keeps a device key that was revoked. A revoked key never acts again.",
        );
    }
    Ok(check_change_time(fields, clock).map(|()| number))
}

/// Step 2 of section 9.6 for an account that takes this change while it has
/// fewer than `most`: that it follows the last one, that no account has or had
/// the new root key, and that there is a place. Returns its number.
pub(super) async fn check_chain(
    conn: &mut PgConnection,
    account: &AccountId,
    fields: &RootKeyChangeFields,
    new_root_key: &VerifyingKey,
    most: usize,
) -> Result<Result<i32, Failure>, Failure> {
    let refuse = |code, detail: &str| Ok(Err(Failure::refuse(code, Place::Content, detail)));
    let before: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT hash FROM identity.root_key_changes WHERE account = $1 ORDER BY number",
    )
    .bind(&account.as_bytes()[..])
    .fetch_all(&mut *conn)
    .await?;
    let previous = fields.previous_change.as_ref().map(|h| &h.as_bytes()[..]);
    if previous != before.last().map(Vec::as_slice) {
        return refuse(
            Code::BrokenChain,
            "The change does not name the account's last root key change.",
        );
    }
    let new_root_key = new_root_key.as_bytes();
    if account_of_root_key(&mut *conn, new_root_key)
        .await?
        .is_some()
    {
        return refuse(
            Code::RootKeyInUse,
            "The new root key has an account already, or had one.",
        );
    }
    if before.len() >= most {
        return refuse(
            Code::RootKeyChangesOver,
            "The account has as many root key changes as it can have.",
        );
    }
    let number = i32::try_from(before.len() + 1);
    Ok(Ok(number.map_err(|_| {
        Failure::Internal("a change number beyond the database")
    })?))
}

/// Step 5 of section 9.6.
pub(super) fn check_change_time(
    fields: &RootKeyChangeFields,
    clock: UnixTime,
) -> Result<(), Failure> {
    check_dated(fields.signed_at, clock, "root key change")?;
    let latest = fields
        .signed_at
        .saturating_add(MAX_ROOT_KEY_CHANGE_AGE_SECS + MAX_CLOCK_SKEW_SECS);
    if clock > latest {
        return Err(Failure::refuse(
            Code::Expired,
            Place::Content,
            "The root key change was signed more than a day ago.",
        ));
    }
    Ok(())
}

/// The atomic acceptance step of section 11 for a request that passed
/// steps 1 to 7 of section 10.6.
///
/// In one transaction: lock the key, read the hub clock, refuse with
/// `expired` if the clock is after the request's expiry, refuse with
/// `wrong_signer` if the key no longer acts for the account, and with
/// `device_paused` if it is paused and not `open_to_paused`, delete the
/// key's expired replay records, and insert the replay record or refuse
/// with `replayed`. The transaction commits also when it refuses, so the
/// clock reading it acted on is stored. Returns whether the account is
/// suspended or closed.
///
/// The database function `identity.accept_request` does all of it. Where
/// nobody holds the key, that is one call, which is a transaction by itself.
/// Otherwise the lock is waited for first, so that the system time is read
/// after the wait.
///
/// `conn` is outside a transaction.
pub(crate) async fn accept_request(
    conn: &mut PgConnection,
    request: &VerifiedRequest,
    open_to_paused: bool,
    env: &Env,
) -> Result<Option<Suspended>, Failure> {
    hook!(env, RequestVerified);
    // A test that stops the step before its commit needs a transaction to
    // stop in.
    #[cfg(test)]
    let at_once = !env.stops_at(crate::hooks::Point::RequestAccepted);
    #[cfg(not(test))]
    let at_once = true;
    if at_once {
        let step = call_accept_request(conn, request, open_to_paused, false, env).await?;
        if step.0 != "locked" {
            return accepted(step);
        }
    }
    let mut tx = conn.begin_with(BEGIN).await?;
    sqlx::query("SELECT 1 FROM identity.device_keys WHERE key_id = $1 FOR NO KEY UPDATE")
        .bind(&request.key_id().as_bytes()[..])
        .execute(&mut *tx)
        .await?;
    let step = call_accept_request(&mut tx, request, open_to_paused, true, env).await?;
    let outcome = accepted(step);
    if outcome.is_ok() {
        hook!(env, RequestAccepted);
    }
    tx.commit().await?;
    outcome
}

/// What `identity.accept_request` answers: the outcome and, if it accepted,
/// whether the account is closed and until when it is suspended.
type Step = (String, Option<bool>, Option<i64>);

/// Calls `identity.accept_request` with the system time of now. `waited` if the
/// caller's transaction waited for the key's lock.
async fn call_accept_request(
    conn: &mut PgConnection,
    request: &VerifiedRequest,
    open_to_paused: bool,
    waited: bool,
    env: &Env,
) -> Result<Step, Failure> {
    Ok(sqlx::query_as(
        "SELECT outcome, closed, suspended_until
         FROM identity.accept_request($1, $2, $3, $4, $5, $6, $7)",
    )
    .bind(&request.key_id().as_bytes()[..])
    .bind(&request.account().as_bytes()[..])
    .bind(&request.nonce().as_bytes()[..])
    .bind(to_db(request.replay_record_expires_at().as_secs())?)
    .bind(to_db(env.now().as_secs())?)
    .bind(open_to_paused)
    .bind(waited)
    .fetch_one(&mut *conn)
    .await?)
}

/// The suspension of an accepted request's account, or the refusal.
fn accepted((outcome, closed, ends_at): Step) -> Result<Option<Suspended>, Failure> {
    match (outcome.as_str(), closed) {
        ("accepted", Some(closed)) => suspension(closed, ends_at),
        ("expired", _) => Err(expired()),
        ("revoked", _) => Err(signer_ended()),
        ("paused", _) => Err(device_paused()),
        ("replayed", _) => Err(replayed()),
        _ => Err(Failure::Internal("an unknown outcome of accept_request")),
    }
}

/// Whether `account` is closed, or until when it is suspended, or `None` if
/// neither is in force at `clock`: of several, the last end counts. Read it
/// after the lock on a key of the account, which [`suspend`] waits for.
///
/// `identity.accept_request` in the database does the same: change both.
pub(crate) async fn suspended(
    conn: &mut PgConnection,
    account: &AccountId,
    clock: UnixTime,
) -> Result<Option<Suspended>, Failure> {
    let (closed, ends_at): (bool, Option<i64>) = sqlx::query_as(
        "SELECT coalesce(bool_or(ends_at IS NULL), false), max(ends_at)
         FROM identity.suspensions WHERE account = $1 AND (ends_at IS NULL OR ends_at > $2)",
    )
    .bind(&account.as_bytes()[..])
    .bind(to_db(clock.as_secs())?)
    .fetch_one(&mut *conn)
    .await?;
    suspension(closed, ends_at)
}

fn suspension(closed: bool, ends_at: Option<i64>) -> Result<Option<Suspended>, Failure> {
    if closed {
        return Ok(Some(Suspended::Closed));
    }
    let ends_at = ends_at.map(from_db).transpose()?;
    Ok(ends_at.map(|at| Suspended::Until(UnixTime::from_secs(at))))
}

/// Locks `account` and its keys for the caller that suspends it or ends that.
/// Returns false if no person has such an account.
///
/// The lock on the account row waits for a deletion, but not for an export,
/// which holds the row for as long as a download takes. The locks on the
/// keys wait for every transaction that publishes under
/// [`lock_key_standing`], and one that locks a key later sees the
/// suspension. A key enrolled meanwhile is not locked: what it signs may be
/// published until the decision commits.
pub(crate) async fn lock_to_suspend(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<bool, Failure> {
    let found = sqlx::query(
        "SELECT 1 FROM identity.accounts WHERE account = $1 AND voice_key IS NULL FOR KEY SHARE",
    )
    .bind(&account.as_bytes()[..])
    .execute(&mut *conn)
    .await?;
    lock_keys(conn, account).await?;
    Ok(found.rows_affected() == 1)
}

/// Suspends `account` for the case `case_id` until `ends_at`, or closes it
/// with `None`, under [`lock_to_suspend`]. Closing it takes the clock row and
/// deletes the shares of its devices. Returns false where that does.
pub(crate) async fn suspend(
    conn: &mut PgConnection,
    account: &AccountId,
    case_id: [u8; 16],
    ends_at: Option<UnixTime>,
    env: &Env,
) -> Result<bool, Failure> {
    if !lock_to_suspend(conn, account).await? {
        return Ok(false);
    }
    sqlx::query("INSERT INTO identity.suspensions (account, case_id, ends_at) VALUES ($1, $2, $3)")
        .bind(&account.as_bytes()[..])
        .bind(&case_id[..])
        .bind(ends_at.map(|at| to_db(at.as_secs())).transpose()?)
        .execute(&mut *conn)
        .await?;
    if ends_at.is_none() {
        let clock = lock_hub_clock(conn, env).await?;
        sharing::end_shares(conn, None, account, ActingRole::Member, clock).await?;
    }
    Ok(true)
}

/// Locks every device key of `account`, in key id order, and returns the ids.
pub(crate) async fn lock_keys(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Vec<Vec<u8>>, Failure> {
    Ok(sqlx::query_scalar(
        "SELECT key_id FROM identity.device_keys WHERE account = $1
         ORDER BY key_id FOR NO KEY UPDATE",
    )
    .bind(&account.as_bytes()[..])
    .fetch_all(&mut *conn)
    .await?)
}

/// Ends the suspension or closing for the case `case_id`, if there is one.
pub(crate) async fn lift(conn: &mut PgConnection, case_id: [u8; 16]) -> Result<(), Failure> {
    sqlx::query("DELETE FROM identity.suspensions WHERE case_id = $1")
        .bind(&case_id[..])
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// The case and the end of each suspension of `account`, ended ones too, and
/// without an end of each closing.
pub(crate) async fn suspensions(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Vec<(Vec<u8>, Option<i64>)>, Failure> {
    Ok(sqlx::query_as(
        "SELECT case_id, ends_at FROM identity.suspensions WHERE account = $1
         ORDER BY ends_at, case_id",
    )
    .bind(&account.as_bytes()[..])
    .fetch_all(&mut *conn)
    .await?)
}

type DeviceRow = (
    Vec<u8>,
    Vec<u8>,
    i64,
    Option<String>,
    Option<Vec<u8>>,
    Option<i32>,
    Option<i64>,
    Option<Vec<u8>>,
    Option<i64>,
    Option<Vec<u8>>,
);

/// A query for devices with their revocations and receiving keys, followed by
/// `$where`.
macro_rules! select_devices {
    ($where:literal) => {
        concat!(
            "SELECT d.key_id, d.certificate, d.recorded_at,
                    r.kind, r.envelope, r.change_number, r.recorded_at, w.envelope, w.due_at,
                    k.envelope
             FROM identity.device_keys d
             LEFT JOIN identity.revocations r ON r.key_id = d.key_id
             LEFT JOIN identity.waiting_revocations w ON w.key_id = d.key_id
             LEFT JOIN identity.receiving_keys k ON k.key_id = d.key_id ",
            $where
        )
    };
}

fn device_from_row(row: DeviceRow) -> Result<Device, Failure> {
    let (
        id,
        certificate,
        recorded_at,
        kind,
        envelope,
        change_number,
        revoked_at,
        waits,
        due_at,
        receiving_key,
    ) = row;
    let revocation = match (kind, revoked_at) {
        (Some(kind), Some(recorded_at)) => Some(Revocation {
            kind: RevocationKind::parse(&kind)?,
            envelope,
            change_number,
            recorded_at: from_db(recorded_at)?,
        }),
        _ => None,
    };
    Ok(Device {
        key_id: key_id(&id)?,
        certificate,
        recorded_at: from_db(recorded_at)?,
        revocation,
        waiting: waits
            .zip(due_at)
            .map(|(envelope, at)| Ok::<_, Failure>((envelope, from_db(at)?)))
            .transpose()?,
        receiving_key,
    })
}

async fn load_device(conn: &mut PgConnection, key_id: &KeyId) -> Result<Device, Failure> {
    let row: DeviceRow = sqlx::query_as(select_devices!("WHERE d.key_id = $1"))
        .bind(&key_id.as_bytes()[..])
        .fetch_one(&mut *conn)
        .await?;
    device_from_row(row)
}

/// One page of the device keys of `account` that no root key change ended, in
/// the order the hub recorded them, then of key id, and whether more follow.
/// It begins after the key `after`, which may have ended since the page
/// before. `None` if that is no device key of the account.
pub(crate) async fn listed_keys(
    pool: &PgPool,
    account: &AccountId,
    after: Option<&KeyId>,
    env: &Env,
) -> Result<Option<(Vec<ListedKey>, bool)>, Failure> {
    let mut conn = pool.acquire().await?;
    let place: Option<(i64, Vec<u8>)> = match after {
        None => Some((-1, Vec::new())),
        Some(key) => {
            sqlx::query_as(
                "SELECT recorded_at, key_id FROM identity.device_keys
                 WHERE key_id = $1 AND account = $2",
            )
            .bind(&key.as_bytes()[..])
            .bind(&account.as_bytes()[..])
            .fetch_optional(&mut *conn)
            .await?
        }
    };
    let Some((recorded_at, id)) = place else {
        return Ok(None);
    };
    let clock = peek_hub_clock(&mut conn, env).await?;
    // Key id, when it was recorded, whether it created the account, R, when a
    // revocation that waits is due.
    type Row = (Vec<u8>, i64, bool, Option<i64>, Option<i64>);
    let mut rows: Vec<Row> = sqlx::query_as(
        "SELECT d.key_id, d.recorded_at, d.key_id = a.creation_key_id, r.recorded_at, w.due_at
         FROM identity.device_keys d
         JOIN identity.accounts a ON a.account = d.account
         LEFT JOIN identity.revocations r ON r.key_id = d.key_id
         LEFT JOIN identity.waiting_revocations w ON w.key_id = d.key_id
         WHERE d.account = $1 AND d.left_out IS NULL AND (d.recorded_at, d.key_id) > ($2, $3)
         ORDER BY d.recorded_at, d.key_id LIMIT $4",
    )
    .bind(&account.as_bytes()[..])
    .bind(recorded_at)
    .bind(&id)
    .bind(i64::try_from(LIST_PAGE + 1).unwrap_or(i64::MAX))
    .fetch_all(&mut *conn)
    .await?;
    let more = rows.len() > LIST_PAGE;
    rows.truncate(LIST_PAGE);
    let keys = rows
        .into_iter()
        .map(|(id, recorded_at, created, revoked_at, due_at)| {
            let recorded_at = from_db(recorded_at)?;
            Ok(ListedKey {
                key_id: key_id(&id)?,
                recorded_at,
                new_until: new_until(recorded_at, created, clock),
                revoked_at: revoked_at.map(from_db).transpose()?,
                due_at: due_at.map(from_db).transpose()?,
            })
        });
    Ok(Some((keys.collect::<Result<_, Failure>>()?, more)))
}

// Account deletion, section 9.5 of the identity protocol.

/// The SQLSTATE of `lock_not_available`, which a lock timeout raises.
const LOCK_NOT_AVAILABLE: &str = "55P03";

/// The SQLSTATE of `serialization_failure`.
const SERIALIZATION_FAILURE: &str = "40001";

fn sqlstate_is(error: &sqlx::Error, code: &str) -> bool {
    error
        .as_database_error()
        .and_then(|e| e.code())
        .is_some_and(|c| c == code)
}

fn busy() -> Failure {
    Failure::refuse(
        Code::AccountBusy,
        Place::Content,
        "The deletion could not acquire a required lock within the lock timeout. Retry with \
         a newly signed deletion if this one has expired.",
    )
}

/// A database error, or `account_busy` if it is a serialization failure
/// or a server-side timeout: the lock timeout, or a statement, idle or
/// transaction timeout the session inherited.
fn busy_or_database(error: sqlx::Error) -> Failure {
    if is_export_timeout(&error) || sqlstate_is(&error, SERIALIZATION_FAILURE) {
        busy()
    } else {
        Failure::Database(error)
    }
}

/// When the hub deleted `account`, by the hub clock, or `None` if it did
/// not.
pub(crate) async fn deleted_at(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<u64>, Failure> {
    let at: Option<i64> =
        sqlx::query_scalar("SELECT deleted_at FROM identity.deleted_accounts WHERE account = $1")
            .bind(&account.as_bytes()[..])
            .fetch_optional(&mut *conn)
            .await?;
    at.map(from_db).transpose()
}

/// Deletes `account` if `deletion` verifies with its root key, for
/// `audience`, is not expired by the hub clock, and arrived in a request
/// signed by `signer`, a device key of the account that acts and is not new.
/// Returns the reading the deletion is recorded with.
///
/// First, without any lock: read the account's root key and a hub clock
/// reading with plain reads, and verify the deletion with them. A deletion
/// that does not verify never waits for a lock and never holds one, so it
/// cannot queue behind an export or ahead of a valid deletion. A deletion
/// whose signature verifies but whose time is past the window stores the
/// hub clock reading it was refused with, so the refusal holds after the
/// system clock is set back.
///
/// Then, in one transaction at `READ COMMITTED`: lock the account row and
/// check that it still holds the root key the deletion verified with, then
/// lock every device key row of the account in key id order, then read the
/// hub clock and check `signer` and the expiry with it. Then record the deletion, retire the key ids, delete the
/// account's replay records, revocations, waiting ones, root key changes, device keys and
/// account row, and call [`ws_core::erase_account`], which publishes the
/// deletion event.
///
/// The account lock conflicts with [`lock_standing`], which every other
/// module takes before it writes about an account, with [`add_device`],
/// with [`record_revocation`] of a device revocation and with
/// [`lock_for_export`]. The key locks conflict with the acceptance
/// step of a request, with the recording of a revocation or sign-out and
/// with [`lock_key_standing`]. Each of those either committed before this
/// transaction got its lock, or waits for it and then finds the account
/// and its keys gone. A lock of the transaction, the clock row's included,
/// that another transaction holds for longer than the lock timeout gives
/// `account_busy`, and nothing is recorded.
pub(crate) async fn delete_account(
    pool: &PgPool,
    account: &AccountId,
    deletion: &ws_protocol::identity::SignedAccountDeletion,
    audience: &ws_protocol::identity::Audience,
    signer: &KeyId,
    env: &Env,
) -> Result<u64, Failure> {
    delete_locked(pool, account, deletion, audience, signer, env)
        .await
        .map_err(or_busy)
}

/// `failure`, with a database error read by [`busy_or_database`].
fn or_busy(failure: Failure) -> Failure {
    match failure {
        Failure::Database(error) => busy_or_database(error),
        other => other,
    }
}

async fn delete_locked(
    pool: &PgPool,
    account: &AccountId,
    deletion: &ws_protocol::identity::SignedAccountDeletion,
    audience: &ws_protocol::identity::Audience,
    signer: &KeyId,
    env: &Env,
) -> Result<u64, Failure> {
    let bytes = &account.as_bytes()[..];
    // Plain reads, no lock: each sees what committed before it started.
    // All on one connection, which goes back to the pool before the
    // signature is verified. The deletion never holds two connections.
    let mut conn = pool.acquire().await?;
    let Some(stored_root) = root_key(&mut *conn, account).await? else {
        return Err(missing_account(&mut conn, account).await?);
    };
    let peeked = peek_hub_clock(&mut conn, env).await?;
    drop(conn);
    let root = ws_crypto::VerifyingKey::from_bytes(&stored_root)
        .map_err(|_| Failure::Internal("a stored root key does not parse"))?;
    let verified = match deletion.verify(&root, account, audience, peeked) {
        Ok(verified) => verified,
        Err(ws_protocol::Error::Expired) => {
            // The signature verified. Store the reading the refusal acted
            // on, as for requests, so a clock set back cannot let the same
            // deletion pass later.
            let mut tx = begin(pool).await?;
            set_deletion_lock_timeout(&mut tx, env).await?;
            hub_clock_at_least(&mut tx, env, peeked).await?;
            tx.commit().await?;
            return Err(deletion_expired());
        }
        Err(err) => return Err(Failure::protocol(err, Place::Content, "account deletion")),
    };

    hook!(env, DeletionVerified);
    let mut tx = begin(pool).await?;
    set_deletion_lock_timeout(&mut tx, env).await?;
    let locked_root: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT root_key FROM identity.accounts WHERE account = $1 FOR UPDATE")
            .bind(bytes)
            .fetch_optional(&mut *tx)
            .await?;
    match locked_root {
        Some(locked) if locked == stored_root => {}
        Some(_) => return Err(root_key_replaced()),
        None => {
            // A statement of its own, after the wait: a deletion that held
            // the row has committed by now.
            return Err(missing_account(&mut tx, account).await?);
        }
    }
    let (keys, clock) = lock_to_erase(&mut tx, account, env, peeked).await?;
    let refusal = match key_state(&mut tx, signer, clock).await? {
        KeyState::Revoked => Some(signer_ended()),
        KeyState::Paused => Some(device_paused()),
        KeyState::Acts if is_new(&mut tx, signer, clock).await? => Some(signer_too_new()),
        KeyState::Acts => {
            let expired = verified.contents().check_not_expired(clock).is_err();
            expired.then(deletion_expired)
        }
    };
    if let Some(refusal) = refusal {
        // The reading this refusal acted on is stored, as for requests.
        tx.commit().await?;
        return Err(refusal);
    }
    erase(&mut tx, account, &keys, clock).await?;
    hook!(env, DeletionRecorded);
    tx.commit().await?;
    Ok(clock.as_secs())
}

/// Locks the device key rows of `account`, whose row `tx` holds locked, and
/// then reads the hub clock: the key ids and the time for [`erase`].
async fn lock_to_erase(
    tx: &mut Transaction<'static, Postgres>,
    account: &AccountId,
    env: &Env,
    peeked: UnixTime,
) -> Result<(Vec<Vec<u8>>, UnixTime), Failure> {
    let keys: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT key_id FROM identity.device_keys WHERE account = $1 ORDER BY key_id FOR UPDATE",
    )
    .bind(&account.as_bytes()[..])
    .fetch_all(&mut **tx)
    .await?;
    hook!(env, DeletionLocked);
    let clock = hub_clock_at_least(tx, env, peeked).await?;
    Ok((keys, clock))
}

/// Deletes `account` and its device keys `keys` at `clock`. `tx` holds the
/// rows of both locked.
async fn erase(
    tx: &mut Transaction<'static, Postgres>,
    account: &AccountId,
    keys: &[Vec<u8>],
    clock: UnixTime,
) -> Result<(), Failure> {
    let bytes = &account.as_bytes()[..];
    let at = to_db(clock.as_secs())?;
    sqlx::query("INSERT INTO identity.deleted_accounts (account, deleted_at) VALUES ($1, $2)")
        .bind(bytes)
        .bind(at)
        .execute(&mut **tx)
        .await?;
    sqlx::query(
        "INSERT INTO identity.retired_keys (key_id) SELECT unnest($1::bytea[])
         ON CONFLICT DO NOTHING",
    )
    .bind(keys)
    .execute(&mut **tx)
    .await?;
    sharing::delete_shares(tx, None, Some(keys), BOTH, Some(clock)).await?;
    sharing::delete_shares(tx, Some(account), None, BOTH, None).await?;
    sharing::forget_loss(tx, account).await?;
    emails::erase(tx, account, clock).await?;
    for statement in [
        "DELETE FROM identity.replay_records WHERE key_id = ANY($1)",
        "DELETE FROM identity.revocations WHERE key_id = ANY($1)",
        "DELETE FROM identity.waiting_revocations WHERE key_id = ANY($1)",
        "DELETE FROM identity.receiving_keys WHERE key_id = ANY($1)",
    ] {
        sqlx::query(statement).bind(keys).execute(&mut **tx).await?;
    }
    // Suspensions, the backup key, changes and device keys before the account: their foreign
    // keys to the account are checked at once, the account's to its creation
    // key at commit.
    for statement in [
        "DELETE FROM identity.voice_approvals WHERE account IN (
             SELECT account FROM identity.voice_approvals WHERE account = $1 OR owner = $1
             ORDER BY account FOR UPDATE)",
        "DELETE FROM identity.suspensions WHERE account = $1",
        "DELETE FROM identity.backup_keys WHERE account = $1",
        "DELETE FROM identity.earlier_backups WHERE account = $1",
        "DELETE FROM identity.openers WHERE account = $1",
        "DELETE FROM identity.opener_lists WHERE account = $1",
        "DELETE FROM identity.opener_requests WHERE account = $1",
        "DELETE FROM identity.root_key_changes WHERE account = $1",
        "DELETE FROM identity.device_keys WHERE account = $1",
        "DELETE FROM identity.terms_acceptances WHERE account = $1",
        "DELETE FROM identity.accounts WHERE account = $1",
        "UPDATE identity.account_ids SET issued_at = NULL WHERE account = $1",
        "UPDATE identity.root_key_changes SET changed_by = NULL WHERE changed_by = $1",
    ] {
        sqlx::query(statement)
            .bind(bytes)
            .execute(&mut **tx)
            .await?;
    }
    ws_core::erase_account(tx, account)
        .await
        .map_err(unpublished)?;
    Ok(())
}

/// When the hub recorded `account`, in seconds since the Unix epoch, or
/// `None` if no person has such an account.
///
/// # Errors
///
/// The database error.
pub async fn recorded_at(pool: &PgPool, account: &AccountId) -> Result<Option<i64>, sqlx::Error> {
    sqlx::query_scalar(
        "SELECT recorded_at FROM identity.accounts WHERE account = $1 AND voice_key IS NULL",
    )
    .bind(&account.as_bytes()[..])
    .fetch_optional(pool)
    .await
}

/// Deletes `account` as [`delete_account`] does, without its keys, for the
/// operator, in the returned transaction: nothing happened until the caller
/// commits it with its record of who deleted. `None` if no person has such an
/// account. Takes the locks of [`delete_account`] in the same order.
///
/// # Errors
///
/// `account_busy` if an export or a write of the account holds it, or the
/// problem of a database that failed.
pub async fn delete_unsigned(
    pool: &PgPool,
    account: &AccountId,
) -> Result<Option<Transaction<'static, Postgres>>, Problem> {
    let env = &Env::new(Arc::new(SystemClock));
    let erased = async {
        let mut tx = begin(pool).await?;
        set_deletion_lock_timeout(&mut tx, env).await?;
        let found: Option<i32> = sqlx::query_scalar(
            "SELECT 1 FROM identity.accounts WHERE account = $1 AND voice_key IS NULL FOR UPDATE",
        )
        .bind(&account.as_bytes()[..])
        .fetch_optional(&mut *tx)
        .await?;
        if found.is_none() {
            return Ok(None);
        }
        let peeked = peek_hub_clock(&mut tx, env).await?;
        let (keys, clock) = lock_to_erase(&mut tx, account, env, peeked).await?;
        erase(&mut tx, account, &keys, clock).await?;
        Ok(Some(tx))
    };
    erased.await.map_err(|failure| or_busy(failure).into())
}

/// Stores `reason`, 1 to 200 characters, for the entry `entry` of the staff
/// log, on the transaction that wrote it.
///
/// # Errors
///
/// The database error.
pub async fn give_reason(
    conn: &mut PgConnection,
    entry: i64,
    reason: &str,
) -> Result<(), sqlx::Error> {
    sqlx::query("INSERT INTO identity.operator_reasons (entry, reason) VALUES ($1, $2)")
        .bind(entry)
        .bind(reason)
        .execute(conn)
        .await
        .map(drop)
}

/// Sets the deletion's lock timeout for the rest of the transaction: its
/// own, or a shorter one the session inherited.
async fn set_deletion_lock_timeout(conn: &mut PgConnection, env: &Env) -> Result<(), Failure> {
    sqlx::query(
        "SELECT set_config('lock_timeout',
                           CASE WHEN setting::bigint = 0 THEN $1
                                ELSE least(setting::bigint, $1)
                           END::text, true)
         FROM pg_settings WHERE name = 'lock_timeout'",
    )
    .bind(env.deletion_lock_timeout_ms())
    .execute(&mut *conn)
    .await?;
    Ok(())
}

fn deletion_expired() -> Failure {
    Failure::refuse(
        Code::Expired,
        Place::Content,
        "The account deletion is older than the allowed clock skew.",
    )
}

/// The standing of each account of `accounts`, in the same order, with
/// each account that exists locked against its deletion until the caller's
/// transaction ends.
///
/// `FOR SHARE` on the account rows, in account id order, conflicts with
/// the `FOR UPDATE` that [`delete_account`] takes first, and not with
/// another `FOR SHARE`. Whether a missing account was deleted is read in a
/// second statement, after any wait, as the module docs explain.
pub(crate) async fn lock_standing(
    conn: &mut PgConnection,
    accounts: &[AccountId],
) -> Result<Vec<ws_core::Standing>, Failure> {
    let mut ids: Vec<Vec<u8>> = accounts.iter().map(|a| a.as_bytes().to_vec()).collect();
    ids.sort_unstable();
    ids.dedup();
    let mut found: Vec<(Vec<u8>, bool)> = sqlx::query_as(
        "SELECT account, voice_key IS NULL FROM identity.accounts WHERE account = ANY($1)
         ORDER BY account FOR SHARE",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    let mut deleted: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT account FROM identity.deleted_accounts WHERE account = ANY($1)")
            .bind(&ids)
            .fetch_all(&mut *conn)
            .await?;
    // Sorted, so each account is looked up in logarithmic time: a caller
    // such as the hub's metering step may lock many thousands at once.
    found.sort_unstable();
    deleted.sort_unstable();
    Ok(accounts
        .iter()
        .map(|a| {
            let bytes = &a.as_bytes()[..];
            let row = found.binary_search_by(|(x, _)| x.as_slice().cmp(bytes));
            match row.ok().and_then(|at| found.get(at)) {
                Some((_, true)) => ws_core::Standing::Active,
                Some((_, false)) => ws_core::Standing::Organisation,
                None if deleted
                    .binary_search_by(|x| x.as_slice().cmp(bytes))
                    .is_ok() =>
                {
                    ws_core::Standing::Deleted
                }
                None => ws_core::Standing::Unknown,
            }
        })
        .collect())
}

/// How many accounts of people the hub created and has not deleted: rows of
/// `accounts`, which the account and its first device key enter together
/// and the deletion removes. A reservation is not an account yet.
pub(crate) async fn count_accounts(
    conn: &mut PgConnection,
    among: Option<&[AccountId]>,
) -> Result<u64, Failure> {
    let among: Option<Vec<&[u8]>> =
        among.map(|accounts| accounts.iter().map(|a| a.as_bytes().as_slice()).collect());
    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM identity.accounts
         WHERE voice_key IS NULL AND ($1::bytea[] IS NULL OR account = ANY($1))",
    )
    .bind(among)
    .fetch_one(&mut *conn)
    .await?;
    u64::try_from(count).map_err(|_| Failure::Internal("a negative count of accounts"))
}

/// The accounts of `accounts` that the hub deleted, without locking.
pub(crate) async fn deleted_among(
    conn: &mut PgConnection,
    accounts: &[AccountId],
) -> Result<Vec<AccountId>, Failure> {
    let ids: Vec<Vec<u8>> = accounts.iter().map(|a| a.as_bytes().to_vec()).collect();
    let rows: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT account FROM identity.deleted_accounts WHERE account = ANY($1)")
            .bind(&ids)
            .fetch_all(&mut *conn)
            .await?;
    rows.iter().map(|b| account_id(b)).collect()
}

/// The accounts of `accounts` that are deleted or closed, without locking.
pub(crate) async fn hidden_among(
    conn: &mut PgConnection,
    accounts: &[AccountId],
) -> Result<Vec<AccountId>, Failure> {
    let ids: Vec<Vec<u8>> = accounts.iter().map(|a| a.as_bytes().to_vec()).collect();
    let rows: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT account FROM identity.deleted_accounts WHERE account = ANY($1)
         UNION SELECT account FROM identity.suspensions
         WHERE account = ANY($1) AND ends_at IS NULL",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    rows.iter().map(|b| account_id(b)).collect()
}

/// As [`hidden_among`], with those that are suspended at `clock`.
pub(crate) async fn barred_among(
    conn: &mut PgConnection,
    accounts: &[AccountId],
    clock: UnixTime,
) -> Result<Vec<AccountId>, Failure> {
    let ids: Vec<Vec<u8>> = accounts.iter().map(|a| a.as_bytes().to_vec()).collect();
    let rows: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT account FROM identity.deleted_accounts WHERE account = ANY($1)
         UNION SELECT account FROM identity.suspensions
         WHERE account = ANY($1) AND (ends_at IS NULL OR ends_at > $2)",
    )
    .bind(&ids)
    .bind(to_db(clock.as_secs())?)
    .fetch_all(&mut *conn)
    .await?;
    rows.iter().map(|b| account_id(b)).collect()
}

/// Whether `account` is an organisation's.
pub(crate) async fn is_organisation(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<bool, Failure> {
    let found: Option<bool> = sqlx::query_scalar(
        "SELECT voice_key IS NOT NULL FROM identity.accounts WHERE account = $1",
    )
    .bind(&account.as_bytes()[..])
    .fetch_optional(conn)
    .await?;
    Ok(found.unwrap_or(false))
}

// Who may read what an account publishes, and the reading passes.

/// Whether only signed-in people may read what `account` publishes, or
/// `None` if the hub has no such account.
pub(crate) async fn signed_in_only(
    pool: &PgPool,
    account: &AccountId,
) -> Result<Option<bool>, Failure> {
    Ok(
        sqlx::query_scalar("SELECT signed_in_only FROM identity.accounts WHERE account = $1")
            .bind(&account.as_bytes()[..])
            .fetch_optional(pool)
            .await?,
    )
}

/// Records whether only signed-in people may read what `account`
/// publishes. False if the hub has no such account.
pub(crate) async fn set_signed_in_only(
    pool: &PgPool,
    account: &AccountId,
    only: bool,
) -> Result<bool, Failure> {
    let updated =
        sqlx::query("UPDATE identity.accounts SET signed_in_only = $2 WHERE account = $1")
            .bind(&account.as_bytes()[..])
            .bind(only)
            .execute(pool)
            .await?;
    Ok(updated.rows_affected() == 1)
}

/// The last backup key statement the hub took for `account`, as received,
/// also after the root key that signed it was replaced.
pub(crate) async fn backup_key(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<Vec<u8>>, Failure> {
    Ok(
        sqlx::query_scalar("SELECT envelope FROM identity.backup_keys WHERE account = $1")
            .bind(&account.as_bytes()[..])
            .fetch_optional(conn)
            .await?,
    )
}

/// Records `statement`, which `root_key` signed, as the backup key of
/// `account`, unless the hub has another one of that root key with the same
/// number or a higher one. One of a replaced root key gives way to any.
pub(crate) async fn record_backup_key(
    pool: &PgPool,
    account: &AccountId,
    root_key: &[u8],
    statement: &VerifiedBackupKey,
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    lock_current_root_key(&mut tx, account, root_key).await?;
    write_backup_key(&mut tx, account, statement).await?;
    tx.commit().await?;
    Ok(())
}

async fn write_backup_key(
    conn: &mut PgConnection,
    account: &AccountId,
    statement: &VerifiedBackupKey,
) -> Result<(), Failure> {
    let recorded = sqlx::query(
        "INSERT INTO identity.backup_keys AS held (account, root_key_id, number, envelope)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (account) DO UPDATE
         SET root_key_id = excluded.root_key_id, number = excluded.number,
             envelope = excluded.envelope
         WHERE held.root_key_id <> excluded.root_key_id
            OR held.number < excluded.number
            OR held.envelope = excluded.envelope",
    )
    .bind(&account.as_bytes()[..])
    .bind(&statement.signer().as_bytes()[..])
    .bind(i64::from(statement.contents().number()))
    .bind(statement.as_bytes())
    .execute(conn)
    .await?;
    if recorded.rows_affected() == 0 {
        return Err(Failure::refuse(
            Code::BrokenChain,
            Place::Content,
            "The hub has another backup key of this root key, with this number or a higher one.",
        ));
    }
    Ok(())
}

/// The accounts of `accounts` whose content only signed-in people may
/// read, without locking.
pub(crate) async fn signed_in_only_among(
    conn: &mut PgConnection,
    accounts: &[AccountId],
) -> Result<Vec<AccountId>, Failure> {
    let ids: Vec<Vec<u8>> = accounts.iter().map(|a| a.as_bytes().to_vec()).collect();
    let rows: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT account FROM identity.accounts WHERE account = ANY($1) AND signed_in_only",
    )
    .bind(&ids)
    .fetch_all(&mut *conn)
    .await?;
    rows.iter().map(|b| account_id(b)).collect()
}

/// In how many seconds a client fetches its next reading pass. A pass
/// opens reads until the hour after its own has ended, so for at least
/// 3600 seconds: a client then has 5 minutes for the next one.
const RENEW_PASS_SECS: u32 = 3300;

/// The hour of the hub clock, stored nowhere: a pass dates nothing.
async fn hour(conn: &mut PgConnection, env: &Env) -> Result<i64, Failure> {
    to_db(peek_hub_clock(conn, env).await?.as_secs() / 3600)
}

/// The reading pass of this hour. The first request of an hour draws it and
/// removes the passes that ended.
pub(crate) async fn reading_pass(
    conn: &mut PgConnection,
    env: &Env,
) -> Result<ws_core::ReadingPass, Failure> {
    let hour = hour(conn, env).await?;
    let drawn: [u8; 32] =
        ws_crypto::random_bytes().map_err(|_| Failure::Internal("the random source failed"))?;
    let new = sqlx::query(
        "INSERT INTO identity.reading_passes (hour, pass)
         SELECT $1, $2 WHERE NOT EXISTS (SELECT 1 FROM identity.reading_passes WHERE hour = $1)
         ON CONFLICT DO NOTHING",
    )
    .bind(hour)
    .bind(&drawn[..])
    .execute(&mut *conn)
    .await?;
    if new.rows_affected() == 1 {
        sqlx::query("DELETE FROM identity.reading_passes WHERE hour < $1 - 1")
            .bind(hour)
            .execute(&mut *conn)
            .await?;
    }
    let pass: Vec<u8> =
        sqlx::query_scalar("SELECT pass FROM identity.reading_passes WHERE hour = $1")
            .bind(hour)
            .fetch_one(&mut *conn)
            .await?;
    Ok(ws_core::ReadingPass {
        pass: crate::text::base64(&pass),
        renew_in: RENEW_PASS_SECS,
    })
}

/// Whether `pass` is the reading pass of this hour or the one before. It
/// compares hashes, so the time it takes says nothing about a pass.
pub(crate) async fn admits(
    conn: &mut PgConnection,
    env: &Env,
    pass: &[u8],
) -> Result<bool, Failure> {
    let Some(pass) = std::str::from_utf8(pass)
        .ok()
        .and_then(crate::text::parse_base64)
    else {
        return Ok(false);
    };
    let hour = hour(conn, env).await?;
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM identity.reading_passes
                        WHERE hour BETWEEN $1 - 1 AND $1 AND sha256(pass) = sha256($2))",
    )
    .bind(hour)
    .bind(&pass)
    .fetch_one(&mut *conn)
    .await?)
}

// The account export.

/// How many rows one export query reads at most.
pub(crate) const EXPORT_PAGE: i64 = 100;

/// How many exports the hub runs at once, across all its processes: one
/// per slot.
pub(crate) const MAX_EXPORTS: i32 = 4;

/// The advisory lock class of the export slots, ASCII "idex". Slot `n` is
/// the transaction-level advisory lock `(EXPORT_SLOT_CLASS, n)` for `n` in
/// `0..MAX_EXPORTS`. Every process of the hub uses the same database, so
/// the slots bound the exports of the whole hub.
pub(crate) const EXPORT_SLOT_CLASS: i32 = 0x6964_6578;

/// The SQLSTATE of `query_canceled`, which a statement timeout raises.
const QUERY_CANCELED: &str = "57014";

/// The SQLSTATE of `idle_in_transaction_session_timeout`.
const IDLE_IN_TRANSACTION_TIMEOUT: &str = "25P03";

/// The SQLSTATE of `transaction_timeout`.
const TRANSACTION_TIMEOUT: &str = "25P04";

/// Whether `error` is one of the export's own server-side limits ending a
/// statement or the session: a lock timeout, a statement timeout, an idle
/// transaction timeout or a transaction timeout.
pub(crate) fn is_export_timeout(error: &sqlx::Error) -> bool {
    [
        LOCK_NOT_AVAILABLE,
        QUERY_CANCELED,
        IDLE_IN_TRANSACTION_TIMEOUT,
        TRANSACTION_TIMEOUT,
    ]
    .iter()
    .any(|code| sqlstate_is(error, code))
}

/// The server-side timers of the export, in the order the export sets
/// them. Each is the shorter of the export's own limit and the value the
/// session inherited from the server, the database or the role, where a
/// zero inherited value means no limit.
const EXPORT_TIMERS: [&str; 4] = [
    "lock_timeout",
    "statement_timeout",
    "idle_in_transaction_session_timeout",
    "transaction_timeout",
];

/// Asks the server to check every `interval`, during a running statement,
/// whether the client socket of `conn` closed, for the rest of the
/// session. Run it outside a transaction: a server that refuses the
/// setting, for example on an operating system that cannot report a
/// closed socket, fails only this statement.
pub(crate) async fn watch_client(
    conn: &mut PgConnection,
    interval: std::time::Duration,
) -> Result<(), sqlx::Error> {
    sqlx::query("SELECT set_config('client_connection_check_interval', $1, false)")
        .bind(interval.as_millis().max(1).to_string())
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Who reads an export, and so what it locks.
#[derive(Clone, Copy)]
pub(crate) enum ExportFor<'a> {
    /// The person, through the route with the signer of its header, or through
    /// the operator without one.
    Person(Option<&'a dyn ExportHeaderSigner>),
    /// An authority. It locks nothing of the account, so that no request of the
    /// person waits for it or is refused because of it.
    Authority,
}

/// The result of [`lock_for_export`].
pub(crate) enum ExportLock {
    /// The export holds a slot and, unless it is for an authority, the
    /// account's standing lock and the account's export lock, and the directory's configuration row until
    /// [`release_export_fence`]. After that the transaction is read-only.
    Held,
    /// No account row is visible: the account does not exist, or no
    /// longer. The caller ends the transaction and asks why.
    Missing,
    /// Another export of the account holds the account's export lock.
    InProgress,
    /// Every slot is taken, the account's row stayed locked for longer
    /// than the lock timeout, or the export's deadline came first.
    Busy,
    /// A row the export locks changed after its snapshot: Postgres refused
    /// the lock with a serialization failure. The caller ends the
    /// transaction and looks again on a new snapshot.
    Conflict,
    /// The configuration check of the export signer refused: this
    /// process's hub key configuration is not the active one. The detail
    /// says why, for the log.
    Unusable(String),
}

/// Begins the export transaction for `account` on `conn`, which holds no
/// transaction: `REPEATABLE READ`, so every section reads one snapshot;
/// then one free export slot; then the account's standing lock, `FOR
/// KEY SHARE` on its `accounts` row, so a deletion waits until the export
/// ends; then the account's export lock, `FOR NO KEY UPDATE NOWAIT` on its
/// `account_ids` row, which only another export of the same account holds
/// at the same time; then, inside the savepoint `export_fence`, the
/// configuration check of the signer, which takes the directory module's
/// configuration row shared, so a process whose hub key configuration is
/// not the active one signs no export header. The route holds that row
/// while it reads the clock and signs the header, and then releases it
/// and makes the transaction read-only with [`release_export_fence`]. An
/// export for the operator signs nothing and has no signer. One for an authority
/// takes none of the locks on the account's rows: the snapshot alone keeps it
/// whole, and a deletion does not wait for it.
///
/// The configuration row comes after the account rows here, while the
/// other transactions take it before them. That makes no cycle: only the
/// activation at start takes the row exclusively, and it takes no account
/// row, device key row or `account_ids` row, and waits for nothing an
/// export holds. A shared request for the row is granted at once while
/// only shared holders have it, also while an activation waits for them.
///
/// The row locks name the account itself, so two accounts never share an
/// export lock. Unless the result is [`ExportLock::Held`], the transaction
/// is still open, possibly failed, and the caller rolls it back before it
/// reads anything else.
///
/// The server enforces `deadline` on the transaction by itself, also when
/// the hub process no longer reads the connection: its `statement_timeout`,
/// `idle_in_transaction_session_timeout` and `transaction_timeout` are the
/// time left until `deadline`, or a shorter limit the session inherited,
/// and `lock_timeout` is the export's lock timeout or a shorter inherited
/// one. The export never lifts a limit the server, the database or the
/// role sets.
///
/// Postgres arms a `transaction_timeout` timer when a transaction starts
/// and keeps it when the setting changes to another positive value inside
/// the transaction. So the export first clears the timer that `BEGIN`
/// armed with the inherited value, in the same statement that sets the new
/// values, and the server arms the export's timer as that statement sets
/// it, before the export takes any lock. That timer is relative, and the
/// server runs the statement after the hub measured the time left, so the
/// server-side deadline is approximate and falls slightly after
/// `deadline`. When `statement_timeout` or
/// `idle_in_transaction_session_timeout` is not shorter than
/// `transaction_timeout`, Postgres arms only the transaction timer, so with
/// equal values the transaction timeout decides, and it ends the session.
/// The slot and the locks end with the session.
pub(crate) async fn lock_for_export(
    conn: &mut PgConnection,
    by: ExportFor<'_>,
    account: &AccountId,
    env: &Env,
    deadline: tokio::time::Instant,
) -> Result<ExportLock, Failure> {
    // The values the session inherited, in milliseconds. Zero means no
    // limit.
    let inherited: Vec<(String, i64)> =
        match sqlx::query_as("SELECT name, setting::bigint FROM pg_settings WHERE name = ANY($1)")
            .bind(&EXPORT_TIMERS[..])
            .fetch_all(&mut *conn)
            .await
        {
            Ok(rows) => rows,
            Err(err) if is_export_timeout(&err) => return Ok(ExportLock::Busy),
            Err(err) => return Err(err.into()),
        };
    let inherited = |name: &str| {
        inherited
            .iter()
            .find(|(n, _)| n == name)
            .map_or(0, |(_, ms)| u128::try_from(*ms).unwrap_or(0))
    };
    // The shorter of `own` and the inherited value, and at least one
    // millisecond: zero would mean no limit.
    let limit = |name: &str, own: std::time::Duration| {
        let own = own.as_millis();
        let ms = match inherited(name) {
            0 => own,
            set => own.min(set),
        };
        ms.clamp(1, i32::MAX as u128).to_string()
    };
    if let Err(err) = sqlx::query("BEGIN ISOLATION LEVEL REPEATABLE READ")
        .execute(&mut *conn)
        .await
    {
        return if is_export_timeout(&err) {
            Ok(ExportLock::Busy)
        } else {
            Err(err.into())
        };
    }
    // The time left, measured as close to the statement that sets it as
    // the hub can.
    let left = deadline.saturating_duration_since(tokio::time::Instant::now());
    if left.is_zero() {
        return Ok(ExportLock::Busy);
    }
    let set = sqlx::query(
        "SELECT set_config('transaction_timeout', '0', true),
                set_config('lock_timeout', $1, true),
                set_config('statement_timeout', $2, true),
                set_config('idle_in_transaction_session_timeout', $3, true),
                set_config('transaction_timeout', $4, true)",
    )
    .bind(limit(EXPORT_TIMERS[0], env.export.lock_timeout))
    .bind(limit(EXPORT_TIMERS[1], left))
    .bind(limit(EXPORT_TIMERS[2], left))
    .bind(limit(EXPORT_TIMERS[3], left))
    .execute(&mut *conn)
    .await;
    match set {
        Ok(_) => {}
        Err(err) if is_export_timeout(&err) => return Ok(ExportLock::Busy),
        Err(err) => return Err(err.into()),
    }
    let mut slot = None;
    for n in 0..MAX_EXPORTS {
        let held = sqlx::query_scalar::<_, bool>("SELECT pg_try_advisory_xact_lock($1, $2)")
            .bind(EXPORT_SLOT_CLASS)
            .bind(n)
            .fetch_one(&mut *conn)
            .await;
        let held = match held {
            Ok(held) => held,
            Err(err) if is_export_timeout(&err) => return Ok(ExportLock::Busy),
            Err(err) => return Err(err.into()),
        };
        if held {
            slot = Some(n);
            break;
        }
    }
    if slot.is_none() {
        return Ok(ExportLock::Busy);
    }
    hook!(env, ExportSnapshot);
    let bytes = &account.as_bytes()[..];
    let found = sqlx::query_scalar::<_, i32>(match by {
        ExportFor::Person(_) => "SELECT 1 FROM identity.accounts WHERE account = $1 FOR KEY SHARE",
        ExportFor::Authority => "SELECT 1 FROM identity.accounts WHERE account = $1",
    })
    .bind(bytes)
    .fetch_optional(&mut *conn)
    .await;
    match found {
        Ok(Some(_)) => {}
        Ok(None) => return Ok(ExportLock::Missing),
        Err(err) if sqlstate_is(&err, SERIALIZATION_FAILURE) => return Ok(ExportLock::Conflict),
        Err(err) if is_export_timeout(&err) => return Ok(ExportLock::Busy),
        Err(err) => return Err(err.into()),
    }
    let own = sqlx::query_scalar::<_, i32>(match by {
        ExportFor::Person(_) => {
            "SELECT 1 FROM identity.account_ids WHERE account = $1 FOR NO KEY UPDATE NOWAIT"
        }
        ExportFor::Authority => "SELECT 1 FROM identity.account_ids WHERE account = $1",
    })
    .bind(bytes)
    .fetch_optional(&mut *conn)
    .await;
    match own {
        Ok(Some(_)) => {}
        Ok(None) => return Err(Failure::Internal("an account without its account id row")),
        Err(err) if sqlstate_is(&err, SERIALIZATION_FAILURE) => return Ok(ExportLock::Conflict),
        Err(err) if sqlstate_is(&err, LOCK_NOT_AVAILABLE) => return Ok(ExportLock::InProgress),
        Err(err) if is_export_timeout(&err) => return Ok(ExportLock::Busy),
        Err(err) => return Err(err.into()),
    }
    match sqlx::query("SAVEPOINT export_fence")
        .execute(&mut *conn)
        .await
    {
        Ok(_) => {}
        Err(err) if is_export_timeout(&err) => return Ok(ExportLock::Busy),
        Err(err) => return Err(err.into()),
    }
    let ExportFor::Person(Some(signer)) = by else {
        return Ok(ExportLock::Held);
    };
    // The fence of every use of the directory key, inside the savepoint,
    // so [`release_export_fence`] lets go of its row lock once the header
    // is signed. Its row lock waits at most the export's lock timeout for
    // a start that activates.
    match signer.check_configuration(conn).await {
        Ok(()) => Ok(ExportLock::Held),
        Err(LookupError::HubKeyUnusable(why)) => Ok(ExportLock::Unusable(why)),
        Err(LookupError::Busy) => Ok(ExportLock::Busy),
        Err(LookupError::Internal(what)) => Err(Failure::Internal(what)),
        Err(LookupError::Database(err)) if sqlstate_is(&err, SERIALIZATION_FAILURE) => {
            Ok(ExportLock::Conflict)
        }
        Err(LookupError::Database(err)) if is_export_timeout(&err) => Ok(ExportLock::Busy),
        Err(LookupError::Database(err)) => Err(err.into()),
    }
}

/// Lets go of the export's fence: rolls back to the savepoint that
/// [`lock_for_export`] set before the configuration check, which releases
/// the configuration row and nothing else, then makes the transaction
/// read-only. The export keeps its slot, its account locks and its
/// snapshot. The route calls it once the export header is signed, so a
/// start that activates waits for an export only that long, not for the
/// whole export. Read-only comes last: Postgres refuses a row lock, the
/// fence's included, in a read-only transaction.
pub(crate) async fn release_export_fence(conn: &mut PgConnection) -> Result<(), Failure> {
    for sql in [
        "ROLLBACK TO SAVEPOINT export_fence",
        "SET TRANSACTION READ ONLY",
    ] {
        sqlx::query(sql).execute(&mut *conn).await?;
    }
    Ok(())
}

/// Ends the transaction that [`lock_for_export`] began, whatever state it
/// is in. Nothing of an export is ever kept.
pub(crate) async fn end_export(conn: &mut PgConnection) -> Result<(), Failure> {
    sqlx::query("ROLLBACK").execute(&mut *conn).await?;
    Ok(())
}

/// What the identity section of an export starts with.
pub(crate) struct ExportedAccount {
    pub(crate) root_key: Vec<u8>,
    pub(crate) recorded_at: u64,
    pub(crate) issued_at: Option<u64>,
    pub(crate) signed_in_only: bool,
}

/// The account row and when its id was handed out.
pub(crate) async fn exported_account(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<ExportedAccount>, Failure> {
    let row: Option<(Vec<u8>, i64, Option<i64>, bool)> = sqlx::query_as(
        "SELECT a.root_key, a.recorded_at, i.issued_at, a.signed_in_only
         FROM identity.accounts a JOIN identity.account_ids i ON i.account = a.account
         WHERE a.account = $1",
    )
    .bind(&account.as_bytes()[..])
    .fetch_optional(&mut *conn)
    .await?;
    row.map(|(root_key, recorded_at, issued_at, signed_in_only)| {
        Ok(ExportedAccount {
            signed_in_only,
            root_key,
            recorded_at: from_db(recorded_at)?,
            issued_at: issued_at.map(from_db).transpose()?,
        })
    })
    .transpose()
}

/// The root key changes of `account` in the order the hub recorded them: the
/// number, the envelope and C of each, and for an organisation the owner in
/// whose request it came. An account has at most 32.
pub(crate) async fn root_key_changes(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Vec<(i32, Vec<u8>, i64, Option<Vec<u8>>)>, Failure> {
    Ok(sqlx::query_as(
        "SELECT number, envelope, recorded_at, changed_by FROM identity.root_key_changes
         WHERE account = $1 ORDER BY number",
    )
    .bind(&account.as_bytes()[..])
    .fetch_all(&mut *conn)
    .await?)
}

/// The organisations whose root key `account` changed, and C of each change.
pub(crate) async fn organisation_changes_by(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Vec<(Vec<u8>, i64)>, Failure> {
    Ok(sqlx::query_as(
        "SELECT account, recorded_at FROM identity.root_key_changes
         WHERE changed_by = $1 ORDER BY recorded_at, account",
    )
    .bind(&account.as_bytes()[..])
    .fetch_all(&mut *conn)
    .await?)
}

/// One page of the account's devices with their revocations, after the key
/// id `after`, in key id order.
pub(crate) async fn device_page(
    conn: &mut PgConnection,
    account: &AccountId,
    after: Option<&KeyId>,
) -> Result<Vec<Device>, Failure> {
    let after = after.map(|k| k.as_bytes().to_vec()).unwrap_or_default();
    let rows: Vec<DeviceRow> = sqlx::query_as(select_devices!(
        "WHERE d.account = $1 AND d.key_id > $2 ORDER BY d.key_id LIMIT $3"
    ))
    .bind(&account.as_bytes()[..])
    .bind(&after)
    .bind(EXPORT_PAGE)
    .fetch_all(&mut *conn)
    .await?;
    rows.into_iter().map(device_from_row).collect()
}

/// A replay record: key id, nonce and expiry.
pub(crate) type ReplayRecord = (KeyId, [u8; 16], u64);

/// One page of the replay records of the account's keys, after the key id
/// and nonce `after`, in that order.
pub(crate) async fn replay_page(
    conn: &mut PgConnection,
    account: &AccountId,
    after: Option<&(KeyId, [u8; 16])>,
) -> Result<Vec<ReplayRecord>, Failure> {
    let (key, nonce) = after
        .map(|(k, n)| (k.as_bytes().to_vec(), n.to_vec()))
        .unwrap_or_default();
    let rows: Vec<(Vec<u8>, Vec<u8>, i64)> = sqlx::query_as(
        "SELECT r.key_id, r.nonce, r.expires_at
         FROM identity.replay_records r JOIN identity.device_keys d ON d.key_id = r.key_id
         WHERE d.account = $1 AND (r.key_id, r.nonce) > ($2, $3)
         ORDER BY r.key_id, r.nonce LIMIT $4",
    )
    .bind(&account.as_bytes()[..])
    .bind(&key)
    .bind(&nonce)
    .bind(EXPORT_PAGE)
    .fetch_all(&mut *conn)
    .await?;
    rows.into_iter()
        .map(|(id, nonce, expires_at)| {
            Ok((
                key_id(&id)?,
                <[u8; 16]>::try_from(nonce.as_slice())
                    .map_err(|_| Failure::Internal("a nonce of the wrong length"))?,
                from_db(expires_at)?,
            ))
        })
        .collect()
}
