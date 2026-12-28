//! The records of organisations and of who belongs to them.
//!
//! # Lock order
//!
//! 0. Where an organisation may close or an owner decides about its voice
//!    key: its own account, through `OrganisationAccounts::lock_organisation`,
//!    in ascending id order.
//! 1. Account standings (shared, through `AccountStanding::lock_standing`).
//! 2. Organisation rows: `FOR UPDATE` in [`lock_for_member`], which every
//!    change of an organisation or its members and an invite go through, and in
//!    both erasures, in ascending id order there. `FOR SHARE` in
//!    [`crate::invitations::accept`] and [`crate::voice::Roles`].
//! 3. Invitation rows: `FOR UPDATE` in an accept, through the unique
//!    constraint in an invite, through the delete in a removal.
//! 4. Rows of verified websites, after the row of the organisation that
//!    takes or gives up the website.
//! 5. The hub clock, by which the account of a closed organisation ends.

use std::collections::HashSet;

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use time::OffsetDateTime;
use ws_core::{
    AccountStanding, Caller, Event, LegalNotice, LookupError, MemberChanged, OrganisationAccounts,
    OrganisationDeleted, OrganisationRoleChanged, OwnerLeft, Page, Position, begin_read_as,
    begin_write, begin_write_as, hex, publish, publish_all,
};
use ws_protocol::AccountId;

use crate::error::{Code, Failure, unpublished};
use crate::voice::begin_as_owner;

/// An account that owns this many organisations creates no other. An
/// owner's invitation or promotion, and the deletion handler, can still
/// make it the owner of more.
const OWNER_LIMIT: i64 = 10;

/// The first key of every advisory lock of this module, "orgs" in ASCII.
const LOCK_CLASS: i32 = 0x6f72_6773;

/// The role integer for a member with no other role.
pub(crate) const ROLE_MEMBER: i16 = 0;

/// The role integer for an editor.
pub(crate) const ROLE_EDITOR: i16 = 1;

/// The role integer for an admin.
pub(crate) const ROLE_ADMIN: i16 = 2;

/// The role integer for an owner.
pub(crate) const ROLE_OWNER: i16 = 3;

/// The cursor prefix of the caller's organisations.
pub(crate) const CURSOR_MINE: char = 'o';

/// How many rows one batch of an erasure handles at most.
pub(crate) const ERASE_BATCH: i64 = 100;

/// How many rows one export query reads at most.
pub(crate) const EXPORT_PAGE: i64 = 100;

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
        "member" => Some(ROLE_MEMBER),
        "editor" => Some(ROLE_EDITOR),
        "admin" => Some(ROLE_ADMIN),
        "owner" => Some(ROLE_OWNER),
        _ => None,
    }
}

pub(crate) fn id(account: &AccountId) -> &[u8] {
    &account.as_bytes()[..]
}

/// 16 random bytes from the operating system.
pub(crate) fn random_id() -> Result<[u8; 16], Failure> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| Failure::Internal("the random source failed"))?;
    Ok(bytes)
}

/// The one 404 of the routes that name an organisation.
pub(crate) fn not_a_member() -> Failure {
    Failure::refuse(
        Code::NotFound,
        "No organisation with this id exists, or the caller is not a member.",
    )
}

/// The role of `account` in the organisation, when it joined, and whether it
/// hides that.
pub(crate) async fn membership(
    conn: &mut PgConnection,
    org: &[u8; 16],
    account: &AccountId,
) -> Result<Option<(i16, OffsetDateTime, bool)>, Failure> {
    Ok(sqlx::query_as(
        "SELECT role, joined_at, hidden FROM organisations.members
         WHERE organisation = $1 AND account = $2",
    )
    .bind(&org[..])
    .bind(id(account))
    .fetch_optional(conn)
    .await?)
}

/// The caller's role, or the 404 that an organisation which does not exist
/// gives too.
pub(crate) async fn require_member(
    conn: &mut PgConnection,
    org: &[u8; 16],
    caller: &AccountId,
) -> Result<i16, Failure> {
    let (role, ..) = membership(conn, org, caller)
        .await?
        .ok_or_else(not_a_member)?;
    Ok(role)
}

/// Locks the organisation `FOR UPDATE` for a member and returns its name
/// and the caller's role. `None` for anyone else, who never waits for the
/// lock: to them an organisation that is locked would answer later than
/// one that does not exist.
///
/// Reads the role after the lock is held, so it is the one that a change
/// which committed during the wait left.
pub(crate) async fn lock_for_member(
    conn: &mut PgConnection,
    org: &[u8; 16],
    caller: &AccountId,
) -> Result<Option<(String, i16)>, Failure> {
    let name: Option<String> = sqlx::query_scalar(
        "SELECT o.name FROM organisations.organisations o
         WHERE o.id = $1 AND EXISTS (
             SELECT 1 FROM organisations.members m
             WHERE m.organisation = o.id AND m.account = $2)
         FOR UPDATE OF o",
    )
    .bind(&org[..])
    .bind(id(caller))
    .fetch_optional(&mut *conn)
    .await?;
    let Some(name) = name else {
        return Ok(None);
    };
    let role = membership(conn, org, caller).await?;
    Ok(role.map(|(role, ..)| (name, role)))
}

/// One organisation as a member sees it, or anyone once it is verified.
#[derive(Debug, Clone)]
pub(crate) struct Organisation {
    pub(crate) id: [u8; 16],
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) links: Vec<String>,
    pub(crate) created_at: OffsetDateTime,
    pub(crate) website: Option<String>,
    pub(crate) legal_notice: Option<LegalNotice>,
    /// What it collects money for, and whether others may see it.
    pub(crate) goal: Option<String>,
    pub(crate) goal_public: bool,
    /// When the website was verified, if it is.
    pub(crate) verified_at: Option<OffsetDateTime>,
    /// The moderation cases whose decisions withhold the page.
    pub(crate) removed_by: Vec<Vec<u8>>,
    /// The caller's role, `None` for someone who is not a member.
    pub(crate) role: Option<i16>,
    /// Whether the caller hides their membership.
    pub(crate) hidden: Option<bool>,
}

impl Organisation {
    /// Whether everyone reads its page.
    pub(crate) fn shown(&self) -> bool {
        self.verified_at.is_some() && self.removed_by.is_empty()
    }
}

/// Creates an organisation with the caller as its owner. Returns it, and
/// whether it is new.
///
/// The caller and the 16 bytes the client drew at random are the creation
/// key. A repeat with it returns the existing organisation and compares
/// nothing of the body, or refuses when the caller is no longer a member.
pub(crate) async fn create(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    client_key: &[u8; 16],
    name: &str,
    description: &str,
) -> Result<(Organisation, bool), Failure> {
    let mut tx = begin_write_as::<Code>(pool, standing, caller).await?;

    // Two creations by one account commit one after the other, so the
    // limit and the look for a repeat hold. The key is 4 bytes of the id.
    let [a, b, c, d, ..] = *caller.as_bytes();
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(LOCK_CLASS)
        .bind(i32::from_be_bytes([a, b, c, d]))
        .execute(&mut *tx)
        .await?;

    let existing: Option<[u8; 16]> = sqlx::query_scalar(
        "SELECT organisation FROM organisations.creation_keys
         WHERE account = $1 AND client_key = $2",
    )
    .bind(id(caller))
    .bind(&client_key[..])
    .fetch_optional(&mut *tx)
    .await?;
    if let Some(org) = existing {
        let found = read(&mut tx, caller, &org).await?;
        return match found {
            Some(org) if org.role.is_some() => Ok((org, false)),
            _ => Err(not_a_member()),
        };
    }

    let owned: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM organisations.members
         WHERE account = $1 AND role = $2",
    )
    .bind(id(caller))
    .bind(ROLE_OWNER)
    .fetch_one(&mut *tx)
    .await?;
    if owned >= OWNER_LIMIT {
        return Err(Failure::refuse(
            Code::OrganisationLimitReached,
            "This account owns 10 or more organisations, the most it may create.",
        ));
    }

    let org = random_id()?;
    sqlx::query(
        "INSERT INTO organisations.organisations (id, name, description)
         VALUES ($1, $2, $3)",
    )
    .bind(&org[..])
    .bind(name)
    .bind(description)
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO organisations.creation_keys (account, client_key, organisation)
         VALUES ($1, $2, $3)",
    )
    .bind(id(caller))
    .bind(&client_key[..])
    .bind(&org[..])
    .execute(&mut *tx)
    .await?;
    sqlx::query(
        "INSERT INTO organisations.members (organisation, account, role)
         VALUES ($1, $2, $3)",
    )
    .bind(&org[..])
    .bind(id(caller))
    .bind(ROLE_OWNER)
    .execute(&mut *tx)
    .await?;
    let created = read(&mut tx, caller, &org)
        .await?
        .ok_or_else(not_a_member)?;
    tx.commit().await?;
    Ok((created, true))
}

/// The columns of [`load`]: name, description, links, creation time, website,
/// legal notice, time of verification, the cases that withhold the page, and
/// the caller's role and whether they hide it, and the goal and whether others
/// may see it.
type OrganisationRow = (
    String,
    String,
    Vec<String>,
    OffsetDateTime,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<String>,
    Option<OffsetDateTime>,
    Vec<Vec<u8>>,
    Option<i16>,
    Option<bool>,
    Option<String>,
    bool,
);

/// The organisation, if the caller is a member or everyone reads its page.
pub(crate) async fn read(
    conn: &mut PgConnection,
    caller: &AccountId,
    org: &[u8; 16],
) -> Result<Option<Organisation>, Failure> {
    let found = load(conn, Some(caller), org).await?;
    Ok(found.filter(|org| org.role.is_some() || org.shown()))
}

/// The organisation in any state, with the role of `caller` in it. Whoever
/// serves it to somebody without a role checks [`Organisation::shown`].
pub(crate) async fn load(
    conn: &mut PgConnection,
    caller: Option<&AccountId>,
    org: &[u8; 16],
) -> Result<Option<Organisation>, Failure> {
    let row: Option<OrganisationRow> = sqlx::query_as(
        "SELECT o.name, o.description, o.links, o.created_at, o.website,
                o.legal_entity, o.legal_address, o.legal_contact, v.verified_at,
                o.removed_by, m.role, m.hidden, o.goal, o.goal_public
         FROM organisations.organisations o
         LEFT JOIN organisations.members m ON m.organisation = o.id AND m.account = $2
         LEFT JOIN organisations.verified_websites v ON v.organisation = o.id
         WHERE o.id = $1",
    )
    .bind(&org[..])
    .bind(caller.map(id))
    .fetch_optional(conn)
    .await?;
    let Some(row) = row else {
        return Ok(None);
    };
    let (
        name,
        description,
        links,
        created_at,
        website,
        entity,
        address,
        contact,
        at,
        by,
        role,
        hidden,
        goal,
        goal_public,
    ) = row;
    let legal_notice = match (entity, address, contact) {
        (Some(entity), Some(address), Some(contact)) => Some(LegalNotice {
            entity,
            address,
            contact,
        }),
        (None, None, None) => None,
        _ => return Err(Failure::Internal("a legal notice is incomplete")),
    };
    Ok(Some(Organisation {
        id: *org,
        name,
        description,
        links,
        created_at,
        website,
        legal_notice,
        goal,
        goal_public,
        verified_at: at,
        removed_by: by,
        role,
        hidden,
    }))
}

/// Those of `orgs` with an owner whose account the hub neither deleted nor
/// closed. Nobody else can correct a page or take it down, so the page of any
/// other is its members' alone.
pub(crate) async fn with_open_owner(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    orgs: &[[u8; 16]],
) -> Result<HashSet<[u8; 16]>, LookupError> {
    let orgs: Vec<&[u8]> = orgs.iter().map(|org| &org[..]).collect();
    let owners = "SELECT organisation, account FROM organisations.members
                  WHERE organisation = ANY($1) AND role = $2";
    let owners = sqlx::query_as(owners).bind(orgs).bind(ROLE_OWNER);
    let owners: Vec<([u8; 16], [u8; 16])> = owners.fetch_all(&mut *conn).await?;
    let accounts: Vec<_> = owners.iter().map(|o| AccountId::from_bytes(o.1)).collect();
    let hidden = standing.hidden(conn, &accounts).await?;
    let open = |o: &&([u8; 16], _)| !hidden.contains(&AccountId::from_bytes(o.1));
    Ok(owners.iter().filter(open).map(|o| o.0).collect())
}

/// The organisation, or a refusal unless everyone who is signed in reads its page.
pub(crate) async fn require_public(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    org: &[u8; 16],
) -> Result<Organisation, Failure> {
    let found = load(conn, None, org).await?.filter(Organisation::shown);
    let found = found.ok_or_else(not_a_member)?;
    if with_open_owner(conn, standing, &[*org]).await?.is_empty() {
        return Err(not_a_member());
    }
    Ok(found)
}

/// Reads the public page of one organisation for somebody the hub does not
/// know.
pub(crate) async fn public_page(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    org: &[u8; 16],
) -> Result<Organisation, Failure> {
    let mut conn = pool.acquire().await?;
    require_public(&mut conn, standing, org).await
}

/// Reads one organisation for a member, or for anyone once it is verified and
/// while an owner's account is open.
pub(crate) async fn get(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    org: &[u8; 16],
) -> Result<Organisation, Failure> {
    let mut tx = begin_read_as::<Code>(pool, standing, caller).await?;
    let found = read(&mut tx, caller, org).await?.ok_or_else(not_a_member)?;
    if found.role.is_none() {
        require_public(&mut tx, standing, org).await?;
    }
    Ok(found)
}

/// The name, the description and, unless they stay as they are, the links.
pub(crate) type Words<'a> = (&'a str, &'a str, Option<&'a [String]>);

/// An admin or owner sets the words of the page to `new`, unless others than
/// `replaced` stand. A verified organisation stays verified, and a page that a
/// moderator removed stays removed.
pub(crate) async fn set_words(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    org: &[u8; 16],
    new: Words<'_>,
    replaced: Words<'_>,
) -> Result<Organisation, Failure> {
    let mut tx = begin_write_as::<Code>(pool, standing, caller).await?;
    let (_, role) = lock_for_member(&mut tx, org, caller)
        .await?
        .ok_or_else(not_a_member)?;
    if role < ROLE_ADMIN {
        return Err(Failure::refuse(
            Code::Forbidden,
            "Only an admin or an owner may change the name, the description and the links.",
        ));
    }
    let old = read(&mut tx, caller, org).await?.ok_or_else(not_a_member)?;
    // The new words may stand already, after an answer that was lost.
    let stands = |(name, description, links): Words<'_>| {
        (name, description) == (&*old.name, &*old.description)
            && links.is_none_or(|links| links == old.links)
    };
    if !stands(replaced) && !stands(new) {
        return Err(Failure::refuse(
            Code::WordsChanged,
            "The name, the description or the links changed since the caller read them.",
        ));
    }
    let links = new.2.unwrap_or(&old.links).to_vec();
    sqlx::query(
        "UPDATE organisations.organisations
         SET name = $2, description = $3, links = $4 WHERE id = $1",
    )
    .bind(&org[..])
    .bind(new.0)
    .bind(new.1)
    .bind(&links)
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Organisation {
        name: new.0.to_owned(),
        description: new.1.to_owned(),
        links,
        ..old
    })
}

/// An owner closes the organisation, whoever else belongs to it. Succeeds for
/// a caller who is not a member, whatever exists.
pub(crate) async fn delete(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    accounts: &dyn OrganisationAccounts,
    caller: &Caller,
    org: &[u8; 16],
) -> Result<(), Failure> {
    let Some(mut tx) = begin_as_owner(pool, standing, accounts, caller, org).await? else {
        return Ok(());
    };
    close(&mut tx, accounts, &caller.account(), &[*org]).await?;
    tx.commit().await?;
    Ok(())
}

/// Closes organisations: every row about one goes with its own, and so does
/// its account. Every member hears of it but `by`, who closes them. The caller
/// must hold the locks of their accounts and the `FOR UPDATE` locks of their
/// rows, and takes no other lock afterwards.
async fn close(
    tx: &mut Transaction<'static, Postgres>,
    accounts: &dyn OrganisationAccounts,
    by: &AccountId,
    orgs: &[[u8; 16]],
) -> Result<(), Failure> {
    let ids: Vec<&[u8]> = orgs.iter().map(|org| &org[..]).collect();
    let members: Vec<([u8; 16], [u8; 16])> = sqlx::query_as(
        "SELECT organisation, account FROM organisations.members
         WHERE organisation = ANY($1) AND account <> $2 ORDER BY organisation, account",
    )
    .bind(&ids)
    .bind(id(by))
    .fetch_all(&mut **tx)
    .await?;
    let told = members.iter().map(|(org, member)| OrganisationDeleted {
        organisation: hex(org),
        account: hex(member),
    });
    publish_all(tx, &told.collect::<Vec<_>>())
        .await
        .map_err(unpublished)?;
    sqlx::query("DELETE FROM organisations.organisations WHERE id = ANY($1)")
        .bind(ids)
        .execute(&mut **tx)
        .await?;
    for org in orgs {
        accounts.end(tx, &AccountId::from_bytes(*org)).await?;
    }
    Ok(())
}

/// Publishes that somebody no longer owns `org`, which others still own.
async fn tell_owner_left(
    tx: &mut Transaction<'_, Postgres>,
    org: &[u8; 16],
) -> Result<(), Failure> {
    let organisation = hex(org);
    tell(tx, &OwnerLeft { organisation }).await
}

/// Publishes that `account` holds less in `org` than its `role` was, or nothing
/// more, and what follows from it for an owner.
pub(crate) async fn tell_role_lowered(
    tx: &mut Transaction<'_, Postgres>,
    org: &[u8; 16],
    account: &AccountId,
    role: i16,
) -> Result<(), Failure> {
    if role == ROLE_OWNER {
        tell_owner_left(tx, org).await?;
    }
    tell_member_changed(tx, org, account).await
}

/// Publishes that `account` has another role in `org`, which it did not choose.
pub(crate) async fn tell_role_changed(
    tx: &mut Transaction<'_, Postgres>,
    org: &[u8; 16],
    account: &[u8],
) -> Result<(), Failure> {
    let changed = OrganisationRoleChanged {
        organisation: hex(org),
        account: hex(account),
    };
    tell(tx, &changed).await
}

/// Publishes that `account` holds less in `org`, or hides that it belongs to it.
pub(crate) async fn tell_member_changed(
    tx: &mut Transaction<'_, Postgres>,
    org: &[u8; 16],
    account: &AccountId,
) -> Result<(), Failure> {
    let changed = MemberChanged {
        organisation: hex(org),
        account: hex(account.as_bytes()),
    };
    tell(tx, &changed).await
}

async fn tell(tx: &mut Transaction<'_, Postgres>, event: &impl Event) -> Result<(), Failure> {
    let told = publish(tx, event).await.map_err(|err| match err {
        ws_core::Error::Database(err) => Failure::Database(err),
        _ => Failure::Internal("an event could not be published"),
    });
    told.map(|_| ())
}

/// One membership of an account: the organisation's id and name, the role,
/// when the account joined, for an owner the highest role of the others, and
/// whether the account hides it.
pub(crate) type Membership = ([u8; 16], String, i16, OffsetDateTime, Option<i16>, bool);

/// The organisations the caller is a member of, newest membership first.
pub(crate) async fn list(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    after: Option<Position>,
    limit: usize,
) -> Result<Page<Membership>, Failure> {
    let mut tx = begin_read_as::<Code>(pool, standing, caller).await?;
    let rows: Vec<Membership> = sqlx::query_as(
        "SELECT o.id, o.name, m.role, m.joined_at,
                CASE WHEN m.role = $5 THEN (
                    SELECT coalesce(max(other.role), 0::smallint) FROM organisations.members other
                    WHERE other.organisation = o.id AND other.account <> m.account) END,
                m.hidden
         FROM organisations.members m
         JOIN organisations.organisations o ON o.id = m.organisation
         WHERE m.account = $1
           AND (m.joined_at, m.organisation)
               < (coalesce($2, 'infinity'), coalesce($3, ''::bytea))
         ORDER BY m.joined_at DESC, m.organisation DESC
         LIMIT $4",
    )
    .bind(id(caller))
    .bind(after.map(|(at, _)| at))
    .bind(after.map(|(_, key)| key))
    .bind(ws_core::one_more(limit))
    .bind(ROLE_OWNER)
    .fetch_all(&mut *tx)
    .await?;
    Ok(Page::new(
        rows,
        limit,
        CURSOR_MINE,
        |&(org, _, _, at, ..)| (at, org),
    ))
}

/// Removes the memberships and the creation keys of a deleted account.
///
/// Where no owner remains, the longest-serving admin becomes the owner,
/// and an organisation with no admin either closes. The new owner starts
/// without the legal notice and the verification: the notice can hold the
/// name and address of the person who left, and the new owner vouched for
/// neither. Works in batches and
/// locks the organisations of each in ascending id order. The creation
/// keys go last, in a transaction that holds no organisation. It locks
/// them in the order of their organisations, the order in which the
/// cascade of another erasure takes them, so the two never deadlock.
pub(crate) async fn erase(
    pool: &PgPool,
    accounts: &dyn OrganisationAccounts,
    account: &AccountId,
) -> Result<(), Failure> {
    let me = id(account);
    loop {
        let mut tx = begin_write(pool).await?;
        let orgs: Vec<[u8; 16]> = sqlx::query_scalar(
            "SELECT organisation FROM organisations.members
             WHERE account = $1 ORDER BY organisation LIMIT $2",
        )
        .bind(me)
        .bind(ERASE_BATCH)
        .fetch_all(&mut *tx)
        .await?;
        if orgs.is_empty() {
            break;
        }
        // All of them, because which one closes shows only under the locks of
        // the rows, and one after another in the order of their ids.
        for org in &orgs {
            let organisation = AccountId::from_bytes(*org);
            accounts.lock_organisation(&mut tx, &organisation).await?;
        }
        let orgs: Vec<&[u8]> = orgs.iter().map(|org| &org[..]).collect();
        sqlx::query(
            "SELECT 1 FROM organisations.organisations
             WHERE id = ANY($1) ORDER BY id FOR UPDATE",
        )
        .bind(&orgs)
        .execute(&mut *tx)
        .await?;
        let owned: Vec<[u8; 16]> = sqlx::query_scalar(
            "WITH left_by AS (DELETE FROM organisations.members
                 WHERE account = $1 AND organisation = ANY($2) RETURNING organisation, role)
             SELECT organisation FROM left_by WHERE role = $3",
        )
        .bind(me)
        .bind(&orgs)
        .bind(ROLE_OWNER)
        .fetch_all(&mut *tx)
        .await?;
        let ownerless: Vec<[u8; 16]> = sqlx::query_scalar(
            "SELECT o.id FROM organisations.organisations o
             WHERE o.id = ANY($1) AND NOT EXISTS (
                 SELECT 1 FROM organisations.members m
                 WHERE m.organisation = o.id AND m.role = $2)
             ORDER BY o.id",
        )
        .bind(&orgs)
        .bind(ROLE_OWNER)
        .fetch_all(&mut *tx)
        .await?;
        let mut closing = Vec::new();
        for org in &ownerless {
            let promoted: Option<[u8; 16]> = sqlx::query_scalar(
                "UPDATE organisations.members SET role = $2
                 WHERE organisation = $1 AND account = (
                     SELECT account FROM organisations.members
                     WHERE organisation = $1 AND role = $3
                     ORDER BY joined_at, account
                     LIMIT 1)
                 RETURNING account",
            )
            .bind(&org[..])
            .bind(ROLE_OWNER)
            .bind(ROLE_ADMIN)
            .fetch_optional(&mut *tx)
            .await?;
            let Some(promoted) = promoted else {
                closing.push(*org);
                continue;
            };
            tell_role_changed(&mut tx, org, &promoted).await?;
            for sql in [
                "DELETE FROM organisations.verified_websites WHERE organisation = $1",
                "UPDATE organisations.organisations
                 SET legal_entity = NULL, legal_address = NULL, legal_contact = NULL
                 WHERE id = $1",
            ] {
                sqlx::query(sql).bind(&org[..]).execute(&mut *tx).await?;
            }
        }
        for org in owned.iter().filter(|org| !closing.contains(org)) {
            tell_owner_left(&mut tx, org).await?;
        }
        close(&mut tx, accounts, account, &closing).await?;
        tx.commit().await?;
    }

    let mut tx = begin_write(pool).await?;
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

/// One page of the account's memberships for the export: up to
/// [`EXPORT_PAGE`] after the organisation `after`, by id.
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    account: &AccountId,
    after: Option<[u8; 16]>,
) -> Result<Vec<([u8; 16], String, i16, bool)>, Failure> {
    Ok(sqlx::query_as(
        "SELECT o.id, o.name, m.role, m.hidden
         FROM organisations.members m
         JOIN organisations.organisations o ON o.id = m.organisation
         WHERE m.account = $1 AND o.id > $2
         ORDER BY o.id
         LIMIT $3",
    )
    .bind(id(account))
    .bind(after.map(|id| id.to_vec()).unwrap_or_default())
    .bind(EXPORT_PAGE)
    .fetch_all(conn)
    .await?)
}
