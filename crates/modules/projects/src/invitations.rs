//! The invitations of a project, and the members they make.
//!
//! # Lock order
//!
//! 1. Account standings (shared, through `AccountStanding::lock_standing`).
//! 2. Project rows: `FOR UPDATE` in [`invite`] and in both erasures, in
//!    ascending id order there, and `FOR SHARE` in [`accept`].
//! 3. Invitation rows: `FOR UPDATE` in [`accept`], through the unique
//!    constraint in [`invite`], through the delete in [`remove`].

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use ws_core::{AccountStanding, BlockCheck, Standing};
use ws_protocol::AccountId;

use crate::error::{Code, Failure};
use crate::store::{
    ERASE_BATCH, EXPORT_PAGE, ROLE_ADMIN, begin, begin_read, deleted, encode_cursor, id,
    lookup_failure, random_id, refuse_deleted_caller,
};
use crate::text::id_from_db;

/// How many open invitations one project may hold at most.
pub const INVITATION_LIMIT: i64 = 100;

/// The cursor prefix of the caller's own invitations.
pub(crate) const CURSOR_MINE: char = 'i';
/// The cursor prefix of a project's invitations.
pub(crate) const CURSOR_PROJECT: char = 'v';
/// The cursor prefix of a project's members.
pub(crate) const CURSOR_MEMBER: char = 'm';

/// The position a page starts after: the time and the id of a row.
pub(crate) type Position = (OffsetDateTime, [u8; 16]);

/// One open invitation.
#[derive(Debug, Clone)]
pub(crate) struct Invitation {
    pub(crate) id: [u8; 16],
    pub(crate) project: [u8; 16],
    pub(crate) project_name: String,
    pub(crate) account: [u8; 16],
    pub(crate) role: i16,
    /// `None` when the hub deleted the inviter's account.
    pub(crate) invited_by: Option<[u8; 16]>,
    pub(crate) created_at: OffsetDateTime,
}

/// The columns of an [`Invitation`], in its order.
type Row = (
    Vec<u8>,
    Vec<u8>,
    String,
    Vec<u8>,
    i16,
    Option<Vec<u8>>,
    OffsetDateTime,
);

fn from_row(row: Row) -> Result<Invitation, Failure> {
    let (inv_id, project, project_name, account, role, invited_by, created_at) = row;
    Ok(Invitation {
        id: id_from_db(&inv_id)?,
        project: id_from_db(&project)?,
        project_name,
        account: id_from_db(&account)?,
        role,
        invited_by: invited_by.as_deref().map(id_from_db).transpose()?,
        created_at,
    })
}

/// Sets `invited_by` to `None` where the hub deleted the inviter and the
/// erasure of this module has not run yet.
async fn hide_deleted_inviters(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    invitations: &mut [Invitation],
) -> Result<(), Failure> {
    let inviters: Vec<AccountId> = invitations
        .iter()
        .filter_map(|inv| inv.invited_by.map(AccountId::from_bytes))
        .collect();
    let gone = standing
        .deleted(conn, &inviters)
        .await
        .map_err(lookup_failure)?;
    for inv in invitations {
        inv.invited_by = inv
            .invited_by
            .filter(|by| !gone.contains(&AccountId::from_bytes(*by)));
    }
    Ok(())
}

/// The caller's role in the project, or the 404 that a project which does
/// not exist gives too.
async fn require_member(
    conn: &mut PgConnection,
    project: &[u8; 16],
    caller: &AccountId,
) -> Result<i16, Failure> {
    member_role(conn, project, caller)
        .await?
        .ok_or_else(not_a_member)
}

async fn member_role(
    conn: &mut PgConnection,
    project: &[u8; 16],
    account: &AccountId,
) -> Result<Option<i16>, Failure> {
    Ok(sqlx::query_scalar(
        "SELECT role FROM projects.members
         WHERE project = $1 AND member_kind = 0 AND member = $2",
    )
    .bind(&project[..])
    .bind(id(account))
    .fetch_optional(conn)
    .await?)
}

/// The one 404 of the routes that name a project.
pub(crate) fn not_a_member() -> Failure {
    Failure::refuse(
        Code::NotFound,
        "No project with this id exists, or the caller is not a member.",
    )
}

fn below_admin() -> Failure {
    Failure::refuse(Code::Forbidden, "Only an admin or the owner may do this.")
}

fn cannot_invite() -> Failure {
    Failure::refuse(Code::CannotInviteAccount, "This account cannot be invited.")
}

fn invitation_not_found() -> Failure {
    Failure::refuse(
        Code::InvitationNotFound,
        "No open invitation with this id for the caller.",
    )
}

/// Begins a writing transaction and locks the caller's standing. A deleted
/// caller gets 410.
async fn begin_for(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = begin(pool).await?;
    let standings = standing
        .lock_standing(&mut tx, std::slice::from_ref(caller))
        .await
        .map_err(lookup_failure)?;
    if standings.contains(&Standing::Deleted) {
        return Err(deleted());
    }
    Ok(tx)
}

/// The owner or an admin of `project` invites `target` with `role`.
/// Returns the open invitation, and whether it is new.
///
/// The caller's right to invite comes before everything the answer could
/// tell about `target`, so only who may send this invitation reaches the
/// neutral refusal. The lock on the project makes the count of open
/// invitations and the look for an existing one hold until the commit.
pub(crate) async fn invite(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    blocks: &dyn BlockCheck,
    caller: &AccountId,
    project: &[u8; 16],
    target: &AccountId,
    role: i16,
) -> Result<(Invitation, bool), Failure> {
    let mut tx = begin(pool).await?;
    let standings = standing
        .lock_standing(&mut tx, &[*caller, *target])
        .await
        .map_err(lookup_failure)?;
    if standings.first() == Some(&Standing::Deleted) {
        return Err(deleted());
    }

    // The join locks nothing for a caller who is not a member.
    let (caller_role, project_name): (i16, String) = sqlx::query_as(
        "SELECT m.role, p.name FROM projects.members m
         JOIN projects.projects p ON p.id = m.project
         WHERE m.project = $1 AND m.member_kind = 0 AND m.member = $2
         FOR UPDATE OF p",
    )
    .bind(&project[..])
    .bind(id(caller))
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(not_a_member)?;
    if caller_role < ROLE_ADMIN {
        return Err(below_admin());
    }
    if role > ROLE_ADMIN {
        return Err(Failure::refuse(
            Code::InvalidRole,
            "A project has one owner. Invite as contributor or admin.",
        ));
    }
    if caller == target {
        return Err(cannot_invite());
    }
    if member_role(&mut tx, project, target).await?.is_some() {
        return Err(Failure::refuse(
            Code::AlreadyAMember,
            "The account is already a member of this project.",
        ));
    }

    let open: Option<Row> = sqlx::query_as(
        "SELECT i.id, i.project, p.name, i.account, i.role, i.invited_by, i.created_at
         FROM projects.invitations i
         JOIN projects.projects p ON p.id = i.project
         WHERE i.project = $1 AND i.account = $2",
    )
    .bind(&project[..])
    .bind(id(target))
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(row) = open {
        let mut invitation = from_row(row)?;
        hide_deleted_inviters(&mut tx, standing, std::slice::from_mut(&mut invitation)).await?;
        return Ok((invitation, false));
    }

    let count: i64 =
        sqlx::query_scalar("SELECT count(*) FROM projects.invitations WHERE project = $1")
            .bind(&project[..])
            .fetch_one(&mut *tx)
            .await?;
    if count >= INVITATION_LIMIT {
        return Err(Failure::refuse(
            Code::InvitationLimitReached,
            "The project has 100 open invitations, the most it may hold.",
        ));
    }

    if standings.get(1) != Some(&Standing::Active)
        || blocks
            .blocked_between(&mut tx, caller, target)
            .await
            .map_err(lookup_failure)?
    {
        return Err(cannot_invite());
    }

    let inv_id = random_id()?;
    let created_at = sqlx::query_scalar(
        "INSERT INTO projects.invitations (id, project, account, role, invited_by)
         VALUES ($1, $2, $3, $4, $5)
         RETURNING created_at",
    )
    .bind(&inv_id[..])
    .bind(&project[..])
    .bind(id(target))
    .bind(role)
    .bind(id(caller))
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    let invitation = Invitation {
        id: inv_id,
        project: *project,
        project_name,
        account: *target.as_bytes(),
        role,
        invited_by: Some(*caller.as_bytes()),
        created_at,
    };
    Ok((invitation, true))
}

/// The membership an accept made or found.
#[derive(Debug, Clone)]
pub(crate) struct Accepted {
    pub(crate) project_name: String,
    pub(crate) role: i16,
    pub(crate) joined_at: OffsetDateTime,
}

/// The caller accepts an invitation and becomes a member with its role.
///
/// When the invitation is gone and the caller is a member, the answer is
/// the membership, so a repeat converges. A block between the caller and
/// the inviter, in either direction, answers as if there were no invitation.
pub(crate) async fn accept(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    blocks: &dyn BlockCheck,
    caller: &AccountId,
    project: &[u8; 16],
    inv_id: &[u8; 16],
) -> Result<Accepted, Failure> {
    let mut tx = begin_for(pool, standing, caller).await?;

    // Only a member or an invited person takes the lock, or waits for it:
    // to anyone else a project that is locked would answer later than one
    // that does not exist.
    let project_name: String = sqlx::query_scalar(
        "SELECT p.name FROM projects.projects p
         WHERE p.id = $1 AND (
             EXISTS (SELECT 1 FROM projects.invitations i
                     WHERE i.project = p.id AND i.account = $2)
             OR EXISTS (SELECT 1 FROM projects.members m
                        WHERE m.project = p.id AND m.member_kind = 0 AND m.member = $2))
         FOR SHARE OF p",
    )
    .bind(&project[..])
    .bind(id(caller))
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(invitation_not_found)?;

    // A second accept, or a withdrawal, waits here for the first to end.
    let offer: Option<(i16, Option<Vec<u8>>)> = sqlx::query_as(
        "SELECT role, invited_by FROM projects.invitations
         WHERE id = $1 AND project = $2 AND account = $3
         FOR UPDATE",
    )
    .bind(&inv_id[..])
    .bind(&project[..])
    .bind(id(caller))
    .fetch_optional(&mut *tx)
    .await?;
    let Some((role, invited_by)) = offer else {
        let (role, joined_at) = sqlx::query_as(
            "SELECT role, joined_at FROM projects.members
             WHERE project = $1 AND member_kind = 0 AND member = $2",
        )
        .bind(&project[..])
        .bind(id(caller))
        .fetch_optional(&mut *tx)
        .await?
        .ok_or_else(invitation_not_found)?;
        return Ok(Accepted {
            project_name,
            role,
            joined_at,
        });
    };

    if let Some(by) = invited_by.as_deref() {
        let inviter = AccountId::from_bytes(id_from_db(by)?);
        if blocks
            .blocked_between(&mut tx, caller, &inviter)
            .await
            .map_err(lookup_failure)?
        {
            return Err(invitation_not_found());
        }
    }

    sqlx::query("DELETE FROM projects.invitations WHERE id = $1")
        .bind(&inv_id[..])
        .execute(&mut *tx)
        .await?;
    let joined_at = sqlx::query_scalar(
        "INSERT INTO projects.members (project, member_kind, member, role)
         VALUES ($1, 0, $2, $3)
         RETURNING joined_at",
    )
    .bind(&project[..])
    .bind(id(caller))
    .bind(role)
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Accepted {
        project_name,
        role,
        joined_at,
    })
}

/// Removes an invitation: the invited person declines it, or the owner or
/// an admin withdraws it. Succeeds when there is nothing to remove.
///
/// A caller who is not a member always succeeds, whatever exists, and a
/// contributor who declines nothing is always refused, so the answer tells
/// neither whether the invitation exists.
pub(crate) async fn remove(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    project: &[u8; 16],
    inv_id: &[u8; 16],
) -> Result<(), Failure> {
    let mut tx = begin_for(pool, standing, caller).await?;
    let role = member_role(&mut tx, project, caller).await?;
    if role.is_some_and(|role| role < ROLE_ADMIN) {
        return Err(below_admin());
    }
    sqlx::query(
        "DELETE FROM projects.invitations
         WHERE id = $1 AND project = $2 AND (account = $3 OR $4)",
    )
    .bind(&inv_id[..])
    .bind(&project[..])
    .bind(id(caller))
    .bind(role.is_some())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// One page of a list, and the cursor of the next page.
#[derive(Debug, Clone)]
pub(crate) struct Page<T> {
    pub(crate) items: Vec<T>,
    pub(crate) next: Option<String>,
}

/// The caller's own open invitations, newest first.
///
/// Leaves out an invitation when a block stands between the caller and its
/// inviter. A page can then hold fewer entries than `limit`, or none, and
/// still have a next one.
pub(crate) async fn mine(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    blocks: &dyn BlockCheck,
    caller: &AccountId,
    after: Option<Position>,
    limit: usize,
) -> Result<Page<Invitation>, Failure> {
    let mut tx = begin_read(pool).await?;
    refuse_deleted_caller(&mut tx, standing, caller).await?;
    // Twice the page, so a few blocked inviters do not make it short.
    let batch = limit.saturating_add(1).saturating_mul(2);
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT i.id, i.project, p.name, i.account, i.role, i.invited_by, i.created_at
         FROM projects.invitations i
         JOIN projects.projects p ON p.id = i.project
         WHERE i.account = $1
           AND (i.created_at, i.id) < (coalesce($2, 'infinity'::timestamptz), coalesce($3, ''::bytea))
         ORDER BY i.created_at DESC, i.id DESC
         LIMIT $4",
    )
    .bind(id(caller))
    .bind(after.map(|(at, _)| at))
    .bind(after.map(|(_, key)| key.to_vec()))
    .bind(i64::try_from(batch).unwrap_or(i64::MAX))
    .fetch_all(&mut *tx)
    .await?;

    let mut more = rows.len() >= batch;
    let mut items = Vec::new();
    // The last row this page looked at: the next page starts after it.
    let mut last = None;
    for row in rows {
        if items.len() >= limit {
            more = true;
            break;
        }
        let invitation = from_row(row)?;
        last = Some((invitation.created_at, invitation.id));
        let blocked = match invitation.invited_by {
            Some(by) => blocks
                .blocked_between(&mut tx, caller, &AccountId::from_bytes(by))
                .await
                .map_err(lookup_failure)?,
            None => false,
        };
        if !blocked {
            items.push(invitation);
        }
    }
    hide_deleted_inviters(&mut tx, standing, &mut items).await?;
    let next = last
        .filter(|_| more)
        .map(|(at, key)| encode_cursor(CURSOR_MINE, at, &key));
    Ok(Page { items, next })
}

/// The open invitations of a project, newest first, for its owner and its
/// admins.
pub(crate) async fn of_project(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    project: &[u8; 16],
    after: Option<Position>,
    limit: usize,
) -> Result<Page<Invitation>, Failure> {
    let mut tx = begin_read(pool).await?;
    refuse_deleted_caller(&mut tx, standing, caller).await?;
    if require_member(&mut tx, project, caller).await? < ROLE_ADMIN {
        return Err(below_admin());
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT i.id, i.project, p.name, i.account, i.role, i.invited_by, i.created_at
         FROM projects.invitations i
         JOIN projects.projects p ON p.id = i.project
         WHERE i.project = $1
           AND (i.created_at, i.id) < (coalesce($2, 'infinity'::timestamptz), coalesce($3, ''::bytea))
         ORDER BY i.created_at DESC, i.id DESC
         LIMIT $4",
    )
    .bind(&project[..])
    .bind(after.map(|(at, _)| at))
    .bind(after.map(|(_, key)| key.to_vec()))
    .bind(i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX))
    .fetch_all(&mut *tx)
    .await?;
    let more = rows.len() > limit;
    let mut items = rows
        .into_iter()
        .take(limit)
        .map(from_row)
        .collect::<Result<Vec<_>, _>>()?;
    hide_deleted_inviters(&mut tx, standing, &mut items).await?;
    let next = items
        .last()
        .filter(|_| more)
        .map(|inv| encode_cursor(CURSOR_PROJECT, inv.created_at, &inv.id));
    Ok(Page { items, next })
}

/// One member of a project.
#[derive(Debug, Clone)]
pub(crate) struct Member {
    pub(crate) account: [u8; 16],
    pub(crate) role: i16,
    pub(crate) joined_at: OffsetDateTime,
}

/// The people who are members of a project, newest first, for every member.
pub(crate) async fn members(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    project: &[u8; 16],
    after: Option<Position>,
    limit: usize,
) -> Result<Page<Member>, Failure> {
    let mut tx = begin_read(pool).await?;
    refuse_deleted_caller(&mut tx, standing, caller).await?;
    require_member(&mut tx, project, caller).await?;
    let rows: Vec<(Vec<u8>, i16, OffsetDateTime)> = sqlx::query_as(
        "SELECT member, role, joined_at FROM projects.members
         WHERE project = $1 AND member_kind = 0
           AND (joined_at, member) < (coalesce($2, 'infinity'::timestamptz), coalesce($3, ''::bytea))
         ORDER BY joined_at DESC, member DESC
         LIMIT $4",
    )
    .bind(&project[..])
    .bind(after.map(|(at, _)| at))
    .bind(after.map(|(_, key)| key.to_vec()))
    .bind(i64::try_from(limit.saturating_add(1)).unwrap_or(i64::MAX))
    .fetch_all(&mut *tx)
    .await?;
    let more = rows.len() > limit;
    let mut items = Vec::new();
    for (account, role, joined_at) in rows.into_iter().take(limit) {
        items.push(Member {
            account: id_from_db(&account)?,
            role,
            joined_at,
        });
    }
    let next = items
        .last()
        .filter(|_| more)
        .map(|member| encode_cursor(CURSOR_MEMBER, member.joined_at, &member.account));
    Ok(Page { items, next })
}

/// Removes the invitations a deleted account received, and clears
/// `invited_by` on those it sent, which belong to the project.
///
/// Works in batches of projects and locks their rows in ascending id order,
/// as [`crate::store::erase`] does. A second run does nothing.
pub(crate) async fn erase(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    let me = id(account);
    loop {
        let mut tx = begin(pool).await?;
        let projects: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT DISTINCT project FROM projects.invitations
             WHERE account = $1 OR invited_by = $1
             ORDER BY project
             LIMIT $2",
        )
        .bind(me)
        .bind(ERASE_BATCH)
        .fetch_all(&mut *tx)
        .await?;
        if projects.is_empty() {
            return Ok(());
        }
        sqlx::query("SELECT 1 FROM projects.projects WHERE id = ANY($1) ORDER BY id FOR UPDATE")
            .bind(&projects)
            .execute(&mut *tx)
            .await?;
        sqlx::query("DELETE FROM projects.invitations WHERE project = ANY($1) AND account = $2")
            .bind(&projects)
            .bind(me)
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "UPDATE projects.invitations SET invited_by = NULL
             WHERE project = ANY($1) AND invited_by = $2",
        )
        .bind(&projects)
        .bind(me)
        .execute(&mut *tx)
        .await?;
        tx.commit().await?;
    }
}

/// One page of the open invitations the account received, for the export:
/// up to [`EXPORT_PAGE`] after the invitation `after`, by id.
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    account: &AccountId,
    after: Option<[u8; 16]>,
) -> Result<Vec<Invitation>, Failure> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT i.id, i.project, p.name, i.account, i.role, i.invited_by, i.created_at
         FROM projects.invitations i
         JOIN projects.projects p ON p.id = i.project
         WHERE i.account = $1 AND i.id > $2
         ORDER BY i.id
         LIMIT $3",
    )
    .bind(id(account))
    .bind(after.map(|id| id.to_vec()).unwrap_or_default())
    .bind(EXPORT_PAGE)
    .fetch_all(&mut *conn)
    .await?;
    let mut invitations = rows
        .into_iter()
        .map(from_row)
        .collect::<Result<Vec<_>, _>>()?;
    hide_deleted_inviters(conn, standing, &mut invitations).await?;
    Ok(invitations)
}
