//! The invitations of an organisation, and the members they make. The lock
//! order is in [`crate::store`].

use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use ws_core::{
    AccountInvited, AccountStanding, BlockCheck, Caller, LookupFuture, OpenInvitations,
    OrganisationAccounts, Page, Position, Standing, begin_read_as, begin_write, begin_write_as,
    begin_write_on, hex, one_more, publish, without_blocked,
};
use ws_protocol::AccountId;

use crate::error::{Code, Failure};
use crate::store::{
    ERASE_BATCH, EXPORT_PAGE, ROLE_ADMIN, id, lock_for_member, membership, not_a_member, random_id,
    require_member,
};

/// How many open invitations one organisation may hold at most.
const INVITATION_LIMIT: i64 = 100;

/// The cursor prefix of the caller's own invitations.
pub(crate) const CURSOR_MINE: char = 'i';
/// The cursor prefix of an organisation's invitations.
pub(crate) const CURSOR_THEIRS: char = 'v';

/// One open invitation.
#[derive(Debug, Clone)]
pub(crate) struct Invitation {
    pub(crate) id: [u8; 16],
    pub(crate) org: [u8; 16],
    pub(crate) org_name: String,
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
    let (id, org, org_name, account, role, invited_by, created_at) = row;
    Invitation {
        id,
        org,
        org_name,
        account,
        role,
        invited_by,
        created_at,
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

fn below_admin(detail: &'static str) -> Failure {
    Failure::refuse(Code::Forbidden, detail)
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

/// An admin or owner of the organisation invites `target` with `role`.
/// Returns the open invitation, and whether it is new.
///
/// The caller's right to invite comes before everything the answer could
/// tell about `target`, so only who may send this invitation reaches the
/// neutral refusal. The lock on the organisation makes the count of open
/// invitations and the look for an existing one hold until the commit. No new
/// device invites an owner or an admin.
#[expect(
    clippy::too_many_arguments,
    reason = "three answers of other modules, the signer and what the invitation says"
)]
pub(crate) async fn invite(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    accounts: &dyn OrganisationAccounts,
    blocks: &dyn BlockCheck,
    signer: &Caller,
    org: &[u8; 16],
    target: &AccountId,
    role: i16,
) -> Result<(Invitation, bool), Failure> {
    let caller = &signer.account();
    let (mut tx, target_standing) = begin_write_on::<Code>(pool, standing, caller, target).await?;

    let (org_name, caller_role) = lock_for_member(&mut tx, org, caller)
        .await?
        .ok_or_else(not_a_member)?;
    if caller_role < ROLE_ADMIN {
        return Err(below_admin("Only an admin or an owner may invite."));
    }
    if role > caller_role {
        return Err(Failure::refuse(
            Code::InvalidRole,
            "Only an owner may invite an owner.",
        ));
    }
    if role >= ROLE_ADMIN {
        let device = signer.key_id();
        accounts.refuse_new_device(&mut tx, device).await?;
    }
    if caller == target {
        return Err(cannot_invite());
    }
    if membership(&mut tx, org, target).await?.is_some() {
        return Err(Failure::refuse(
            Code::AlreadyAMember,
            "The account is already a member of this organisation.",
        ));
    }

    let open: Option<Row> = sqlx::query_as(
        "SELECT i.id, i.organisation, o.name, i.account, i.role, i.invited_by, i.created_at
         FROM organisations.invitations i
         JOIN organisations.organisations o ON o.id = i.organisation
         WHERE i.organisation = $1 AND i.account = $2",
    )
    .bind(&org[..])
    .bind(id(target))
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(row) = open {
        let mut invitation = from_row(row);
        hide_deleted_inviters(&mut tx, standing, std::slice::from_mut(&mut invitation)).await?;
        return Ok((invitation, false));
    }

    let count: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM organisations.invitations WHERE organisation = $1",
    )
    .bind(&org[..])
    .fetch_one(&mut *tx)
    .await?;
    if count >= INVITATION_LIMIT {
        return Err(Failure::refuse(
            Code::InvitationLimitReached,
            "The organisation has 100 open invitations, the most it may hold.",
        ));
    }

    if target_standing != Standing::Active
        || blocks.blocked_between(&mut tx, caller, target).await?
    {
        return Err(cannot_invite());
    }

    let inv_id = random_id()?;
    let created_at = sqlx::query_scalar(
        "INSERT INTO organisations.invitations (id, organisation, account, role, invited_by)
         VALUES ($1, $2, $3, $4, $5)
         RETURNING created_at",
    )
    .bind(&inv_id[..])
    .bind(&org[..])
    .bind(id(target))
    .bind(role)
    .bind(id(caller))
    .fetch_one(&mut *tx)
    .await?;
    let event = AccountInvited {
        organisation: hex(org),
        account: hex(id(target)),
    };
    publish(&mut tx, &event).await.map_err(|err| match err {
        ws_core::Error::Database(err) => Failure::Database(err),
        _ => Failure::Internal("an event could not be published"),
    })?;
    tx.commit().await?;
    let invitation = Invitation {
        id: inv_id,
        org: *org,
        org_name,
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
    pub(crate) org_name: String,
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
    org: &[u8; 16],
    inv_id: &[u8; 16],
) -> Result<Accepted, Failure> {
    let mut tx = begin_write_as::<Code>(pool, standing, caller).await?;

    // Only a member or an invited person takes the lock, or waits for it,
    // as in `lock_for_member`.
    let org_name: String = sqlx::query_scalar(
        "SELECT o.name FROM organisations.organisations o
         WHERE o.id = $1 AND (
             EXISTS (SELECT 1 FROM organisations.invitations i
                     WHERE i.id = $3 AND i.organisation = o.id AND i.account = $2)
             OR EXISTS (SELECT 1 FROM organisations.members m
                        WHERE m.organisation = o.id AND m.account = $2))
         FOR SHARE OF o",
    )
    .bind(&org[..])
    .bind(id(caller))
    .bind(&inv_id[..])
    .fetch_optional(&mut *tx)
    .await?
    .ok_or_else(invitation_not_found)?;

    // A second accept, or a withdrawal, waits here for the first to end.
    let offer: Option<(i16, Option<[u8; 16]>)> = sqlx::query_as(
        "SELECT role, invited_by FROM organisations.invitations
         WHERE id = $1 AND organisation = $2 AND account = $3
         FOR UPDATE",
    )
    .bind(&inv_id[..])
    .bind(&org[..])
    .bind(id(caller))
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((role, invited_by)) = offer {
        if let Some(by) = invited_by.map(AccountId::from_bytes)
            && blocks.blocked_between(&mut tx, caller, &by).await?
        {
            return Err(invitation_not_found());
        }
        sqlx::query("DELETE FROM organisations.invitations WHERE id = $1")
            .bind(&inv_id[..])
            .execute(&mut *tx)
            .await?;
        sqlx::query(
            "INSERT INTO organisations.members (organisation, account, role)
             VALUES ($1, $2, $3)",
        )
        .bind(&org[..])
        .bind(id(caller))
        .bind(role)
        .execute(&mut *tx)
        .await?;
    }

    // The membership this accept made, or an earlier one.
    let (role, joined_at, _) = membership(&mut tx, org, caller)
        .await?
        .ok_or_else(invitation_not_found)?;
    tx.commit().await?;
    Ok(Accepted {
        org_name,
        role,
        joined_at,
    })
}

/// Removes an invitation: the invited person declines it, or an admin or
/// owner withdraws it. Succeeds when there is nothing to remove.
///
/// A caller who is not a member always succeeds, whatever exists, and a
/// member below admin who declines nothing is always refused, so the answer tells
/// neither whether the invitation exists. A suspended caller withdraws only an
/// invitation they sent.
pub(crate) async fn remove(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    signer: &Caller,
    org: &[u8; 16],
    inv_id: &[u8; 16],
) -> Result<(), Failure> {
    let caller = &signer.account();
    let mut tx = begin_write_as::<Code>(pool, standing, caller).await?;
    let member = membership(&mut tx, org, caller).await?;
    if member.is_some_and(|(role, ..)| role < ROLE_ADMIN) {
        return Err(below_admin(
            "Only an admin or an owner may withdraw an invitation.",
        ));
    }
    let own: Option<bool> = sqlx::query_scalar(
        "DELETE FROM organisations.invitations
         WHERE id = $1 AND organisation = $2 AND (account = $3 OR $4)
         RETURNING coalesce(account = $3 OR invited_by = $3, FALSE)",
    )
    .bind(&inv_id[..])
    .bind(&org[..])
    .bind(id(caller))
    .bind(member.is_some())
    .fetch_optional(&mut *tx)
    .await?;
    if own == Some(false) {
        signer.refuse_suspended()?;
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
    pool: &PgPool,
    standing: &dyn AccountStanding,
    blocks: &dyn BlockCheck,
    caller: &AccountId,
    mut after: Option<Position>,
    limit: usize,
) -> Result<Page<Invitation>, Failure> {
    let mut tx = begin_read_as::<Code>(pool, standing, caller).await?;
    let mut batch = one_more(limit);
    let mut shown = Vec::new();
    let mut ended = false;
    while shown.len() <= limit && !ended {
        let rows: Vec<Row> = sqlx::query_as(
            "SELECT i.id, i.organisation, o.name, i.account, i.role, i.invited_by, i.created_at
             FROM organisations.invitations i
             JOIN organisations.organisations o ON o.id = i.organisation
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
        shown.extend(without_blocked(&mut tx, blocks, caller, rows, inviter).await?);
        batch = batch.saturating_mul(2).min(MAX_BATCH);
    }
    hide_deleted_inviters(&mut tx, standing, &mut shown).await?;
    Ok(Page::new(shown, limit, CURSOR_MINE, |inv| {
        (inv.created_at, inv.id)
    }))
}

/// The module's [`OpenInvitations`]. Put it into the app state with
/// [`AppState::with_open_invitations`](ws_core::AppState::with_open_invitations).
#[derive(Debug, Clone, Copy, Default)]
pub struct InvitationRecords;

impl OpenInvitations for InvitationRecords {
    fn open_invitations<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        account: &'a AccountId,
        ids: &'a [[u8; 16]],
    ) -> LookupFuture<'a, Vec<([u8; 16], Option<AccountId>)>> {
        Box::pin(async move {
            let ids: Vec<&[u8]> = ids.iter().map(|id| &id[..]).collect();
            let rows: Vec<([u8; 16], Option<[u8; 16]>)> = sqlx::query_as(
                "SELECT organisation, invited_by FROM organisations.invitations
                 WHERE account = $1 AND organisation = ANY($2)",
            )
            .bind(id(account))
            .bind(&ids)
            .fetch_all(conn)
            .await?;
            Ok(rows
                .into_iter()
                .map(|(id, by)| (id, by.map(AccountId::from_bytes)))
                .collect())
        })
    }
}

/// The open invitations of an organisation, newest first, for its admins and
/// owners.
pub(crate) async fn of_organisation(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    org: &[u8; 16],
    after: Option<Position>,
    limit: usize,
) -> Result<Page<Invitation>, Failure> {
    let mut tx = begin_read_as::<Code>(pool, standing, caller).await?;
    if require_member(&mut tx, org, caller).await? < ROLE_ADMIN {
        return Err(below_admin("Only an admin or an owner may do this."));
    }
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT i.id, i.organisation, o.name, i.account, i.role, i.invited_by, i.created_at
         FROM organisations.invitations i
         JOIN organisations.organisations o ON o.id = i.organisation
         WHERE i.organisation = $1
           AND (i.created_at, i.id) < (coalesce($2, 'infinity'), coalesce($3, ''::bytea))
         ORDER BY i.created_at DESC, i.id DESC
         LIMIT $4",
    )
    .bind(&org[..])
    .bind(after.map(|(at, _)| at))
    .bind(after.map(|(_, key)| key))
    .bind(one_more(limit))
    .fetch_all(&mut *tx)
    .await?;
    let mut items: Vec<Invitation> = rows.into_iter().map(from_row).collect();
    hide_deleted_inviters(&mut tx, standing, &mut items).await?;
    Ok(Page::new(items, limit, CURSOR_THEIRS, |inv| {
        (inv.created_at, inv.id)
    }))
}

/// Removes the invitations a deleted account received, and clears
/// `invited_by` on those it sent, which belong to the organisation.
///
/// Works in batches of organisations and locks their rows in ascending id order,
/// as [`crate::store::erase`] does. A second run does nothing.
pub(crate) async fn erase(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    let me = id(account);
    loop {
        let mut tx = begin_write(pool).await?;
        let orgs: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT DISTINCT organisation FROM organisations.invitations
             WHERE account = $1 OR invited_by = $1
             ORDER BY organisation
             LIMIT $2",
        )
        .bind(me)
        .bind(ERASE_BATCH)
        .fetch_all(&mut *tx)
        .await?;
        if orgs.is_empty() {
            return Ok(());
        }
        sqlx::query(
            "SELECT 1 FROM organisations.organisations WHERE id = ANY($1) ORDER BY id FOR UPDATE",
        )
        .bind(&orgs)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "DELETE FROM organisations.invitations WHERE organisation = ANY($1) AND account = $2",
        )
        .bind(&orgs)
        .bind(me)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "UPDATE organisations.invitations SET invited_by = NULL
             WHERE organisation = ANY($1) AND invited_by = $2",
        )
        .bind(&orgs)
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
        "SELECT i.id, i.organisation, o.name, i.account, i.role, i.invited_by, i.created_at
         FROM organisations.invitations i
         JOIN organisations.organisations o ON o.id = i.organisation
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

/// The open invitations of `org`, for its export, by id. One page holds them
/// all: an organisation has at most [`INVITATION_LIMIT`].
pub(crate) async fn export_sent(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    org: &[u8; 16],
) -> Result<Vec<Invitation>, Failure> {
    let rows: Vec<Row> = sqlx::query_as(
        "SELECT i.id, i.organisation, o.name, i.account, i.role, i.invited_by, i.created_at
         FROM organisations.invitations i
         JOIN organisations.organisations o ON o.id = i.organisation
         WHERE i.organisation = $1 ORDER BY i.id LIMIT $2",
    )
    .bind(&org[..])
    .bind(INVITATION_LIMIT)
    .fetch_all(&mut *conn)
    .await?;
    let mut sent: Vec<Invitation> = rows.into_iter().map(from_row).collect();
    hide_deleted_inviters(conn, standing, &mut sent).await?;
    Ok(sent)
}
