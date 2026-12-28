//! Who acts for an organisation, and what its owners decide about its voice
//! key: section 20.2 of `docs/protocol/identity.md`. The identity module holds
//! the account and its keys, and this module says who the owners are.

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use ws_core::{
    AccountStanding, ActingRole, ActsFor, AppState, Caller, LookupFuture, OrganisationAccounts,
    OrganisationKeyChanged, OrganisationMember, RateLimited, RootKeyChanged, begin_write, hex,
    lock_caller, publish_all,
};
use ws_fetch::Egress;
use ws_protocol::{AccountId, KeyId, UnixTime};

use crate::error::{Code, Failure, unpublished};
use crate::store::{
    ROLE_ADMIN, ROLE_EDITOR, ROLE_MEMBER, ROLE_OWNER, id, lock_for_member, membership, not_a_member,
};
use crate::verification::{ROOT_KEY, WebsiteReader, look, start_look, vouching};

/// Answers who acts for an organisation from the roles of its members.
#[derive(Debug, Clone, Copy, Default)]
pub struct Roles;

const fn least(role: ActingRole) -> i16 {
    match role {
        ActingRole::Member => ROLE_MEMBER,
        ActingRole::Editor => ROLE_EDITOR,
        ActingRole::Admin => ROLE_ADMIN,
        ActingRole::Owner => ROLE_OWNER,
    }
}

/// The role that a stored one stands for.
pub(crate) const fn acting_role(role: i16) -> ActingRole {
    match role {
        ROLE_OWNER => ActingRole::Owner,
        ROLE_ADMIN => ActingRole::Admin,
        ROLE_EDITOR => ActingRole::Editor,
        _ => ActingRole::Member,
    }
}

impl ActsFor for Roles {
    fn holds_role<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        person: &'a AccountId,
        organisation: &'a AccountId,
        role: ActingRole,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            Ok(sqlx::query_scalar(
                "SELECT EXISTS (SELECT 1 FROM organisations.members
                     WHERE organisation = $1 AND account = $2 AND role >= $3)",
            )
            .bind(id(organisation))
            .bind(id(person))
            .bind(least(role))
            .fetch_one(conn)
            .await?)
        })
    }

    fn acts_for<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        person: &'a AccountId,
        organisation: &'a AccountId,
        role: ActingRole,
    ) -> LookupFuture<'a, bool> {
        Box::pin(async move {
            sqlx::query("SELECT 1 FROM organisations.organisations WHERE id = $1 FOR SHARE")
                .bind(id(organisation))
                .execute(&mut *conn)
                .await?;
            // A statement of its own reads what a change left that the lock
            // waited for.
            self.holds_role(conn, person, organisation, role).await
        })
    }

    fn holders<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        organisation: &'a AccountId,
        role: ActingRole,
    ) -> LookupFuture<'a, Vec<AccountId>> {
        Box::pin(async move {
            let rows: Vec<[u8; 16]> = sqlx::query_scalar(
                "SELECT account FROM organisations.members
                 WHERE organisation = $1 AND role >= $2",
            )
            .bind(id(organisation))
            .bind(least(role))
            .fetch_all(conn)
            .await?;
            Ok(rows.into_iter().map(AccountId::from_bytes).collect())
        })
    }

    fn members<'a>(
        &'a self,
        conn: &'a mut PgConnection,
        organisation: &'a AccountId,
    ) -> LookupFuture<'a, Vec<OrganisationMember>> {
        Box::pin(async move {
            let rows: Vec<([u8; 16], i16, OffsetDateTime, bool)> = sqlx::query_as(
                "SELECT account, role, joined_at, hidden FROM organisations.members
                 WHERE organisation = $1",
            )
            .bind(id(organisation))
            .fetch_all(conn)
            .await?;
            let member = |(account, role, joined_at, hidden)| OrganisationMember {
                account: AccountId::from_bytes(account),
                role: acting_role(role),
                joined_at,
                hidden,
            };
            Ok(rows.into_iter().map(member).collect())
        })
    }
}

/// Begins a transaction in which an owner decides about the account of an
/// organisation: it holds that account, the caller's and the organisation
/// locked. `None` if the caller is not a member. Refuses a member below owner,
/// and an owner's device that is new.
///
/// Only an owner's request reaches the locks of the account, so nobody else
/// waits for them, and nobody has the account of a person locked as if it were
/// an organisation's.
pub(crate) async fn begin_as_owner(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    accounts: &dyn OrganisationAccounts,
    caller: &Caller,
    org: &[u8; 16],
) -> Result<Option<Transaction<'static, Postgres>>, Failure> {
    let person = caller.account();
    // Again for someone who became an owner in between, who holds no lock of
    // the account.
    for _ in 0..2 {
        let mut tx = begin_write(pool).await?;
        let role = membership(&mut tx, org, &person)
            .await?
            .map(|(role, ..)| role);
        let owner = role == Some(ROLE_OWNER);
        if owner {
            accounts.refuse_new_device(&mut tx, caller.key_id()).await?;
            let organisation = AccountId::from_bytes(*org);
            accounts.lock_organisation(&mut tx, &organisation).await?;
        }
        lock_caller(&mut tx, standing, &person).await?;
        let Some((_, role)) = lock_for_member(&mut tx, org, &person).await? else {
            return Ok(None);
        };
        if role < ROLE_OWNER {
            break;
        }
        if owner {
            return Ok(Some(tx));
        }
    }
    Err(Failure::refuse(
        Code::Forbidden,
        "Only an owner may do this.",
    ))
}

/// What a voice key is approved as.
pub(crate) enum Approval {
    /// The first one, of an account with this encoded root key.
    First(Vec<u8>),
    /// The one that replaces this current one.
    Replaces(KeyId),
}

/// Approves the voice key `key` of `org` for the caller. Returns until when it
/// can enrol.
pub(crate) async fn approve(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    accounts: &dyn OrganisationAccounts,
    caller: &Caller,
    org: &[u8; 16],
    key: KeyId,
    approval: &Approval,
) -> Result<UnixTime, Failure> {
    let tx = begin_as_owner(pool, standing, accounts, caller, org).await?;
    let mut tx = tx.ok_or_else(not_a_member)?;
    let org = AccountId::from_bytes(*org);
    let ends = match approval {
        Approval::First(root) => accounts.reserve(&mut tx, &org, root, key, caller),
        Approval::Replaces(old) => accounts.approve(&mut tx, &org, key, *old, caller),
    }
    .await?;
    tx.commit().await?;
    Ok(ends)
}

/// Records the device revocation `envelope` of a voice key of `org`. Returns
/// when the hub first recorded one for that key.
pub(crate) async fn revoke(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    accounts: &dyn OrganisationAccounts,
    caller: &Caller,
    org: &[u8; 16],
    envelope: &[u8],
) -> Result<UnixTime, Failure> {
    let tx = begin_as_owner(pool, standing, accounts, caller, org).await?;
    let mut tx = tx.ok_or_else(not_a_member)?;
    let org = AccountId::from_bytes(*org);
    let recorded_at = accounts.revoke(&mut tx, &org, envelope).await?;
    tx.commit().await?;
    Ok(recorded_at)
}

/// Records `envelope`, a change of the root key of `org` or its replacement
/// (section 20.6 of the identity protocol), and tells every owner and admin.
/// For a replacement the website of the organisation has to show the code of
/// the new root key.
///
/// The first pass finds every other reason for a refusal before the hub asks
/// the website, and undoes what it wrote: no lock is held while the hub waits
/// for a website. The second one checks all of it again. Before it asks, the hub
/// refuses an account that had it ask a short time ago.
pub(crate) async fn change_root_key(
    state: &AppState,
    (standing, accounts): (&dyn AccountStanding, &dyn OrganisationAccounts),
    (reader, egress): (&dyn WebsiteReader, &Egress),
    caller: &Caller,
    org: &[u8; 16],
    envelope: &[u8],
) -> Result<Result<RootKeyChanged, RateLimited>, Failure> {
    let organisation = AccountId::from_bytes(*org);
    let mut shown = None;
    loop {
        let tx = begin_as_owner(state.pool(), standing, accounts, caller, org).await?;
        let mut tx = tx.ok_or_else(not_a_member)?;
        let changed = accounts
            .change_root_key(state, &mut tx, &organisation, envelope, caller)
            .await?;
        if !changed.new {
            tx.commit().await?;
            return Ok(Ok(changed));
        }
        if let Some(code) = &changed.replacement {
            let website = vouching(&mut tx, org).await?;
            match &shown {
                Some(shown) if *shown == website => {}
                Some(_) => {
                    return Err(Failure::refuse(
                        Code::WebsiteChanged,
                        "The website changed during the check. Try again.",
                    ));
                }
                None => {
                    tx.rollback().await?;
                    if let Some(refusal) = start_look(state.pool(), org, &caller.account()).await? {
                        return Ok(Err(refusal));
                    }
                    look(reader, egress, &website, ROOT_KEY, code).await?;
                    shown = Some(website);
                    continue;
                }
            }
        }
        let replaced = changed.replacement.is_some();
        tell_key_changed(&mut tx, org, replaced).await?;
        tx.commit().await?;
        return Ok(Ok(changed));
    }
}

/// Tells every owner and admin of `org` that its root key is another one.
async fn tell_key_changed(
    tx: &mut Transaction<'_, Postgres>,
    org: &[u8; 16],
    replaced: bool,
) -> Result<(), Failure> {
    let told: Vec<Vec<u8>> = sqlx::query_scalar(
        "SELECT account FROM organisations.members WHERE organisation = $1 AND role >= $2",
    )
    .bind(&org[..])
    .bind(ROLE_ADMIN)
    .fetch_all(&mut **tx)
    .await?;
    let events = told.iter().map(|account| OrganisationKeyChanged {
        organisation: hex(org),
        account: hex(account),
        replaced,
    });
    publish_all(tx, &events.collect::<Vec<_>>())
        .await
        .map_err(unpublished)?;
    Ok(())
}
