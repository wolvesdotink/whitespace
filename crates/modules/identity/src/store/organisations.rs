//! The accounts of organisations: section 20 of `docs/protocol/identity.md`.
//!
//! Every transaction here takes [`lock`] first: an advisory lock on the
//! organisation's id, because the account may not exist yet, then the account
//! row `FOR UPDATE` and its device key rows in key id order. The rest follows
//! the order of the parent module.

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{
    ActingRole, ActsFor, Caller, LookupError, OrganisationAccounts, OrganisationFuture, Standing,
};
use ws_crypto::VerifyingKey;
use ws_protocol::identity::{SharedKey, SignedDeviceRevocation, VerifiedRequest};
use ws_protocol::{AccountId, KeyId, UnixTime};

use super::sharing;
use super::{
    Device, KeyState, NewDevice, RESERVATION_LIFETIME_SECS, RevocationKind, account_deleted,
    account_id, add_device, begin, check_dated, check_fresh, conflict_refusal, deleted_at,
    end_keys, erase, from_db, hub_clock, insert_account, insert_device, key_state, load_device,
    lock_hub_clock, lock_keys, lock_standing, peek_hub_clock, record_nonce, refuse_new_signer,
    stamp_device, to_db, unknown_account, unstage_account, unstage_device,
};
use crate::IdentityDirectory;
use crate::env::Env;
use crate::error::{Code, Failure, Place};
use crate::routes::check_root_key;

type Tx = Transaction<'static, Postgres>;

/// The advisory lock class of the account of an organisation.
const ORGANISATION_LOCK_CLASS: i32 = 0x6964_6f72;

/// The hub has no module that knows the roles in organisations.
pub(crate) const NO_ROLES: &str = "nobody says who acts for organisations";

/// An organisation's root key and its current voice key.
struct OrganisationKeys {
    root_key: Vec<u8>,
    voice_key: Vec<u8>,
}

fn refuse<T>(code: Code, detail: &str) -> Result<T, Failure> {
    Err(Failure::refuse(code, Place::Content, detail))
}

/// Locks `organisation` as the module docs say, and returns its keys, or
/// `None` without an account.
async fn lock(tx: &mut Tx, organisation: &AccountId) -> Result<Option<OrganisationKeys>, Failure> {
    let bytes = &organisation.as_bytes()[..];
    sqlx::query("SELECT pg_advisory_xact_lock($1, hashtext(encode($2, 'hex')))")
        .bind(ORGANISATION_LOCK_CLASS)
        .bind(bytes)
        .execute(&mut **tx)
        .await?;
    let row: Option<(Vec<u8>, Option<Vec<u8>>)> = sqlx::query_as(
        "SELECT root_key, voice_key FROM identity.accounts WHERE account = $1 FOR UPDATE",
    )
    .bind(bytes)
    .fetch_optional(&mut **tx)
    .await?;
    lock_keys(tx, organisation).await?;
    match row {
        None => Ok(None),
        Some((root_key, Some(voice_key))) => Ok(Some(OrganisationKeys {
            root_key,
            voice_key,
        })),
        Some((_, None)) => Err(Failure::Internal("an organisation has a person's account")),
    }
}

/// [`lock`], refusing an organisation that ended.
async fn lock_open(
    tx: &mut Tx,
    organisation: &AccountId,
) -> Result<Option<OrganisationKeys>, Failure> {
    let keys = lock(tx, organisation).await?;
    if keys.is_none() && deleted_at(tx, organisation).await?.is_some() {
        return Err(account_deleted());
    }
    Ok(keys)
}

/// Deletes the approvals that expired: nothing else would, for an organisation
/// whose owners ask for no other. Leaves out one that a transaction holds, so
/// it waits for nobody.
pub(crate) async fn delete_expired_approvals(pool: &PgPool, env: &Env) -> Result<(), Failure> {
    let clock = peek_hub_clock(&mut *pool.acquire().await?, env).await?;
    sqlx::query(
        "DELETE FROM identity.voice_approvals WHERE account IN (
             SELECT account FROM identity.voice_approvals WHERE expires_at < $1
             FOR UPDATE SKIP LOCKED)",
    )
    .bind(to_db(clock.as_secs())?)
    .execute(pool)
    .await?;
    Ok(())
}

/// Stores the approval of `key_id` in place of an earlier one. Returns when it
/// ends.
async fn store_approval(
    tx: &mut Tx,
    organisation: &AccountId,
    root_key: &[u8],
    key_id: &KeyId,
    owner: &Caller,
    env: &Env,
) -> Result<UnixTime, Failure> {
    let clock = hub_clock(tx, env).await?;
    let expires_at = clock.saturating_add(RESERVATION_LIFETIME_SECS);
    issue_id(tx, organisation, clock).await?;
    sqlx::query(
        "INSERT INTO identity.voice_approvals
             (account, root_key, key_id, owner, expires_at, device)
         VALUES ($1, $2, $3, $4, $5, $6)
         ON CONFLICT (account) DO UPDATE SET root_key = EXCLUDED.root_key,
             key_id = EXCLUDED.key_id, owner = EXCLUDED.owner, expires_at = EXCLUDED.expires_at,
             device = EXCLUDED.device",
    )
    .bind(&organisation.as_bytes()[..])
    .bind(root_key)
    .bind(&key_id.as_bytes()[..])
    .bind(&owner.account().as_bytes()[..])
    .bind(to_db(expires_at.as_secs())?)
    .bind(&owner.key_id().as_bytes()[..])
    .execute(&mut **tx)
    .await?;
    Ok(expires_at)
}

/// Records the id of an organisation among those no new account gets.
async fn issue_id(tx: &mut Tx, organisation: &AccountId, clock: UnixTime) -> Result<(), Failure> {
    sqlx::query(
        "INSERT INTO identity.account_ids (account, issued_at) VALUES ($1, $2)
         ON CONFLICT DO NOTHING",
    )
    .bind(&organisation.as_bytes()[..])
    .bind(to_db(clock.as_secs())?)
    .execute(&mut **tx)
    .await?;
    Ok(())
}

async fn reserve(
    tx: &mut Tx,
    organisation: &AccountId,
    root_key: &[u8],
    key_id: &KeyId,
    owner: &Caller,
    env: &Env,
) -> Result<UnixTime, Failure> {
    check_root_key(root_key)?;
    if lock_open(tx, organisation).await?.is_some() {
        return refuse(Code::AccountExists, "The organisation has an account.");
    }
    store_approval(tx, organisation, root_key, key_id, owner, env).await
}

async fn approve(
    tx: &mut Tx,
    organisation: &AccountId,
    key_id: &KeyId,
    replaces: &KeyId,
    owner: &Caller,
    env: &Env,
) -> Result<UnixTime, Failure> {
    let keys = lock_open(tx, organisation).await?;
    let keys = keys.ok_or_else(unknown_account)?;
    if keys.voice_key != replaces.as_bytes() {
        return refuse(
            Code::VoiceKeyReplaced,
            "Another voice key took the place of the one this approval names.",
        );
    }
    store_approval(tx, organisation, &keys.root_key, key_id, owner, env).await
}

async fn revoke(
    tx: &mut Tx,
    organisation: &AccountId,
    envelope: &[u8],
    env: &Env,
) -> Result<UnixTime, Failure> {
    let keys = lock_open(tx, organisation).await?;
    let keys = keys.ok_or_else(unknown_account)?;
    let root_key = VerifyingKey::from_bytes(&keys.root_key)
        .map_err(|_| Failure::Internal("a stored key does not parse"))?;
    let verified = SignedDeviceRevocation::from_bytes(envelope)
        .and_then(|signed| signed.verify(&root_key, organisation, env.now()))
        .map_err(|err| Failure::protocol(err, Place::Content, "revocation"))?;
    let revoked = verified.contents().device_key();
    if keys.voice_key == revoked.as_bytes() {
        return refuse(
            Code::LastVoiceKey,
            "This is the current voice key. Another one takes its place first.",
        );
    }
    let clock = hub_clock(tx, env).await?;
    check_dated(verified.contents().signed_at(), clock, "revocation")?;
    let recorded = sqlx::query(
        "INSERT INTO identity.revocations (key_id, kind, envelope, recorded_at)
         SELECT key_id, $3, $4, $5 FROM identity.device_keys WHERE key_id = $1 AND account = $2
         ON CONFLICT (key_id) DO NOTHING",
    )
    .bind(&revoked.as_bytes()[..])
    .bind(&organisation.as_bytes()[..])
    .bind(RevocationKind::DeviceRevocation.as_str())
    .bind(envelope)
    .bind(to_db(clock.as_secs())?)
    .execute(&mut **tx)
    .await?;
    if recorded.rows_affected() == 1 {
        let ended = [revoked.as_bytes().to_vec()];
        let kind = RevocationKind::DeviceRevocation;
        end_keys(tx, organisation, &ended, kind, clock).await?;
    }
    let recorded_at: Option<i64> = sqlx::query_scalar(
        "SELECT r.recorded_at FROM identity.revocations r
         JOIN identity.device_keys d ON d.key_id = r.key_id
         WHERE r.key_id = $1 AND d.account = $2",
    )
    .bind(&revoked.as_bytes()[..])
    .bind(&organisation.as_bytes()[..])
    .fetch_optional(&mut **tx)
    .await?;
    match recorded_at {
        Some(at) => Ok(UnixTime::from_secs(from_db(at)?)),
        None => refuse(
            Code::WrongAccount,
            "The revoked key id is not a voice key of this organisation.",
        ),
    }
}

async fn end(tx: &mut Tx, organisation: &AccountId, env: &Env) -> Result<(), Failure> {
    lock(tx, organisation).await?;
    if deleted_at(tx, organisation).await?.is_some() {
        return Ok(());
    }
    let keys = lock_keys(tx, organisation).await?;
    let clock = lock_hub_clock(tx, env).await?;
    issue_id(tx, organisation, clock).await?;
    erase(tx, organisation, &keys, clock).await
}

/// The root key that signs the certificate of an enrolment for `account`, and
/// whether the account is, or will be, one of an organisation. `None` without
/// an account and an approval.
pub(crate) async fn enrolling(
    pool: &PgPool,
    account: &AccountId,
) -> Result<Option<(Vec<u8>, bool)>, Failure> {
    Ok(sqlx::query_as(
        "SELECT root_key, voice_key IS NOT NULL FROM identity.accounts WHERE account = $1
         UNION ALL
         SELECT root_key, true FROM identity.voice_approvals v WHERE account = $1
             AND NOT EXISTS (SELECT 1 FROM identity.accounts a WHERE a.account = v.account)",
    )
    .bind(&account.as_bytes()[..])
    .fetch_optional(pool)
    .await?)
}

/// Whether `key` is a recorded device key of `account`, revoked ones and
/// voice keys included.
pub(crate) async fn is_recorded<'e>(
    executor: impl sqlx::PgExecutor<'e>,
    account: &AccountId,
    key: &KeyId,
) -> Result<bool, Failure> {
    Ok(sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM identity.device_keys WHERE key_id = $1 AND account = $2)",
    )
    .bind(&key.as_bytes()[..])
    .bind(&account.as_bytes()[..])
    .fetch_one(executor)
    .await?)
}

fn not_approved<T>() -> Result<T, Failure> {
    refuse(
        Code::NotApproved,
        "No owner of the organisation approved this voice key, or the approval ended.",
    )
}

/// Records the voice key `device` of `organisation` and accepts `request`,
/// the enrolment request that it signed, as section 20.2 says. The first one
/// creates the account with `root_key`, which signed the certificate. A key
/// that is recorded already is a retry, see [`add_device`].
///
/// A refusal leaves nothing behind but the hub clock reading it acted on. The
/// approval stays until it ends, so the owner's app can try again.
pub(crate) async fn enrol(
    pool: &PgPool,
    acts_for: Option<&dyn ActsFor>,
    organisation: &AccountId,
    root_key: &[u8],
    device: &NewDevice<'_>,
    request: &VerifiedRequest,
    env: &Env,
) -> Result<(Device, bool), Failure> {
    let mut tx = begin(pool).await?;
    let first = lock_open(&mut tx, organisation).await?.is_none();
    if is_recorded(&mut *tx, organisation, &device.key_id).await? {
        drop(tx);
        return add_device(pool, organisation, root_key, device, request, env).await;
    }
    let approval: Option<(Vec<u8>, i64, [u8; 32])> = sqlx::query_as(
        "SELECT owner, expires_at, device FROM identity.voice_approvals
         WHERE account = $1 AND root_key = $2 AND key_id = $3",
    )
    .bind(&organisation.as_bytes()[..])
    .bind(root_key)
    .bind(&device.key_id.as_bytes()[..])
    .fetch_optional(&mut *tx)
    .await?;
    let Some((owner, expires_at, approver)) = approval else {
        return not_approved();
    };
    let owner = account_id(&owner)?;
    let expires_at = UnixTime::from_secs(from_db(expires_at)?);
    // Without the owner's lock their role could outlive their account.
    let standing = lock_standing(&mut tx, std::slice::from_ref(&owner)).await?;
    // Its revocation takes the same row, so it comes before this enrolment or
    // after it.
    let approver = KeyId::from_bytes(approver);
    let device_row = "SELECT 1 FROM identity.device_keys WHERE key_id = $1 FOR SHARE";
    let device_row = sqlx::query(device_row).bind(&approver.as_bytes()[..]);
    let known = device_row.fetch_optional(&mut *tx).await?.is_some();
    let acts_for = acts_for.ok_or(Failure::Internal(NO_ROLES))?;
    if !known
        || standing != [Standing::Active]
        || !acts_for
            .acts_for(&mut tx, &owner, organisation, ActingRole::Owner)
            .await
            .map_err(lookup_failure)?
    {
        return not_approved();
    }

    if first {
        insert_account(&mut tx, organisation, root_key, &device.key_id).await?;
    }
    let refusal = match insert_device(&mut tx, organisation, device, env).await? {
        Err(conflict) => Some(conflict_refusal(&conflict)),
        Ok(()) => {
            let clock = hub_clock(&mut tx, env).await?;
            let approver = key_state(&mut tx, &approver, clock).await?;
            let checked = if clock > expires_at || approver != KeyState::Acts {
                not_approved()
            } else {
                check_dated(device.issued_at, clock, "certificate")
                    .and_then(|()| check_fresh(request, clock))
            };
            match checked {
                Ok(()) => {
                    make_current(&mut tx, organisation, &device.key_id, clock).await?;
                    // The key is new, so its first nonce cannot be a replay.
                    record_nonce(&mut tx, request, clock).await??;
                    None
                }
                Err(refusal) => {
                    unstage_device(&mut tx, &device.key_id).await?;
                    Some(refusal)
                }
            }
        }
    };
    if let Some(refusal) = refusal {
        if first {
            unstage_account(&mut tx, organisation).await?;
        }
        tx.commit().await?;
        return Err(refusal);
    }
    let recorded = load_device(&mut tx, &device.key_id).await?;
    tx.commit().await?;
    Ok((recorded, true))
}

/// Makes the staged `key` the current voice key, uses up its approval and
/// deletes the shares of the key before it. Of an account staged beside it, also
/// records when the hub created it.
async fn make_current(
    tx: &mut Tx,
    organisation: &AccountId,
    key: &KeyId,
    clock: UnixTime,
) -> Result<(), Failure> {
    stamp_device(tx, key, clock).await?;
    sqlx::query(
        "UPDATE identity.accounts SET voice_key = $2,
             recorded_at = CASE WHEN creation_key_id = $2 THEN $3 ELSE recorded_at END
         WHERE account = $1",
    )
    .bind(&organisation.as_bytes()[..])
    .bind(&key.as_bytes()[..])
    .bind(to_db(clock.as_secs())?)
    .execute(&mut **tx)
    .await?;
    sqlx::query("DELETE FROM identity.voice_approvals WHERE account = $1")
        .bind(&organisation.as_bytes()[..])
        .execute(&mut **tx)
        .await?;
    let voice = &[SharedKey::Voice];
    sharing::delete_shares(tx, Some(organisation), None, voice, None).await?;
    // Last: whoever records a loss of the old key holds a share of it first.
    sharing::forget_loss(tx, organisation).await
}

pub(crate) fn lookup_failure(error: LookupError) -> Failure {
    match error {
        LookupError::Database(err) => Failure::Database(err),
        LookupError::Internal(what) => Failure::Internal(what),
        LookupError::HubKeyUnusable(_) | LookupError::Busy => {
            Failure::Internal("the lookup of a role gave no answer")
        }
    }
}

impl OrganisationAccounts for IdentityDirectory {
    fn refuse_new_device<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        device: KeyId,
    ) -> OrganisationFuture<'a, ()> {
        Box::pin(async move { Ok(refuse_new_signer(conn, &device, self.env()).await?) })
    }

    fn lock_organisation<'a>(
        &'a self,
        tx: &'a mut Tx,
        organisation: &'a AccountId,
    ) -> OrganisationFuture<'a, ()> {
        Box::pin(async move { Ok(lock(tx, organisation).await.map(drop)?) })
    }

    fn reserve<'a>(
        &'a self,
        tx: &'a mut Tx,
        organisation: &'a AccountId,
        root_key: &'a [u8],
        key_id: KeyId,
        owner: &'a Caller,
    ) -> OrganisationFuture<'a, UnixTime> {
        let env = self.env();
        Box::pin(async move { Ok(reserve(tx, organisation, root_key, &key_id, owner, env).await?) })
    }

    fn approve<'a>(
        &'a self,
        tx: &'a mut Tx,
        organisation: &'a AccountId,
        key_id: KeyId,
        replaces: KeyId,
        owner: &'a Caller,
    ) -> OrganisationFuture<'a, UnixTime> {
        let env = self.env();
        Box::pin(
            async move { Ok(approve(tx, organisation, &key_id, &replaces, owner, env).await?) },
        )
    }

    fn revoke<'a>(
        &'a self,
        tx: &'a mut Tx,
        organisation: &'a AccountId,
        envelope: &'a [u8],
    ) -> OrganisationFuture<'a, UnixTime> {
        Box::pin(async move { Ok(revoke(tx, organisation, envelope, self.env()).await?) })
    }

    fn end<'a>(
        &'a self,
        tx: &'a mut Tx,
        organisation: &'a AccountId,
    ) -> OrganisationFuture<'a, ()> {
        Box::pin(async move { Ok(end(tx, organisation, self.env()).await?) })
    }

    fn end_shares<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        organisation: &'a AccountId,
        person: &'a AccountId,
        role: ActingRole,
    ) -> OrganisationFuture<'a, ()> {
        Box::pin(async move {
            // The time shows to the owners and decides nothing, so a peek does.
            let clock = peek_hub_clock(conn, self.env()).await?;
            Ok(sharing::end_shares(conn, Some(organisation), person, role, clock).await?)
        })
    }
}
