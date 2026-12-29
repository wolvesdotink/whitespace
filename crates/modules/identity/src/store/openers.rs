//! The openers of a person's account: section 21 of
//! `docs/protocol/identity.md`.
//!
//! [`put`] and a root key change hold the account's row until they commit, so
//! the lists of an account come one after another. The rows of `openers` come
//! after the clock, in the order of the list: two accounts that take in the
//! same openers do not wait for each other in a cycle.

use std::collections::HashSet;

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::Caller;
use ws_crypto::{ContentHash, VerifyingKey};
use ws_protocol::identity::{
    Audience, OpenerEntry, OpenerShare, Openers, SignedOpeners, VerifiedOpeners,
};
use ws_protocol::{AccountId, KeyId, UnixTime};

use super::{
    KeyState, begin, device_paused, from_db, hub_clock, is_new, key_state, missing_account,
    signer_ended, signer_too_new, to_db, unpublished,
};
use crate::env::Env;
use crate::error::{Code, Failure, Place};

const DAY: u64 = 86_400;

/// Most openers in a list that a new device sends: the last four places stay
/// for a device that is not new.
const MOST_FROM_NEW_DEVICE: usize = 12;

/// A list with the copies that came with it, before any check.
pub(crate) struct NewList {
    pub(crate) list: SignedOpeners,
    pub(crate) shares: Vec<OpenerShare>,
}

/// What the hub itself knows of an opener.
pub(crate) struct TakenOpener {
    pub(crate) opener: Vec<u8>,
    pub(crate) taken_on: u64,
    pub(crate) taken_by: Vec<u8>,
    pub(crate) first_opened_on: Option<u64>,
}

fn malformed(detail: &str) -> Failure {
    Failure::refuse(Code::Malformed, Place::Content, detail)
}

fn not_found() -> Failure {
    Failure::refuse(
        Code::OpenerNotFound,
        Place::Content,
        "No account has this opener.",
    )
}

/// The last list of `account`, as received.
pub(crate) async fn list(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Option<Vec<u8>>, Failure> {
    Ok(
        sqlx::query_scalar("SELECT envelope FROM identity.opener_lists WHERE account = $1")
            .bind(&account.as_bytes()[..])
            .fetch_optional(conn)
            .await?,
    )
}

type NoteRow = (Vec<u8>, i64, Vec<u8>, Option<i64>);

/// What the hub noted of each opener of `account`, in the order of the list.
pub(crate) async fn taken(
    conn: &mut PgConnection,
    account: &AccountId,
) -> Result<Vec<TakenOpener>, Failure> {
    let rows: Vec<NoteRow> = sqlx::query_as(
        "SELECT opener, taken_on, taken_by, first_opened_on FROM identity.openers
         WHERE account = $1 ORDER BY opener",
    )
    .bind(&account.as_bytes()[..])
    .fetch_all(conn)
    .await?;
    let taken = rows.into_iter().map(|(opener, on, taken_by, opened)| {
        Ok(TakenOpener {
            opener,
            taken_on: from_db(on)?,
            taken_by,
            first_opened_on: opened.map(from_db).transpose()?,
        })
    });
    taken.collect()
}

/// The account of `opener`, the copy that is sealed to it and the list.
pub(crate) async fn find(
    pool: &PgPool,
    opener: &KeyId,
) -> Result<(Vec<u8>, Vec<u8>, Vec<u8>), Failure> {
    let found = sqlx::query_as(
        "SELECT o.account, o.share, l.envelope
         FROM identity.openers o JOIN identity.opener_lists l ON l.account = o.account
         WHERE o.opener = $1",
    )
    .bind(&opener.as_bytes()[..])
    .fetch_optional(pool)
    .await?;
    found.ok_or_else(not_found)
}

/// Notes that `opener` of `account` opened its copy today. An earlier day stays.
pub(crate) async fn note_opened(
    pool: &PgPool,
    account: &AccountId,
    opener: &KeyId,
    env: &Env,
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    let clock = hub_clock(&mut tx, env).await?;
    note(&mut tx, account, opener, clock).await?;
    tx.commit().await?;
    Ok(())
}

async fn note(
    conn: &mut PgConnection,
    account: &AccountId,
    opener: &KeyId,
    clock: UnixTime,
) -> Result<(), Failure> {
    let noted = sqlx::query(
        "UPDATE identity.openers SET first_opened_on = COALESCE(first_opened_on, $3)
         WHERE opener = $1 AND account = $2",
    )
    .bind(&opener.as_bytes()[..])
    .bind(&account.as_bytes()[..])
    .bind(day(clock)?)
    .execute(conn)
    .await?;
    if noted.rows_affected() == 0 {
        return Err(not_found());
    }
    Ok(())
}

fn day(clock: UnixTime) -> Result<i64, Failure> {
    to_db(clock.as_secs() / DAY)
}

/// The last list of `account`, verified again with `root_key`, its current one.
async fn held(
    conn: &mut PgConnection,
    account: &AccountId,
    root_key: &VerifyingKey,
    audience: &Audience,
    clock: UnixTime,
) -> Result<Option<VerifiedOpeners>, Failure> {
    let stored = list(conn, account).await?;
    let verified = stored.map(|envelope| {
        SignedOpeners::from_bytes(&envelope)
            .and_then(|list| list.verify(root_key, account, audience, None, clock))
            .map_err(|_| Failure::Internal("a stored list of openers does not verify"))
    });
    verified.transpose()
}

/// Verifies `new` as the list with this `number` of `root_key`.
fn verified(
    new: &NewList,
    number: Option<u32>,
    account: &AccountId,
    root_key: &VerifyingKey,
    audience: &Audience,
    clock: UnixTime,
) -> Result<VerifiedOpeners, Failure> {
    let list = (new.list)
        .verify(root_key, account, audience, None, clock)
        .map_err(|err| Failure::protocol(err, Place::Content, "list of openers"))?;
    if Some(list.contents().number()) != number {
        return Err(Failure::refuse(
            Code::BrokenChain,
            Place::Content,
            "The number of the list is not the next one of this root key.",
        ));
    }
    Ok(list)
}

/// Checks that each share is for an opener of `list` and says that it carries
/// the root key `signer`, and that there is one for each of `needed`. What is
/// sealed in a share the hub cannot see.
fn check_shares(
    list: &VerifiedOpeners,
    shares: &[OpenerShare],
    needed: &[ContentHash],
) -> Result<(), Failure> {
    let mut given = HashSet::new();
    for share in shares {
        if share.account() != list.contents().account() || share.key_id() != list.signer() {
            return Err(Failure::refuse(
                Code::WrongAccount,
                Place::Content,
                "A share names another account or another root key than the list.",
            ));
        }
        if list.contents().entry(&share.recipient()).is_none() {
            return Err(malformed(
                "A share is for an opener that is not in the list.",
            ));
        }
        if !given.insert(*share.recipient().as_bytes()) {
            return Err(malformed("Two shares are for the same opener."));
        }
    }
    if needed
        .iter()
        .all(|opener| given.contains(opener.as_bytes()))
    {
        Ok(())
    } else {
        Err(malformed("An opener that needs a share has none."))
    }
}

/// The entries of `list` that `before` does not have byte for byte.
fn new_entries<'a>(
    list: &'a Openers,
    before: Option<&'a Openers>,
) -> impl Iterator<Item = &'a OpenerEntry> {
    let known = before.map_or(&[][..], Openers::entries);
    let entries = list.entries().iter();
    entries.filter(|entry| !known.contains(entry))
}

/// The openers of `list` whose entry `before` does not have byte for byte.
fn added(list: &Openers, before: Option<&Openers>) -> Vec<ContentHash> {
    new_entries(list, before)
        .map(OpenerEntry::public_key_hash)
        .collect()
}

/// Checks that each entry that is new in `list` names the root key that signed
/// it. One over another root key may never open the account (section 21.5), and
/// the person would hear of it when they need it.
fn check_tags(list: &VerifiedOpeners, before: Option<&Openers>) -> Result<(), Failure> {
    let own = list.signer();
    if new_entries(list.contents(), before).all(|entry| entry.tagged_root_key() == own) {
        return Ok(());
    }
    Err(Failure::refuse(
        Code::OpenerMismatch,
        Place::Content,
        "A new opener in the list was made for another root key than the one that signs it.",
    ))
}

/// Takes the next list of the caller's account, with a copy for each opener
/// that is new in it (section 21.6). A repeat of the last one succeeds and
/// changes nothing.
///
/// Publishes [`ws_core::AccountKeysChanged`] if an opener came or went.
pub(crate) async fn put(
    pool: &PgPool,
    caller: &Caller,
    audience: &Audience,
    new: &NewList,
    env: &Env,
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    let (root_key, clock) = lock_for(&mut tx, caller, env).await?;
    let checked = check_put(&mut tx, caller, &root_key, audience, new, clock).await;
    let next = match checked {
        Ok(next) => next,
        // A refusal goes by the reading of the clock, so the reading stays.
        Err(refusal) => {
            tx.commit().await?;
            return Err(refusal);
        }
    };
    if let Some((next, changes)) = next {
        next.write(&mut tx, &caller.key_id(), clock).await?;
        if changes {
            let told = ws_core::AccountKeysChanged::new(&caller.account(), &caller.key_id());
            ws_core::publish(&mut tx, &told)
                .await
                .map_err(unpublished)?;
        }
    }
    tx.commit().await?;
    Ok(())
}

/// Holds the account and the device key of `caller` until `tx` ends. Returns
/// the account's root key and the hub clock.
pub(super) async fn lock_for(
    tx: &mut Transaction<'_, Postgres>,
    caller: &Caller,
    env: &Env,
) -> Result<(VerifyingKey, UnixTime), Failure> {
    let account = caller.account();
    let root_key: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT root_key FROM identity.accounts WHERE account = $1 FOR NO KEY UPDATE",
    )
    .bind(&account.as_bytes()[..])
    .fetch_optional(&mut **tx)
    .await?;
    let Some(root_key) = root_key else {
        return Err(missing_account(tx, &account).await?);
    };
    let root_key = VerifyingKey::from_bytes(&root_key)
        .map_err(|_| Failure::Internal("a stored key does not parse"))?;
    // Its revocation takes the same row, so it comes before this or after it.
    sqlx::query("SELECT 1 FROM identity.device_keys WHERE key_id = $1 FOR SHARE")
        .bind(&caller.key_id().as_bytes()[..])
        .execute(&mut **tx)
        .await?;
    Ok((root_key, hub_clock(tx, env).await?))
}

/// Refuses a device that somebody ended or paused since it signed the request.
/// The caller holds its row.
pub(super) async fn check_acts(
    conn: &mut PgConnection,
    signer: &KeyId,
    clock: UnixTime,
) -> Result<(), Failure> {
    match key_state(conn, signer, clock).await? {
        KeyState::Acts => Ok(()),
        KeyState::Paused => Err(device_paused()),
        KeyState::Revoked => Err(signer_ended()),
    }
}

/// Checks the list that [`put`] takes, and says whether an opener comes or
/// goes. `None` for a repeat of the last one.
async fn check_put<'a>(
    conn: &mut PgConnection,
    caller: &Caller,
    root_key: &VerifyingKey,
    audience: &Audience,
    new: &'a NewList,
    clock: UnixTime,
) -> Result<Option<(NextOpeners<'a>, bool)>, Failure> {
    let (account, signer) = (caller.account(), caller.key_id());
    check_acts(conn, &signer, clock).await?;
    let held = held(conn, &account, root_key, audience, clock).await?;
    if held
        .as_ref()
        .is_some_and(|held| held.as_bytes() == new.list.as_bytes())
    {
        return Ok(None);
    }
    let before = held.as_ref().map(VerifiedOpeners::contents);
    let number = before.map_or(Some(1), |list| list.number().checked_add(1));
    let list = verified(new, number, &account, root_key, audience, clock)?;
    let added = added(list.contents(), before);
    if is_new(conn, &signer, clock).await? {
        let keeps = before.is_none_or(|before| list.contents().added_since(before).is_some());
        let few = list.contents().entries().len() <= MOST_FROM_NEW_DEVICE;
        let only_new = (new.shares.iter()).all(|share| added.contains(&share.recipient()));
        if !keeps || !few || !only_new || added.is_empty() {
            return Err(signer_too_new());
        }
    }
    check_tags(&list, before)?;
    check_shares(&list, &new.shares, &added)?;
    let went =
        before.is_some_and(|before| before.entries().len() > list.contents().entries().len());
    let changes = went || !added.is_empty();
    let next = NextOpeners {
        before: held,
        list,
        shares: &new.shares,
        opened: None,
    };
    Ok(Some((next, changes)))
}

/// A list that is checked and not written yet, with the one before it.
pub(crate) struct NextOpeners<'a> {
    before: Option<VerifiedOpeners>,
    list: VerifiedOpeners,
    shares: &'a [OpenerShare],
    /// The one that opened its copy before the list was sent.
    opened: Option<&'a KeyId>,
}

/// Checks the openers that come with the change from `old` to `new` root key:
/// the first list of the new one, and a copy for each opener in it. Without a
/// list the change is refused if the account has one, because nobody could sign
/// in with an opener any more. `opened` has to be an opener of the list.
pub(super) async fn check_change<'a>(
    conn: &mut PgConnection,
    account: &AccountId,
    (old, new): (&VerifyingKey, &VerifyingKey),
    audience: &Audience,
    (openers, opened): (Option<&'a NewList>, Option<&'a KeyId>),
    clock: UnixTime,
) -> Result<Option<NextOpeners<'a>>, Failure> {
    let before = held(conn, account, old, audience, clock).await?;
    let not_listed = || malformed("The opener that opened its copy is not in the list.");
    let Some(openers) = openers else {
        if opened.is_some() {
            return Err(not_listed());
        }
        return match before {
            None => Ok(None),
            Some(_) => Err(Failure::refuse(
                Code::OpenersMissing,
                Place::Content,
                "The account has openers. The change has to come with the list that follows, \
                 signed by the new root key.",
            )),
        };
    };
    let next = check_first(account, new, audience, openers, before, clock)?;
    let entries = next.list.contents().entries();
    let is_listed = |opener: &KeyId| {
        (entries.iter()).any(|entry| entry.public_key_hash().as_bytes() == opener.as_bytes())
    };
    if !opened.is_none_or(is_listed) {
        return Err(not_listed());
    }
    Ok(Some(NextOpeners { opened, ..next }))
}

/// Checks the first list of the root key `new`, which follows `before` or no
/// list, and a copy for each opener in it.
pub(super) fn check_first<'a>(
    account: &AccountId,
    new: &VerifyingKey,
    audience: &Audience,
    openers: &'a NewList,
    before: Option<VerifiedOpeners>,
    clock: UnixTime,
) -> Result<NextOpeners<'a>, Failure> {
    let list = verified(openers, Some(1), account, new, audience, clock)?;
    check_tags(&list, before.as_ref().map(VerifiedOpeners::contents))?;
    let all = added(list.contents(), None);
    check_shares(&list, &openers.shares, &all)?;
    Ok(NextOpeners {
        before,
        list,
        shares: &openers.shares,
        opened: None,
    })
}

/// Deletes the openers of `account`, with their copies and what new devices
/// asked for. The caller holds the account's row.
pub(super) async fn end_all(conn: &mut PgConnection, account: &AccountId) -> Result<(), Failure> {
    for statement in [
        "DELETE FROM identity.openers WHERE account = $1",
        "DELETE FROM identity.opener_lists WHERE account = $1",
        "DELETE FROM identity.opener_requests WHERE account = $1",
    ] {
        sqlx::query(statement)
            .bind(&account.as_bytes()[..])
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

impl NextOpeners<'_> {
    /// Writes the list, which came in a request of `signer`.
    pub(super) async fn write(
        &self,
        tx: &mut Transaction<'_, Postgres>,
        signer: &KeyId,
        clock: UnixTime,
    ) -> Result<(), Failure> {
        let before = self.before.as_ref().map(VerifiedOpeners::contents);
        write(tx, before, &self.list, self.shares, signer, clock).await?;
        match self.opened {
            Some(opener) => note(tx, &self.list.contents().account(), opener, clock).await,
            None => Ok(()),
        }
    }
}

/// Stores the checked `list` in place of `before`. An entry that stays keeps
/// what the hub noted of it. One that changed is another opener with the same
/// key: the hub takes it today.
async fn write(
    tx: &mut Transaction<'_, Postgres>,
    before: Option<&Openers>,
    list: &VerifiedOpeners,
    shares: &[OpenerShare],
    signer: &KeyId,
    clock: UnixTime,
) -> Result<(), Failure> {
    let account = list.contents().account();
    let bytes = &account.as_bytes()[..];
    let added = added(list.contents(), before);
    let (today, signer) = (day(clock)?, &signer.as_bytes()[..]);
    sqlx::query(
        "INSERT INTO identity.opener_lists (account, envelope) VALUES ($1, $2)
         ON CONFLICT (account) DO UPDATE SET envelope = excluded.envelope",
    )
    .bind(bytes)
    .bind(list.as_bytes())
    .execute(&mut **tx)
    .await?;
    let entries = list.contents().entries().iter();
    let openers: Vec<ContentHash> = entries.map(|entry| entry.public_key_hash()).collect();
    let stay = openers.iter().filter(|opener| !added.contains(opener));
    let stay: Vec<Vec<u8>> = stay.map(|opener| opener.as_bytes().to_vec()).collect();
    sqlx::query("DELETE FROM identity.openers WHERE account = $1 AND opener <> ALL($2)")
        .bind(bytes)
        .bind(&stay)
        .execute(&mut **tx)
        .await?;
    for opener in &openers {
        let Some(share) = shares.iter().find(|share| share.recipient() == *opener) else {
            continue;
        };
        let written = sqlx::query(
            "INSERT INTO identity.openers AS held (opener, account, share, taken_on, taken_by)
             VALUES ($1, $2, $3, $4, $5)
             ON CONFLICT (opener) DO UPDATE SET share = excluded.share
             WHERE held.account = excluded.account",
        )
        .bind(&opener.as_bytes()[..])
        .bind(bytes)
        .bind(share.as_bytes())
        .bind(today)
        .bind(signer)
        .execute(&mut **tx)
        .await?;
        if written.rows_affected() == 0 {
            return Err(Failure::refuse(
                Code::OpenerInUse,
                Place::Content,
                "An opener of the list is an opener of another account.",
            ));
        }
    }
    // Somebody agreed to these.
    let listed: Vec<&[u8]> = openers
        .iter()
        .map(|opener| &opener.as_bytes()[..])
        .collect();
    sqlx::query("DELETE FROM identity.opener_requests WHERE account = $1 AND opener = ANY($2)")
        .bind(bytes)
        .bind(&listed)
        .execute(&mut **tx)
        .await?;
    Ok(())
}
