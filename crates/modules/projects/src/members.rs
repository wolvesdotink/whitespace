//! Who belongs to a project: the list, role changes, the hand-over to
//! another owner, removal and leaving. The lock order is in
//! [`crate::store`].

use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use ws_core::{
    AccountStanding, Caller, OrganisationAccounts, Page, Position, begin_read_as, begin_write_as,
    begin_write_on, one_more,
};
use ws_protocol::AccountId;

use crate::error::{Code, Failure};
use crate::store::{
    ROLE_ADMIN, ROLE_OWNER, below_admin, delete_without_members, id, lock_for_member,
    lock_to_change, membership, not_a_member, read, tell,
};

/// The cursor prefix of a project's members.
pub(crate) const CURSOR: char = 'm';

/// One member of a project: the account, the role and when they joined.
pub(crate) type Member = ([u8; 16], i16, OffsetDateTime);

/// The people who are members of a project, newest first, for every member,
/// and once it is public for everyone. Nobody else is shown an account that
/// the hub deleted or a moderator closed.
pub(crate) async fn list(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    project: &[u8; 16],
    after: Option<Position>,
    limit: usize,
) -> Result<Page<Member>, Failure> {
    let mut tx = begin_read_as::<Code>(pool, standing, caller).await?;
    let found = read(&mut tx, caller, project).await?;
    let found = found.ok_or_else(not_a_member)?;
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
    let mut page = Page::new(rows, limit, CURSOR, |&(account, _, at)| (at, account));
    if found.role.is_none() {
        let account = |m: &Member| AccountId::from_bytes(m.0);
        let accounts: Vec<AccountId> = page.items.iter().map(account).collect();
        let hidden = standing.hidden(&mut tx, &accounts).await?;
        page.items.retain(|m| !hidden.contains(&account(m)));
    }
    Ok(page)
}

fn owner_stays() -> Failure {
    Failure::refuse(
        Code::LastOwner,
        "Hand the project to another member first, or archive it.",
    )
}

/// Sets the role of `target` and returns when they joined.
///
/// The owner or an admin makes a member who is not the owner contributor or
/// admin, and any member but the owner lowers their own role. The owner
/// hands the project over by making another member owner, and becomes an
/// admin. The role a member has already changes nothing, so a repeat of a
/// hand-over, which then comes from an admin, converges. No new device hands
/// a project over.
pub(crate) async fn set_role(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    accounts: &dyn OrganisationAccounts,
    signer: &Caller,
    project: &[u8; 16],
    target: &AccountId,
    role: i16,
) -> Result<OffsetDateTime, Failure> {
    let refuse = |code, detail| Err(Failure::refuse(code, detail));
    let caller = &signer.account();
    let (mut tx, _) = begin_write_on::<Code>(pool, standing, caller, target).await?;
    let (_, caller_role) = lock_to_change(&mut tx, project, caller)
        .await?
        .ok_or_else(not_a_member)?;
    // Before the target is read, so that a contributor gets the same answer
    // for a member and for an account that is none.
    if caller != target && caller_role < ROLE_ADMIN {
        return Err(below_admin());
    }
    let no_member = "The account is not a member of this project.";
    let Some((current, joined_at)) = membership(&mut tx, project, target).await? else {
        return refuse(Code::NotFound, no_member);
    };
    if role == current {
        return Ok(joined_at);
    }
    if caller == target {
        if role > current {
            return refuse(Code::Forbidden, "A member may only lower their own role.");
        }
        if current == ROLE_OWNER {
            return Err(owner_stays());
        }
    } else if current > caller_role {
        return refuse(Code::Forbidden, "Nobody else changes the owner's role.");
    } else if role > caller_role {
        return refuse(
            Code::InvalidRole,
            "Only the owner may hand the project over.",
        );
    }
    if role == ROLE_OWNER {
        // An account that the hub deleted or a moderator closed cannot act
        // for the project, also before an erasure removed the member.
        let hidden = standing.hidden(&mut tx, &[*target]).await?;
        if !hidden.is_empty() {
            return refuse(Code::NotFound, no_member);
        }
        let device = signer.key_id();
        accounts.refuse_new_device(&mut tx, device).await?;
        // First, because the database allows no second owner.
        write_role(&mut tx, project, caller, ROLE_ADMIN).await?;
        tell(&mut tx, project, id(target), true).await?;
    }
    write_role(&mut tx, project, target, role).await?;
    tx.commit().await?;
    Ok(joined_at)
}

/// Sets the role of a member. The caller holds the project `FOR UPDATE`.
pub(crate) async fn write_role(
    conn: &mut PgConnection,
    project: &[u8],
    account: &AccountId,
    role: i16,
) -> Result<(), Failure> {
    sqlx::query(
        "UPDATE projects.members SET role = $3
         WHERE project = $1 AND member_kind = 0 AND member = $2",
    )
    .bind(project)
    .bind(id(account))
    .bind(role)
    .execute(conn)
    .await?;
    Ok(())
}

/// The owner or an admin removes a member who is not the owner. Succeeds
/// when there is nobody to remove, and for a caller who is not a member,
/// whatever exists.
pub(crate) async fn remove(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    project: &[u8; 16],
    target: &AccountId,
) -> Result<(), Failure> {
    let mut tx = begin_write_as::<Code>(pool, standing, caller).await?;
    let Some((_, caller_role)) = lock_to_change(&mut tx, project, caller).await? else {
        return Ok(());
    };
    if caller_role < ROLE_ADMIN {
        return Err(below_admin());
    }
    let Some((role, _)) = membership(&mut tx, project, target).await? else {
        return Ok(());
    };
    if caller == target && role == ROLE_OWNER {
        return Err(owner_stays());
    }
    if role > caller_role {
        return Err(Failure::refuse(
            Code::Forbidden,
            "Nobody removes the owner.",
        ));
    }
    delete(&mut tx, project, target).await?;
    tx.commit().await?;
    Ok(())
}

/// The caller ends their own membership. The owner does so only once the
/// project is archived, and from no new device, because the last one takes the
/// project along. Succeeds for a caller who is not a member, whatever
/// exists. A project that its last member leaves goes.
pub(crate) async fn leave(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    accounts: &dyn OrganisationAccounts,
    signer: &Caller,
    project: &[u8; 16],
) -> Result<(), Failure> {
    let caller = &signer.account();
    let mut tx = begin_write_as::<Code>(pool, standing, caller).await?;
    let Some(locked) = lock_for_member(&mut tx, project, caller).await? else {
        return Ok(());
    };
    if locked.role == ROLE_OWNER {
        if !locked.archived {
            return Err(owner_stays());
        }
        let device = signer.key_id();
        accounts.refuse_new_device(&mut tx, device).await?;
    }
    delete(&mut tx, project, caller).await?;
    delete_without_members(&mut tx, &[project]).await?;
    tx.commit().await?;
    Ok(())
}

async fn delete(
    conn: &mut PgConnection,
    project: &[u8; 16],
    account: &AccountId,
) -> Result<(), Failure> {
    sqlx::query(
        "DELETE FROM projects.members
         WHERE project = $1 AND member_kind = 0 AND member = $2",
    )
    .bind(&project[..])
    .bind(id(account))
    .execute(conn)
    .await?;
    Ok(())
}
