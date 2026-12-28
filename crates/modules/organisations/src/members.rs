//! Who belongs to an organisation: the lists, whether a member shows it, role
//! changes, removal and leaving.

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use ws_core::{
    AccountStanding, ActingRole, Caller, OrganisationAccounts, Page, Position, begin_read_as,
    begin_write_as,
};
use ws_protocol::AccountId;

use crate::error::{Code, Failure};
use crate::search::Match;
use crate::store::{
    EXPORT_PAGE, ROLE_ADMIN, ROLE_OWNER, id, lock_for_member, membership, not_a_member,
    require_member, require_public, tell_member_changed, tell_role_changed, tell_role_lowered,
    with_open_owner,
};
use crate::voice::acting_role;

/// The cursor prefix of an organisation's members.
pub(crate) const CURSOR: char = 'm';

/// The cursor prefix of the members a public page shows.
pub(crate) const CURSOR_SHOWN: char = 'p';

/// The cursor prefix of the organisations a person shows.
pub(crate) const CURSOR_OF: char = 'a';

/// One member: the account, the role, when it joined and whether it hides
/// that.
pub(crate) type Member = ([u8; 16], i16, OffsetDateTime, bool);

/// The members of an organisation, newest first, for every member. One below
/// admin is shown none who hide it, apart from themselves.
pub(crate) async fn list(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    org: &[u8; 16],
    after: Option<Position>,
    limit: usize,
) -> Result<Page<Member>, Failure> {
    let mut tx = begin_read_as::<Code>(pool, standing, caller).await?;
    let role = require_member(&mut tx, org, caller).await?;
    let rows: Vec<Member> = sqlx::query_as(
        "SELECT account, role, joined_at, hidden FROM organisations.members
         WHERE organisation = $1 AND (NOT hidden OR $5 OR account = $6)
           AND (joined_at, account) < (coalesce($2, 'infinity'), coalesce($3, ''::bytea))
         ORDER BY joined_at DESC, account DESC
         LIMIT $4",
    )
    .bind(&org[..])
    .bind(after.map(|(at, _)| at))
    .bind(after.map(|(_, key)| key))
    .bind(ws_core::one_more(limit))
    .bind(role >= ROLE_ADMIN)
    .bind(id(caller))
    .fetch_all(&mut *tx)
    .await?;
    Ok(Page::new(rows, limit, CURSOR, |&(account, _, at, _)| {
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
        "SELECT account, role, joined_at, hidden FROM organisations.members
         WHERE organisation = $1 AND account > $2 ORDER BY account LIMIT $3",
    )
    .bind(&org[..])
    .bind(after.map(|id| id.to_vec()).unwrap_or_default())
    .bind(EXPORT_PAGE)
    .fetch_all(conn)
    .await?)
}

/// The position of a row in the lists that everyone reads, which stand in the
/// order of ids. Their cursors name a row that the reader got and no time: when
/// somebody joined is for the members.
fn by_id(id: [u8; 16]) -> Position {
    (OffsetDateTime::UNIX_EPOCH, id)
}

/// The members a public page shows to everyone, by account id: those who do
/// not hide it and whose account the hub neither deleted nor closed.
pub(crate) async fn shown(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    org: &[u8; 16],
    after: Option<Position>,
    limit: usize,
) -> Result<Page<[u8; 16]>, Failure> {
    let mut tx = begin_read_as::<Code>(pool, standing, caller).await?;
    require_public(&mut tx, standing, org).await?;
    let mut last = after.map(|(_, key)| key);
    let mut shown = Vec::new();
    loop {
        let rows: Vec<[u8; 16]> = sqlx::query_scalar(
            "SELECT account FROM organisations.members
             WHERE organisation = $1 AND NOT hidden AND account > coalesce($2, ''::bytea)
             ORDER BY account
             LIMIT $3",
        )
        .bind(&org[..])
        .bind(last)
        .bind(ws_core::one_more(limit))
        .fetch_all(&mut *tx)
        .await?;
        last = rows.last().copied();
        let ended = rows.len() <= limit;
        let accounts: Vec<_> = rows.into_iter().map(AccountId::from_bytes).collect();
        let gone = standing.hidden(&mut tx, &accounts).await?;
        let open = accounts.iter().filter(|account| !gone.contains(account));
        shown.extend(open.map(|account| *account.as_bytes()));
        if ended || shown.len() > limit {
            return Ok(Page::new(shown, limit, CURSOR_SHOWN, |id| by_id(*id)));
        }
    }
}

/// The organisations a person's profile shows to everyone, by their id: those
/// with a public page whose membership the person does not hide. None for an
/// account that the hub deleted or a moderator closed.
pub(crate) async fn shown_of(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    person: &AccountId,
    after: Option<Position>,
    limit: usize,
) -> Result<Page<Match>, Failure> {
    let mut tx = begin_read_as::<Code>(pool, standing, caller).await?;
    let gone = standing.hidden(&mut tx, &[*person]).await?.contains(person);
    let mut last = after.map(|(_, key)| key);
    let mut shown: Vec<Match> = Vec::new();
    loop {
        let rows: Vec<Match> = sqlx::query_as(
            "SELECT o.id, o.name, v.website, v.verified_at
             FROM organisations.members m
             JOIN organisations.organisations o ON o.id = m.organisation AND o.removed_by = '{}'
             JOIN organisations.verified_websites v ON v.organisation = o.id
             WHERE m.account = $1 AND NOT m.hidden AND NOT $4
               AND m.organisation > coalesce($2, ''::bytea)
             ORDER BY m.organisation
             LIMIT $3",
        )
        .bind(id(person))
        .bind(last)
        .bind(ws_core::one_more(limit))
        .bind(gone)
        .fetch_all(&mut *tx)
        .await?;
        let orgs: Vec<_> = rows.iter().map(|org| org.0).collect();
        last = orgs.last().copied();
        let open = with_open_owner(&mut tx, standing, &orgs).await?;
        shown.extend(rows.into_iter().filter(|org| open.contains(&org.0)));
        if orgs.len() <= limit || shown.len() > limit {
            return Ok(Page::new(shown, limit, CURSOR_OF, |org| by_id(org.0)));
        }
    }
}

/// The caller hides their own membership, or shows it again.
pub(crate) async fn set_hidden(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    org: &[u8; 16],
    hidden: bool,
) -> Result<Member, Failure> {
    let mut tx = begin_write_as::<Code>(pool, standing, caller).await?;
    let member: Option<Member> = sqlx::query_as(
        "UPDATE organisations.members SET hidden = $3
         WHERE organisation = $1 AND account = $2
         RETURNING account, role, joined_at, hidden",
    )
    .bind(&org[..])
    .bind(id(caller))
    .bind(hidden)
    .fetch_optional(&mut *tx)
    .await?;
    if hidden && member.is_some() {
        tell_member_changed(&mut tx, org, caller).await?;
    }
    tx.commit().await?;
    member.ok_or_else(not_a_member)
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

/// Sets the role of `target` and returns the membership.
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
) -> Result<Member, Failure> {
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
    let Some((current, joined_at, hidden)) = membership(&mut tx, org, target).await? else {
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
    let changed = (*target.as_bytes(), role, joined_at, hidden);
    if role == current {
        return Ok(changed);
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
    if role < current {
        tell_role_lowered(&mut tx, org, target, current).await?;
    }
    if caller != target {
        tell_role_changed(&mut tx, org, target.as_bytes()).await?;
    }
    let org = AccountId::from_bytes(*org);
    accounts
        .end_shares(&mut tx, &org, target, acting_role(role))
        .await?;
    tx.commit().await?;
    Ok(changed)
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
    let Some((role, ..)) = membership(&mut tx, org, target).await? else {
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
    tell_role_lowered(tx, org, account, role).await
}
