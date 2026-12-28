//! The invitations of a project, and the members they make. The lock order
//! is in [`crate::store`].

use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use ws_core::{
    AccountStanding, BlockCheck, LookupError, LookupFuture, Page, Position, ProjectPlace,
    ProjectPlaces, Standing, begin_write, one_more, without_blocked,
};
use ws_protocol::AccountId;

use crate::acting::Acting;
use crate::error::{Code, Failure};
use crate::named::is_named;
use crate::pages::role_of;
use crate::store::{
    ERASE_BATCH, EXPORT_PAGE, Member, ORGANISATION, ROLE_ADMIN, ROLE_OWNER, announce, below_admin,
    id, membership, not_a_member, random_id, require_member, tell,
};

/// How many open invitations one project may hold at most.
const INVITATION_LIMIT: i64 = 100;

/// The cursor prefix of the caller's own invitations.
pub(crate) const CURSOR_MINE: char = 'i';
/// The cursor prefix of a project's invitations.
pub(crate) const CURSOR_PROJECT: char = 'v';

/// One open invitation.
#[derive(Debug, Clone)]
pub(crate) struct Invitation {
    pub(crate) id: [u8; 16],
    pub(crate) project: [u8; 16],
    pub(crate) project_name: String,
    pub(crate) account: [u8; 16],
    /// 0 for a person, or [`ORGANISATION`](crate::store::ORGANISATION).
    pub(crate) kind: i16,
    pub(crate) role: i16,
    /// `None` when the hub deleted the inviter's account.
    pub(crate) invited_by: Option<[u8; 16]>,
    pub(crate) created_at: OffsetDateTime,
    /// Since when the project is public, or when it goes public.
    pub(crate) public_at: Option<OffsetDateTime>,
}

/// The columns of an [`Invitation`], in its order.
type Row = (
    [u8; 16],
    [u8; 16],
    String,
    [u8; 16],
    i16,
    i16,
    Option<[u8; 16]>,
    OffsetDateTime,
    Option<OffsetDateTime>,
);

fn from_row(row: Row) -> Invitation {
    let (id, project, project_name, account, kind, role, invited_by, created_at, public_at) = row;
    Invitation {
        id,
        project,
        project_name,
        account,
        kind,
        role,
        invited_by,
        created_at,
        public_at,
    }
}

fn inviter(invitation: &Invitation) -> Option<AccountId> {
    invitation.invited_by.map(AccountId::from_bytes)
}

/// Sets `invited_by` to `None` where the hub deleted the inviter and the
/// erasure of this module has not run yet.
async fn hide_deleted_inviters(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    invitations: &mut [Invitation],
) -> Result<(), Failure> {
    let inviters: Vec<AccountId> = invitations.iter().filter_map(inviter).collect();
    let gone = standing.deleted(conn, &inviters).await?;
    for inv in invitations {
        inv.invited_by = inv
            .invited_by
            .filter(|by| !gone.contains(&AccountId::from_bytes(*by)));
    }
    Ok(())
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

/// The owner or an admin of `project` invites `target` with `role`.
/// Returns the open invitation, and whether it is new.
///
/// The caller's right to invite comes before everything the answer could
/// tell about `target`, so only who may send this invitation reaches the
/// neutral refusal. An organisation invites while its page is public. The lock on the project makes the count of open
/// invitations and the look for an existing one hold until the commit.
pub(crate) async fn invite(
    acting: &Acting<'_>,
    project: &[u8; 16],
    target: &AccountId,
    role: i16,
) -> Result<(Invitation, bool), Failure> {
    let (mut tx, actor, standing) = acting.begin_write_on_in(project, target).await?;
    let caller = &actor.account;
    let (project_name, caller_role) = acting
        .lock(&mut tx, project, &actor)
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
    // The invitation shows its name to people who did not look for it.
    if acting.kind(caller) == ORGANISATION {
        acting.refuse_unverified(&mut tx, caller).await?;
    }
    if membership(&mut tx, project, target).await?.is_some() {
        return Err(Failure::refuse(
            Code::AlreadyAMember,
            "The account is already a member of this project.",
        ));
    }

    let open: Option<Row> = sqlx::query_as(
        "SELECT i.id, i.project, p.name, i.account, i.account_kind, i.role, i.invited_by, i.created_at, p.public_at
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
        hide_deleted_inviters(
            &mut tx,
            acting.standing,
            std::slice::from_mut(&mut invitation),
        )
        .await?;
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

    let kind = i16::from(standing == Standing::Organisation);
    let joins = match standing {
        Standing::Active => true,
        Standing::Organisation => acting.is_public(&mut tx, target).await?,
        _ => false,
    };
    let blocks = acting.blocks()?;
    if !joins || blocks.blocked_between(&mut tx, caller, target).await? {
        return Err(cannot_invite());
    }

    let inv_id = random_id()?;
    let (created_at, public_at) = sqlx::query_as(
        "INSERT INTO projects.invitations (id, project, account, account_kind, role, invited_by)
         VALUES ($1, $2, $3, $4, $5, $6)
         RETURNING created_at, (SELECT public_at FROM projects.projects WHERE id = $2)",
    )
    .bind(&inv_id[..])
    .bind(&project[..])
    .bind(id(target))
    .bind(kind)
    .bind(role)
    .bind(id(caller))
    .fetch_one(&mut *tx)
    .await?;
    tell(&mut tx, project, id(target), false).await?;
    tx.commit().await?;
    let invitation = Invitation {
        id: inv_id,
        project: *project,
        project_name,
        account: *target.as_bytes(),
        kind,
        role,
        invited_by: Some(*caller.as_bytes()),
        created_at,
        public_at,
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
/// Whoever joins a project that is or goes public is told, since they may have
/// read the invitation before that was announced.
pub(crate) async fn accept(
    acting: &Acting<'_>,
    project: &[u8; 16],
    inv_id: &[u8; 16],
) -> Result<Accepted, Failure> {
    let (mut tx, ref caller) = acting.begin_write().await?;

    // Only a member or an invited person takes the lock, or waits for it,
    // as in `lock_for_member`. An archived project has no invitations.
    let (project_name, announced, private): (String, bool, bool) = sqlx::query_as(
        "SELECT p.name, p.public_at IS NOT NULL,
                coalesce(p.public_at > clock_timestamp(), TRUE) FROM projects.projects p
         WHERE p.id = $1 AND (
             EXISTS (SELECT 1 FROM projects.invitations i
                     WHERE i.id = $3 AND i.project = p.id AND i.account = $2)
             OR EXISTS (SELECT 1 FROM projects.members m
                        WHERE m.project = p.id AND m.member = $2))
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
        // First, so that the answer is the one for an invitation that is gone.
        let blocks = acting.blocks()?;
        if let Some(by) = invited_by.map(AccountId::from_bytes)
            && blocks.blocked_between(&mut tx, caller, &by).await?
        {
            return Err(invitation_not_found());
        }
        let kind = acting.kind(caller);
        if kind == ORGANISATION {
            acting.refuse_unverified(&mut tx, caller).await?;
        }
        sqlx::query("DELETE FROM projects.invitations WHERE id = $1")
            .bind(&inv_id[..])
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO projects.members (project, member_kind, member, role)
             VALUES ($1, $2, $3, $4)",
        )
        .bind(&project[..])
        .bind(kind)
        .bind(id(caller))
        .bind(role)
        .execute(&mut *tx)
        .await?;
        if private {
            acting.note_left(&mut tx, project, caller, false).await?;
        }
        if announced {
            announce(&mut tx, project, &[*caller.as_bytes()]).await?;
        }
    }

    // The membership this accept made, or an earlier one.
    let member = membership(&mut tx, project, caller).await?;
    let Member {
        role, joined_at, ..
    } = member.ok_or_else(invitation_not_found)?;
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
/// neither whether the invitation exists. A suspended caller withdraws only an
/// invitation they sent.
pub(crate) async fn remove(
    acting: &Acting<'_>,
    project: &[u8; 16],
    inv_id: &[u8; 16],
) -> Result<(), Failure> {
    let (mut tx, actor) = acting.begin_write_in(project).await?;
    let caller = &actor.account;
    let member = membership(&mut tx, project, caller).await?;
    if member
        .as_ref()
        .is_some_and(|member| member.role < ROLE_ADMIN)
    {
        return Err(below_admin());
    }
    let own: Option<bool> = sqlx::query_scalar(
        "DELETE FROM projects.invitations
         WHERE id = $1 AND project = $2 AND (account = $3 OR $4)
         RETURNING coalesce(account = $3 OR invited_by = $3, FALSE)",
    )
    .bind(&inv_id[..])
    .bind(&project[..])
    .bind(id(caller))
    .bind(member.is_some())
    .fetch_optional(&mut *tx)
    .await?;
    if own == Some(false) {
        acting.signed.caller().refuse_suspended()?;
    }
    tx.commit().await?;
    Ok(())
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
    acting: &Acting<'_>,
    mut after: Option<Position>,
    limit: usize,
) -> Result<Page<Invitation>, Failure> {
    let (mut tx, ref caller) = acting.begin_read().await?;
    let mut batch = one_more(limit);
    let mut shown = Vec::new();
    let mut ended = false;
    while shown.len() <= limit && !ended {
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT i.id, i.project, p.name, i.account, i.account_kind, i.role, i.invited_by, i.created_at, p.public_at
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
        shown.extend(without_blocked(&mut tx, acting.blocks()?, caller, rows, inviter).await?);
        batch = batch.saturating_mul(2).min(MAX_BATCH);
    }
    hide_deleted_inviters(&mut tx, acting.standing, &mut shown).await?;
    Ok(Page::new(shown, limit, CURSOR_MINE, |inv| {
        (inv.created_at, inv.id)
    }))
}

/// The module's [`ProjectPlaces`], [`Pages`](ws_core::Pages) and
/// [`ProjectFounding`](ws_core::ProjectFounding), for the app state.
#[derive(Debug, Clone, Copy, Default)]
pub struct PlaceRecords;

/// The project of a member, their role, whether it is archived, since when it is
/// public, and the day before which no paid part takes it public, both in Unix
/// seconds.
type PlaceRow = ([u8; 16], i16, bool, Option<i64>, Option<i64>);

impl ProjectPlaces for PlaceRecords {
    fn project_places<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        ids: &'a [[u8; 16]],
    ) -> LookupFuture<'a, Vec<([u8; 16], ProjectPlace)>> {
        Box::pin(async move {
            let ids: Vec<&[u8]> = ids.iter().map(|id| &id[..]).collect();
            let invited: Vec<([u8; 16], Option<[u8; 16]>)> = sqlx::query_as(
                "SELECT project, invited_by FROM projects.invitations
                 WHERE account = $1 AND project = ANY($2)",
            )
            .bind(id(account))
            .bind(&ids)
            .fetch_all(&mut *conn)
            .await?;
            let member: Vec<PlaceRow> = sqlx::query_as(
                "SELECT m.project, m.role, p.archived_at IS NOT NULL, floor(extract(epoch FROM p.public_at))::bigint,
                        CASE WHEN p.part_from IS NOT NULL
                                  AND coalesce(p.public_at > now(), p.archived_at IS NULL)
                             THEN floor(extract(epoch FROM least(p.public_at, p.part_from)))::bigint
                        END
                 FROM projects.members m JOIN projects.projects p ON p.id = m.project
                 WHERE m.member = $1 AND m.project = ANY($2)",
            )
            .bind(id(account))
            .bind(&ids)
            .fetch_all(&mut *conn)
            .await?;
            let named: Vec<([u8; 16], [u8; 16])> = sqlx::query_as(
                "SELECT project, organisation FROM projects.named
                 WHERE person = $1 AND project = ANY($2)",
            )
            .bind(id(account))
            .bind(&ids)
            .fetch_all(conn)
            .await?;
            let mut places = Vec::new();
            for (project, by) in named {
                places.push((project, ProjectPlace::Named(AccountId::from_bytes(by))));
            }
            for (project, by) in invited {
                let by = by.map(AccountId::from_bytes);
                places.push((project, ProjectPlace::Invited(by)));
            }
            for (project, role, is_archived, public_at, part_from) in member {
                let role = match role {
                    ROLE_OWNER => ProjectPlace::Owner,
                    ROLE_ADMIN => ProjectPlace::Admin,
                    _ => ProjectPlace::Contributor,
                };
                places.push((project, role));
                places.extend(is_archived.then_some((project, ProjectPlace::Archived)));
                places.extend(public_at.map(|at| (project, ProjectPlace::Announced(at))));
                places.extend(part_from.map(|at| (project, ProjectPlace::PartExpected(at))));
            }
            Ok(places)
        })
    }

    fn may_post<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        author: &'a AccountId,
        project: &'a [u8; 16],
    ) -> LookupFuture<'a, bool> {
        Box::pin(holds(conn, project, author, i16::MIN, false))
    }

    fn is_private<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            // Not `now()`: the project may have gone public while the caller's
            // transaction waited for its lock.
            let private: Option<bool> = sqlx::query_scalar(
                "SELECT coalesce(public_at > clock_timestamp(), TRUE)
                 FROM projects.projects WHERE id = $1",
            )
            .bind(&project[..])
            .fetch_optional(conn)
            .await?;
            Ok(private.unwrap_or(false))
        })
    }

    fn manages<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        person: &'a AccountId,
        project: &'a [u8; 16],
    ) -> LookupFuture<'a, bool> {
        Box::pin(holds(conn, project, person, ROLE_ADMIN, true))
    }

    fn named<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
        organisation: &'a AccountId,
        person: &'a AccountId,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move { Ok(is_named(conn, project, organisation, person).await?) })
    }

    fn keep_names<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        project: &'a [u8; 16],
    ) -> LookupFuture<'a, ()> {
        Box::pin(async move {
            sqlx::query("SELECT 1 FROM projects.projects WHERE id = $1 FOR SHARE")
                .bind(&project[..])
                .execute(conn)
                .await?;
            Ok(())
        })
    }
}

/// Whether `person` holds at least `role` in `project`, which is not archived
/// unless `archived` allows it. If so, the project stays locked, shared.
async fn holds(
    conn: &mut PgConnection,
    project: &[u8; 16],
    person: &AccountId,
    role: i16,
    archived: bool,
) -> Result<bool, LookupError> {
    // Asked before the lock too, which a stranger must not wait for.
    if role_of(conn, project, person).await? < Some(role) {
        return Ok(false);
    }
    let locked = sqlx::query(
        "SELECT 1 FROM projects.projects WHERE id = $1 AND ($2 OR archived_at IS NULL) FOR SHARE",
    )
    .bind(&project[..])
    .bind(archived)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(locked.is_some() && role_of(conn, project, person).await? >= Some(role))
}

/// The open invitations of a project, newest first, for its owner and its
/// admins.
pub(crate) async fn of_project(
    acting: &Acting<'_>,
    project: &[u8; 16],
    after: Option<Position>,
    limit: usize,
) -> Result<Page<Invitation>, Failure> {
    let (mut tx, actor) = acting.begin_read_in(project).await?;
    if require_member(&mut tx, project, &actor.account).await? < ROLE_ADMIN {
        return Err(below_admin());
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT i.id, i.project, p.name, i.account, i.account_kind, i.role, i.invited_by, i.created_at, p.public_at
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
    hide_deleted_inviters(&mut tx, acting.standing, &mut items).await?;
    Ok(Page::new(items, limit, CURSOR_PROJECT, |inv| {
        (inv.created_at, inv.id)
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
        let mut tx = begin_write(pool).await?;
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
/// up to [`EXPORT_PAGE`] after the invitation `after`, by id, and the last
/// id read, or `None` at the end. Leaves out what [`mine`] leaves out.
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    blocks: &dyn BlockCheck,
    account: &AccountId,
    after: Option<[u8; 16]>,
) -> Result<(Vec<Invitation>, Option<[u8; 16]>), Failure> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT i.id, i.project, p.name, i.account, i.account_kind, i.role, i.invited_by, i.created_at, p.public_at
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
    let rows: Vec<Invitation> = rows.into_iter().map(from_row).collect();
    let last = rows.last().map(|inv| inv.id);
    let mut shown = without_blocked(conn, blocks, account, rows, inviter).await?;
    hide_deleted_inviters(conn, standing, &mut shown).await?;
    Ok((shown, last))
}
