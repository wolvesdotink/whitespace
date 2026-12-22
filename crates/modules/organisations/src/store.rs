//! The module's records: organisations and their memberships.
//!
//! Every transaction that writes runs at `READ COMMITTED`, set explicitly
//! by [`begin`]. Every read runs in a `REPEATABLE READ READ ONLY`
//! transaction, set by [`begin_read`], so a read that takes more than one
//! query sees one snapshot.

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::{AccountStanding, BlockCheck};
use ws_protocol::AccountId;

use crate::error::{Code, Failure};
use crate::text;

/// How many organisations one account may own at most: 10. A promotion
/// by the deletion handler can take it above.
pub const OWNER_LIMIT: u32 = 10;

/// The first key of every advisory lock of this module, "orgs" in ASCII.
const LOCK_CLASS: i32 = 0x6f72_6773;

/// The role integer for an admin.
pub(crate) const ROLE_ADMIN: i16 = 2;

/// The role integer for an owner.
pub(crate) const ROLE_OWNER: i16 = 3;

/// How many open invitations one organisation may hold at most: 100.
pub const INVITATION_LIMIT: i64 = 100;

/// The role of an integer as a string.
pub(crate) fn role_name(role: i16) -> &'static str {
    match role {
        0 => "member",
        1 => "editor",
        2 => "admin",
        3 => "owner",
        _ => "unknown",
    }
}

/// The role integer for a name, or `None`.
pub(crate) fn parse_role(name: &str) -> Option<i16> {
    match name {
        "member" => Some(0),
        "editor" => Some(1),
        "admin" => Some(2),
        "owner" => Some(3),
        _ => None,
    }
}

/// What [`create`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Created {
    /// The organisation was created now.
    New {
        /// The id.
        id: [u8; 16],
        /// The stored name.
        name: String,
        /// The stored description.
        description: String,
        /// Unix timestamp of the creation.
        created_at: i64,
    },
    /// The creation key was used before: the existing organisation.
    Existing {
        /// The id.
        id: [u8; 16],
        /// The stored name.
        name: String,
        /// The stored description.
        description: String,
        /// Unix timestamp of the creation.
        created_at: i64,
    },
}

/// A membership row for the list.
#[derive(Debug, Clone)]
pub(crate) struct Membership {
    pub(crate) org_id: [u8; 16],
    pub(crate) name: String,
    pub(crate) role: i16,
}

/// One page of a list: the memberships and the opaque cursor to read on.
#[derive(Debug, Clone)]
pub(crate) struct MembershipPage {
    pub(crate) memberships: Vec<Membership>,
    pub(crate) next: Option<String>,
}

fn id(account: &AccountId) -> &[u8] {
    &account.as_bytes()[..]
}

fn lookup_failure(error: ws_core::LookupError) -> Failure {
    match error {
        ws_core::LookupError::Database(err) => Failure::Database(err),
        ws_core::LookupError::Internal(what) => Failure::Internal(what),
        ws_core::LookupError::HubKeyUnusable(_) => {
            Failure::Internal("a lookup of another module found a hub key unusable")
        }
        ws_core::LookupError::Busy => Failure::Internal("a lookup of another module was busy"),
    }
}

fn deleted() -> Failure {
    Failure::refuse(Code::AccountDeleted, "The hub deleted this account.")
}

/// Refuses a read by a deleted `caller`.
async fn refuse_deleted_caller(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    caller: &AccountId,
) -> Result<(), Failure> {
    let gone = standing
        .deleted(conn, std::slice::from_ref(caller))
        .await
        .map_err(lookup_failure)?;
    if gone.is_empty() {
        Ok(())
    } else {
        Err(deleted())
    }
}

/// Begins a writing transaction at `READ COMMITTED`.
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

/// 16 random bytes from the operating system.
fn random_id() -> Result<[u8; 16], Failure> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| Failure::Internal("the random source failed"))?;
    Ok(bytes)
}

/// Creates an organisation. The caller's account concatenated with the
/// client's 16 random bytes forms the creation key. A retry with the
/// same key returns the existing organisation and compares nothing of
/// the body.
///
/// Refuses when the caller already owns [`OWNER_LIMIT`] or more
/// organisations.
pub(crate) async fn create(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    client_key: &[u8; 16],
    name: &str,
    description: &str,
) -> Result<Created, Failure> {
    let mut tx = begin(pool).await?;

    let standings = standing
        .lock_standing(&mut tx, std::slice::from_ref(caller))
        .await
        .map_err(lookup_failure)?;
    if standings.contains(&ws_core::Standing::Deleted) {
        tx.rollback().await?;
        return Err(deleted());
    }

    // Advisory lock per account, so two creations by one account
    // commit in order. The key is 4 bytes of the account id.
    let [a, b, c, d, ..] = *caller.as_bytes();
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(LOCK_CLASS)
        .bind(i32::from_be_bytes([a, b, c, d]))
        .execute(&mut *tx)
        .await?;

    // Check for a repeat.
    let existing: Option<(Vec<u8>, String, String, time::OffsetDateTime)> = sqlx::query_as(
        "SELECT ck.organisation, o.name, o.description, o.created_at
         FROM organisations.creation_keys ck
         JOIN organisations.organisations o ON o.id = ck.organisation
         WHERE ck.account = $1 AND ck.client_key = $2",
    )
    .bind(id(caller))
    .bind(&client_key[..])
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((existing_id, existing_name, existing_description, created_at)) = existing {
        tx.rollback().await?;
        return Ok(Created::Existing {
            id: text::org_from_db(&existing_id)?,
            name: existing_name,
            description: existing_description,
            created_at: created_at.unix_timestamp(),
        });
    }

    // Count how many organisations the caller owns.
    let owned: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM organisations.members
         WHERE account = $1 AND role = $2",
    )
    .bind(id(caller))
    .bind(ROLE_OWNER)
    .fetch_one(&mut *tx)
    .await?;
    if owned >= i64::from(OWNER_LIMIT) {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::OrganisationLimitReached,
            "This account owns 10 or more organisations, the most it may create.",
        ));
    }

    let org_id = random_id()?;
    let created_at: time::OffsetDateTime = sqlx::query_scalar(
        "INSERT INTO organisations.organisations (id, name, description)
         VALUES ($1, $2, $3)
         RETURNING created_at",
    )
    .bind(&org_id[..])
    .bind(name)
    .bind(description)
    .fetch_one(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT INTO organisations.creation_keys (account, client_key, organisation)
         VALUES ($1, $2, $3)",
    )
    .bind(id(caller))
    .bind(&client_key[..])
    .bind(&org_id[..])
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT INTO organisations.members (organisation, account, role)
         VALUES ($1, $2, $3)",
    )
    .bind(&org_id[..])
    .bind(id(caller))
    .bind(ROLE_OWNER)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(Created::New {
        id: org_id,
        name: name.to_owned(),
        description: description.to_owned(),
        created_at: created_at.unix_timestamp(),
    })
}

/// Reads one organisation for a member. Returns None if the caller is
/// not a member or the organisation does not exist: both get the same
/// 404.
pub(crate) async fn get(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    org_id: &[u8; 16],
) -> Result<Option<OrgView>, Failure> {
    let mut tx = begin_read(pool).await?;
    refuse_deleted_caller(&mut tx, standing, caller).await?;
    let row: Option<(String, String, time::OffsetDateTime, i16)> = sqlx::query_as(
        "SELECT o.name, o.description, o.created_at, m.role
         FROM organisations.organisations o
         JOIN organisations.members m ON m.organisation = o.id
         WHERE o.id = $1 AND m.account = $2",
    )
    .bind(&org_id[..])
    .bind(id(caller))
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    let Some((name, description, created_at, role)) = row else {
        return Ok(None);
    };
    Ok(Some(OrgView {
        id: *org_id,
        name,
        description,
        created_at,
        verified: false,
        role,
    }))
}

/// The view of one organisation for a member.
#[derive(Debug, Clone)]
pub(crate) struct OrgView {
    pub(crate) id: [u8; 16],
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) created_at: time::OffsetDateTime,
    pub(crate) verified: bool,
    pub(crate) role: i16,
}

/// Encodes a cursor from joined_at and organisation id.
pub(crate) fn encode_cursor(joined_at: time::OffsetDateTime, org_id: &[u8; 16]) -> String {
    let micros = joined_at
        .unix_timestamp_nanos()
        .checked_div(1_000)
        .unwrap_or(0);
    format!("{}:{}", micros, text::hex(org_id))
}

/// Decodes a cursor into (OffsetDateTime, org_id). The first part is
/// one or more ASCII digits with no sign or space, and the microseconds
/// must convert to a valid `OffsetDateTime`.
pub(crate) fn decode_cursor(value: &[u8]) -> Option<(time::OffsetDateTime, [u8; 16])> {
    let text = std::str::from_utf8(value).ok()?;
    let (micros_str, hex_str) = text.split_once(':')?;
    if micros_str.is_empty() || !micros_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let micros: i64 = micros_str.parse().ok()?;
    let nanos = i128::from(micros).checked_mul(1_000)?;
    let ts = time::OffsetDateTime::from_unix_timestamp_nanos(nanos).ok()?;
    let org_id = text::parse_hex::<16>(hex_str.as_bytes())?;
    Some((ts, org_id))
}

/// Lists the organisations the caller is a member of, newest
/// membership first, in pages, with the keyset (joined_at, organisation)
/// for a strict total order.
pub(crate) async fn list(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    before: Option<(time::OffsetDateTime, [u8; 16])>,
    limit: u32,
) -> Result<MembershipPage, Failure> {
    let mut tx = begin_read(pool).await?;
    refuse_deleted_caller(&mut tx, standing, caller).await?;

    let fetch = i64::from(limit).saturating_add(1);

    let rows: Vec<(Vec<u8>, String, i16, time::OffsetDateTime)> = if let Some((ts, org_id)) = before
    {
        sqlx::query_as(
            "SELECT o.id, o.name, m.role, m.joined_at
                 FROM organisations.members m
                 JOIN organisations.organisations o ON o.id = m.organisation
                 WHERE m.account = $1
                   AND (m.joined_at, m.organisation) < ($2, $3)
                 ORDER BY m.joined_at DESC, m.organisation DESC
                 LIMIT $4",
        )
        .bind(id(caller))
        .bind(ts)
        .bind(&org_id[..])
        .bind(fetch)
        .fetch_all(&mut *tx)
        .await?
    } else {
        sqlx::query_as(
            "SELECT o.id, o.name, m.role, m.joined_at
                 FROM organisations.members m
                 JOIN organisations.organisations o ON o.id = m.organisation
                 WHERE m.account = $1
                 ORDER BY m.joined_at DESC, m.organisation DESC
                 LIMIT $2",
        )
        .bind(id(caller))
        .bind(fetch)
        .fetch_all(&mut *tx)
        .await?
    };

    tx.commit().await?;
    let more = i64::try_from(rows.len()).unwrap_or(i64::MAX) > i64::from(limit);
    let limit_usize = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut memberships = Vec::with_capacity(rows.len().min(limit_usize));
    let mut last_cursor = None;
    for (org_id_bytes, name, role, joined_at) in rows.into_iter().take(limit_usize) {
        let org_id = text::org_from_db(&org_id_bytes)?;
        last_cursor = Some(encode_cursor(joined_at, &org_id));
        memberships.push(Membership { org_id, name, role });
    }
    Ok(MembershipPage {
        memberships,
        next: if more { last_cursor } else { None },
    })
}

/// How many rows one batch of [`erase`] handles at most.
pub(crate) const ERASE_BATCH: i64 = 100;

/// Removes the memberships of a deleted account. For organisations
/// where the account was the last owner and there is no admin, removes
/// the organisation entirely.
///
/// Works in batches, in `ORDER BY organisation` to avoid deadlocks with
/// another concurrent erasure. Locks organisation rows `FOR UPDATE` before
/// counting owners and admins. After all batches, a separate transaction
/// deletes the account's creation keys without holding any organisation
/// lock, so it cannot deadlock with another erasure's cascade.
/// Idempotent: if the rows are gone, does nothing.
pub(crate) async fn erase(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    let me = id(account);
    loop {
        let mut tx = begin(pool).await?;

        let orgs: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT organisation FROM organisations.members
             WHERE account = $1
             ORDER BY organisation
             LIMIT $2",
        )
        .bind(me)
        .bind(ERASE_BATCH)
        .fetch_all(&mut *tx)
        .await?;

        if orgs.is_empty() {
            tx.rollback().await?;
            break;
        }

        // Lock the organisation rows in order to prevent deadlocks.
        sqlx::query(
            "SELECT id FROM organisations.organisations
             WHERE id = ANY($1)
             ORDER BY id
             FOR UPDATE",
        )
        .bind(&orgs)
        .execute(&mut *tx)
        .await?;

        for org_id in &orgs {
            // Remove this account's membership.
            sqlx::query(
                "DELETE FROM organisations.members
                 WHERE organisation = $1 AND account = $2",
            )
            .bind(org_id)
            .bind(me)
            .execute(&mut *tx)
            .await?;

            // Check whether any owner remains.
            let owners: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM organisations.members
                 WHERE organisation = $1 AND role = $2",
            )
            .bind(org_id)
            .bind(ROLE_OWNER)
            .fetch_one(&mut *tx)
            .await?;

            if owners == 0 {
                let admins: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM organisations.members
                     WHERE organisation = $1 AND role >= 2",
                )
                .bind(org_id)
                .fetch_one(&mut *tx)
                .await?;

                if admins > 0 {
                    sqlx::query(
                        "UPDATE organisations.members SET role = $2
                         WHERE organisation = $1 AND account = (
                             SELECT account FROM organisations.members
                             WHERE organisation = $1 AND role >= 2
                             ORDER BY joined_at ASC, account ASC
                             LIMIT 1
                         )",
                    )
                    .bind(org_id)
                    .bind(ROLE_OWNER)
                    .execute(&mut *tx)
                    .await?;
                } else {
                    sqlx::query("DELETE FROM organisations.organisations WHERE id = $1")
                        .bind(org_id)
                        .execute(&mut *tx)
                        .await?;
                }
            }
        }

        tx.commit().await?;
    }

    // Delete the creation keys in a transaction of their own, which
    // holds no organisation lock, and lock them by organisation first.
    // Another erasure that closes several organisations takes their
    // creation keys through the cascade in the same order, so the two
    // can wait for each other but never in a cycle.
    let mut tx = begin(pool).await?;
    sqlx::query(
        "SELECT 1 FROM organisations.creation_keys
         WHERE account = $1
         ORDER BY organisation
         FOR UPDATE",
    )
    .bind(me)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM organisations.creation_keys WHERE account = $1")
        .bind(me)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;

    Ok(())
}

/// How many rows one export query reads at most.
pub(crate) const EXPORT_PAGE: i64 = 100;

/// One page of the account's memberships for the export: up to
/// [`EXPORT_PAGE`] memberships after `after_org`, by organisation id.
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    account: &AccountId,
    after_org: Option<[u8; 16]>,
) -> Result<Vec<ExportRow>, Failure> {
    let after = after_org.map(|id| id.to_vec()).unwrap_or_default();
    let rows: Vec<(Vec<u8>, String, i16)> = sqlx::query_as(
        "SELECT o.id, o.name, m.role
         FROM organisations.members m
         JOIN organisations.organisations o ON o.id = m.organisation
         WHERE m.account = $1 AND o.id > $2
         ORDER BY o.id
         LIMIT $3",
    )
    .bind(id(account))
    .bind(after)
    .bind(EXPORT_PAGE)
    .fetch_all(&mut *conn)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for (org_id, name, role) in rows {
        out.push(ExportRow {
            org_id: text::org_from_db(&org_id)?,
            name,
            role,
        });
    }
    Ok(out)
}

/// One row of the export.
#[derive(Debug, Clone)]
pub(crate) struct ExportRow {
    pub(crate) org_id: [u8; 16],
    pub(crate) name: String,
    pub(crate) role: i16,
}

// --- Invitations ---

/// An invitation as the routes answer it.
#[derive(Debug, Clone)]
pub(crate) struct InvitationView {
    pub(crate) id: [u8; 16],
    pub(crate) org_id: [u8; 16],
    pub(crate) org_name: String,
    pub(crate) account: [u8; 16],
    pub(crate) role: i16,
    pub(crate) invited_by: [u8; 16],
    pub(crate) created_at: i64,
}

/// What [`invite`] did.
#[derive(Debug, Clone)]
pub(crate) enum Invited {
    /// A new invitation was created.
    New(InvitationView),
    /// An open invitation for this account already exists.
    Existing(InvitationView),
}

/// An admin or owner of `org_id` invites `target` with `role`.
///
/// Lock order: standing of [caller, target] (shared), then
/// organisation row FOR SHARE, then the unique constraint on
/// (organisation, account) serialises two invitations of the same
/// target.
#[allow(clippy::too_many_arguments)]
pub(crate) async fn invite(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    block_check: &dyn BlockCheck,
    caller: &AccountId,
    org_id: &[u8; 16],
    target: &AccountId,
    role: i16,
) -> Result<Invited, Failure> {
    let mut tx = begin(pool).await?;

    // 1. Lock standing of both accounts.
    let standings = standing
        .lock_standing(&mut tx, &[*caller, *target])
        .await
        .map_err(lookup_failure)?;

    if standings.first().copied() == Some(ws_core::Standing::Deleted) {
        tx.rollback().await?;
        return Err(deleted());
    }

    // The target must be active: not the caller, not deleted, not unknown.
    if caller == target
        || standings.get(1).copied() != Some(ws_core::Standing::Active)
    {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::CannotInviteAccount,
            "This account cannot be invited.",
        ));
    }

    // 2. Check block between the two accounts.
    let blocked = block_check
        .blocked_between(&mut tx, caller, target)
        .await
        .map_err(lookup_failure)?;
    if blocked {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::CannotInviteAccount,
            "This account cannot be invited.",
        ));
    }

    // 3. Lock the organisation FOR SHARE and check the caller's membership.
    let caller_role: Option<i16> = sqlx::query_scalar(
        "SELECT m.role FROM organisations.members m
         JOIN organisations.organisations o ON o.id = m.organisation
         WHERE m.organisation = $1 AND m.account = $2
         FOR SHARE OF o",
    )
    .bind(&org_id[..])
    .bind(id(caller))
    .fetch_optional(&mut *tx)
    .await?;
    let Some(caller_role) = caller_role else {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::NotFound,
            "No organisation with this id exists, or the caller is not a member.",
        ));
    };
    if caller_role < ROLE_ADMIN {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::Forbidden,
            "Only an admin or an owner may invite.",
        ));
    }
    // Only an owner may invite an owner.
    if role == ROLE_OWNER && caller_role < ROLE_OWNER {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::InvalidRole,
            "Only an owner may invite an owner.",
        ));
    }

    // 4. Check if the target is already a member.
    let already_member: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM organisations.members WHERE organisation = $1 AND account = $2)",
    )
    .bind(&org_id[..])
    .bind(id(target))
    .fetch_one(&mut *tx)
    .await?;
    if already_member {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::AlreadyAMember,
            "The account is already a member of this organisation.",
        ));
    }

    // 5. Check if an open invitation exists.
    let existing: Option<(Vec<u8>, i16, Vec<u8>, time::OffsetDateTime)> = sqlx::query_as(
        "SELECT i.id, i.role, i.invited_by, i.created_at
         FROM organisations.invitations i
         WHERE i.organisation = $1 AND i.account = $2",
    )
    .bind(&org_id[..])
    .bind(id(target))
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((inv_id, inv_role, inv_by, inv_at)) = existing {
        let org_name: String = sqlx::query_scalar(
            "SELECT name FROM organisations.organisations WHERE id = $1",
        )
        .bind(&org_id[..])
        .fetch_one(&mut *tx)
        .await?;
        tx.rollback().await?;
        return Ok(Invited::Existing(InvitationView {
            id: text::org_from_db(&inv_id)?,
            org_id: *org_id,
            org_name,
            account: *<&[u8; 16]>::try_from(&target.as_bytes()[..])
                .map_err(|_| Failure::Internal("account id wrong length"))?,
            role: inv_role,
            invited_by: text::org_from_db(&inv_by)?,
            created_at: inv_at.unix_timestamp(),
        }));
    }

    // 6. Check the invitation limit.
    let open: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM organisations.invitations WHERE organisation = $1",
    )
    .bind(&org_id[..])
    .fetch_one(&mut *tx)
    .await?;
    if open >= INVITATION_LIMIT {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::InvitationLimitReached,
            "The organisation has 100 open invitations, the most it may hold.",
        ));
    }

    // 7. Insert the invitation.
    let inv_id = random_id()?;
    let org_name: String = sqlx::query_scalar(
        "SELECT name FROM organisations.organisations WHERE id = $1",
    )
    .bind(&org_id[..])
    .fetch_one(&mut *tx)
    .await?;
    let created_at: time::OffsetDateTime = sqlx::query_scalar(
        "INSERT INTO organisations.invitations (id, organisation, account, role, invited_by)
         VALUES ($1, $2, $3, $4, $5)
         RETURNING created_at",
    )
    .bind(&inv_id[..])
    .bind(&org_id[..])
    .bind(id(target))
    .bind(role)
    .bind(id(caller))
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(Invited::New(InvitationView {
        id: inv_id,
        org_id: *org_id,
        org_name,
        account: *<&[u8; 16]>::try_from(&target.as_bytes()[..])
            .map_err(|_| Failure::Internal("target id wrong length"))?,
        role,
        invited_by: *<&[u8; 16]>::try_from(&caller.as_bytes()[..])
            .map_err(|_| Failure::Internal("caller id wrong length"))?,
        created_at: created_at.unix_timestamp(),
    }))
}

/// The caller's open invitations, in pages, newest first.
pub(crate) async fn my_invitations(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    before: Option<(time::OffsetDateTime, [u8; 16])>,
    limit: u32,
) -> Result<InvitationPage, Failure> {
    let mut tx = begin_read(pool).await?;
    refuse_deleted_caller(&mut tx, standing, caller).await?;
    let fetch = i64::from(limit).saturating_add(1);
    let rows: Vec<(Vec<u8>, Vec<u8>, String, i16, Vec<u8>, time::OffsetDateTime)> =
        if let Some((ts, inv_id)) = before {
            sqlx::query_as(
                "SELECT i.id, i.organisation, o.name, i.role, i.invited_by, i.created_at
                 FROM organisations.invitations i
                 JOIN organisations.organisations o ON o.id = i.organisation
                 WHERE i.account = $1
                   AND (i.created_at, i.id) < ($2, $3)
                 ORDER BY i.created_at DESC, i.id DESC
                 LIMIT $4",
            )
            .bind(id(caller))
            .bind(ts)
            .bind(&inv_id[..])
            .bind(fetch)
            .fetch_all(&mut *tx)
            .await?
        } else {
            sqlx::query_as(
                "SELECT i.id, i.organisation, o.name, i.role, i.invited_by, i.created_at
                 FROM organisations.invitations i
                 JOIN organisations.organisations o ON o.id = i.organisation
                 WHERE i.account = $1
                 ORDER BY i.created_at DESC, i.id DESC
                 LIMIT $2",
            )
            .bind(id(caller))
            .bind(fetch)
            .fetch_all(&mut *tx)
            .await?
        };
    tx.commit().await?;
    let more = i64::try_from(rows.len()).unwrap_or(i64::MAX) > i64::from(limit);
    let limit_usize = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut items = Vec::with_capacity(rows.len().min(limit_usize));
    let mut last_cursor = None;
    let caller_bytes = *<&[u8; 16]>::try_from(&caller.as_bytes()[..])
        .map_err(|_| Failure::Internal("caller id wrong length"))?;
    for (inv_id, org_id, org_name, role, invited_by, created_at) in
        rows.into_iter().take(limit_usize)
    {
        let inv_id = text::org_from_db(&inv_id)?;
        last_cursor = Some(encode_inv_cursor(created_at, &inv_id));
        items.push(InvitationView {
            id: inv_id,
            org_id: text::org_from_db(&org_id)?,
            org_name,
            account: caller_bytes,
            role,
            invited_by: text::org_from_db(&invited_by)?,
            created_at: created_at.unix_timestamp(),
        });
    }
    Ok(InvitationPage {
        items,
        next: if more { last_cursor } else { None },
    })
}

/// One page of invitations.
#[derive(Debug, Clone)]
pub(crate) struct InvitationPage {
    pub(crate) items: Vec<InvitationView>,
    pub(crate) next: Option<String>,
}

/// Encodes a cursor from created_at and invitation id, with prefix "i".
pub(crate) fn encode_inv_cursor(ts: time::OffsetDateTime, inv_id: &[u8; 16]) -> String {
    let micros = ts
        .unix_timestamp_nanos()
        .checked_div(1_000)
        .unwrap_or(0);
    format!("i{}:{}", micros, text::hex(inv_id))
}

/// Decodes an invitation cursor.
pub(crate) fn decode_inv_cursor(value: &[u8]) -> Option<(time::OffsetDateTime, [u8; 16])> {
    let text = std::str::from_utf8(value).ok()?;
    let rest = text.strip_prefix('i')?;
    let (micros_str, hex_str) = rest.split_once(':')?;
    if micros_str.is_empty() || !micros_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let micros: i64 = micros_str.parse().ok()?;
    let nanos = i128::from(micros).checked_mul(1_000)?;
    let ts = time::OffsetDateTime::from_unix_timestamp_nanos(nanos).ok()?;
    let inv_id = text::parse_hex::<16>(hex_str.as_bytes())?;
    Some((ts, inv_id))
}

/// Accept an invitation: the caller becomes a member with the offered
/// role. The invitation is deleted. Both in one transaction.
///
/// If the invitation is gone but the caller is already a member, returns
/// the membership.
pub(crate) async fn accept(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    inv_id: &[u8; 16],
) -> Result<AcceptResult, Failure> {
    let mut tx = begin(pool).await?;

    let caller_standing = standing
        .lock_standing(&mut tx, std::slice::from_ref(caller))
        .await
        .map_err(lookup_failure)?;
    if caller_standing.contains(&ws_core::Standing::Deleted) {
        tx.rollback().await?;
        return Err(deleted());
    }

    // Read the invitation.
    let row: Option<(Vec<u8>, Vec<u8>, i16)> = sqlx::query_as(
        "SELECT organisation, account, role FROM organisations.invitations
         WHERE id = $1 FOR UPDATE",
    )
    .bind(&inv_id[..])
    .fetch_optional(&mut *tx)
    .await?;

    let Some((org_id_bytes, inv_account, role)) = row else {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::InvitationNotFound,
            "No open invitation with this id for the caller.",
        ));
    };

    // The invitation must be for the caller.
    let inv_account_id = text::org_from_db(&inv_account)?;
    if &inv_account_id != <&[u8; 16]>::try_from(&caller.as_bytes()[..]).map_err(|_| {
        Failure::Internal("caller id wrong length")
    })? {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::InvitationNotFound,
            "No open invitation with this id for the caller.",
        ));
    }

    let org_id = text::org_from_db(&org_id_bytes)?;

    // Lock the organisation FOR SHARE to prevent closure.
    let org_exists: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM organisations.organisations WHERE id = $1 FOR SHARE)",
    )
    .bind(&org_id[..])
    .fetch_one(&mut *tx)
    .await?;
    if !org_exists {
        // Organisation closed while the invitation was open.
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::InvitationNotFound,
            "No open invitation with this id for the caller.",
        ));
    }

    // Delete the invitation.
    sqlx::query("DELETE FROM organisations.invitations WHERE id = $1")
        .bind(&inv_id[..])
        .execute(&mut *tx)
        .await?;

    // Insert the member. Use ON CONFLICT for the race where two accepts
    // of the same invitation arrive: only one deletes the invitation,
    // and the other finds the caller already a member.
    sqlx::query(
        "INSERT INTO organisations.members (organisation, account, role)
         VALUES ($1, $2, $3)
         ON CONFLICT (organisation, account) DO NOTHING",
    )
    .bind(&org_id[..])
    .bind(id(caller))
    .bind(role)
    .execute(&mut *tx)
    .await?;

    // Read the membership to return it.
    let (name, member_role, joined_at): (String, i16, time::OffsetDateTime) = sqlx::query_as(
        "SELECT o.name, m.role, m.joined_at
         FROM organisations.members m
         JOIN organisations.organisations o ON o.id = m.organisation
         WHERE m.organisation = $1 AND m.account = $2",
    )
    .bind(&org_id[..])
    .bind(id(caller))
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(AcceptResult {
        org_id,
        name,
        role: member_role,
        joined_at: joined_at.unix_timestamp(),
    })
}

/// The result of accepting an invitation.
#[derive(Debug, Clone)]
pub(crate) struct AcceptResult {
    pub(crate) org_id: [u8; 16],
    pub(crate) name: String,
    pub(crate) role: i16,
    pub(crate) joined_at: i64,
}

/// Decline an invitation: delete it. The organisation learns nothing
/// more than that it is gone.
pub(crate) async fn decline(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    inv_id: &[u8; 16],
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    let caller_standing = standing
        .lock_standing(&mut tx, std::slice::from_ref(caller))
        .await
        .map_err(lookup_failure)?;
    if caller_standing.contains(&ws_core::Standing::Deleted) {
        tx.rollback().await?;
        return Err(deleted());
    }

    let deleted = sqlx::query_scalar::<_, i64>(
        "WITH d AS (
             DELETE FROM organisations.invitations
             WHERE id = $1 AND account = $2
             RETURNING 1
         ) SELECT count(*) FROM d",
    )
    .bind(&inv_id[..])
    .bind(id(caller))
    .fetch_one(&mut *tx)
    .await?;

    tx.commit().await?;
    if deleted == 0 {
        return Err(Failure::refuse(
            Code::InvitationNotFound,
            "No open invitation with this id for the caller.",
        ));
    }
    Ok(())
}

/// Withdraw an invitation (admin or owner of the organisation).
pub(crate) async fn withdraw(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    org_id: &[u8; 16],
    inv_id: &[u8; 16],
) -> Result<(), Failure> {
    let mut tx = begin(pool).await?;
    let caller_standing = standing
        .lock_standing(&mut tx, std::slice::from_ref(caller))
        .await
        .map_err(lookup_failure)?;
    if caller_standing.contains(&ws_core::Standing::Deleted) {
        tx.rollback().await?;
        return Err(deleted());
    }

    // Check membership and role.
    let caller_role: Option<i16> = sqlx::query_scalar(
        "SELECT m.role FROM organisations.members m
         WHERE m.organisation = $1 AND m.account = $2",
    )
    .bind(&org_id[..])
    .bind(id(caller))
    .fetch_optional(&mut *tx)
    .await?;
    let Some(caller_role) = caller_role else {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::NotFound,
            "No organisation with this id exists, or the caller is not a member.",
        ));
    };
    if caller_role < ROLE_ADMIN {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::Forbidden,
            "Only an admin or an owner may withdraw an invitation.",
        ));
    }

    let deleted = sqlx::query_scalar::<_, i64>(
        "WITH d AS (
             DELETE FROM organisations.invitations
             WHERE id = $1 AND organisation = $2
             RETURNING 1
         ) SELECT count(*) FROM d",
    )
    .bind(&inv_id[..])
    .bind(&org_id[..])
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    if deleted == 0 {
        return Err(Failure::refuse(
            Code::InvitationNotFound,
            "No open invitation with this id in this organisation.",
        ));
    }
    Ok(())
}

/// A member of the organisation.
#[derive(Debug, Clone)]
pub(crate) struct MemberView {
    pub(crate) account: [u8; 16],
    pub(crate) role: i16,
    pub(crate) joined_at: i64,
}

/// A page of members.
#[derive(Debug, Clone)]
pub(crate) struct MemberPage {
    pub(crate) members: Vec<MemberView>,
    pub(crate) next: Option<String>,
}

/// Encodes a member cursor from joined_at and account id, prefix "m".
pub(crate) fn encode_member_cursor(ts: time::OffsetDateTime, account: &[u8; 16]) -> String {
    let micros = ts
        .unix_timestamp_nanos()
        .checked_div(1_000)
        .unwrap_or(0);
    format!("m{}:{}", micros, text::hex(account))
}

/// Decodes a member cursor.
pub(crate) fn decode_member_cursor(value: &[u8]) -> Option<(time::OffsetDateTime, [u8; 16])> {
    let text = std::str::from_utf8(value).ok()?;
    let rest = text.strip_prefix('m')?;
    let (micros_str, hex_str) = rest.split_once(':')?;
    if micros_str.is_empty() || !micros_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let micros: i64 = micros_str.parse().ok()?;
    let nanos = i128::from(micros).checked_mul(1_000)?;
    let ts = time::OffsetDateTime::from_unix_timestamp_nanos(nanos).ok()?;
    let account = text::parse_hex::<16>(hex_str.as_bytes())?;
    Some((ts, account))
}

/// List members of an organisation (any member may read).
pub(crate) async fn list_members(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    org_id: &[u8; 16],
    before: Option<(time::OffsetDateTime, [u8; 16])>,
    limit: u32,
) -> Result<MemberPage, Failure> {
    let mut tx = begin_read(pool).await?;
    refuse_deleted_caller(&mut tx, standing, caller).await?;

    // Check membership.
    let is_member: bool = sqlx::query_scalar(
        "SELECT EXISTS (SELECT 1 FROM organisations.members WHERE organisation = $1 AND account = $2)",
    )
    .bind(&org_id[..])
    .bind(id(caller))
    .fetch_one(&mut *tx)
    .await?;
    if !is_member {
        tx.commit().await?;
        return Err(Failure::refuse(
            Code::NotFound,
            "No organisation with this id exists, or the caller is not a member.",
        ));
    }

    let fetch = i64::from(limit).saturating_add(1);
    let rows: Vec<(Vec<u8>, i16, time::OffsetDateTime)> = if let Some((ts, acct)) = before {
        sqlx::query_as(
            "SELECT account, role, joined_at
             FROM organisations.members
             WHERE organisation = $1
               AND (joined_at, account) < ($2, $3)
             ORDER BY joined_at DESC, account DESC
             LIMIT $4",
        )
        .bind(&org_id[..])
        .bind(ts)
        .bind(&acct[..])
        .bind(fetch)
        .fetch_all(&mut *tx)
        .await?
    } else {
        sqlx::query_as(
            "SELECT account, role, joined_at
             FROM organisations.members
             WHERE organisation = $1
             ORDER BY joined_at DESC, account DESC
             LIMIT $2",
        )
        .bind(&org_id[..])
        .bind(fetch)
        .fetch_all(&mut *tx)
        .await?
    };
    tx.commit().await?;

    let more = i64::try_from(rows.len()).unwrap_or(i64::MAX) > i64::from(limit);
    let limit_usize = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut members = Vec::with_capacity(rows.len().min(limit_usize));
    let mut last_cursor = None;
    for (account_bytes, role, joined_at) in rows.into_iter().take(limit_usize) {
        let account = text::org_from_db(&account_bytes)?;
        last_cursor = Some(encode_member_cursor(joined_at, &account));
        members.push(MemberView {
            account,
            role,
            joined_at: joined_at.unix_timestamp(),
        });
    }
    Ok(MemberPage {
        members,
        next: if more { last_cursor } else { None },
    })
}

/// List open invitations of an organisation (admin or owner).
pub(crate) async fn list_org_invitations(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    org_id: &[u8; 16],
    before: Option<(time::OffsetDateTime, [u8; 16])>,
    limit: u32,
) -> Result<InvitationPage, Failure> {
    let mut tx = begin_read(pool).await?;
    refuse_deleted_caller(&mut tx, standing, caller).await?;

    let caller_role: Option<i16> = sqlx::query_scalar(
        "SELECT role FROM organisations.members WHERE organisation = $1 AND account = $2",
    )
    .bind(&org_id[..])
    .bind(id(caller))
    .fetch_optional(&mut *tx)
    .await?;
    let Some(caller_role) = caller_role else {
        tx.commit().await?;
        return Err(Failure::refuse(
            Code::NotFound,
            "No organisation with this id exists, or the caller is not a member.",
        ));
    };
    if caller_role < ROLE_ADMIN {
        tx.commit().await?;
        return Err(Failure::refuse(
            Code::Forbidden,
            "Only an admin or an owner may read the invitations.",
        ));
    }

    let fetch = i64::from(limit).saturating_add(1);
    let rows: Vec<(Vec<u8>, Vec<u8>, i16, Vec<u8>, time::OffsetDateTime)> =
        if let Some((ts, inv_id)) = before {
            sqlx::query_as(
                "SELECT i.id, i.account, i.role, i.invited_by, i.created_at
                 FROM organisations.invitations i
                 WHERE i.organisation = $1
                   AND (i.created_at, i.id) < ($2, $3)
                 ORDER BY i.created_at DESC, i.id DESC
                 LIMIT $4",
            )
            .bind(&org_id[..])
            .bind(ts)
            .bind(&inv_id[..])
            .bind(fetch)
            .fetch_all(&mut *tx)
            .await?
        } else {
            sqlx::query_as(
                "SELECT i.id, i.account, i.role, i.invited_by, i.created_at
                 FROM organisations.invitations i
                 WHERE i.organisation = $1
                 ORDER BY i.created_at DESC, i.id DESC
                 LIMIT $2",
            )
            .bind(&org_id[..])
            .bind(fetch)
            .fetch_all(&mut *tx)
            .await?
        };
    tx.commit().await?;

    let more = i64::try_from(rows.len()).unwrap_or(i64::MAX) > i64::from(limit);
    let limit_usize = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut items = Vec::with_capacity(rows.len().min(limit_usize));
    let mut last_cursor = None;
    for (inv_id, inv_account, role, invited_by, created_at) in
        rows.into_iter().take(limit_usize)
    {
        let inv_id = text::org_from_db(&inv_id)?;
        last_cursor = Some(encode_inv_cursor(created_at, &inv_id));
        items.push(InvitationView {
            id: inv_id,
            org_id: *org_id,
            org_name: String::new(),
            account: text::org_from_db(&inv_account)?,
            role,
            invited_by: text::org_from_db(&invited_by)?,
            created_at: created_at.unix_timestamp(),
        });
    }
    Ok(InvitationPage {
        items,
        next: if more { last_cursor } else { None },
    })
}

/// Removes the invitations that an erased account received, in batches,
/// locking the organisation rows in ascending id order.
pub(crate) async fn erase_invitations(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    let me = id(account);
    loop {
        let mut tx = begin(pool).await?;
        let orgs: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT DISTINCT organisation FROM organisations.invitations
             WHERE account = $1
             ORDER BY organisation
             LIMIT $2",
        )
        .bind(me)
        .bind(ERASE_BATCH)
        .fetch_all(&mut *tx)
        .await?;
        if orgs.is_empty() {
            tx.rollback().await?;
            break;
        }
        // Lock the organisation rows in order.
        sqlx::query(
            "SELECT id FROM organisations.organisations
             WHERE id = ANY($1)
             ORDER BY id
             FOR UPDATE",
        )
        .bind(&orgs)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "DELETE FROM organisations.invitations
             WHERE account = $1 AND organisation = ANY($2)",
        )
        .bind(me)
        .bind(&orgs)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
    }
    Ok(())
}

/// One page of the account's open invitations for the export.
pub(crate) async fn export_invitations_page(
    conn: &mut PgConnection,
    account: &AccountId,
    after_inv: Option<[u8; 16]>,
) -> Result<Vec<InvitationExportRow>, Failure> {
    let after = after_inv.map(|id| id.to_vec()).unwrap_or_default();
    let rows: Vec<(Vec<u8>, Vec<u8>, String, i16, Vec<u8>, time::OffsetDateTime)> =
        sqlx::query_as(
            "SELECT i.id, i.organisation, o.name, i.role, i.invited_by, i.created_at
             FROM organisations.invitations i
             JOIN organisations.organisations o ON o.id = i.organisation
             WHERE i.account = $1 AND i.id > $2
             ORDER BY i.id
             LIMIT $3",
        )
        .bind(id(account))
        .bind(after)
        .bind(EXPORT_PAGE)
        .fetch_all(&mut *conn)
        .await?;
    let mut out = Vec::with_capacity(rows.len());
    for (inv_id, org_id, org_name, role, invited_by, created_at) in rows {
        out.push(InvitationExportRow {
            id: text::org_from_db(&inv_id)?,
            org_id: text::org_from_db(&org_id)?,
            org_name,
            role,
            invited_by: text::org_from_db(&invited_by)?,
            created_at: created_at.unix_timestamp(),
        });
    }
    Ok(out)
}

/// One row of the invitation export.
#[derive(Debug, Clone)]
pub(crate) struct InvitationExportRow {
    pub(crate) id: [u8; 16],
    pub(crate) org_id: [u8; 16],
    pub(crate) org_name: String,
    pub(crate) role: i16,
    pub(crate) invited_by: [u8; 16],
    pub(crate) created_at: i64,
}
