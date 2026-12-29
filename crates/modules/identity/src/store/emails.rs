//! The email address of an account, the codes that confirm it, and the mails
//! that wait: section 7 of `docs/decisions/0016-sign-in.md`.
//!
//! A step that somebody has to hear of writes its mail in its own transaction,
//! so a step that is not recorded sends nothing. The worker sends it later, see
//! `mail_queue`.

use std::time::Duration;

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{Caller, RateLimited};
use ws_crypto::VerifyingKey;
use ws_protocol::identity::{
    Audience, RECOVERY_SALT_LEN, RecoveryAddress, RecoveryConsent, SignedRecoveryConsent,
    VerifiedRecoveryConsent, recovery_address_hash,
};
use ws_protocol::{AccountId, KeyId, UnixTime};

use super::openers::{check_acts, lock_for};
use super::{
    KeyState, begin, from_db, hub_clock, is_new, key_state, peek_hub_clock, recoveries,
    signer_too_new, to_db, unpublished,
};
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
/// How many notices an account gets in a day that its way back went on or off.
/// They have a number of their own, so that neither kind hides the other.
const SWITCHES: i32 = 10;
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
    /// Another address is there instead.
    AddressChanged,
    AddressRemoved,
    /// The address opens the way back from now on.
    WayBackOn,
    /// The address stays for notices.
    WayBackOff,
    AccountDeleted,
    /// Somebody began the way back by mail, or it still runs.
    WayBackRuns,
    /// It can finish now.
    WayBackReady,
    WayBackStopped,
    WayBackLapsed,
    /// A new device has the account.
    WayBackDone,
    /// The money of the account goes to another bank account.
    PayoutBank,
    /// That of an organisation that the account owns.
    OrganisationPayoutBank,
}

impl Notice {
    /// The kind of its mail in the database.
    pub(crate) const fn kind(self) -> &'static str {
        match self {
            Self::NewDevice => "new_device",
            Self::NewRootKey => "new_root_key",
            Self::AddressChanged => "address_changed",
            Self::AddressRemoved => "address_removed",
            Self::WayBackOn => "way_back_on",
            Self::WayBackOff => "way_back_off",
            Self::AccountDeleted => "account_deleted",
            Self::WayBackRuns => "way_back_runs",
            Self::WayBackReady => "way_back_ready",
            Self::WayBackStopped => "way_back_stopped",
            Self::WayBackLapsed => "way_back_lapsed",
            Self::WayBackDone => "way_back_done",
            Self::PayoutBank => "payout_bank",
            Self::OrganisationPayoutBank => "organisation_payout_bank",
        }
    }

    pub(crate) fn of_kind(kind: &str) -> Option<Self> {
        let all = [
            Self::NewDevice,
            Self::NewRootKey,
            Self::AddressChanged,
            Self::AddressRemoved,
            Self::WayBackOn,
            Self::WayBackOff,
            Self::AccountDeleted,
            Self::WayBackRuns,
            Self::WayBackReady,
            Self::WayBackStopped,
            Self::WayBackLapsed,
            Self::WayBackDone,
            Self::PayoutBank,
            Self::OrganisationPayoutBank,
        ];
        all.into_iter().find(|notice| notice.kind() == kind)
    }
}

pub(super) fn new_id() -> Result<[u8; ID_LEN], Failure> {
    ws_crypto::random_bytes().map_err(|_| Failure::Internal("the random source failed"))
}

/// The id of a row as the database holds it.
pub(crate) fn row_id(bytes: &[u8]) -> Result<[u8; ID_LEN], Failure> {
    bytes
        .try_into()
        .map_err(|_| Failure::Internal("an id of the wrong length in the database"))
}

/// The address that an account confirmed.
pub(crate) struct Held {
    id: [u8; ID_LEN],
    search: Vec<u8>,
    pub(crate) address: Address,
    pub(crate) confirmed_at: u64,
    /// That of the hash in the last consent for this address.
    pub(crate) salt: [u8; RECOVERY_SALT_LEN],
}

/// What a device says of the address of its account, before any check.
pub(crate) struct NewConsent {
    pub(crate) consent: SignedRecoveryConsent,
    pub(crate) salt: Option<[u8; RECOVERY_SALT_LEN]>,
}

/// The last consent of `account` under its current root key, as received.
pub(super) async fn consent(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<Vec<u8>>, Failure> {
    let envelope = "SELECT envelope FROM identity.recovery_consents WHERE account = $1";
    Ok(sqlx::query_scalar(envelope)
        .bind(&account.as_bytes()[..])
        .fetch_optional(conn)
        .await?)
}

/// The address of `account`.
async fn held(
    conn: &mut PgConnection,
    account: &AccountId,
    key: Option<&EmailKey>,
) -> Result<Option<Held>, Failure> {
    Ok(read(conn, account, key).await?.0)
}

/// What tells one answer about the address of the caller's account from the
/// next: another one comes with each consent. `None` if the current root key said
/// nothing yet, on a hub that keeps no addresses, and for a paused device, which
/// may not learn of the address.
pub(crate) async fn mark(
    pool: &PgPool,
    caller: &Caller,
    env: &Env,
) -> Result<Option<Vec<u8>>, Failure> {
    if env.email_key().is_none() {
        return Ok(None);
    }
    let mut conn = pool.acquire().await?;
    let clock = peek_hub_clock(&mut conn, env).await?;
    if key_state(&mut conn, &caller.key_id(), clock).await? != KeyState::Acts {
        return Ok(None);
    }
    let mark = "SELECT sha256(envelope) FROM identity.recovery_consents WHERE account = $1";
    Ok(sqlx::query_scalar(mark)
        .bind(&caller.account().as_bytes()[..])
        .fetch_optional(&mut *conn)
        .await?)
}

/// The columns of `identity.emails`, the envelope of the last consent, and when
/// the hub took it.
type Row = (
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<Vec<u8>>,
    Option<i64>,
    Option<Vec<u8>>,
    Option<i64>,
);

/// A consent as received, and when the hub took it, if it kept that.
pub(crate) type Taken = (Vec<u8>, Option<u64>);

/// The address of `account`, and its last consent as [`consent`] gives it. One
/// statement reads both, so that the salt is the one of that consent.
pub(crate) async fn read(
    conn: &mut PgConnection,
    account: &AccountId,
    key: Option<&EmailKey>,
) -> Result<(Option<Held>, Option<Taken>), Failure> {
    let row: Option<Row> = sqlx::query_as(
        "SELECT id, search, sealed, salt, confirmed_at, envelope, taken_at
         FROM identity.emails FULL JOIN identity.recovery_consents USING (account)
         WHERE account = $1",
    )
    .bind(&account.as_bytes()[..])
    .fetch_optional(conn)
    .await?;
    let Some((id, search, sealed, salt, confirmed_at, envelope, taken_at)) = row else {
        return Ok((None, None));
    };
    let taken_at = taken_at.map(from_db).transpose()?;
    let consent = envelope.map(|envelope| (envelope, taken_at));
    let (Some(id), Some(search), Some(sealed), Some(salt), Some(confirmed_at)) =
        (id, search, sealed, salt, confirmed_at)
    else {
        return Ok((None, consent));
    };
    let id = row_id(&id)?;
    let bound_to = bound_to(Some(account), &id);
    let opened = key.and_then(|key| {
        let address = key.open(&sealed, &bound_to)?;
        Some((address, key.open_salt(&salt, &bound_to)?))
    });
    let (address, salt) = opened.ok_or(Failure::Internal(
        "an email address does not open with the key of this hub",
    ))?;
    let held = Held {
        id,
        search,
        address,
        confirmed_at: from_db(confirmed_at)?,
        salt,
    };
    Ok((Some(held), consent))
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

/// What a code is for: an account, or somebody who did not sign in, and the way
/// back that it finishes.
type For<'a> = (Option<&'a AccountId>, Option<&'a [u8; ID_LEN]>);

/// Writes a code for `address` and the mail that brings it.
async fn write_code(
    conn: &mut PgConnection,
    (account, recovery): For<'_>,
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
        "INSERT INTO identity.email_codes (id, account, search, sealed, asked_at, recovery)
         VALUES ($1, $2, $3, $4, $5, $6)",
    )
    .bind(&id[..])
    .bind(&account)
    .bind(&search[..])
    .bind(&sealed)
    .bind(now)
    .bind(recovery.map(|id| id.to_vec()))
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

/// Ends the codes that `account` waits for, for the way back `recovery` or for
/// an address, and the mails that would bring them. The rows stay for the
/// limits.
async fn end_codes(
    conn: &mut PgConnection,
    account: &AccountId,
    recovery: Option<&[u8; ID_LEN]>,
) -> Result<(), Failure> {
    for statement in [
        "DELETE FROM identity.mails WHERE code IN (
             SELECT id FROM identity.email_codes
             WHERE account = $1 AND recovery IS NOT DISTINCT FROM $2)",
        "UPDATE identity.email_codes SET sealed = NULL
         WHERE account = $1 AND recovery IS NOT DISTINCT FROM $2 AND sealed IS NOT NULL",
    ] {
        sqlx::query(statement)
            .bind(&account.as_bytes()[..])
            .bind(recovery.map(|id| id.to_vec()))
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

/// Sends a code for `account` to `address`, for the way back `recovery` or to
/// confirm the address. The one before it ends. Each of the two has limits of
/// its own.
pub(super) async fn send_code(
    conn: &mut PgConnection,
    account: &AccountId,
    recovery: Option<&[u8; ID_LEN]>,
    address: &Address,
    key: &EmailKey,
    clock: UnixTime,
) -> Result<(), Failure> {
    let asked: Vec<i64> = sqlx::query_scalar(
        "SELECT asked_at FROM identity.email_codes
         WHERE account = $1 AND recovery IS NOT DISTINCT FROM $2
         ORDER BY asked_at DESC LIMIT $3",
    )
    .bind(&account.as_bytes()[..])
    .bind(recovery.map(|id| id.to_vec()))
    .bind(i64::try_from(A_DAY).unwrap_or(i64::MAX))
    .fetch_all(&mut *conn)
    .await?;
    if let Some(wait) = wait(&asked, A_DAY, clock) {
        return Err(Failure::RateLimited(RateLimited::new(wait)));
    }
    end_codes(conn, account, recovery).await?;
    let found = (address, &key.search(address));
    write_code(conn, (Some(account), recovery), found, key, clock).await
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
    let sent = async {
        check_names(&mut tx, &caller.key_id(), clock).await?;
        send_code(&mut tx, &account, None, address, key, clock).await
    };
    let sent = sent.await;
    if let Err(Failure::Database(_) | Failure::Internal(_)) = sent {
        return sent;
    }
    tx.commit().await?;
    sent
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
        write_code(&mut tx, (None, None), (address, &search), key, clock).await?;
    }
    tx.commit().await?;
    Ok(())
}

/// Takes what the root key says of the address of the caller's account. With
/// `code` the account gets the address to which that code went. Without one it
/// keeps the address it has, or loses it, as the consent says. The holder of an
/// address hears if it goes, and if it opens a way back from now on or no longer.
/// A repeat succeeds and changes nothing.
///
/// Publishes [`ws_core::AccountKeysChanged`] if the account has another address
/// than before, or the same one for something else.
pub(crate) async fn put(
    pool: &PgPool,
    caller: &Caller,
    (new, code): (&NewConsent, Option<&str>),
    (audience, key): (&Audience, &EmailKey),
    env: &Env,
) -> Result<(), Failure> {
    let account = caller.account();
    let mut tx = begin(pool).await?;
    let (root_key, clock) = lock_for(&mut tx, caller, env).await?;
    let taken = async {
        check_names(&mut tx, &caller.key_id(), clock).await?;
        let of = (&account, &root_key, audience);
        if take(&mut tx, of, (new, code), key, clock).await? {
            let changed = ws_core::AccountKeysChanged::new(&account, &caller.key_id());
            ws_core::publish(&mut tx, &changed)
                .await
                .map_err(unpublished)?;
        }
        Ok(())
    };
    let taken = taken.await;
    match taken {
        // The tries count, and the clock reading the refusal acted on.
        Ok(()) | Err(Failure::Refused(_)) => tx.commit().await?,
        Err(_) => tx.rollback().await?,
    }
    taken
}

/// An account with the root key it has, and this hub.
type Of<'a> = (&'a AccountId, &'a VerifyingKey, &'a Audience);

/// The last consent of an account, verified again.
async fn last_consent(
    conn: &mut PgConnection,
    (account, root_key, audience): Of<'_>,
    clock: UnixTime,
) -> Result<Option<VerifiedRecoveryConsent>, Failure> {
    let stored = consent(conn, account).await?;
    let verified = stored.map(|envelope| {
        SignedRecoveryConsent::from_bytes(&envelope)
            .and_then(|consent| consent.verify(root_key, account, audience, None, clock))
            .map_err(|_| Failure::Internal("a stored recovery consent does not verify"))
    });
    verified.transpose()
}

fn other_address() -> Failure {
    Failure::refuse(
        Code::EmailConsentWrong,
        Place::Content,
        "The consent is not for the address and the choice of this account. Read them again.",
    )
}

/// Whether `consent` is for `address`, with this `salt`.
fn is_for(
    consent: &RecoveryAddress,
    address: &Address,
    salt: &[u8; RECOVERY_SALT_LEN],
) -> Result<bool, Failure> {
    let hash = recovery_address_hash(salt, address.typed())
        .map_err(|_| Failure::Internal("an email address has no hash"))?;
    Ok(match consent {
        RecoveryAddress::None => false,
        RecoveryAddress::NoticesOnly(signed) | RecoveryAddress::WayBack(signed) => *signed == hash,
    })
}

/// Returns whether the account has another address than before, or the same one
/// for something else.
async fn take(
    tx: &mut Transaction<'_, Postgres>,
    of: Of<'_>,
    (new, code): (&NewConsent, Option<&str>),
    key: &EmailKey,
    clock: UnixTime,
) -> Result<bool, Failure> {
    let (account, root_key, audience) = of;
    let before = last_consent(tx, of, clock).await?;
    let consent = (new.consent)
        .verify(root_key, account, audience, before.as_ref(), clock)
        .map_err(|err| Failure::protocol(err, Place::Content, "consent"))?;
    let before = before.as_ref().map(VerifiedRecoveryConsent::contents);
    if before == Some(consent.contents()) {
        return Ok(false);
    }
    let before = before.map(RecoveryConsent::address);
    let says = consent.contents().address();
    let same_use =
        before.is_some_and(|before| std::mem::discriminant(before) == std::mem::discriminant(says));
    let is_same = match (says, new.salt, code) {
        (RecoveryAddress::None, None, None) => {
            // Without a number for a day. An address gets one mail when it goes,
            // and the next one needs a code, of which a day has `A_DAY`.
            notify_always(tx, account, Notice::AddressRemoved, clock).await?;
            end_codes(tx, account, None).await?;
            sqlx::query("DELETE FROM identity.emails WHERE account = $1")
                .bind(&account.as_bytes()[..])
                .execute(&mut **tx)
                .await?;
            same_use
        }
        (RecoveryAddress::NoticesOnly(_) | RecoveryAddress::WayBack(_), Some(salt), code) => {
            let search: Option<Vec<u8>> =
                sqlx::query_scalar("SELECT search FROM identity.emails WHERE account = $1")
                    .bind(&account.as_bytes()[..])
                    .fetch_optional(&mut **tx)
                    .await?;
            // Only without a code does the hub open the address it has, so a new
            // one can follow an address that does not open any more.
            let (next, confirmed_at) = if let Some(code) = code {
                let next = read_code(tx, account, None, code, key, clock).await?;
                (next, clock.as_secs())
            } else {
                let held = held(tx, account, Some(key)).await?;
                let held = held.ok_or_else(other_address)?;
                ((held.id, held.search, held.address), held.confirmed_at)
            };
            if !is_for(says, &next.2, &salt)? {
                return Err(other_address());
            }
            let is_same = search.as_ref() == Some(&next.1);
            let had_way_back = matches!(before, Some(RecoveryAddress::WayBack(_)));
            let has_way_back = matches!(says, RecoveryAddress::WayBack(_));
            let notice = match (had_way_back, has_way_back) {
                // It is not of this account yet, and got the code.
                _ if search.is_none() => None,
                _ if !is_same => Some(Notice::AddressChanged),
                (false, true) => Some(Notice::WayBackOn),
                (true, false) => Some(Notice::WayBackOff),
                _ => None,
            };
            let is_told = match notice {
                // The switch itself counts all the same: the person must always
                // be able to turn it off.
                Some(Notice::WayBackOn | Notice::WayBackOff) => {
                    count_switch(tx, account, clock).await?
                }
                // Another address needed a code.
                _ => true,
            };
            if let Some(notice) = notice.filter(|_| is_told) {
                notify_always(tx, account, notice, clock).await?;
            }
            write(tx, account, next, &salt, key, confirmed_at).await?;
            if code.is_some() {
                end_codes(tx, account, None).await?;
            }
            is_same && same_use
        }
        _ => {
            return Err(Failure::refuse(
                Code::Malformed,
                Place::Content,
                "A consent for an address comes with its salt, and one for none without a salt \
                 and without a code.",
            ));
        }
    };
    // An attempt goes on only if the same address still opens the way back.
    if !(is_same && matches!(says, RecoveryAddress::WayBack(_))) {
        recoveries::end(tx, account).await?;
    }
    write_consent(tx, account, &consent, clock).await?;
    Ok(!is_same)
}

/// Counts a switch of the way back, which needs no code. Returns whether the
/// address hears of it. Without a consent there is nothing to count at, which
/// only a new root key leaves behind.
async fn count_switch(
    conn: &mut PgConnection,
    account: &AccountId,
    clock: UnixTime,
) -> Result<bool, Failure> {
    let switches: Option<i32> = sqlx::query_scalar(
        "UPDATE identity.recovery_consents
         SET switches = CASE WHEN switched_on = $2 THEN LEAST(switches, $3) + 1 ELSE 1 END,
             switched_on = $2
         WHERE account = $1
         RETURNING switches",
    )
    .bind(&account.as_bytes()[..])
    .bind(to_db(clock.as_secs() / DAY)?)
    .bind(SWITCHES)
    .fetch_optional(conn)
    .await?;
    Ok(switches.is_none_or(|switches| switches <= SWITCHES))
}

async fn write(
    conn: &mut PgConnection,
    account: &AccountId,
    (id, search, address): NextAddress,
    salt: &[u8; RECOVERY_SALT_LEN],
    key: &EmailKey,
    confirmed_at: u64,
) -> Result<(), Failure> {
    let bound_to = bound_to(Some(account), &id);
    let sealed = key.seal(&address, &bound_to);
    let salt = key.seal_salt(salt, &bound_to);
    let (sealed, salt) = sealed
        .zip(salt)
        .ok_or(Failure::Internal("an email address was not sealed"))?;
    sqlx::query(
        "INSERT INTO identity.emails (account, id, search, sealed, salt, confirmed_at)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (account) DO UPDATE SET id = excluded.id, search = excluded.search,
             sealed = excluded.sealed, salt = excluded.salt,
             confirmed_at = excluded.confirmed_at",
    )
    .bind(&account.as_bytes()[..])
    .bind(&id[..])
    .bind(&search)
    .bind(&sealed)
    .bind(&salt)
    .bind(to_db(confirmed_at)?)
    .execute(conn)
    .await?;
    Ok(())
}

async fn write_consent(
    conn: &mut PgConnection,
    account: &AccountId,
    consent: &VerifiedRecoveryConsent,
    clock: UnixTime,
) -> Result<(), Failure> {
    let way_back = matches!(consent.contents().address(), RecoveryAddress::WayBack(_));
    sqlx::query(
        "INSERT INTO identity.recovery_consents (account, envelope, way_back, taken_at)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (account) DO UPDATE SET envelope = excluded.envelope,
             way_back = excluded.way_back, taken_at = excluded.taken_at",
    )
    .bind(&account.as_bytes()[..])
    .bind(consent.as_bytes())
    .bind(way_back)
    .bind(to_db(clock.as_secs())?)
    .execute(conn)
    .await?;
    Ok(())
}

/// The first consent of a new root key, for the address that the account has.
pub(super) struct NextConsent {
    consent: VerifiedRecoveryConsent,
    held: Held,
    salt: [u8; RECOVERY_SALT_LEN],
}

/// Checks the consent that comes with a change of the root key of an account to
/// `new`: for the same address and the same choice. Without one the change is
/// refused if the account has an address, because the way back would end and
/// nobody would hear of it.
///
/// A change never fails for a reason that lies with the hub, or a thief could
/// keep the account. If the hub cannot open the address, the consent stays
/// away: the address goes on with notices and opens no way back until a device
/// signs a new consent. The same holds for a paused `signer` without one. A
/// thief's new device can pause the owner's, which may not read the address,
/// and the change is the owner's way out.
pub(super) async fn check_change(
    conn: &mut PgConnection,
    of: Of<'_>,
    signer: &KeyId,
    new: &VerifyingKey,
    brought: Option<&NewConsent>,
    key: Option<&EmailKey>,
    clock: UnixTime,
) -> Result<Option<NextConsent>, Failure> {
    let (account, _, audience) = of;
    let held = match held(conn, account, key).await {
        Ok(Some(held)) => held,
        Ok(None) if brought.is_none() => return Ok(None),
        Ok(None) => return Err(other_address()),
        Err(Failure::Internal(why)) => {
            tracing::warn!(why, "a new root key takes over without a consent");
            return Ok(None);
        }
        Err(failure) => return Err(failure),
    };
    let Some(brought) = brought else {
        if key_state(conn, signer, clock).await? == KeyState::Paused {
            return Ok(None);
        }
        return Err(Failure::refuse(
            Code::EmailConsentMissing,
            Place::Content,
            "The account has an email address. The change has to come with a consent for it, \
             signed by the new root key.",
        ));
    };
    let consent = (brought.consent)
        .verify(new, account, audience, None, clock)
        .map_err(|err| Failure::protocol(err, Place::Content, "consent"))?;
    // After the highest number of all the root key could sign no other one.
    if consent.contents().number() != 1 {
        return Err(Failure::refuse(
            Code::BrokenChain,
            Place::Content,
            "The first consent of a root key has the number 1.",
        ));
    }
    let says = consent.contents().address();
    let before = last_consent(conn, of, clock).await?;
    // An address without a consent opens no way back.
    let same_choice = match before {
        Some(before) => {
            std::mem::discriminant(before.contents().address()) == std::mem::discriminant(says)
        }
        None => matches!(says, RecoveryAddress::NoticesOnly(_)),
    };
    let salt = brought.salt.ok_or_else(other_address)?;
    if !same_choice || !is_for(says, &held.address, &salt)? {
        return Err(other_address());
    }
    Ok(Some(NextConsent {
        consent,
        held,
        salt,
    }))
}

/// Ends the consent of the root key that is gone, and writes the one of the new
/// root key.
pub(super) async fn write_change(
    conn: &mut PgConnection,
    account: &AccountId,
    next: Option<NextConsent>,
    key: Option<&EmailKey>,
    clock: UnixTime,
) -> Result<(), Failure> {
    sqlx::query("DELETE FROM identity.recovery_consents WHERE account = $1")
        .bind(&account.as_bytes()[..])
        .execute(&mut *conn)
        .await?;
    let Some((next, key)) = next.zip(key) else {
        return Ok(());
    };
    let Held {
        id,
        search,
        address,
        confirmed_at,
        ..
    } = next.held;
    let address = (id, search, address);
    write(conn, account, address, &next.salt, key, confirmed_at).await?;
    write_consent(conn, account, &next.consent, clock).await
}

/// The id, the search hash and the text of an address.
type NextAddress = ([u8; ID_LEN], Vec<u8>, Address);

fn wrong_code() -> Failure {
    Failure::refuse(
        Code::EmailCodeWrong,
        Place::Content,
        "This is not the code that the hub sent last.",
    )
}

type CodeRow = (Vec<u8>, Vec<u8>, Option<Vec<u8>>, i32, i64);

/// The address to which the last code of `account` went, for the way back
/// `recovery` or for an address, if `code` is that code. A wrong one counts.
pub(super) async fn read_code(
    tx: &mut Transaction<'_, Postgres>,
    account: &AccountId,
    recovery: Option<&[u8; ID_LEN]>,
    code: &str,
    key: &EmailKey,
    clock: UnixTime,
) -> Result<NextAddress, Failure> {
    let over = || {
        Failure::refuse(
            Code::EmailCodeOver,
            Place::Content,
            "The account waits for no code, or the last one is over.",
        )
    };
    let last: Option<CodeRow> = sqlx::query_as(
        "SELECT id, search, sealed, tries, asked_at FROM identity.email_codes
         WHERE account = $1 AND recovery IS NOT DISTINCT FROM $2
         ORDER BY asked_at DESC, sealed NULLS LAST LIMIT 1",
    )
    .bind(&account.as_bytes()[..])
    .bind(recovery.map(|id| id.to_vec()))
    .fetch_optional(&mut **tx)
    .await?;
    let Some((id, search, Some(sealed), tries, asked_at)) = last else {
        return Err(over());
    };
    let ends_at = from_db(asked_at)?.saturating_add(CODE_SECS);
    if clock.as_secs() >= ends_at {
        return Err(over());
    }
    let id = row_id(&id)?;
    let purpose = recovery.map_or(Purpose::Confirm, |_| Purpose::Finish);
    if key.is_code(code, purpose, &id) {
        let address = key.open(&sealed, &bound_to(Some(account), &id));
        let address = address.ok_or(Failure::Internal(
            "an email address does not open with the key of this hub",
        ))?;
        return Ok((id, search, address));
    }
    sqlx::query(
        "UPDATE identity.email_codes SET tries = tries + 1,
             sealed = CASE WHEN tries + 1 < $2 THEN sealed END
         WHERE id = $1",
    )
    .bind(&id[..])
    .bind(TRIES)
    .execute(&mut **tx)
    .await?;
    let left = TRIES.saturating_sub(tries).saturating_sub(1);
    Err(if left > 0 { wrong_code() } else { over() })
}

/// Checks the code of somebody who did not sign in, for the address that has
/// the keyed hash `search`. Each code of the address counts, because a stranger
/// who asks for one must not end the one of the person. A wrong try counts for
/// all of them, so an address never gives more than the tries of one code.
///
/// The refusal follows from the requests, the tries and the time alone. It is
/// the same whether the code of a row went out, was used or never was one:
/// otherwise it would tell a stranger whether an account has the address.
pub(super) async fn check_unsigned(
    conn: &mut PgConnection,
    search: &[u8; 32],
    code: &str,
    key: &EmailKey,
    clock: UnixTime,
) -> Result<(), Failure> {
    let rows: Vec<(Vec<u8>, i32, bool)> = sqlx::query_as(
        "SELECT id, tries, sealed IS NOT NULL AND NOT unknown FROM identity.email_codes
         WHERE account IS NULL AND search = $1 AND asked_at > $2
         ORDER BY id FOR UPDATE",
    )
    .bind(&search[..])
    .bind(to_db(clock.as_secs().saturating_sub(CODE_SECS))?)
    .fetch_all(&mut *conn)
    .await?;
    for (id, _, holds) in &rows {
        if *holds && key.is_code(code, Purpose::WayBack, &row_id(id)?) {
            return Ok(());
        }
    }
    sqlx::query(
        "UPDATE identity.email_codes SET tries = tries + 1,
             sealed = CASE WHEN tries + 1 < $2 THEN sealed END
         WHERE id = ANY($1)",
    )
    .bind(rows.iter().map(|(id, ..)| id.clone()).collect::<Vec<_>>())
    .bind(TRIES)
    .execute(conn)
    .await?;
    let stays = rows
        .iter()
        .any(|(_, tries, _)| tries.saturating_add(1) < TRIES);
    Err(if stays {
        wrong_code()
    } else {
        Failure::refuse(
            Code::EmailCodeOver,
            Place::Content,
            "The address waits for no code, or the last one is over.",
        )
    })
}

/// Ends the codes that people who did not sign in asked for, for the address
/// that has the keyed hash `search`: one of them did what it is for.
pub(super) async fn end_unsigned(
    conn: &mut PgConnection,
    search: &[u8; 32],
) -> Result<(), Failure> {
    sqlx::query(
        "UPDATE identity.email_codes SET sealed = NULL
         WHERE account IS NULL AND search = $1 AND sealed IS NOT NULL",
    )
    .bind(&search[..])
    .execute(conn)
    .await?;
    Ok(())
}

/// The id and the sealed address of `account`, if it has one.
async fn address_of(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<(Vec<u8>, Vec<u8>)>, Failure> {
    Ok(
        sqlx::query_as("SELECT id, sealed FROM identity.emails WHERE account = $1")
            .bind(&account.as_bytes()[..])
            .fetch_optional(conn)
            .await?,
    )
}

/// As [`notify`], and without its number for a day: whoever makes noise first
/// must not keep this one from the person. So it is for what the root key signed,
/// or what the mailbox itself began, and never for what a stranger can cause. The
/// caller sees to it that something else ends them, or one account could fill
/// the queue.
pub(super) async fn notify_always(
    conn: &mut PgConnection,
    account: &AccountId,
    notice: Notice,
    clock: UnixTime,
) -> Result<(), Failure> {
    let Some(row) = address_of(conn, account).await? else {
        return Ok(());
    };
    let ends_at = clock.as_secs().saturating_add(NOTICE_SECS);
    write_notice(
        conn,
        (account, Some(account)),
        row,
        notice,
        clock,
        (ends_at, None),
    )
    .await
}

/// Tells each of `accounts` that has an address that the money goes to another
/// bank account, found at `since`, and to none before `opens_at`: their own, or that of an
/// organisation they own. All of them or none, so that a redelivery after a
/// failure repeats no mail.
pub(crate) async fn tell_of_payout_bank(
    pool: &PgPool,
    env: &Env,
    accounts: &[AccountId],
    notice: Notice,
    (since, opens_at): (UnixTime, u64),
) -> Result<(), Failure> {
    let mut accounts = accounts.to_vec();
    accounts.sort_by_key(|account| *account.as_bytes());
    let mut tx = begin(pool).await?;
    let mut there = Vec::new();
    for account in &accounts {
        // One may have gone since.
        if recoveries::is_locked(&mut tx, account).await? {
            there.push(account);
        }
    }
    let clock = hub_clock(&mut tx, env).await?;
    for account in there {
        if let Some(row) = address_of(&mut tx, account).await? {
            let whose = (account, Some(account));
            let ends_at = clock.as_secs().saturating_add(NOTICE_SECS);
            write_notice(
                &mut tx,
                whose,
                row,
                notice,
                since,
                (ends_at, Some(opens_at)),
            )
            .await?;
        }
    }
    tx.commit().await?;
    Ok(())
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
    write_notice(
        conn,
        (account, Some(account)),
        row,
        notice,
        clock,
        (ends_at, None),
    )
    .await
}

/// Deletes the address of `account`, its consent, its codes and its mails, and
/// leaves one last notice that does not name the account.
pub(crate) async fn erase(
    conn: &mut PgConnection,
    account: &AccountId,
    clock: UnixTime,
) -> Result<(), Failure> {
    let owner = &account.as_bytes()[..];
    recoveries::end(conn, account).await?;
    let row: Option<(Vec<u8>, Vec<u8>)> =
        sqlx::query_as("DELETE FROM identity.emails WHERE account = $1 RETURNING id, sealed")
            .bind(owner)
            .fetch_optional(&mut *conn)
            .await?;
    for statement in [
        "DELETE FROM identity.mails WHERE account = $1",
        "DELETE FROM identity.email_codes WHERE account = $1",
        "DELETE FROM identity.recovery_consents WHERE account = $1",
    ] {
        sqlx::query(statement)
            .bind(owner)
            .execute(&mut *conn)
            .await?;
    }
    let Some(row) = row else { return Ok(()) };
    let ends_at = clock.as_secs().saturating_add(LAST_SECS);
    let last = Notice::AccountDeleted;
    write_notice(conn, (account, None), row, last, clock, (ends_at, None)).await
}

/// `whose` is the account of the address, and the one that the mail names in
/// the database. `at` is when it happened. The last two times are until when it is
/// sent, and the one that it names besides `at`.
async fn write_notice(
    conn: &mut PgConnection,
    whose: (&AccountId, Option<&AccountId>),
    (id, sealed): (Vec<u8>, Vec<u8>),
    notice: Notice,
    at: UnixTime,
    (ends_at, opens_at): (u64, Option<u64>),
) -> Result<(), Failure> {
    sqlx::query(
        "INSERT INTO identity.mails
             (id, kind, account, bound_to, sealed, happened_at, next_try_at, ends_at, recovery,
              opens_at)
         VALUES ($1, $2, $3, $4, $5, $6, $6, $7,
             (SELECT id FROM identity.recoveries WHERE account = $3 AND $8), $9)",
    )
    .bind(&new_id()?[..])
    .bind(notice.kind())
    .bind(whose.1.map(|account| account.as_bytes().to_vec()))
    .bind(&bound_to(Some(whose.0), &row_id(&id)?)[..])
    .bind(sealed)
    .bind(to_db(at.as_secs())?)
    .bind(to_db(ends_at)?)
    .bind(matches!(notice, Notice::WayBackRuns | Notice::WayBackReady))
    .bind(opens_at.map(to_db).transpose()?)
    .execute(conn)
    .await?;
    Ok(())
}
