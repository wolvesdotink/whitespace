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
    [u8; 16],
    [u8; 16],
    String,
    [u8; 16],
    i16,
    Option<[u8; 16]>,
    OffsetDateTime,
);

fn from_row(row: Row) -> Invitation {
    let (id, project, project_name, account, role, invited_by, created_at) = row;
    Invitation {
        id,
        project,
        project_name,
        account,
        role,
        invited_by,
        created_at,
    }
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

/// The inviters with whom a block stands, in either direction.
async fn blocked(
    conn: &mut PgConnection,
    blocks: &dyn BlockCheck,
    caller: &AccountId,
    inviters: impl Iterator<Item = [u8; 16]>,
) -> Result<Vec<AccountId>, Failure> {
    let inviters: Vec<AccountId> = inviters.map(AccountId::from_bytes).collect();
    blocks
        .blocked_among(conn, caller, &inviters)
        .await
        .map_err(lookup_failure)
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

    // The join locks nothing for a caller who is not a member. It reads the
    // role before it waits for the lock, which holds while no route lowers a
    // role or removes a member: a route that does must read it again here.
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
        let mut invitation = from_row(row);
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
                     WHERE i.id = $3 AND i.project = p.id AND i.account = $2)
             OR EXISTS (SELECT 1 FROM projects.members m
                        WHERE m.project = p.id AND m.member_kind = 0 AND m.member = $2))
         FOR SHARE OF p",
    )
    .bind(&project[..])
    .bind(id(caller))
    .bind(&inv_id[..])
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(invitation_not_found)?;

    // A second accept, or a withdrawal, waits here for the first to end.
    let offer: Option<(i16, Option<[u8; 16]>)> = sqlx::query_as(
        "SELECT role, invited_by FROM projects.invitations
         WHERE id = $1 AND project = $2 AND account = $3
         FOR UPDATE",
    )
    .bind(&inv_id[..])
    .bind(&project[..])
    .bind(id(caller))
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((role, invited_by)) = offer {
        let hidden = blocked(&mut tx, blocks, caller, invited_by.into_iter()).await?;
        if !hidden.is_empty() {
            return Err(invitation_not_found());
        }
        sqlx::query("DELETE FROM projects.invitations WHERE id = $1")
            .bind(&inv_id[..])
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO projects.members (project, member_kind, member, role)
             VALUES ($1, 0, $2, $3)",
        )
        .bind(&project[..])
        .bind(id(caller))
        .bind(role)
        .execute(&mut *tx)
        .await?;
    }

    // The membership this accept made, or an earlier one.
    let (role, joined_at) = sqlx::query_as(
        "SELECT role, joined_at FROM projects.members
         WHERE project = $1 AND member_kind = 0 AND member = $2",
    )
    .bind(&project[..])
    .bind(id(caller))
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(invitation_not_found)?;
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

/// The first `limit` of `rows`, with a cursor after the last of them when
/// there are more.
fn page<T>(
    mut rows: Vec<T>,
    limit: usize,
    prefix: char,
    position: impl Fn(&T) -> Position,
) -> Page<T> {
    let more = rows.len() > limit;
    rows.truncate(limit);
    let next = rows.last().filter(|_| more).map(|row| {
        let (at, key) = position(row);
        encode_cursor(prefix, at, &key)
    });
    Page { items: rows, next }
}

/// The most rows one batch of [`mine`] reads.
const MAX_BATCH: i64 = 1024;

/// The caller's own open invitations, newest first.
///
/// Leaves out an invitation when a block stands between the caller and its
/// inviter, before it chooses the page: the read goes on in batches until
/// it holds one invitation more than the page, or the rows end. So neither
/// the length of a page nor its cursor tells that a row was left out.
pub(crate) async fn mine(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    blocks: &dyn BlockCheck,
    caller: &AccountId,
    mut after: Option<Position>,
    limit: usize,
) -> Result<Page<Invitation>, Failure> {
    let mut tx = begin_read(pool).await?;
    refuse_deleted_caller(&mut tx, standing, caller).await?;
    let mut batch = one_more(limit);
    let mut shown = Vec::new();
    let mut ended = false;
    while shown.len() <= limit && !ended {
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT i.id, i.project, p.name, i.account, i.role, i.invited_by, i.created_at
             FROM projects.invitations i
             JOIN projects.projects p ON p.id = i.project
             WHERE i.account = $1
               AND (i.created_at, i.id) < (coalesce($2, 'infinity'), coalesce($3, ''::bytea))
             ORDER BY i.created_at DESC, i.id DESC
             LIMIT $4",
        )
        .bind(id(caller))
        .bind(after.map(|(at, _)| at))
        .bind(after.map(|(_, key)| key))
        .bind(batch)
        .fetch_all(&mut *tx)
        .await?;
        ended = i64::try_from(rows.len()).unwrap_or(i64::MAX) < batch;
        let rows: Vec<Invitation> = rows.into_iter().map(from_row).collect();
        if let Some(last) = rows.last() {
            after = Some((last.created_at, last.id));
        }
        let inviters = rows.iter().filter_map(|inv| inv.invited_by);
        let hidden = blocked(&mut tx, blocks, caller, inviters).await?;
        shown.extend(rows.into_iter().filter(|inv| {
            !inv.invited_by
                .is_some_and(|by| hidden.contains(&AccountId::from_bytes(by)))
        }));
        batch = batch.saturating_mul(2).min(MAX_BATCH);
    }
    hide_deleted_inviters(&mut tx, standing, &mut shown).await?;
    Ok(page(shown, limit, CURSOR_MINE, |inv| {
        (inv.created_at, inv.id)
    }))
}

/// How many rows to read to know whether a page of `limit` has a next one.
fn one_more(limit: usize) -> i64 {
    i64::try_from(limit).unwrap_or(i64::MAX).saturating_add(1)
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
           AND (i.created_at, i.id) < (coalesce($2, 'infinity'), coalesce($3, ''::bytea))
         ORDER BY i.created_at DESC, i.id DESC
         LIMIT $4",
    )
    .bind(&project[..])
    .bind(after.map(|(at, _)| at))
    .bind(after.map(|(_, key)| key))
    .bind(one_more(limit))
    .fetch_all(&mut *tx)
    .await?;
    let mut items: Vec<Invitation> = rows.into_iter().map(from_row).collect();
    hide_deleted_inviters(&mut tx, standing, &mut items).await?;
    Ok(page(items, limit, CURSOR_PROJECT, |inv| {
        (inv.created_at, inv.id)
    }))
}

/// One member of a project: the account, the role and when they joined.
pub(crate) type Member = ([u8; 16], i16, OffsetDateTime);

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
    let rows: Vec<Member> = sqlx::query_as(
        "SELECT member, role, joined_at FROM projects.members
         WHERE project = $1 AND member_kind = 0
           AND (joined_at, member) < (coalesce($2, 'infinity'), coalesce($3, ''::bytea))
         ORDER BY joined_at DESC, member DESC
         LIMIT $4",
    )
    .bind(&project[..])
    .bind(after.map(|(at, _)| at))
    .bind(after.map(|(_, key)| key))
    .bind(one_more(limit))
    .fetch_all(&mut *tx)
    .await?;
    Ok(page(rows, limit, CURSOR_MEMBER, |&(account, _, at)| {
        (at, account)
    }))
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
    let mut invitations: Vec<Invitation> = rows.into_iter().map(from_row).collect();
    hide_deleted_inviters(conn, standing, &mut invitations).await?;
    Ok(invitations)
}
