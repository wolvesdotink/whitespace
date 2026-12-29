//! Who belongs to a project: the list, role changes, the hand-over to
//! another owner, removal and leaving. The lock order is in
//! [`crate::store`].

use sqlx::{PgConnection, Postgres, Transaction};
use ws_core::{Page, Position, ProjectChange, one_more};
use ws_protocol::AccountId;

use crate::acting::{Acting, Actor};
use crate::error::{Code, Failure};
use crate::store::{
    Member, MemberRow, ORGANISATION, ROLE_ADMIN, ROLE_OWNER, below_admin, delete_without_members,
    id, lock_for_member, membership, not_a_member, read, tell, tell_others, tell_role,
};

/// The cursor prefix of a project's members.
pub(crate) const CURSOR: char = 'm';

/// The people and organisations who are members of a project, newest first, for every member,
/// and once it is public for everyone. Nobody else is shown an account that
/// the hub deleted or a moderator closed.
pub(crate) async fn list(
    acting: &Acting<'_>,
    project: &[u8; 16],
    after: Option<Position>,
    limit: usize,
) -> Result<Page<Member>, Failure> {
    let (mut tx, actor) = acting.begin_read_in(project).await?;
    let found = read(&mut tx, &actor.account, project).await?;
    let found = found.ok_or_else(not_a_member)?;
    let rows: Vec<MemberRow> = sqlx::query_as(
        "SELECT member, member_kind, role, joined_at FROM projects.members
         WHERE project = $1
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
    let rows: Vec<Member> = rows.into_iter().map(Member::from).collect();
    let mut page = Page::new(rows, limit, CURSOR, |member| {
        (member.joined_at, *member.account.as_bytes())
    });
    if found.role.is_none() {
        let accounts: Vec<AccountId> = page.items.iter().map(|m| m.account).collect();
        let hidden = acting.standing.hidden(&mut tx, &accounts).await?;
        page.items.retain(|m| !hidden.contains(&m.account));
    }
    Ok(page)
}

fn owner_stays() -> Failure {
    Failure::refuse(
        Code::LastOwner,
        "Hand the project to another member first, or archive it.",
    )
}

/// Refuses whoever an organisation named what they would do to its own
/// membership: its owners and admins decide about that.
fn refuse_named(actor: &Actor, target: &AccountId) -> Result<(), Failure> {
    if actor.named && actor.account == *target {
        return Err(Failure::refuse(
            Code::Forbidden,
            "The owners and admins of an organisation decide about its own membership.",
        ));
    }
    Ok(())
}

/// Sets the role of `target` and returns the membership.
///
/// The owner or an admin makes a member who is not the owner contributor or
/// admin, and any member but the owner lowers their own role. The owner
/// hands the project over by making another member owner, and becomes an
/// admin. The role a member has already changes nothing, so a repeat of a
/// hand-over, which then comes from an admin, converges. No new device hands
/// a project over, and no organisation gets one while its page is not public.
pub(crate) async fn set_role(
    acting: &Acting<'_>,
    project: &[u8; 16],
    target: &AccountId,
    role: i16,
) -> Result<Member, Failure> {
    let refuse = |code, detail| Err(Failure::refuse(code, detail));
    let (mut tx, actor, _) = acting.begin_write_on_in(project, target).await?;
    let caller = &actor.account;
    let (_, caller_role) = acting
        .lock(&mut tx, project, &actor)
        .await?
        .ok_or_else(not_a_member)?;
    refuse_named(&actor, target)?;
    // Before the target is read, so that a contributor gets the same answer
    // for a member and for an account that is none.
    if caller != target && caller_role < ROLE_ADMIN {
        return Err(below_admin());
    }
    let no_member = "The account is not a member of this project.";
    let Some(member) = membership(&mut tx, project, target).await? else {
        return refuse(Code::NotFound, no_member);
    };
    let current = member.role;
    if role == current {
        return Ok(member);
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
        let hidden = acting.standing.hidden(&mut tx, &[*target]).await?;
        if !hidden.is_empty() {
            return refuse(Code::NotFound, no_member);
        }
        if member.kind == ORGANISATION {
            acting.refuse_unverified(&mut tx, target).await?;
        }
        acting.refuse_new_device(&mut tx).await?;
        // First, because the database allows no second owner.
        write_role(&mut tx, project, caller, ROLE_ADMIN).await?;
        tell(&mut tx, project, id(target), true).await?;
        tell_others(&mut tx, project, &[caller, target], ProjectChange::PassedOn).await?;
    } else if caller != target {
        tell_role(&mut tx, project, target).await?;
    }
    write_role(&mut tx, project, target, role).await?;
    tx.commit().await?;
    Ok(Member { role, ..member })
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
         WHERE project = $1 AND member = $2",
    )
    .bind(project)
    .bind(id(account))
    .bind(role)
    .execute(conn)
    .await?;
    Ok(())
}

/// The owner or an admin removes a member who is not the owner, and from no new
/// device one who gets a share of the project's money. Succeeds when there is nobody to remove, and for a caller who is not a member,
/// whatever exists.
pub(crate) async fn remove(
    acting: &Acting<'_>,
    project: &[u8; 16],
    target: &AccountId,
) -> Result<(), Failure> {
    let (mut tx, actor) = acting.begin_write_in(project).await?;
    let caller = &actor.account;
    let Some((_, caller_role)) = acting.lock(&mut tx, project, &actor).await? else {
        return Ok(());
    };
    refuse_named(&actor, target)?;
    if caller_role < ROLE_ADMIN {
        return Err(below_admin());
    }
    let Some(Member { role, .. }) = membership(&mut tx, project, target).await? else {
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
    acting
        .refuse_open_part(&mut tx, project, Some(target))
        .await?;
    if acting.has_share(&mut tx, project, target).await? {
        acting.refuse_new_device(&mut tx).await?;
    }
    delete(acting, &mut tx, project, target).await?;
    tx.commit().await?;
    Ok(())
}

/// The caller ends their own membership. The owner does so only once the
/// project is archived, and from no new device, because the last one takes the
/// project along. Succeeds for a caller who is not a member, whatever
/// exists. A project that its last member leaves goes.
pub(crate) async fn leave(acting: &Acting<'_>, project: &[u8; 16]) -> Result<(), Failure> {
    let (mut tx, ref caller) = acting.begin_write().await?;
    let Some(locked) = lock_for_member(&mut tx, project, caller).await? else {
        return Ok(());
    };
    if locked.role == ROLE_OWNER {
        if !locked.archived {
            return Err(owner_stays());
        }
        acting.refuse_new_device(&mut tx).await?;
    }
    if !locked.archived {
        acting
            .refuse_open_part(&mut tx, project, Some(caller))
            .await?;
    }
    delete(acting, &mut tx, project, caller).await?;
    delete_without_members(&mut tx, &[project]).await?;
    tx.commit().await?;
    Ok(())
}

/// Ends the membership, and tells the posts of the member if the project is
/// private now. The caller holds the project's row.
async fn delete(
    acting: &Acting<'_>,
    tx: &mut Transaction<'static, Postgres>,
    project: &[u8; 16],
    account: &AccountId,
) -> Result<(), Failure> {
    let was_private: Option<bool> = sqlx::query_scalar(
        "DELETE FROM projects.members
         WHERE project = $1 AND member = $2
         RETURNING (SELECT coalesce(public_at > clock_timestamp(), TRUE)
                    FROM projects.projects WHERE id = $1)",
    )
    .bind(&project[..])
    .bind(id(account))
    .fetch_optional(&mut **tx)
    .await?;
    if was_private == Some(true) {
        acting.note_left(tx, project, account, true).await?;
    }
    Ok(())
}
