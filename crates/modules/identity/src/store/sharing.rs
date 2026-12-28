//! Receiving keys, and the keys of an organisation that are sealed to them:
//! sections 20.3 and 20.4 of `docs/protocol/identity.md`.
//!
//! [`put_share`] holds the accounts, the organisation's row and the device's
//! row until it commits. Whatever ends a share locks one of them first, so no
//! share outlives what it rests on, but for one: a closing does not lock a
//! device enrolled while it runs, so a share for that device can stay. Nobody
//! can fetch it while the account is closed. [`delete_shares`] takes the rows
//! of `key_shares` in one order.

use sqlx::{PgConnection, PgPool};
use ws_core::{ActingRole, AppState, Caller, KeyShared, hex, may_act};
use ws_crypto::{ContentHash, VerifyingKey};
use ws_protocol::identity::{KeyShare, SharedKey, SignedReceivingKey};
use ws_protocol::post::KeyStatus;
use ws_protocol::{AccountId, KeyId, UnixTime};

use super::organisations::{NO_ROLES, lookup_failure};
use super::{
    KeyState, account_id, begin, from_db, is_new, key_id, key_state, lock_key_standing,
    peek_hub_clock, signer_ended, to_db, unpublished,
};
use crate::env::Env;
use crate::error::{Code, Failure, Place};

/// How many devices one page lists: each has an envelope of 5 KB.
pub(crate) const RECIPIENT_PAGE: i64 = 20;

const DAY: u64 = 86_400;

/// Every key of an organisation that is shared.
pub(crate) const BOTH: &[SharedKey] = &[SharedKey::Voice, SharedKey::Root];

/// The number of a kind of key in `key_shares`, as in a share.
const fn number(kind: SharedKey) -> i16 {
    match kind {
        SharedKey::Voice => 1,
        SharedKey::Root => 2,
    }
}

/// How a share names the receiving key of `device`, whose row the caller holds,
/// or `None` without one.
async fn recipient(
    conn: &mut PgConnection,
    device: &KeyId,
    env: &Env,
) -> Result<Option<ContentHash>, Failure> {
    let stored: Option<(Vec<u8>, Vec<u8>, Vec<u8>)> = sqlx::query_as(
        "SELECT d.account, d.device_key, r.envelope
         FROM identity.receiving_keys r JOIN identity.device_keys d ON d.key_id = r.key_id
         WHERE r.key_id = $1",
    )
    .bind(&device.as_bytes()[..])
    .fetch_optional(conn)
    .await?;
    let Some((account, device_key, envelope)) = stored else {
        return Ok(None);
    };
    let device_key = VerifyingKey::from_bytes(&device_key)
        .map_err(|_| Failure::Internal("a stored key does not parse"))?;
    let account = account_id(&account)?;
    let verified = SignedReceivingKey::from_bytes(&envelope)
        .and_then(|signed| signed.verify(&device_key, &account, KeyStatus::Active, env.now()))
        .map_err(|_| Failure::Internal("a stored receiving key does not verify"))?;
    let key = verified.contents().key().as_bytes();
    Ok(Some(ContentHash::of(key)))
}

/// Stores the receiving key that the caller's device signed, in place of the
/// one before. What was sealed to another key goes: the device cannot open it
/// any more. The rows stay, because the device may still have the keys.
pub(crate) async fn put_receiving_key(
    pool: &PgPool,
    caller: &Caller,
    envelope: &[u8],
    env: &Env,
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    let (account, device) = (caller.account(), caller.key_id());
    let id = &device.as_bytes()[..];
    // Exclusive, so that nobody seals to the old key meanwhile.
    let device_key: Option<Vec<u8>> = sqlx::query_scalar(
        "SELECT device_key FROM identity.device_keys
         WHERE key_id = $1 AND account = $2 FOR NO KEY UPDATE",
    )
    .bind(id)
    .bind(&account.as_bytes()[..])
    .fetch_optional(&mut *tx)
    .await?;
    let device_key = device_key.ok_or_else(signer_ended)?;
    // The clock tells a paused key from one whose revocation is due, and neither
    // acts. So nothing here rests on the reading, and it is not stored.
    let clock = peek_hub_clock(&mut tx, env).await?;
    if key_state(&mut tx, &device, clock).await? != KeyState::Acts {
        return Err(signer_ended());
    }
    let device_key = VerifyingKey::from_bytes(&device_key)
        .map_err(|_| Failure::Internal("a stored key does not parse"))?;
    SignedReceivingKey::from_bytes(envelope)
        .and_then(|signed| signed.verify(&device_key, &account, KeyStatus::Active, env.now()))
        .map_err(|err| Failure::protocol(err, Place::Content, "receiving key"))?;
    let before = recipient(&mut tx, &device, env).await?;
    sqlx::query(
        "INSERT INTO identity.receiving_keys (key_id, envelope) VALUES ($1, $2)
         ON CONFLICT (key_id) DO UPDATE SET envelope = EXCLUDED.envelope",
    )
    .bind(id)
    .bind(envelope)
    .execute(&mut *tx)
    .await?;
    if recipient(&mut tx, &device, env).await? != before {
        lock_shares(&mut tx, &[id.to_vec()]).await?;
        sqlx::query("UPDATE identity.key_shares SET share = NULL WHERE device = $1")
            .bind(id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    Ok(())
}

type RecipientRow = (Vec<u8>, Vec<u8>, i64, Vec<u8>, Vec<i16>);

/// A device that may receive a share.
pub(crate) struct Recipient {
    pub(crate) account: Vec<u8>,
    pub(crate) key_id: Vec<u8>,
    pub(crate) recorded_at: u64,
    /// Its receiving key, as it signed it.
    pub(crate) envelope: Vec<u8>,
    /// The kinds of the shares it has, as in a share.
    pub(crate) shares: Vec<i16>,
}

/// The devices of `accounts` that may receive a key of `organisation`: with a
/// receiving key, neither ended nor paused, of a person who is neither
/// suspended nor closed. One page in the order of their key ids, after `after`,
/// or the device `only`.
pub(crate) async fn recipients(
    conn: &mut PgConnection,
    organisation: &AccountId,
    accounts: &[AccountId],
    after: Option<&KeyId>,
    only: Option<&KeyId>,
    env: &Env,
) -> Result<Vec<Recipient>, Failure> {
    let clock = peek_hub_clock(conn, env).await?;
    let accounts: Vec<Vec<u8>> = accounts.iter().map(|a| a.as_bytes().to_vec()).collect();
    let bytes = |key: &KeyId| key.as_bytes().to_vec();
    let rows: Vec<RecipientRow> = sqlx::query_as(
        "SELECT d.account, d.key_id, d.recorded_at, r.envelope,
                ARRAY(SELECT s.kind FROM identity.key_shares s
                      WHERE s.device = d.key_id AND s.organisation = $1
                        AND s.share IS NOT NULL ORDER BY s.kind)
         FROM identity.receiving_keys r JOIN identity.device_keys d ON d.key_id = r.key_id
         WHERE d.account = ANY($2)
           AND ($3::bytea IS NULL OR d.key_id > $3) AND ($4::bytea IS NULL OR d.key_id = $4)
           AND NOT EXISTS (SELECT 1 FROM identity.waiting_revocations w WHERE w.key_id = d.key_id)
           AND NOT EXISTS (SELECT 1 FROM identity.suspensions p
                           WHERE p.account = d.account AND (p.ends_at IS NULL OR p.ends_at > $5))
         ORDER BY d.key_id LIMIT $6",
    )
    .bind(&organisation.as_bytes()[..])
    .bind(&accounts)
    .bind(after.map(bytes))
    .bind(only.map(bytes))
    .bind(to_db(clock.as_secs())?)
    .bind(RECIPIENT_PAGE)
    .fetch_all(conn)
    .await?;
    let recipient = |(account, key_id, recorded_at, envelope, shares)| {
        Ok(Recipient {
            account,
            key_id,
            recorded_at: from_db(recorded_at)?,
            envelope,
            shares,
        })
    };
    rows.into_iter().map(recipient).collect()
}

/// The key ids of the current voice key of `organisation`, whose account the
/// caller holds, and of its root key.
pub(crate) async fn current_keys(
    conn: &mut PgConnection,
    organisation: &AccountId,
) -> Result<(KeyId, KeyId), Failure> {
    let (voice, root): (Vec<u8>, Vec<u8>) = sqlx::query_as(
        "SELECT voice_key, root_key FROM identity.accounts
         WHERE account = $1 AND voice_key IS NOT NULL",
    )
    .bind(&organisation.as_bytes()[..])
    .fetch_one(conn)
    .await?;
    let root = VerifyingKey::from_bytes(&root)
        .map_err(|_| Failure::Internal("a stored key does not parse"))?;
    Ok((key_id(&voice)?, KeyId::of(&root)))
}

/// The key ids of the voice keys of `organisation` that no root key change
/// ended, in hex.
pub(crate) async fn open_voice_keys(
    conn: &mut PgConnection,
    organisation: &AccountId,
) -> Result<Vec<String>, Failure> {
    Ok(sqlx::query_scalar(
        "SELECT encode(key_id, 'hex') FROM identity.device_keys
         WHERE account = $1 AND left_out IS NULL ORDER BY key_id",
    )
    .bind(&organisation.as_bytes()[..])
    .fetch_all(conn)
    .await?)
}

/// Stores `share` for `device`, in place of an earlier one of the same key. An
/// admin or owner passes on the voice key, to whoever publishes in the voice,
/// and an owner the root key, to an owner. Tells the owners and admins when a new
/// device gets a key it had no share of.
pub(crate) async fn put_share(
    state: &AppState,
    caller: &Caller,
    device: &KeyId,
    share: &KeyShare,
    env: &Env,
) -> Result<(), Failure> {
    let refuse = |code, detail| Err(Failure::refuse(code, Place::Content, detail));
    let not_a_recipient = "The device may not receive this key now, or has another receiving key.";
    let id = &device.as_bytes()[..];
    let mut tx = begin(state.pool()).await?;
    // A key id never changes its account, so this needs no lock.
    let person: Option<Vec<u8>> =
        sqlx::query_scalar("SELECT account FROM identity.device_keys WHERE key_id = $1")
            .bind(id)
            .fetch_optional(&mut *tx)
            .await?;
    let person: Vec<AccountId> = person
        .iter()
        .map(|p| account_id(p))
        .collect::<Result<_, _>>()?;
    let organisation = share.organisation();
    let (gives, receives) = match share.kind() {
        SharedKey::Voice => (ActingRole::Admin, ActingRole::Editor),
        SharedKey::Root => (ActingRole::Owner, ActingRole::Owner),
    };
    let me = &caller.account();
    let allowed = may_act(state, &mut tx, me, &organisation, gives, &person).await;
    if !allowed.map_err(lookup_failure)? {
        return refuse(
            Code::OrganisationNotFound,
            "The caller may not share this key of an organisation with this id.",
        );
    }
    let (voice_key, root_key) = current_keys(&mut tx, &organisation).await?;
    match share.kind() {
        SharedKey::Voice if share.key_id() != voice_key => {
            return refuse(
                Code::VoiceKeyReplaced,
                "The share does not name the current voice key.",
            );
        }
        SharedKey::Root if share.key_id() != root_key => {
            return refuse(
                Code::WrongAccount,
                "The share does not name the root key of the organisation.",
            );
        }
        SharedKey::Voice | SharedKey::Root => {}
    }
    let Some(person) = person.first() else {
        return refuse(Code::NotARecipient, not_a_recipient);
    };
    let acts_for = state.acts_for().ok_or(Failure::Internal(NO_ROLES))?;
    let holds = acts_for.holds_role(&mut tx, person, &organisation, receives);
    if !holds.await.map_err(lookup_failure)? {
        return refuse(Code::NotARecipient, not_a_recipient);
    }
    lock_key_standing(&mut tx, device, env).await?;
    let person = std::slice::from_ref(person);
    let found = recipients(&mut tx, &organisation, person, None, Some(device), env).await?;
    let names = Some(share.recipient());
    if found.is_empty() || recipient(&mut tx, device, env).await? != names {
        return refuse(Code::NotARecipient, not_a_recipient);
    }
    let clock = peek_hub_clock(&mut tx, env).await?;
    // Also one that the device could not open counts as had.
    let had: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM identity.key_shares
                        WHERE device = $1 AND organisation = $2 AND kind = $3)",
    )
    .bind(id)
    .bind(&organisation.as_bytes()[..])
    .bind(number(share.kind()))
    .fetch_one(&mut *tx)
    .await?;
    if !had && is_new(&mut tx, device, clock).await? {
        let told = acts_for.holders(&mut tx, &organisation, ActingRole::Admin);
        let told = told.await.map_err(lookup_failure)?;
        let events = told.iter().map(|account| KeyShared {
            organisation: hex(organisation.as_bytes()),
            account: hex(account.as_bytes()),
        });
        ws_core::publish_all(&mut tx, &events.collect::<Vec<_>>())
            .await
            .map_err(unpublished)?;
    }
    sqlx::query(
        "INSERT INTO identity.key_shares (device, organisation, kind, share)
         VALUES ($1, $2, $3, $4)
         ON CONFLICT (device, organisation, kind) DO UPDATE SET share = EXCLUDED.share",
    )
    .bind(id)
    .bind(&organisation.as_bytes()[..])
    .bind(number(share.kind()))
    .bind(share.as_bytes())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// The shares of keys of `organisation` that `device` has, the voice key first.
pub(crate) async fn shares(
    conn: &mut PgConnection,
    device: &KeyId,
    organisation: &AccountId,
) -> Result<Vec<Vec<u8>>, Failure> {
    Ok(sqlx::query_scalar(
        "SELECT share FROM identity.key_shares WHERE device = $1 AND organisation = $2
             AND share IS NOT NULL ORDER BY kind",
    )
    .bind(&device.as_bytes()[..])
    .bind(&organisation.as_bytes()[..])
    .fetch_all(conn)
    .await?)
}

/// Drops the share of the key `shared` of `organisation` that `device` could not
/// open. Its row stays, for [`put_share`] and for a loss. A share names its key
/// in the 32 bytes from offset 22 (section 20.4).
pub(crate) async fn drop_share(
    conn: &mut PgConnection,
    device: &KeyId,
    organisation: &AccountId,
    shared: &KeyId,
) -> Result<(), Failure> {
    sqlx::query(
        "UPDATE identity.key_shares SET share = NULL
         WHERE device = $1 AND organisation = $2 AND substring(share FROM 23 FOR 32) = $3",
    )
    .bind(&device.as_bytes()[..])
    .bind(&organisation.as_bytes()[..])
    .bind(&shared.as_bytes()[..])
    .execute(conn)
    .await?;
    Ok(())
}

/// Since which day the voice key of `organisation` is due to be replaced, or
/// `None` while the hub knows of nobody with a share of it who is gone.
pub(crate) async fn lost_since(
    conn: &mut PgConnection,
    organisation: &AccountId,
) -> Result<Option<u64>, Failure> {
    let since: Option<i64> =
        sqlx::query_scalar("SELECT since FROM identity.voice_losses WHERE organisation = $1")
            .bind(&organisation.as_bytes()[..])
            .fetch_optional(conn)
            .await?;
    since.map(from_db).transpose()
}

/// Forgets the loss of a voice key of `organisation`: the caller replaced the
/// key and deleted its shares, or ends the organisation.
pub(crate) async fn forget_loss(
    conn: &mut PgConnection,
    organisation: &AccountId,
) -> Result<(), Failure> {
    sqlx::query("DELETE FROM identity.voice_losses WHERE organisation = $1")
        .bind(&organisation.as_bytes()[..])
        .execute(conn)
        .await?;
    Ok(())
}

/// Locks the shares for `devices` in the order of [`delete_shares`], for a
/// transaction that deletes them in more than one step.
pub(crate) async fn lock_shares(
    conn: &mut PgConnection,
    devices: &[Vec<u8>],
) -> Result<(), Failure> {
    sqlx::query(
        "SELECT 1 FROM identity.key_shares WHERE device = ANY($1)
         ORDER BY device, organisation, kind FOR UPDATE",
    )
    .bind(devices)
    .execute(conn)
    .await?;
    Ok(())
}

/// Deletes the shares of the keys `kinds`, of `organisation` and for `devices`
/// alone where given, and takes their rows in the order of the primary key. With
/// `lost`, a reading of the hub clock, somebody who may no longer have the keys
/// still knows them, so the voice key of each organisation among them is due to
/// be replaced since that day, or since an earlier loss. The time is the start of
/// the day in UTC: the exact one would match the time at which the hub deleted
/// an account or blocked a device, and so say whose it was.
pub(crate) async fn delete_shares(
    conn: &mut PgConnection,
    organisation: Option<&AccountId>,
    devices: Option<&[Vec<u8>]>,
    kinds: &[SharedKey],
    lost: Option<UnixTime>,
) -> Result<(), Failure> {
    let kinds: Vec<i16> = kinds.iter().map(|kind| number(*kind)).collect();
    sqlx::query(
        "WITH gone AS (
             DELETE FROM identity.key_shares WHERE (device, organisation, kind) IN (
                 SELECT device, organisation, kind FROM identity.key_shares
                 WHERE ($1::bytea IS NULL OR organisation = $1)
                   AND ($2::bytea[] IS NULL OR device = ANY($2)) AND kind = ANY($3)
                 ORDER BY device, organisation, kind FOR UPDATE)
             RETURNING organisation, kind)
         INSERT INTO identity.voice_losses (organisation, since)
         SELECT DISTINCT organisation, $4::bigint FROM gone
         WHERE kind = $5 AND $4 IS NOT NULL ORDER BY organisation
         ON CONFLICT (organisation) DO NOTHING",
    )
    .bind(organisation.map(|id| id.as_bytes().to_vec()))
    .bind(devices)
    .bind(&kinds)
    .bind(lost.map(|at| to_db(at.as_secs() / DAY * DAY)).transpose()?)
    .bind(number(SharedKey::Voice))
    .execute(conn)
    .await?;
    Ok(())
}

/// Deletes the shares of the devices of `person` that `role` does not allow, of
/// `organisation` alone where given. `clock` is a reading of the hub clock.
pub(crate) async fn end_shares(
    conn: &mut PgConnection,
    organisation: Option<&AccountId>,
    person: &AccountId,
    role: ActingRole,
    clock: UnixTime,
) -> Result<(), Failure> {
    let kinds = match role {
        ActingRole::Owner => return Ok(()),
        ActingRole::Admin | ActingRole::Editor => &[SharedKey::Root][..],
        ActingRole::Member => BOTH,
    };
    let devices: Vec<Vec<u8>> =
        sqlx::query_scalar("SELECT key_id FROM identity.device_keys WHERE account = $1")
            .bind(&person.as_bytes()[..])
            .fetch_all(&mut *conn)
            .await?;
    delete_shares(conn, organisation, Some(&devices), kinds, Some(clock)).await
}

/// The device, organisation and kind of each share the hub keeps for `devices`,
/// for the export.
pub(crate) async fn shares_of(
    conn: &mut PgConnection,
    devices: &[Vec<u8>],
) -> Result<Vec<(Vec<u8>, Vec<u8>, i16)>, Failure> {
    Ok(sqlx::query_as(
        "SELECT device, organisation, kind FROM identity.key_shares WHERE device = ANY($1)
         ORDER BY device, organisation, kind",
    )
    .bind(devices)
    .fetch_all(conn)
    .await?)
}
