//! The module's records: organisations, their memberships and invitations.
//!
//! Every transaction that writes runs at `READ COMMITTED`, set explicitly
//! by [`begin`]. Every read runs in a `REPEATABLE READ READ ONLY`
//! transaction, set by [`begin_read`], so a read that takes more than one
//! query sees one snapshot.
//!
//! # Lock order
//!
//! 1. Account standings (shared, through `AccountStanding::lock_standing`).
//! 2. Organisation rows: `FOR UPDATE` in invite, set-role, remove, leave
//!    and erasure, `FOR SHARE` in accept.
//! 3. Invitation rows: `FOR UPDATE` in accept, through the unique
//!    constraint in invite, through delete in decline and withdraw.
//!
//! The erasure handler takes organisation rows in ascending id order, so
//! two concurrent erasures never deadlock.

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

// --- Helpers ---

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

/// Begins a writing transaction and locks the caller's standing. Returns
/// the transaction. A deleted caller gets 410.
async fn begin_and_lock_caller(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = begin(pool).await?;
    let standings = standing
        .lock_standing(&mut tx, std::slice::from_ref(caller))
        .await
        .map_err(lookup_failure)?;
    if standings.contains(&ws_core::Standing::Deleted) {
        tx.rollback().await?;
        return Err(deleted());
    }
    Ok(tx)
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

/// 16 random bytes from the operating system.
fn random_id() -> Result<[u8; 16], Failure> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| Failure::Internal("the random source failed"))?;
    Ok(bytes)
}

/// The caller's membership role in `org_id`, or `None`.
async fn membership_role(
    conn: &mut PgConnection,
    org_id: &[u8; 16],
    caller: &AccountId,
) -> Result<Option<i16>, Failure> {
    let role: Option<i16> = sqlx::query_scalar(
        "SELECT role FROM organisations.members WHERE organisation = $1 AND account = $2",
    )
    .bind(&org_id[..])
    .bind(id(caller))
    .fetch_optional(&mut *conn)
    .await?;
    Ok(role)
}

/// Checks that the caller is a member of `org_id` and returns the role.
/// A missing org or a non-member gets the same 404.
async fn require_membership(
    conn: &mut PgConnection,
    org_id: &[u8; 16],
    caller: &AccountId,
) -> Result<i16, Failure> {
    membership_role(conn, org_id, caller).await?.ok_or_else(|| {
        Failure::refuse(
            Code::NotFound,
            "No organisation with this id exists, or the caller is not a member.",
        )
    })
}

/// Checks that the caller is an admin or owner. Returns the role.
async fn require_admin(
    conn: &mut PgConnection,
    org_id: &[u8; 16],
    caller: &AccountId,
) -> Result<i16, Failure> {
    let role = require_membership(conn, org_id, caller).await?;
    if role < ROLE_ADMIN {
        return Err(Failure::refuse(
            Code::Forbidden,
            "Only an admin or an owner may do this.",
        ));
    }
    Ok(role)
}

// --- Cursors ---

/// Encodes a keyset cursor with a prefix byte.
pub(crate) fn encode_cursor(prefix: u8, ts: time::OffsetDateTime, key: &[u8; 16]) -> String {
    let micros = ts.unix_timestamp_nanos().checked_div(1_000).unwrap_or(0);
    format!("{}{}:{}", prefix as char, micros, text::hex(key))
}

/// Decodes a keyset cursor that starts with `prefix`.
pub(crate) fn decode_cursor(prefix: u8, value: &[u8]) -> Option<(time::OffsetDateTime, [u8; 16])> {
    let text = std::str::from_utf8(value).ok()?;
    let rest = text.strip_prefix(prefix as char)?;
    let (micros_str, hex_str) = rest.split_once(':')?;
    if micros_str.is_empty() || !micros_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let micros: i64 = micros_str.parse().ok()?;
    let nanos = i128::from(micros).checked_mul(1_000)?;
    let ts = time::OffsetDateTime::from_unix_timestamp_nanos(nanos).ok()?;
    let key = text::parse_hex::<16>(hex_str.as_bytes())?;
    Some((ts, key))
}

/// The cursor prefix for the organisation list.
pub(crate) const CURSOR_ORG: u8 = b'o';
/// The cursor prefix for the caller's invitation list.
pub(crate) const CURSOR_MY_INV: u8 = b'i';
/// The cursor prefix for an organisation's invitation list.
pub(crate) const CURSOR_ORG_INV: u8 = b'v';
/// The cursor prefix for the member list.
pub(crate) const CURSOR_MEMBER: u8 = b'm';

// --- Organisations ---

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
    let mut tx = begin_and_lock_caller(pool, standing, caller).await?;

    let [a, b, c, d, ..] = *caller.as_bytes();
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(LOCK_CLASS)
        .bind(i32::from_be_bytes([a, b, c, d]))
        .execute(&mut *tx)
        .await?;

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

/// Reads one organisation for a member.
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

/// Lists the organisations the caller is a member of.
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
             WHERE m.account = $1 AND (m.joined_at, m.organisation) < ($2, $3)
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

    let limit_usize = usize::try_from(limit).unwrap_or(usize::MAX);
    let more = rows.len() > limit_usize;
    let mut memberships = Vec::with_capacity(rows.len().min(limit_usize));
    let mut last = None;
    for (org_bytes, name, role, joined_at) in rows.into_iter().take(limit_usize) {
        let org_id = text::org_from_db(&org_bytes)?;
        last = Some((joined_at, org_id));
        memberships.push(Membership { org_id, name, role });
    }
    let next = if more {
        last.map(|(ts, id)| encode_cursor(CURSOR_ORG, ts, &id))
    } else {
        None
    };
    Ok(MembershipPage { memberships, next })
}

// --- Invitations ---

/// An invitation as the routes answer it.
#[derive(Debug, Clone)]
pub(crate) struct InvitationView {
    pub(crate) id: [u8; 16],
    pub(crate) org_id: [u8; 16],
    pub(crate) org_name: String,
    pub(crate) role: i16,
    pub(crate) invited_by: Option<[u8; 16]>,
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
/// Check order (finding 1): lock both standings, then the caller's
/// deletion, then org membership and role, then caller==target,
/// already-member, existing invitation, the limit, and only then the
/// target's standing and the block check.
///
/// Lock order: standings (shared), then organisation row `FOR UPDATE`
/// (finding 3: serialises the limit check and duplicate-invite check).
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

    // 2. A deleted caller gets 410.
    if standings.first().copied() == Some(ws_core::Standing::Deleted) {
        tx.rollback().await?;
        return Err(deleted());
    }

    // 3. Lock the organisation FOR UPDATE and check membership and role.
    let caller_row: Option<(i16, String)> = sqlx::query_as(
        "SELECT m.role, o.name FROM organisations.members m
         JOIN organisations.organisations o ON o.id = m.organisation
         WHERE m.organisation = $1 AND m.account = $2
         FOR UPDATE OF o",
    )
    .bind(&org_id[..])
    .bind(id(caller))
    .fetch_optional(&mut *tx)
    .await?;
    let Some((caller_role, org_name)) = caller_row else {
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
    if role > caller_role {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::InvalidRole,
            "Only an owner may invite an owner.",
        ));
    }

    // 4. The caller may not invite themselves.
    if caller == target {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::CannotInviteAccount,
            "This account cannot be invited.",
        ));
    }

    // 5. The target must not already be a member.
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

    // 6. An open invitation for this account returns it unchanged.
    type ExistingRow = (Vec<u8>, i16, Option<Vec<u8>>, time::OffsetDateTime);
    let existing: Option<ExistingRow> = sqlx::query_as(
        "SELECT i.id, i.role, i.invited_by, i.created_at
         FROM organisations.invitations i
         WHERE i.organisation = $1 AND i.account = $2",
    )
    .bind(&org_id[..])
    .bind(id(target))
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((inv_id, inv_role, inv_by, inv_at)) = existing {
        // Finding 5: a deleted inviter answers null.
        let invited_by = match inv_by.as_deref().and_then(|b| text::org_from_db(b).ok()) {
            Some(by_id) => {
                let inviter = AccountId::from_bytes(by_id);
                let gone = standing
                    .deleted(&mut tx, std::slice::from_ref(&inviter))
                    .await
                    .map_err(lookup_failure)?;
                if gone.is_empty() { Some(by_id) } else { None }
            }
            None => None,
        };
        tx.rollback().await?;
        return Ok(Invited::Existing(InvitationView {
            id: text::org_from_db(&inv_id)?,
            org_id: *org_id,
            org_name,
            role: inv_role,
            invited_by,
            created_at: inv_at.unix_timestamp(),
        }));
    }

    // 7. The invitation limit.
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

    // 8. The target's standing: must be active.
    if standings.get(1).copied() != Some(ws_core::Standing::Active) {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::CannotInviteAccount,
            "This account cannot be invited.",
        ));
    }

    // 9. Block check.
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

    // 10. Insert the invitation.
    let inv_id = random_id()?;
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
        role,
        invited_by: Some(*caller.as_bytes()),
        created_at: created_at.unix_timestamp(),
    }))
}

/// One page of invitations.
#[derive(Debug, Clone)]
pub(crate) struct InvitationPage {
    pub(crate) items: Vec<InvitationView>,
    pub(crate) next: Option<String>,
}

/// The caller's open invitations, in pages, newest first.
///
/// An invitation whose inviter blocks the caller or is blocked by the
/// caller is left out of the list (finding 6). The row stays in the
/// database and counts against the limit.
pub(crate) async fn my_invitations(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    block_check: &dyn BlockCheck,
    caller: &AccountId,
    before: Option<(time::OffsetDateTime, [u8; 16])>,
    limit: u32,
) -> Result<InvitationPage, Failure> {
    let mut tx = begin_read(pool).await?;
    refuse_deleted_caller(&mut tx, standing, caller).await?;

    // Fetch more than the limit to account for rows filtered by blocks.
    let fetch = i64::from(limit).saturating_add(1).saturating_mul(2);
    type InvRow = (
        Vec<u8>,
        Vec<u8>,
        String,
        i16,
        Option<Vec<u8>>,
        time::OffsetDateTime,
    );
    let rows: Vec<InvRow> = if let Some((ts, inv_id)) = before {
        sqlx::query_as(
            "SELECT i.id, i.organisation, o.name, i.role, i.invited_by, i.created_at
             FROM organisations.invitations i
             JOIN organisations.organisations o ON o.id = i.organisation
             WHERE i.account = $1 AND (i.created_at, i.id) < ($2, $3)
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

    let limit_usize = usize::try_from(limit).unwrap_or(usize::MAX);
    let fetch_usize = usize::try_from(fetch).unwrap_or(usize::MAX);
    let batch_full = rows.len() >= fetch_usize;
    let mut items = Vec::with_capacity(limit_usize);
    // The last row this request looked at. The next page starts after it,
    // so a row is never skipped: the loop stops at the first row it does
    // not look at.
    let mut last_seen: Option<(time::OffsetDateTime, [u8; 16])> = None;
    let mut more = false;

    for (inv_id_bytes, org_id_bytes, org_name, role, invited_by_bytes, created_at) in rows {
        if items.len() >= limit_usize {
            more = true;
            break;
        }
        let inv_id = text::org_from_db(&inv_id_bytes)?;
        last_seen = Some((created_at, inv_id));

        if let Some(ref by_bytes) = invited_by_bytes
            && let Ok(inviter_id) = text::org_from_db(by_bytes)
        {
            let inviter = AccountId::from_bytes(inviter_id);
            let is_blocked = block_check
                .blocked_between(&mut tx, caller, &inviter)
                .await
                .map_err(lookup_failure)?;
            if is_blocked {
                continue;
            }
        }
        items.push(InvitationView {
            id: inv_id,
            org_id: text::org_from_db(&org_id_bytes)?,
            org_name,
            role,
            invited_by: invited_by_bytes
                .as_deref()
                .and_then(|b| text::org_from_db(b).ok()),
            created_at: created_at.unix_timestamp(),
        });
    }

    // Finding 5: a deleted inviter answers null.
    let inviters: Vec<AccountId> = items
        .iter()
        .filter_map(|v| v.invited_by.map(AccountId::from_bytes))
        .collect();
    if !inviters.is_empty() {
        let gone = standing
            .deleted(&mut tx, &inviters)
            .await
            .map_err(lookup_failure)?;
        if !gone.is_empty() {
            for item in &mut items {
                if let Some(by) = item.invited_by
                    && gone.contains(&AccountId::from_bytes(by))
                {
                    item.invited_by = None;
                }
            }
        }
    }
    tx.commit().await?;

    // A cursor when a row of the batch was not looked at, or when the
    // batch was full and later rows may exist. A page may then be short or
    // empty and still have a next one.
    let next = if more || batch_full {
        last_seen.map(|(ts, inv_id)| encode_cursor(CURSOR_MY_INV, ts, &inv_id))
    } else {
        None
    };

    Ok(InvitationPage { items, next })
}

/// Accept an invitation: the caller becomes a member with the offered
/// role.
///
/// Lock order: the caller's standing, the organisation `FOR SHARE` (by
/// the org_id from the path), then the invitation `FOR UPDATE`. The
/// block check runs on the locked row, and the delete must remove
/// exactly one row.
///
/// Convergence (finding 4): when the invitation is gone and the caller
/// is a member of the organisation, the accept answers 200 with the
/// membership.
///
/// Block check (finding 6): when the inviter blocks the caller or vice
/// versa, the accept answers 404 `invitation_not_found`.
pub(crate) async fn accept(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    block_check: &dyn BlockCheck,
    caller: &AccountId,
    org_id: &[u8; 16],
    inv_id: &[u8; 16],
) -> Result<AcceptResult, Failure> {
    let mut tx = begin_and_lock_caller(pool, standing, caller).await?;

    // Lock the organisation FOR SHARE.
    let org_name: Option<String> =
        sqlx::query_scalar("SELECT name FROM organisations.organisations WHERE id = $1 FOR SHARE")
            .bind(&org_id[..])
            .fetch_optional(&mut *tx)
            .await?;
    let Some(org_name) = org_name else {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::InvitationNotFound,
            "No open invitation with this id for the caller.",
        ));
    };

    // Lock the invitation FOR UPDATE so a concurrent accept or withdraw
    // blocks until this transaction ends.
    let row: Option<(i16, Option<Vec<u8>>)> = sqlx::query_as(
        "SELECT role, invited_by FROM organisations.invitations
         WHERE id = $1 AND organisation = $2 AND account = $3
         FOR UPDATE",
    )
    .bind(&inv_id[..])
    .bind(&org_id[..])
    .bind(id(caller))
    .fetch_optional(&mut *tx)
    .await?;

    if let Some((role, invited_by_bytes)) = row {
        // Check block between caller and inviter (finding 6).
        if let Some(ref by_bytes) = invited_by_bytes
            && let Ok(inviter_id) = text::org_from_db(by_bytes)
        {
            let inviter = AccountId::from_bytes(inviter_id);
            let is_blocked = block_check
                .blocked_between(&mut tx, caller, &inviter)
                .await
                .map_err(lookup_failure)?;
            if is_blocked {
                tx.rollback().await?;
                return Err(Failure::refuse(
                    Code::InvitationNotFound,
                    "No open invitation with this id for the caller.",
                ));
            }
        }

        // Delete the invitation and require that one row went.
        let gone = sqlx::query(
            "DELETE FROM organisations.invitations
             WHERE id = $1 AND organisation = $2 AND account = $3",
        )
        .bind(&inv_id[..])
        .bind(&org_id[..])
        .bind(id(caller))
        .execute(&mut *tx)
        .await?;
        if gone.rows_affected() != 1 {
            tx.rollback().await?;
            return Err(Failure::Internal("the locked invitation vanished"));
        }

        // Insert the member.
        let joined_at: time::OffsetDateTime = sqlx::query_scalar(
            "INSERT INTO organisations.members (organisation, account, role)
             VALUES ($1, $2, $3)
             RETURNING joined_at",
        )
        .bind(&org_id[..])
        .bind(id(caller))
        .bind(role)
        .fetch_one(&mut *tx)
        .await?;

        tx.commit().await?;
        return Ok(AcceptResult {
            org_id: *org_id,
            name: org_name,
            role,
            joined_at: joined_at.unix_timestamp(),
        });
    }

    // Invitation not found. Convergent accept (finding 4): if the caller
    // is already a member, return the membership.
    let membership: Option<(i16, time::OffsetDateTime)> = sqlx::query_as(
        "SELECT role, joined_at FROM organisations.members
         WHERE organisation = $1 AND account = $2",
    )
    .bind(&org_id[..])
    .bind(id(caller))
    .fetch_optional(&mut *tx)
    .await?;

    tx.commit().await?;
    if let Some((member_role, joined_at)) = membership {
        Ok(AcceptResult {
            org_id: *org_id,
            name: org_name,
            role: member_role,
            joined_at: joined_at.unix_timestamp(),
        })
    } else {
        Err(Failure::refuse(
            Code::InvitationNotFound,
            "No open invitation with this id for the caller.",
        ))
    }
}

/// The result of accepting an invitation.
#[derive(Debug, Clone)]
pub(crate) struct AcceptResult {
    pub(crate) org_id: [u8; 16],
    pub(crate) name: String,
    pub(crate) role: i16,
    pub(crate) joined_at: i64,
}

/// What [`remove_invitation`] did.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Removed {
    /// The invitation was deleted or was already gone: 204.
    Done,
    /// The caller is a member below admin: 403.
    Forbidden,
}

/// Removes an invitation: the invited person declines, or an admin or
/// owner withdraws.
///
/// A non-member always gets 204, whatever exists, so the route tells
/// nobody whether an invitation or an organisation exists. A member
/// below admin always gets 403.
pub(crate) async fn remove_invitation(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    org_id: &[u8; 16],
    inv_id: &[u8; 16],
) -> Result<Removed, Failure> {
    let mut tx = begin_and_lock_caller(pool, standing, caller).await?;

    // 1. Try decline: the caller is the invited person.
    let declined: i64 = sqlx::query_scalar::<_, i64>(
        "WITH d AS (
             DELETE FROM organisations.invitations
             WHERE id = $1 AND organisation = $2 AND account = $3
             RETURNING 1
         ) SELECT count(*) FROM d",
    )
    .bind(&inv_id[..])
    .bind(&org_id[..])
    .bind(id(caller))
    .fetch_one(&mut *tx)
    .await?;

    if declined > 0 {
        tx.commit().await?;
        return Ok(Removed::Done);
    }

    // 2. The caller's role decides the rest.
    let role = membership_role(&mut tx, org_id, caller).await?;
    match role {
        Some(r) if r >= ROLE_ADMIN => {
            // Admin or owner: delete if present, 204 either way.
            sqlx::query(
                "DELETE FROM organisations.invitations
                 WHERE id = $1 AND organisation = $2",
            )
            .bind(&inv_id[..])
            .bind(&org_id[..])
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            Ok(Removed::Done)
        }
        Some(_) => {
            // Member below admin: 403.
            tx.rollback().await?;
            Ok(Removed::Forbidden)
        }
        None => {
            // Not a member: 204, whatever exists.
            tx.commit().await?;
            Ok(Removed::Done)
        }
    }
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
    require_membership(&mut tx, org_id, caller).await?;

    let fetch = i64::from(limit).saturating_add(1);
    let rows: Vec<(Vec<u8>, i16, time::OffsetDateTime)> = if let Some((ts, acct)) = before {
        sqlx::query_as(
            "SELECT account, role, joined_at FROM organisations.members
             WHERE organisation = $1 AND (joined_at, account) < ($2, $3)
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
            "SELECT account, role, joined_at FROM organisations.members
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

    let limit_usize = usize::try_from(limit).unwrap_or(usize::MAX);
    let more = rows.len() > limit_usize;
    let mut members = Vec::with_capacity(rows.len().min(limit_usize));
    let mut last_ts: Option<(time::OffsetDateTime, [u8; 16])> = None;
    for (account_bytes, role, joined_at) in rows.into_iter().take(limit_usize) {
        let account = text::org_from_db(&account_bytes)?;
        last_ts = Some((joined_at, account));
        members.push(MemberView {
            account,
            role,
            joined_at: joined_at.unix_timestamp(),
        });
    }
    let next = if more {
        last_ts.map(|(ts, acct)| encode_cursor(CURSOR_MEMBER, ts, &acct))
    } else {
        None
    };
    Ok(MemberPage { members, next })
}

/// An invitation from the organisation's side.
#[derive(Debug, Clone)]
pub(crate) struct OrgInvitationView {
    pub(crate) id: [u8; 16],
    pub(crate) account: [u8; 16],
    pub(crate) role: i16,
    pub(crate) invited_by: Option<[u8; 16]>,
    pub(crate) created_at: i64,
}

/// A page of an organisation's invitations.
#[derive(Debug, Clone)]
pub(crate) struct OrgInvitationPage {
    pub(crate) items: Vec<OrgInvitationView>,
    pub(crate) next: Option<String>,
}

/// List open invitations of an organisation (admin or owner).
pub(crate) async fn list_org_invitations(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    org_id: &[u8; 16],
    before: Option<(time::OffsetDateTime, [u8; 16])>,
    limit: u32,
) -> Result<OrgInvitationPage, Failure> {
    let mut tx = begin_read(pool).await?;
    refuse_deleted_caller(&mut tx, standing, caller).await?;
    require_admin(&mut tx, org_id, caller).await?;

    let fetch = i64::from(limit).saturating_add(1);
    type OrgInvRow = (Vec<u8>, Vec<u8>, i16, Option<Vec<u8>>, time::OffsetDateTime);
    let rows: Vec<OrgInvRow> = if let Some((ts, inv_id)) = before {
        sqlx::query_as(
            "SELECT id, account, role, invited_by, created_at
             FROM organisations.invitations
             WHERE organisation = $1 AND (created_at, id) < ($2, $3)
             ORDER BY created_at DESC, id DESC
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
            "SELECT id, account, role, invited_by, created_at
             FROM organisations.invitations
             WHERE organisation = $1
             ORDER BY created_at DESC, id DESC
             LIMIT $2",
        )
        .bind(&org_id[..])
        .bind(fetch)
        .fetch_all(&mut *tx)
        .await?
    };

    let limit_usize = usize::try_from(limit).unwrap_or(usize::MAX);
    let more = rows.len() > limit_usize;
    let mut items = Vec::with_capacity(rows.len().min(limit_usize));
    let mut last_ts: Option<(time::OffsetDateTime, [u8; 16])> = None;
    for (inv_id_bytes, acct_bytes, role, invited_by_bytes, created_at) in
        rows.into_iter().take(limit_usize)
    {
        let inv_id = text::org_from_db(&inv_id_bytes)?;
        last_ts = Some((created_at, inv_id));
        items.push(OrgInvitationView {
            id: inv_id,
            account: text::org_from_db(&acct_bytes)?,
            role,
            invited_by: invited_by_bytes
                .as_deref()
                .and_then(|b| text::org_from_db(b).ok()),
            created_at: created_at.unix_timestamp(),
        });
    }

    // Finding 5: a deleted inviter answers null.
    let inviters: Vec<AccountId> = items
        .iter()
        .filter_map(|v| v.invited_by.map(AccountId::from_bytes))
        .collect();
    if !inviters.is_empty() {
        let gone = standing
            .deleted(&mut tx, &inviters)
            .await
            .map_err(lookup_failure)?;
        if !gone.is_empty() {
            for item in &mut items {
                if let Some(by) = item.invited_by
                    && gone.contains(&AccountId::from_bytes(by))
                {
                    item.invited_by = None;
                }
            }
        }
    }
    tx.commit().await?;

    let next = if more {
        last_ts.map(|(ts, inv_id)| encode_cursor(CURSOR_ORG_INV, ts, &inv_id))
    } else {
        None
    };
    Ok(OrgInvitationPage { items, next })
}

// --- Role changes, removal and leaving ---

/// The result of [`set_role`].
#[derive(Debug, Clone)]
pub(crate) struct RoleResult {
    pub(crate) account: [u8; 16],
    pub(crate) role: i16,
    pub(crate) joined_at: i64,
}

/// Sets `target`'s role in `org_id` to `new_role`.
///
/// Rules: the caller must be admin or owner. Only an owner may change
/// an owner or set a role to owner. A caller may change only a member
/// whose current role is not above their own. A caller may change
/// their own role only downwards, and an owner only when another owner
/// remains. Setting the same role returns the membership unchanged.
///
/// Lock order: the caller's standing, then the organisation `FOR UPDATE`.
pub(crate) async fn set_role(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    org_id: &[u8; 16],
    target: &AccountId,
    new_role: i16,
) -> Result<RoleResult, Failure> {
    let mut tx = begin_and_lock_caller(pool, standing, caller).await?;

    // Lock the organisation FOR UPDATE so owner counts are serialised.
    let org_exists: Option<()> =
        sqlx::query_as("SELECT FROM organisations.organisations WHERE id = $1 FOR UPDATE")
            .bind(&org_id[..])
            .fetch_optional(&mut *tx)
            .await?;
    if org_exists.is_none() {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::NotFound,
            "No organisation with this id exists, or the caller is not a member.",
        ));
    }

    let caller_role = membership_role(&mut tx, org_id, caller).await?;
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
            "Only an admin or an owner may change a role.",
        ));
    }

    let target_row: Option<(i16, time::OffsetDateTime)> = sqlx::query_as(
        "SELECT role, joined_at FROM organisations.members
         WHERE organisation = $1 AND account = $2",
    )
    .bind(&org_id[..])
    .bind(id(target))
    .fetch_optional(&mut *tx)
    .await?;
    let Some((current_role, joined_at)) = target_row else {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::NotFound,
            "The account is not a member of this organisation.",
        ));
    };

    // Only an owner may change an owner.
    if current_role >= ROLE_OWNER && caller_role < ROLE_OWNER {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::Forbidden,
            "Only an owner may change an owner's role.",
        ));
    }

    // A caller may change only a member whose role is not above theirs.
    if current_role > caller_role {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::Forbidden,
            "Only an admin or an owner may change a role.",
        ));
    }

    // Only an owner may set the role to owner.
    if new_role > caller_role {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::InvalidRole,
            "Only an owner may set the role to owner.",
        ));
    }

    // Self-change: only downwards.
    if caller == target && new_role > current_role {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::Forbidden,
            "A member may only lower their own role.",
        ));
    }

    // Setting the same role returns unchanged.
    if new_role == current_role {
        tx.rollback().await?;
        return Ok(RoleResult {
            account: *target.as_bytes(),
            role: current_role,
            joined_at: joined_at.unix_timestamp(),
        });
    }

    // Last-owner check: lowering an owner when no other owner remains.
    if current_role >= ROLE_OWNER && new_role < ROLE_OWNER {
        let owners: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM organisations.members
             WHERE organisation = $1 AND role = $2",
        )
        .bind(&org_id[..])
        .bind(ROLE_OWNER)
        .fetch_one(&mut *tx)
        .await?;
        if owners <= 1 {
            tx.rollback().await?;
            return Err(Failure::refuse(
                Code::LastOwner,
                "Make another member owner first.",
            ));
        }
    }

    sqlx::query(
        "UPDATE organisations.members SET role = $3
         WHERE organisation = $1 AND account = $2",
    )
    .bind(&org_id[..])
    .bind(id(target))
    .bind(new_role)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(RoleResult {
        account: *target.as_bytes(),
        role: new_role,
        joined_at: joined_at.unix_timestamp(),
    })
}

/// What [`remove_member`] did.
#[derive(Debug, Clone, Copy)]
pub(crate) enum MemberRemoved {
    /// The member was removed or was not a member: 204.
    Done,
    /// The caller is a member below admin: 403.
    Forbidden,
    /// The target's role is above the caller's: 403.
    RoleAbove,
    /// Removing would leave the organisation without an owner: 409.
    LastOwner,
}

/// An admin or owner removes a member.
///
/// A non-member caller gets Done (tells nobody whether the org exists).
/// A member below admin gets Forbidden. An admin or owner whose target
/// is not a member gets Done (convergent). Only an owner removes an
/// owner.
///
/// Lock order: the caller's standing, then the organisation `FOR UPDATE`.
pub(crate) async fn remove_member(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    org_id: &[u8; 16],
    target: &AccountId,
) -> Result<MemberRemoved, Failure> {
    let mut tx = begin_and_lock_caller(pool, standing, caller).await?;

    // Lock the organisation FOR UPDATE so owner counts are serialised.
    let org_exists: Option<()> =
        sqlx::query_as("SELECT FROM organisations.organisations WHERE id = $1 FOR UPDATE")
            .bind(&org_id[..])
            .fetch_optional(&mut *tx)
            .await?;

    let caller_role = if org_exists.is_some() {
        membership_role(&mut tx, org_id, caller).await?
    } else {
        None
    };

    match caller_role {
        Some(r) if r >= ROLE_ADMIN => {
            // Check whether the target is a member.
            let target_role: Option<i16> = sqlx::query_scalar(
                "SELECT role FROM organisations.members
                 WHERE organisation = $1 AND account = $2",
            )
            .bind(&org_id[..])
            .bind(id(target))
            .fetch_optional(&mut *tx)
            .await?;

            let Some(target_role) = target_role else {
                // Target not a member: convergent 204.
                tx.commit().await?;
                return Ok(MemberRemoved::Done);
            };

            // Only an owner removes an owner.
            if target_role > r {
                tx.rollback().await?;
                return Ok(MemberRemoved::RoleAbove);
            }

            // Last-owner check.
            if target_role >= ROLE_OWNER {
                let owners: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM organisations.members
                     WHERE organisation = $1 AND role = $2",
                )
                .bind(&org_id[..])
                .bind(ROLE_OWNER)
                .fetch_one(&mut *tx)
                .await?;
                if owners <= 1 {
                    tx.rollback().await?;
                    return Ok(MemberRemoved::LastOwner);
                }
            }

            sqlx::query(
                "DELETE FROM organisations.members
                 WHERE organisation = $1 AND account = $2",
            )
            .bind(&org_id[..])
            .bind(id(target))
            .execute(&mut *tx)
            .await?;
            tx.commit().await?;
            Ok(MemberRemoved::Done)
        }
        Some(_) => {
            tx.rollback().await?;
            Ok(MemberRemoved::Forbidden)
        }
        None => {
            // Not a member or org does not exist: 204.
            tx.commit().await?;
            Ok(MemberRemoved::Done)
        }
    }
}

/// What [`leave_organisation`] did.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Left {
    /// The caller left or was not a member: 204.
    Done,
    /// The caller is the last owner: 409.
    LastOwner,
}

/// A member ends their own membership.
///
/// A non-member gets Done (convergent and tells nobody). The last
/// owner cannot leave.
///
/// Lock order: the caller's standing, then the organisation `FOR UPDATE`.
pub(crate) async fn leave_organisation(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    org_id: &[u8; 16],
) -> Result<Left, Failure> {
    let mut tx = begin_and_lock_caller(pool, standing, caller).await?;

    // Lock the organisation FOR UPDATE so owner counts are serialised.
    let org_exists: Option<()> =
        sqlx::query_as("SELECT FROM organisations.organisations WHERE id = $1 FOR UPDATE")
            .bind(&org_id[..])
            .fetch_optional(&mut *tx)
            .await?;

    if org_exists.is_none() {
        // Org does not exist: convergent 204.
        tx.commit().await?;
        return Ok(Left::Done);
    }

    let caller_role = membership_role(&mut tx, org_id, caller).await?;
    let Some(caller_role) = caller_role else {
        // Not a member: convergent 204.
        tx.commit().await?;
        return Ok(Left::Done);
    };

    if caller_role >= ROLE_OWNER {
        let owners: i64 = sqlx::query_scalar(
            "SELECT count(*) FROM organisations.members
             WHERE organisation = $1 AND role = $2",
        )
        .bind(&org_id[..])
        .bind(ROLE_OWNER)
        .fetch_one(&mut *tx)
        .await?;
        if owners <= 1 {
            tx.rollback().await?;
            return Ok(Left::LastOwner);
        }
    }

    sqlx::query(
        "DELETE FROM organisations.members
         WHERE organisation = $1 AND account = $2",
    )
    .bind(&org_id[..])
    .bind(id(caller))
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Left::Done)
}

// --- Erasure ---

/// How many rows one batch of [`erase`] handles at most.
pub(crate) const ERASE_BATCH: i64 = 100;

/// Removes the memberships of a deleted account.
pub(crate) async fn erase(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    let me = id(account);
    loop {
        let mut tx = begin(pool).await?;
        let orgs: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT organisation FROM organisations.members
             WHERE account = $1 ORDER BY organisation LIMIT $2",
        )
        .bind(me)
        .bind(ERASE_BATCH)
        .fetch_all(&mut *tx)
        .await?;
        if orgs.is_empty() {
            tx.rollback().await?;
            break;
        }
        sqlx::query(
            "SELECT id FROM organisations.organisations
             WHERE id = ANY($1) ORDER BY id FOR UPDATE",
        )
        .bind(&orgs)
        .execute(&mut *tx)
        .await?;
        for org_id in &orgs {
            sqlx::query(
                "DELETE FROM organisations.members
                 WHERE organisation = $1 AND account = $2",
            )
            .bind(org_id)
            .bind(me)
            .execute(&mut *tx)
            .await?;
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

    let mut tx = begin(pool).await?;
    sqlx::query(
        "SELECT 1 FROM organisations.creation_keys
         WHERE account = $1 ORDER BY organisation FOR UPDATE",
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

/// Removes the invitations that an erased account received, and sets
/// `invited_by` to NULL on the invitations the account sent, in batches,
/// locking the organisation rows in ascending id order.
pub(crate) async fn erase_invitations(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    let me = id(account);
    // Remove received invitations.
    loop {
        let mut tx = begin(pool).await?;
        let orgs: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT DISTINCT organisation FROM organisations.invitations
             WHERE account = $1 ORDER BY organisation LIMIT $2",
        )
        .bind(me)
        .bind(ERASE_BATCH)
        .fetch_all(&mut *tx)
        .await?;
        if orgs.is_empty() {
            tx.rollback().await?;
            break;
        }
        sqlx::query(
            "SELECT id FROM organisations.organisations
             WHERE id = ANY($1) ORDER BY id FOR UPDATE",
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
    // Set invited_by to NULL on invitations the account sent (finding 8).
    loop {
        let mut tx = begin(pool).await?;
        let orgs: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT DISTINCT organisation FROM organisations.invitations
             WHERE invited_by = $1 ORDER BY organisation LIMIT $2",
        )
        .bind(me)
        .bind(ERASE_BATCH)
        .fetch_all(&mut *tx)
        .await?;
        if orgs.is_empty() {
            tx.rollback().await?;
            break;
        }
        sqlx::query(
            "SELECT id FROM organisations.organisations
             WHERE id = ANY($1) ORDER BY id FOR UPDATE",
        )
        .bind(&orgs)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE organisations.invitations SET invited_by = NULL
             WHERE invited_by = $1 AND organisation = ANY($2)",
        )
        .bind(me)
        .bind(&orgs)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
    }
    Ok(())
}

// --- Export ---

/// How many rows one export query reads at most.
pub(crate) const EXPORT_PAGE: i64 = 100;

/// One page of the account's memberships for the export.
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
         ORDER BY o.id LIMIT $3",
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

/// One page of the account's open invitations for the export.
pub(crate) async fn export_invitations_page(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    account: &AccountId,
    after_inv: Option<[u8; 16]>,
) -> Result<Vec<InvitationExportRow>, Failure> {
    let after = after_inv.map(|id| id.to_vec()).unwrap_or_default();
    type InvRow = (
        Vec<u8>,
        Vec<u8>,
        String,
        i16,
        Option<Vec<u8>>,
        time::OffsetDateTime,
    );
    let rows: Vec<InvRow> = sqlx::query_as(
        "SELECT i.id, i.organisation, o.name, i.role, i.invited_by, i.created_at
         FROM organisations.invitations i
         JOIN organisations.organisations o ON o.id = i.organisation
         WHERE i.account = $1 AND i.id > $2
         ORDER BY i.id LIMIT $3",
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
            invited_by: invited_by
                .as_deref()
                .and_then(|b| text::org_from_db(b).ok()),
            created_at: created_at.unix_timestamp(),
        });
    }
    // Finding 5: a deleted inviter answers null.
    let inviters: Vec<AccountId> = out
        .iter()
        .filter_map(|r| r.invited_by.map(AccountId::from_bytes))
        .collect();
    if !inviters.is_empty() {
        let gone = standing
            .deleted(&mut *conn, &inviters)
            .await
            .map_err(lookup_failure)?;
        if !gone.is_empty() {
            for row in &mut out {
                if let Some(by) = row.invited_by
                    && gone.contains(&AccountId::from_bytes(by))
                {
                    row.invited_by = None;
                }
            }
        }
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
    pub(crate) invited_by: Option<[u8; 16]>,
    pub(crate) created_at: i64,
}
