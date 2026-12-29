//! The email address of an account, the codes that confirm it, and the mails
//! that wait: section 7 of `docs/decisions/0016-sign-in.md`.
//!
//! A step that somebody has to hear of writes its mail in its own transaction,
//! so a step that is not recorded sends nothing. The worker sends it later, see
//! `mail_queue`.

use std::time::Duration;

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{Caller, RateLimited};
use ws_protocol::{AccountId, KeyId, UnixTime};

use super::openers::{check_acts, lock_for};
use super::{begin, from_db, hub_clock, is_new, signer_too_new, to_db};
use crate::email_key::{Address, EmailKey, ID_LEN, Purpose, bound_to};
use crate::env::Env;
use crate::error::{Code, Failure, Place};

pub(crate) const HOUR: u64 = 3600;
pub(crate) const DAY: u64 = 24 * HOUR;
/// How long a code holds.
pub(crate) const CODE_SECS: u64 = 600;
/// How many wrong codes end one.
const TRIES: i32 = 5;
/// How many codes somebody gets in an hour.
const AN_HOUR: usize = 3;
/// How many codes an account gets in a day for the addresses it wants.
const A_DAY: usize = 5;
/// How many codes an address gets in a day from people who did not sign in.
const A_DAY_UNSIGNED: usize = 10;
/// How many notices an account gets in a day.
const NOTICES: i32 = 20;
/// How long a notice waits for a provider that does not answer.
const NOTICE_SECS: u64 = 3 * DAY;
/// How long the address of a deleted account stays, for the last notice.
const LAST_SECS: u64 = HOUR;
/// The first key of the advisory lock that orders the requests for one
/// address. The second is from its keyed hash.
const ADDRESS_LOCK: i32 = 0x6964_656d;

/// What the hub tells the holder of an address, beside codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Notice {
    NewDevice,
    NewRootKey,
    AddressChanged,
    AccountDeleted,
}

impl Notice {
    /// The kind of its mail in the database.
    pub(crate) const fn kind(self) -> &'static str {
        match self {
            Self::NewDevice => "new_device",
            Self::NewRootKey => "new_root_key",
            Self::AddressChanged => "address_changed",
            Self::AccountDeleted => "account_deleted",
        }
    }

    pub(crate) fn of_kind(kind: &str) -> Option<Self> {
        let all = [
            Self::NewDevice,
            Self::NewRootKey,
            Self::AddressChanged,
            Self::AccountDeleted,
        ];
        all.into_iter().find(|notice| notice.kind() == kind)
    }
}

fn new_id() -> Result<[u8; ID_LEN], Failure> {
    ws_crypto::random_bytes().map_err(|_| Failure::Internal("the random source failed"))
}

/// The id of a row as the database holds it.
pub(crate) fn row_id(bytes: &[u8]) -> Result<[u8; ID_LEN], Failure> {
    bytes
        .try_into()
        .map_err(|_| Failure::Internal("an id of the wrong length in the database"))
}

/// The address of `account`, and when it was confirmed.
pub(crate) async fn address(
    conn: &mut PgConnection,
    account: &AccountId,
    key: Option<&EmailKey>,
) -> Result<Option<(Address, u64)>, Failure> {
    let row: Option<(Vec<u8>, Vec<u8>, i64)> =
        sqlx::query_as("SELECT id, sealed, confirmed_at FROM identity.emails WHERE account = $1")
            .bind(&account.as_bytes()[..])
            .fetch_optional(conn)
            .await?;
    let Some((id, sealed, confirmed_at)) = row else {
        return Ok(None);
    };
    let bound_to = bound_to(Some(account), &row_id(&id)?);
    let address = key
        .and_then(|key| key.open(&sealed, &bound_to))
        .ok_or(Failure::Internal(
            "an email address does not open with the key of this hub",
        ))?;
    Ok(Some((address, from_db(confirmed_at)?)))
}

/// Refuses a device that may not name the address. A new one may be a thief's
/// with a stolen passkey, who would get the codes for the way back.
async fn check_names(
    conn: &mut PgConnection,
    signer: &KeyId,
    clock: UnixTime,
) -> Result<(), Failure> {
    check_acts(conn, signer, clock).await?;
    if is_new(conn, signer, clock).await? {
        return Err(signer_too_new());
    }
    Ok(())
}

/// How long somebody waits for the next code who asked at these times, the
/// last first, and gets `a_day` of them.
fn wait(asked: &[i64], a_day: usize, clock: UnixTime) -> Option<Duration> {
    let until = |count: usize, secs: u64| {
        let at = asked.get(count.checked_sub(1)?)?;
        let over = u64::try_from(*at).ok()?.saturating_add(secs);
        over.checked_sub(clock.as_secs()).filter(|wait| *wait > 0)
    };
    let wait = until(AN_HOUR, HOUR).max(until(a_day, DAY))?;
    Some(Duration::from_secs(wait))
}

/// Writes a code for `address` and the mail that brings it.
async fn write_code(
    conn: &mut PgConnection,
    account: Option<&AccountId>,
    (address, search): (&Address, &[u8; 32]),
    key: &EmailKey,
    clock: UnixTime,
) -> Result<(), Failure> {
    let id = new_id()?;
    let bound_to = bound_to(account, &id);
    let sealed = key
        .seal(address, &bound_to)
        .ok_or(Failure::Internal("an email address was not sealed"))?;
    let account = account.map(|account| account.as_bytes().to_vec());
    let now = to_db(clock.as_secs())?;
    sqlx::query(
        "INSERT INTO identity.email_codes (id, account, search, sealed, asked_at)
         VALUES ($1, $2, $3, $4, $5)",
    )
    .bind(&id[..])
    .bind(&account)
    .bind(&search[..])
    .bind(&sealed)
    .bind(now)
    .execute(&mut *conn)
    .await?;
    sqlx::query(
        "INSERT INTO identity.mails
             (id, kind, account, code, bound_to, sealed, happened_at, next_try_at, ends_at)
         VALUES ($1, 'code', $2, $3, $4, $5, $6, $6, $7)",
    )
    .bind(&new_id()?[..])
    .bind(&account)
    .bind(&id[..])
    .bind(&bound_to[..])
    .bind(&sealed)
    .bind(now)
    .bind(to_db(clock.as_secs().saturating_add(CODE_SECS))?)
    .execute(conn)
    .await?;
    Ok(())
}

/// Ends the codes that `account` waits for, and the mails that would bring
/// them. The rows stay for the limits.
async fn end_codes(conn: &mut PgConnection, account: &AccountId) -> Result<(), Failure> {
    for statement in [
        "DELETE FROM identity.mails WHERE account = $1 AND kind = 'code'",
        "UPDATE identity.email_codes SET sealed = NULL WHERE account = $1 AND sealed IS NOT NULL",
    ] {
        sqlx::query(statement)
            .bind(&account.as_bytes()[..])
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

/// Sends a code to `address`, which the caller wants for their account. The
/// one before it ends.
pub(crate) async fn ask(
    pool: &PgPool,
    caller: &Caller,
    address: &Address,
    key: &EmailKey,
    env: &Env,
) -> Result<(), Failure> {
    let account = caller.account();
    let mut tx = begin(pool).await?;
    let (_, clock) = lock_for(&mut tx, caller, env).await?;
    let checked = async {
        check_names(&mut tx, &caller.key_id(), clock).await?;
        let asked: Vec<i64> = sqlx::query_scalar(
            "SELECT asked_at FROM identity.email_codes WHERE account = $1
             ORDER BY asked_at DESC LIMIT $2",
        )
        .bind(&account.as_bytes()[..])
        .bind(i64::try_from(A_DAY).unwrap_or(i64::MAX))
        .fetch_all(&mut *tx)
        .await?;
        match wait(&asked, A_DAY, clock) {
            Some(wait) => Err(Failure::RateLimited(RateLimited::new(wait))),
            None => Ok(()),
        }
    };
    let checked = checked.await;
    if checked.is_ok() {
        end_codes(&mut tx, &account).await?;
        let found = (address, &key.search(address));
        write_code(&mut tx, Some(&account), found, key, clock).await?;
    }
    tx.commit().await?;
    checked
}

/// Notes that somebody who did not sign in wants a code sent to `address`. The
/// worker decides later whether an account has it, so neither the answer nor its
/// time says so. A quicker answer can say that the address had its share of
/// codes, whoever asked for them.
///
/// These requests have limits of their own. The codes that a person asks for
/// on their own device stay out of a stranger's reach.
pub(crate) async fn ask_unsigned(
    pool: &PgPool,
    address: &Address,
    key: &EmailKey,
    env: &Env,
) -> Result<(), Failure> {
    let search = key.search(address);
    let mut tx = begin(pool).await?;
    let [a, b, c, d, ..] = search;
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(ADDRESS_LOCK)
        .bind(i32::from_be_bytes([a, b, c, d]))
        .execute(&mut *tx)
        .await?;
    let clock = hub_clock(&mut tx, env).await?;
    let asked: Vec<i64> = sqlx::query_scalar(
        "SELECT asked_at FROM identity.email_codes WHERE account IS NULL AND search = $1
         ORDER BY asked_at DESC LIMIT $2",
    )
    .bind(&search[..])
    .bind(i64::try_from(A_DAY_UNSIGNED).unwrap_or(i64::MAX))
    .fetch_all(&mut *tx)
    .await?;
    if wait(&asked, A_DAY_UNSIGNED, clock).is_none() {
        write_code(&mut tx, None, (address, &search), key, clock).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Gives the caller's account the address to which the last code went, if
/// `code` is that code. The address before gets a notice. A repeat of the one
/// that did it succeeds and changes nothing.
pub(crate) async fn confirm(
    pool: &PgPool,
    caller: &Caller,
    code: &str,
    key: &EmailKey,
    env: &Env,
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    let (_, clock) = lock_for(&mut tx, caller, env).await?;
    let confirmed = match check_names(&mut tx, &caller.key_id(), clock).await {
        Ok(()) => take_code(&mut tx, &caller.account(), code, key, clock).await,
        Err(refusal) => Err(refusal),
    };
    match confirmed {
        // The tries count, and the clock reading the refusal acted on.
        Ok(()) | Err(Failure::Refused(_)) => tx.commit().await?,
        Err(_) => tx.rollback().await?,
    }
    confirmed
}

type CodeRow = (Vec<u8>, Vec<u8>, Option<Vec<u8>>, i32, i64);

async fn take_code(
    tx: &mut Transaction<'_, Postgres>,
    account: &AccountId,
    code: &str,
    key: &EmailKey,
    clock: UnixTime,
) -> Result<(), Failure> {
    let over = || {
        Failure::refuse(
            Code::EmailCodeOver,
            Place::Content,
            "The account waits for no code, or the last one is over.",
        )
    };
    let owner = &account.as_bytes()[..];
    let last: Option<CodeRow> = sqlx::query_as(
        // Of two in one second the open one, or else the one that was used.
        "SELECT id, search, sealed, tries, asked_at FROM identity.email_codes c
         WHERE account = $1
         ORDER BY asked_at DESC, sealed NULLS LAST,
             EXISTS (SELECT 1 FROM identity.emails e WHERE e.id = c.id) DESC
         LIMIT 1",
    )
    .bind(owner)
    .fetch_optional(&mut **tx)
    .await?;
    let Some((id, search, sealed, tries, asked_at)) = last else {
        return Err(over());
    };
    let is_right = key.is_code(code, Purpose::Confirm, &row_id(&id)?);
    let held: Option<(Vec<u8>, Vec<u8>)> =
        sqlx::query_as("SELECT id, search FROM identity.emails WHERE account = $1")
            .bind(owner)
            .fetch_optional(&mut **tx)
            .await?;
    let Some(sealed) = sealed else {
        let done = is_right && held.is_some_and(|(held, _)| held == id);
        return if done { Ok(()) } else { Err(over()) };
    };
    let ends_at = from_db(asked_at)?.saturating_add(CODE_SECS);
    if clock.as_secs() >= ends_at {
        return Err(over());
    }
    if !is_right {
        sqlx::query(
            "UPDATE identity.email_codes SET tries = tries + 1,
                 sealed = CASE WHEN tries + 1 < $2 THEN sealed END
             WHERE id = $1",
        )
        .bind(&id)
        .bind(TRIES)
        .execute(&mut **tx)
        .await?;
        let left = TRIES.saturating_sub(tries).saturating_sub(1);
        return Err(if left > 0 {
            Failure::refuse(
                Code::EmailCodeWrong,
                Place::Content,
                "This is not the code that the hub sent last.",
            )
        } else {
            over()
        });
    }
    if held.is_some_and(|(_, before)| before != search) {
        notify(tx, account, Notice::AddressChanged, clock).await?;
    }
    sqlx::query(
        "INSERT INTO identity.emails (account, id, search, sealed, confirmed_at)
         VALUES ($1, $2, $3, $4, $5)
         ON CONFLICT (account) DO UPDATE SET id = excluded.id, search = excluded.search,
             sealed = excluded.sealed, confirmed_at = excluded.confirmed_at",
    )
    .bind(owner)
    .bind(&id)
    .bind(&search)
    .bind(&sealed)
    .bind(to_db(clock.as_secs())?)
    .execute(&mut **tx)
    .await?;
    end_codes(tx, account).await
}

/// Tells the holder of the address of `account`, if it has one, what happened
/// at `clock`. The caller holds the account's row.
pub(crate) async fn notify(
    conn: &mut PgConnection,
    account: &AccountId,
    notice: Notice,
    clock: UnixTime,
) -> Result<(), Failure> {
    let row: Option<(Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "UPDATE identity.emails
         SET notices = CASE WHEN noticed_on = $2 THEN notices + 1 ELSE 1 END, noticed_on = $2
         WHERE account = $1 AND (noticed_on <> $2 OR notices < $3)
         RETURNING id, sealed",
    )
    .bind(&account.as_bytes()[..])
    .bind(to_db(clock.as_secs() / DAY)?)
    .bind(NOTICES)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(row) = row else { return Ok(()) };
    let ends_at = clock.as_secs().saturating_add(NOTICE_SECS);
    write_notice(conn, (account, Some(account)), row, notice, clock, ends_at).await
}

/// Deletes the address of `account`, its codes and its mails, and leaves one
/// last notice that does not name the account.
pub(crate) async fn erase(
    conn: &mut PgConnection,
    account: &AccountId,
    clock: UnixTime,
) -> Result<(), Failure> {
    let owner = &account.as_bytes()[..];
    let row: Option<(Vec<u8>, Vec<u8>)> =
        sqlx::query_as("DELETE FROM identity.emails WHERE account = $1 RETURNING id, sealed")
            .bind(owner)
            .fetch_optional(&mut *conn)
            .await?;
    for statement in [
        "DELETE FROM identity.mails WHERE account = $1",
        "DELETE FROM identity.email_codes WHERE account = $1",
    ] {
        sqlx::query(statement)
            .bind(owner)
            .execute(&mut *conn)
            .await?;
    }
    let Some(row) = row else { return Ok(()) };
    let ends_at = clock.as_secs().saturating_add(LAST_SECS);
    let last = Notice::AccountDeleted;
    write_notice(conn, (account, None), row, last, clock, ends_at).await
}

/// `whose` is the account of the address, and the one that the mail names in
/// the database.
async fn write_notice(
    conn: &mut PgConnection,
    whose: (&AccountId, Option<&AccountId>),
    (id, sealed): (Vec<u8>, Vec<u8>),
    notice: Notice,
    clock: UnixTime,
    ends_at: u64,
) -> Result<(), Failure> {
    sqlx::query(
        "INSERT INTO identity.mails
             (id, kind, account, bound_to, sealed, happened_at, next_try_at, ends_at)
         VALUES ($1, $2, $3, $4, $5, $6, $6, $7)",
    )
    .bind(&new_id()?[..])
    .bind(notice.kind())
    .bind(whose.1.map(|account| account.as_bytes().to_vec()))
    .bind(&bound_to(Some(whose.0), &row_id(&id)?)[..])
    .bind(sealed)
    .bind(to_db(clock.as_secs())?)
    .bind(to_db(ends_at)?)
    .execute(conn)
    .await?;
    Ok(())
}
