//! The way back by mail while it runs: section 4 of
//! `docs/decisions/0016-sign-in.md`.
//!
//! Whatever begins, stops or finishes an attempt holds the row of the account
//! first. So a stop that was answered comes before every later step.

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::Caller;
use ws_protocol::identity::VerifiedRequest;
use ws_protocol::limits::MAX_ROOT_KEY_CHANGES;
use ws_protocol::{AccountId, KeyId, UnixTime};

use super::emails::{self, DAY, Notice, row_id};
use super::openers::{check_acts, lock_for};
use super::{begin, check_fresh, from_db, hub_clock, missing_account, peek_hub_clock, to_db};
use super::{key_id, unpublished};
use crate::email_key::{Address, EmailKey, ID_LEN};
use crate::env::Env;
use crate::error::{Code, Failure, Place};
use crate::hooks::hook;

type Tx = Transaction<'static, Postgres>;

/// How long the account goes on as it is, before the attempt can finish.
pub(crate) const WAIT_SECS: u64 = 14 * DAY;
/// How long it can finish after that.
const FINISH_SECS: u64 = 30 * DAY;
/// On which days the hub reminds of it, after the day it began.
/// On the last one it can finish.
const REMINDERS: [u64; 3] = [7, 13, WAIT_SECS / DAY];
/// How many accounts of one address somebody can choose from, the ones that
/// confirmed it last.
const MOST_ACCOUNTS: i64 = 100;

/// An attempt that runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Attempt {
    pub(crate) started_at: u64,
}

impl Attempt {
    /// From when it can finish.
    pub(crate) fn opens_at(self) -> u64 {
        self.started_at.saturating_add(WAIT_SECS)
    }

    /// When it ends by itself.
    pub(crate) fn ends_at(self) -> u64 {
        self.opens_at().saturating_add(FINISH_SECS)
    }
}

/// An account of an address, for somebody who reads its mail.
pub(crate) struct Reachable {
    pub(crate) account: AccountId,
    pub(crate) way_back: bool,
    pub(crate) running: bool,
}

/// The device that begins an attempt, and the request it signed.
pub(crate) struct Beginner<'a> {
    pub(crate) device_key: &'a [u8],
    pub(crate) request: &'a VerifiedRequest,
}

pub(super) fn refuse<T>(code: Code, detail: &str) -> Result<T, Failure> {
    Err(Failure::refuse(code, Place::Content, detail))
}

pub(crate) fn over() -> Failure {
    Failure::refuse(
        Code::RecoveryOver,
        Place::Content,
        "No way back into this account runs any more.",
    )
}

/// Holds the row of `account` until `tx` ends.
pub(super) async fn lock_account(tx: &mut Tx, account: &AccountId) -> Result<(), Failure> {
    if is_locked(tx, account).await? {
        Ok(())
    } else {
        Err(missing_account(tx, account).await?)
    }
}

/// The lock of [`lock_account`], or `false` if there is no such account.
pub(super) async fn is_locked(tx: &mut Tx, account: &AccountId) -> Result<bool, Failure> {
    let known: Option<i32> =
        sqlx::query_scalar("SELECT 1 FROM identity.accounts WHERE account = $1 FOR NO KEY UPDATE")
            .bind(&account.as_bytes()[..])
            .fetch_optional(&mut **tx)
            .await?;
    Ok(known.is_some())
}

/// The attempt that the hub holds for `account`, also one whose time is over.
pub(crate) async fn held(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<Attempt>, Failure> {
    Ok(row(conn, account).await?.map(|(attempt, _)| attempt))
}

/// The attempt of `account` that runs at `clock`, and the key that began it.
async fn running(
    conn: &mut PgConnection,
    account: &AccountId,
    clock: UnixTime,
) -> Result<Option<(Attempt, KeyId)>, Failure> {
    let held = row(conn, account).await?;
    Ok(held.filter(|(attempt, _)| clock.as_secs() < attempt.ends_at()))
}

async fn row(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<(Attempt, KeyId)>, Failure> {
    let row: Option<(i64, Vec<u8>)> =
        sqlx::query_as("SELECT started_at, key_id FROM identity.recoveries WHERE account = $1")
            .bind(&account.as_bytes()[..])
            .fetch_optional(conn)
            .await?;
    row.map(|(started_at, key)| {
        let started_at = from_db(started_at)?;
        Ok((Attempt { started_at }, key_id(&key)?))
    })
    .transpose()
}

/// The device key that began the attempt of `account`, if `key` is it.
pub(crate) async fn device_key(
    pool: &PgPool,
    account: &AccountId,
    key: &KeyId,
) -> Result<Option<Vec<u8>>, Failure> {
    Ok(sqlx::query_scalar(
        "SELECT device_key FROM identity.recoveries WHERE account = $1 AND key_id = $2",
    )
    .bind(&account.as_bytes()[..])
    .bind(&key.as_bytes()[..])
    .fetch_optional(pool)
    .await?)
}

/// The attempt of `account` that runs now.
pub(crate) async fn read(
    pool: &PgPool,
    account: &AccountId,
    env: &Env,
) -> Result<Option<Attempt>, Failure> {
    let mut conn = pool.acquire().await?;
    let clock = peek_hub_clock(&mut conn, env).await?;
    let running = running(&mut conn, account, clock).await?;
    Ok(running.map(|(attempt, _)| attempt))
}

/// The accounts of `address`, for the code that went there. The code still
/// holds afterwards: the person chooses one of them with it. With `sends_links`
/// the address hears of each attempt that runs once more, for which the code is
/// used: so the limit of the codes is the limit of these mails.
pub(crate) async fn accounts_of(
    pool: &PgPool,
    (address, code): (&Address, &str),
    sends_links: bool,
    key: &EmailKey,
    env: &Env,
) -> Result<Vec<Reachable>, Failure> {
    let search = key.search(address);
    let mut tx = begin(pool).await?;
    let clock = hub_clock(&mut tx, env).await?;
    let checked = emails::check_unsigned(&mut tx, &search, code, key, clock).await;
    if let Err(refusal @ Failure::Refused(_)) = checked {
        // The tries count.
        tx.commit().await?;
        return Err(refusal);
    }
    checked?;
    let rows: Vec<(Vec<u8>, bool, bool)> = sqlx::query_as(
        "SELECT e.account, COALESCE(c.way_back, false), r.started_at > $2 IS TRUE
         FROM identity.emails e
         LEFT JOIN identity.recovery_consents c ON c.account = e.account
         LEFT JOIN identity.recoveries r ON r.account = e.account
         WHERE e.search = $1 ORDER BY e.confirmed_at DESC, e.account LIMIT $3",
    )
    .bind(&search[..])
    .bind(to_db(lapsed_before(clock))?)
    .bind(MOST_ACCOUNTS)
    .fetch_all(&mut *tx)
    .await?;
    let found = rows.into_iter().map(|(account, way_back, running)| {
        Ok(Reachable {
            account: super::account_id(&account)?,
            way_back,
            running,
        })
    });
    let found = found.collect::<Result<Vec<Reachable>, Failure>>()?;
    let runs = |found: &&Reachable| sends_links && found.running;
    if found.iter().any(|found| runs(&found)) {
        emails::end_unsigned(&mut tx, &search).await?;
    }
    tx.commit().await?;
    // Each in a transaction of its own: whoever begins one holds the account
    // before the code.
    for found in found.iter().filter(runs) {
        tell_again(pool, &found.account, env).await?;
    }
    Ok(found)
}

/// Tells the address of `account` of the attempt that runs, if one does.
async fn tell_again(pool: &PgPool, account: &AccountId, env: &Env) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    match lock_account(&mut tx, account).await {
        // The account ended since.
        Err(Failure::Refused(_)) => return Ok(()),
        held => held?,
    }
    let clock = hub_clock(&mut tx, env).await?;
    if let Some((attempt, _)) = running(&mut tx, account, clock).await? {
        tell(&mut tx, account, attempt, clock).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Attempts that began no later than this are over at `clock`.
fn lapsed_before(clock: UnixTime) -> u64 {
    clock.as_secs().saturating_sub(WAIT_SECS + FINISH_SECS)
}

/// Begins the way back into `account` for the device that signed, with the code
/// that went to `address`. A repeat by the same device changes nothing.
pub(crate) async fn start(
    pool: &PgPool,
    account: &AccountId,
    beginner: &Beginner<'_>,
    (address, code): (&Address, &str),
    key: &EmailKey,
    env: &Env,
) -> Result<(Attempt, bool), Failure> {
    let search = key.search(address);
    let mut tx = begin(pool).await?;
    lock_account(&mut tx, account).await?;
    let clock = hub_clock(&mut tx, env).await?;
    let started = begin_attempt(&mut tx, account, beginner, (&search, code), key, clock).await;
    match started {
        // The tries count, and somebody who began a second one was told.
        Ok(_) | Err(Failure::Refused(_)) => tx.commit().await?,
        Err(_) => tx.rollback().await?,
    }
    started
}

async fn begin_attempt(
    tx: &mut Tx,
    account: &AccountId,
    beginner: &Beginner<'_>,
    (search, code): (&[u8; 32], &str),
    key: &EmailKey,
    clock: UnixTime,
) -> Result<(Attempt, bool), Failure> {
    check_fresh(beginner.request, clock)?;
    let signer = beginner.request.key_id();
    let running = running(tx, account, clock).await?;
    if let Some((attempt, _)) = running.filter(|(_, by)| *by == signer) {
        return Ok((attempt, false));
    }
    emails::check_unsigned(tx, search, code, key, clock).await?;
    let owner = &account.as_bytes()[..];
    // Without a consent of the current root key nobody comes back.
    let way_back: Option<bool> = sqlx::query_scalar(
        "SELECT COALESCE(c.way_back, false)
         FROM identity.emails e
         LEFT JOIN identity.recovery_consents c ON c.account = e.account
         WHERE e.account = $1 AND e.search = $2",
    )
    .bind(owner)
    .bind(&search[..])
    .fetch_optional(&mut **tx)
    .await?;
    let Some(way_back) = way_back else {
        return refuse(Code::WrongAccount, "The account has another address.");
    };
    if !way_back {
        return refuse(
            Code::WayBackOff,
            "The way back by mail is off for this account.",
        );
    }
    if let Some((running, _)) = running {
        emails::end_unsigned(tx, search).await?;
        tell(tx, account, running, clock).await?;
        return refuse(
            Code::RecoveryRunning,
            "A way back into this account runs already. The mail about it can stop it.",
        );
    }
    let changes: i64 =
        sqlx::query_scalar("SELECT count(*) FROM identity.root_key_changes WHERE account = $1")
            .bind(owner)
            .fetch_one(&mut **tx)
            .await?;
    if usize::try_from(changes).is_ok_and(|changes| changes >= MAX_ROOT_KEY_CHANGES) {
        return refuse(
            Code::RootKeyChangesOver,
            "The account has as many root key changes as it can have.",
        );
    }
    // One that is over by its time, which nobody deleted yet.
    delete(tx, account).await?;
    let key_bytes = &signer.as_bytes()[..];
    let started = sqlx::query(
        "INSERT INTO identity.recoveries (account, id, key_id, device_key, started_at)
         SELECT $1, $2, $3, $4, $5
         WHERE NOT EXISTS (SELECT 1 FROM identity.device_keys WHERE key_id = $3)
           AND NOT EXISTS (SELECT 1 FROM identity.retired_keys WHERE key_id = $3)
         ON CONFLICT DO NOTHING",
    )
    .bind(owner)
    .bind(&emails::new_id()?[..])
    .bind(key_bytes)
    .bind(beginner.device_key)
    .bind(to_db(clock.as_secs())?)
    .execute(&mut **tx)
    .await?;
    if started.rows_affected() == 0 {
        return refuse(Code::KeyInUse, "The hub knows this device key already.");
    }
    emails::end_unsigned(tx, search).await?;
    let started_at = clock.as_secs();
    let attempt = Attempt { started_at };
    tell(tx, account, attempt, clock).await?;
    wake(tx, account, &signer).await?;
    Ok((attempt, true))
}

/// Wakes every device of `account` but `signer`. They ask the hub what is new.
async fn wake(tx: &mut Tx, account: &AccountId, signer: &KeyId) -> Result<(), Failure> {
    let changed = ws_core::AccountKeysChanged::new(account, signer);
    ws_core::publish(tx, &changed).await.map_err(unpublished)?;
    Ok(())
}

async fn delete(conn: &mut PgConnection, account: &AccountId) -> Result<bool, Failure> {
    let gone = sqlx::query("DELETE FROM identity.recoveries WHERE account = $1")
        .bind(&account.as_bytes()[..])
        .execute(conn)
        .await?;
    Ok(gone.rows_affected() > 0)
}

/// Stops the attempt for the account of `caller`, if one runs.
pub(crate) async fn stop(pool: &PgPool, caller: &Caller, env: &Env) -> Result<(), Failure> {
    let (account, signer) = (caller.account(), caller.key_id());
    let mut tx = begin(pool).await?;
    let (_, clock) = lock_for(&mut tx, caller, env).await?;
    let acts = check_acts(&mut tx, &signer, clock).await;
    if acts.is_ok() && running(&mut tx, &account, clock).await?.is_some() {
        stopped(&mut tx, &account, &signer, clock).await?;
    }
    tx.commit().await?;
    acts
}

async fn stopped(
    tx: &mut Tx,
    account: &AccountId,
    signer: &KeyId,
    clock: UnixTime,
) -> Result<(), Failure> {
    delete(tx, account).await?;
    emails::notify_always(tx, account, Notice::WayBackStopped, clock).await?;
    wake(tx, account, signer).await
}

/// The account whose attempt has this id, and the attempt.
pub(crate) async fn of_link(
    pool: &PgPool,
    id: &[u8; ID_LEN],
    env: &Env,
) -> Result<Option<(AccountId, Attempt)>, Failure> {
    let mut conn = pool.acquire().await?;
    let clock = peek_hub_clock(&mut conn, env).await?;
    let row: Option<(Vec<u8>, i64)> =
        sqlx::query_as("SELECT account, started_at FROM identity.recoveries WHERE id = $1")
            .bind(&id[..])
            .fetch_optional(&mut *conn)
            .await?;
    let Some((account, started_at)) = row else {
        return Ok(None);
    };
    let attempt = Attempt {
        started_at: from_db(started_at)?,
    };
    let runs = clock.as_secs() < attempt.ends_at();
    Ok(runs.then_some((super::account_id(&account)?, attempt)))
}

/// Stops the attempt with this id. Says whether it ran.
pub(crate) async fn stop_by_link(
    pool: &PgPool,
    id: &[u8; ID_LEN],
    env: &Env,
) -> Result<bool, Failure> {
    let Some((account, _)) = of_link(pool, id, env).await? else {
        return Ok(false);
    };
    hook!(env, LinkFound);
    let mut tx = begin(pool).await?;
    match lock_account(&mut tx, &account).await {
        // The account ended since, and the attempt with it.
        Err(Failure::Refused(_)) => return Ok(false),
        held => held?,
    }
    let clock = hub_clock(&mut tx, env).await?;
    // Another one may have taken its place since.
    let held: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT id FROM identity.recoveries WHERE account = $1")
            .bind(&account.as_bytes()[..])
            .fetch_optional(&mut *tx)
            .await?;
    let same = held.map(|held| row_id(&held)).transpose()? == Some(*id);
    let running = running(&mut tx, &account, clock).await?;
    let ran = match running.filter(|_| same) {
        // No device stopped it, so none is left out of the wake-up.
        Some((_, beginner)) => {
            stopped(&mut tx, &account, &beginner, clock).await?;
            true
        }
        None => false,
    };
    tx.commit().await?;
    Ok(ran)
}

/// Ends the attempt of `account` without a word about it: whatever ends it has
/// its own notice. The caller holds the account's row.
pub(crate) async fn end(conn: &mut PgConnection, account: &AccountId) -> Result<(), Failure> {
    delete(conn, account).await.map(drop)
}

/// Writes the reminders that are due, and ends the attempts whose time is over.
pub(crate) async fn remind(pool: &PgPool, env: &Env) -> Result<(), Failure> {
    let clock = peek_hub_clock(&mut *pool.acquire().await?, env).await?;
    let days = REMINDERS.map(|day| i32::try_from(day).unwrap_or(i32::MAX));
    let began = REMINDERS.map(|day| to_db(clock.as_secs().saturating_sub(day * DAY)));
    let began = began.into_iter().collect::<Result<Vec<i64>, _>>()?;
    let due: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT account FROM identity.recoveries
         WHERE started_at <= $3 OR EXISTS (
             SELECT 1 FROM unnest($1::int[], $2::bigint[]) AS reminder (day, began)
             WHERE started_at <= reminder.began AND reminded < reminder.day)",
    )
    .bind(&days[..])
    .bind(began)
    .bind(to_db(lapsed_before(clock))?)
    .fetch_all(pool)
    .await?;
    for account in due {
        let account = super::account_id(&account)?;
        let mut tx = begin(pool).await?;
        // The account may have gone since.
        if lock_account(&mut tx, &account).await.is_ok() {
            let clock = hub_clock(&mut tx, env).await?;
            remind_one(&mut tx, &account, clock).await?;
            tx.commit().await?;
        }
    }
    Ok(())
}

/// Tells the holder of the address of `account` how `attempt` stands, with the
/// link that stops it.
async fn tell(
    tx: &mut Tx,
    account: &AccountId,
    attempt: Attempt,
    clock: UnixTime,
) -> Result<(), Failure> {
    let notice = if clock.as_secs() < attempt.opens_at() {
        Notice::WayBackRuns
    } else {
        Notice::WayBackReady
    };
    emails::notify_always(tx, account, notice, clock).await
}

async fn remind_one(tx: &mut Tx, account: &AccountId, clock: UnixTime) -> Result<(), Failure> {
    let Some((attempt, signer)) = running(tx, account, clock).await? else {
        if delete(tx, account).await? {
            emails::notify_always(tx, account, Notice::WayBackLapsed, clock).await?;
        }
        return Ok(());
    };
    let days = clock.as_secs().saturating_sub(attempt.started_at) / DAY;
    let Some(day) = REMINDERS.into_iter().rfind(|day| *day <= days) else {
        return Ok(());
    };
    let reminded = sqlx::query(
        "UPDATE identity.recoveries SET reminded = $2 WHERE account = $1 AND reminded < $2",
    )
    .bind(&account.as_bytes()[..])
    .bind(i32::try_from(day).unwrap_or(i32::MAX))
    .execute(&mut **tx)
    .await?;
    if reminded.rows_affected() > 0 {
        tell(tx, account, attempt, clock).await?;
        wake(tx, account, &signer).await?;
    }
    Ok(())
}
