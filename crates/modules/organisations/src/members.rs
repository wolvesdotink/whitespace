//! Who belongs to an organisation: the list, role changes, removal and
//! leaving.

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use ws_core::{
    AccountStanding, ActingRole, Caller, OrganisationAccounts, Page, Position, begin_read_as,
    begin_write_as,
};
use ws_protocol::AccountId;

use crate::error::{Code, Failure};
use crate::store::{
    EXPORT_PAGE, ROLE_ADMIN, ROLE_OWNER, id, lock_for_member, membership, not_a_member,
    require_member, tell_owner_left,
};
use crate::voice::acting_role;

/// The cursor prefix of an organisation's members.
pub(crate) const CURSOR: char = 'm';

/// One member: the account, the role and when it joined.
pub(crate) type Member = ([u8; 16], i16, OffsetDateTime);

/// The members of an organisation, newest first, for every member.
pub(crate) async fn list(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    org: &[u8; 16],
    after: Option<Position>,
    limit: usize,
) -> Result<Page<Member>, Failure> {
    let mut tx = begin_read_as::<Code>(pool, standing, caller).await?;
    require_member(&mut tx, org, caller).await?;
    let rows: Vec<Member> = sqlx::query_as(
        "SELECT account, role, joined_at FROM organisations.members
         WHERE organisation = $1
           AND (joined_at, account) < (coalesce($2, 'infinity'), coalesce($3, ''::bytea))
         ORDER BY joined_at DESC, account DESC
         LIMIT $4",
    )
    .bind(&org[..])
    .bind(after.map(|(at, _)| at))
    .bind(after.map(|(_, key)| key))
    .bind(ws_core::one_more(limit))
    .fetch_all(&mut *tx)
    .await?;
    Ok(Page::new(rows, limit, CURSOR, |&(account, _, at)| {
        (at, account)
    }))
}

/// One page of the members of `org`, for its export: up to [`EXPORT_PAGE`]
/// after the account `after`, by account.
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    org: &[u8; 16],
    after: Option<[u8; 16]>,
) -> Result<Vec<Member>, Failure> {
    Ok(sqlx::query_as(
        "SELECT account, role, joined_at FROM organisations.members
         WHERE organisation = $1 AND account > $2 ORDER BY account LIMIT $3",
    )
    .bind(&org[..])
    .bind(after.map(|id| id.to_vec()).unwrap_or_default())
    .bind(EXPORT_PAGE)
    .fetch_all(conn)
    .await?)
}

/// Refuses when no owner would remain without `leaving`. An owner whose
/// account the hub deleted does not count: its erasure would find no other
/// and could close the organisation. The caller must hold the
/// organisation's `FOR UPDATE` lock.
async fn require_other_owner(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    org: &[u8; 16],
    leaving: &AccountId,
) -> Result<(), Failure> {
    let others: Vec<[u8; 16]> = sqlx::query_scalar(
        "SELECT account FROM organisations.members
         WHERE organisation = $1 AND role = $2 AND account <> $3",
    )
    .bind(&org[..])
    .bind(ROLE_OWNER)
    .bind(id(leaving))
    .fetch_all(&mut *conn)
    .await?;
    let others: Vec<AccountId> = others.into_iter().map(AccountId::from_bytes).collect();
    let gone = standing.deleted(conn, &others).await?;
    if others.iter().all(|owner| gone.contains(owner)) {
        return Err(Failure::refuse(
            Code::LastOwner,
            "Make another member owner first.",
        ));
    }
    Ok(())
}

/// Sets the role of `target` and returns when it joined.
///
/// An admin or owner gives a member whose role is not above their own a
/// role up to their own. Any member lowers their own role, an owner only
/// when another owner remains. The role a member has already changes
/// nothing. No new device makes an owner or an admin, or takes away the
/// role of owner.
pub(crate) async fn set_role(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    accounts: &dyn OrganisationAccounts,
    signer: &Caller,
    org: &[u8; 16],
    target: &AccountId,
    role: i16,
) -> Result<OffsetDateTime, Failure> {
    let refuse = |code, detail| Err(Failure::refuse(code, detail));
    let caller = &signer.account();
    let mut tx = begin_write_as::<Code>(pool, standing, caller).await?;
    let (_, caller_role) = lock_for_member(&mut tx, org, caller)
        .await?
        .ok_or_else(not_a_member)?;
    // Before the target is read, so that a member below admin gets the
    // same answer for a member and for an account that is none.
    if caller != target && caller_role < ROLE_ADMIN {
        return refuse(
            Code::Forbidden,
            "Only an admin or an owner may change a role.",
        );
    }
    let Some((current, joined_at)) = membership(&mut tx, org, target).await? else {
        return refuse(
            Code::NotFound,
            "The account is not a member of this organisation.",
        );
    };
    if caller == target {
        if role > current {
            return refuse(Code::Forbidden, "A member may only lower their own role.");
        }
    } else if current > caller_role {
        return refuse(Code::Forbidden, "Only an owner may change an owner's role.");
    } else if role > caller_role {
        return refuse(
            Code::InvalidRole,
            "Only an owner may set the role to owner.",
        );
    }
    if role == current {
        return Ok(joined_at);
    }
    if role >= ROLE_ADMIN || current == ROLE_OWNER {
        let device = signer.key_id();
        accounts.refuse_new_device(&mut tx, device).await?;
    }
    // Only an owner changes an owner's role, so when the target is another
    // account the caller remains.
    if caller == target && current == ROLE_OWNER {
        require_other_owner(&mut tx, standing, org, caller).await?;
    }
    sqlx::query(
        "UPDATE organisations.members SET role = $3
         WHERE organisation = $1 AND account = $2",
    )
    .bind(&org[..])
    .bind(id(target))
    .bind(role)
    .execute(&mut *tx)
    .await?;
    if current == ROLE_OWNER {
        tell_owner_left(&mut tx, org).await?;
    }
    let org = AccountId::from_bytes(*org);
    accounts
        .end_shares(&mut tx, &org, target, acting_role(role))
        .await?;
    tx.commit().await?;
    Ok(joined_at)
}

/// An admin or owner removes a member whose role is not above their own.
/// Succeeds when there is nobody to remove, and for a caller who is not a
/// member, whatever exists. No new device removes an owner.
pub(crate) async fn remove(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    accounts: &dyn OrganisationAccounts,
    signer: &Caller,
    org: &[u8; 16],
    target: &AccountId,
) -> Result<(), Failure> {
    let caller = &signer.account();
    let mut tx = begin_write_as::<Code>(pool, standing, caller).await?;
    let Some((_, caller_role)) = lock_for_member(&mut tx, org, caller).await? else {
        return Ok(());
    };
    if caller_role < ROLE_ADMIN {
        return Err(Failure::refuse(
            Code::Forbidden,
            "Only an admin or an owner may remove a member.",
        ));
    }
    let Some((role, _)) = membership(&mut tx, org, target).await? else {
        return Ok(());
    };
    if role > caller_role {
        return Err(Failure::refuse(
            Code::Forbidden,
            "Only an owner may remove an owner.",
        ));
    }
    if role == ROLE_OWNER {
        let device = signer.key_id();
        accounts.refuse_new_device(&mut tx, device).await?;
    }
    if caller == target && role == ROLE_OWNER {
        require_other_owner(&mut tx, standing, org, caller).await?;
    }
    delete(&mut tx, accounts, org, target, role).await?;
    tx.commit().await?;
    Ok(())
}

/// The caller ends their own membership, the last owner excepted. Succeeds
/// for a caller who is not a member, whatever exists. No owner leaves from a
/// new device.
pub(crate) async fn leave(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    accounts: &dyn OrganisationAccounts,
    signer: &Caller,
    org: &[u8; 16],
) -> Result<(), Failure> {
    let caller = &signer.account();
    let mut tx = begin_write_as::<Code>(pool, standing, caller).await?;
    let Some((_, role)) = lock_for_member(&mut tx, org, caller).await? else {
        return Ok(());
    };
    if role == ROLE_OWNER {
        let device = signer.key_id();
        accounts.refuse_new_device(&mut tx, device).await?;
        require_other_owner(&mut tx, standing, org, caller).await?;
    }
    delete(&mut tx, accounts, org, caller, role).await?;
    tx.commit().await?;
    Ok(())
}

/// Ends the membership, and with it the shares of the organisation's keys that
/// the hub keeps for the devices of `account`.
async fn delete(
    tx: &mut Transaction<'_, Postgres>,
    accounts: &dyn OrganisationAccounts,
    org: &[u8; 16],
    account: &AccountId,
    role: i16,
) -> Result<(), Failure> {
    sqlx::query("DELETE FROM organisations.members WHERE organisation = $1 AND account = $2")
        .bind(&org[..])
        .bind(id(account))
        .execute(&mut **tx)
        .await?;
    let organisation = AccountId::from_bytes(*org);
    accounts
        .end_shares(tx, &organisation, account, ActingRole::Member)
        .await?;
    if role == ROLE_OWNER {
        tell_owner_left(tx, org).await?;
    }
    Ok(())
}
