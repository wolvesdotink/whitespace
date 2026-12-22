//! The records of organisations and of who belongs to them.
//!
//! # Lock order
//!
//! 1. Account standings (shared, through `AccountStanding::lock_standing`).
//! 2. Organisation rows: `FOR UPDATE` in [`lock_for_member`], which every
//!    change of an organisation's members and an invite go through, and in
//!    both erasures, in ascending id order there. `FOR SHARE` in
//!    [`crate::invitations::accept`].
//! 3. Invitation rows: `FOR UPDATE` in an accept, through the unique
//!    constraint in an invite, through the delete in a removal.

use sqlx::{PgConnection, PgPool};
use time::OffsetDateTime;
use ws_core::{AccountStanding, Page, Position, begin_read_as, begin_write, begin_write_as};
use ws_protocol::AccountId;

use crate::error::{Code, Failure};

/// An account that owns this many organisations creates no other. An
/// owner's invitation or promotion, and the deletion handler, can still
/// make it the owner of more.
const OWNER_LIMIT: i64 = 10;

/// The first key of every advisory lock of this module, "orgs" in ASCII.
const LOCK_CLASS: i32 = 0x6f72_6773;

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
        "member" => Some(0),
        "editor" => Some(1),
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

/// The role of `account` in the organisation, and when it joined.
pub(crate) async fn membership(
    conn: &mut PgConnection,
    org: &[u8; 16],
    account: &AccountId,
) -> Result<Option<(i16, OffsetDateTime)>, Failure> {
    Ok(sqlx::query_as(
        "SELECT role, joined_at FROM organisations.members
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
    let (role, _) = membership(conn, org, caller)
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
    Ok(role.map(|(role, _)| (name, role)))
}

/// One organisation as a member sees it.
#[derive(Debug, Clone)]
pub(crate) struct Organisation {
    pub(crate) id: [u8; 16],
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) created_at: OffsetDateTime,
    /// The caller's role.
    pub(crate) role: i16,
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
        return found.map(|org| (org, false)).ok_or_else(not_a_member);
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
    let created_at = sqlx::query_scalar(
        "INSERT INTO organisations.organisations (id, name, description)
         VALUES ($1, $2, $3)
         RETURNING created_at",
    )
    .bind(&org[..])
    .bind(name)
    .bind(description)
    .fetch_one(&mut *tx)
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
    tx.commit().await?;
    let created = Organisation {
        id: org,
        name: name.to_owned(),
        description: description.to_owned(),
        created_at,
        role: ROLE_OWNER,
    };
    Ok((created, true))
}

async fn read(
    conn: &mut PgConnection,
    caller: &AccountId,
    org: &[u8; 16],
) -> Result<Option<Organisation>, Failure> {
    let row: Option<(String, String, OffsetDateTime, i16)> = sqlx::query_as(
        "SELECT o.name, o.description, o.created_at, m.role
         FROM organisations.organisations o
         JOIN organisations.members m ON m.organisation = o.id
         WHERE o.id = $1 AND m.account = $2",
    )
    .bind(&org[..])
    .bind(id(caller))
    .fetch_optional(conn)
    .await?;
    Ok(
        row.map(|(name, description, created_at, role)| Organisation {
            id: *org,
            name,
            description,
            created_at,
            role,
        }),
    )
}

/// Reads one organisation for a member.
pub(crate) async fn get(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    org: &[u8; 16],
) -> Result<Organisation, Failure> {
    let mut tx = begin_read_as::<Code>(pool, standing, caller).await?;
    read(&mut tx, caller, org).await?.ok_or_else(not_a_member)
}

/// One membership of an account: the organisation's id and name, the role
/// and when the account joined.
pub(crate) type Membership = ([u8; 16], String, i16, OffsetDateTime);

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
        "SELECT o.id, o.name, m.role, m.joined_at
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
    .fetch_all(&mut *tx)
    .await?;
    Ok(Page::new(rows, limit, CURSOR_MINE, |&(org, _, _, at)| {
        (at, org)
    }))
}

/// Removes the memberships and the creation keys of a deleted account.
///
/// Where no owner remains, the longest-serving admin becomes the owner,
/// and an organisation with no admin either closes. Works in batches and
/// locks the organisations of each in ascending id order. The creation
/// keys go last, in a transaction that holds no organisation. It locks
/// them in the order of their organisations, the order in which the
/// cascade of another erasure takes them, so the two never deadlock.
pub(crate) async fn erase(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    let me = id(account);
    loop {
        let mut tx = begin_write(pool).await?;
        let orgs: Vec<Vec<u8>> = sqlx::query_scalar(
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
        sqlx::query(
            "SELECT 1 FROM organisations.organisations
             WHERE id = ANY($1) ORDER BY id FOR UPDATE",
        )
        .bind(&orgs)
        .execute(&mut *tx)
        .await?;
        sqlx::query(
            "DELETE FROM organisations.members
             WHERE account = $1 AND organisation = ANY($2)",
        )
        .bind(me)
        .bind(&orgs)
        .execute(&mut *tx)
        .await?;
        let ownerless: Vec<Vec<u8>> = sqlx::query_scalar(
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
        for org in &ownerless {
            let promoted = sqlx::query(
                "UPDATE organisations.members SET role = $2
                 WHERE organisation = $1 AND account = (
                     SELECT account FROM organisations.members
                     WHERE organisation = $1 AND role = $3
                     ORDER BY joined_at, account
                     LIMIT 1)",
            )
            .bind(org)
            .bind(ROLE_OWNER)
            .bind(ROLE_ADMIN)
            .execute(&mut *tx)
            .await?;
            if promoted.rows_affected() == 0 {
                sqlx::query("DELETE FROM organisations.organisations WHERE id = $1")
                    .bind(org)
                    .execute(&mut *tx)
                    .await?;
            }
        }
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
) -> Result<Vec<([u8; 16], String, i16)>, Failure> {
    Ok(sqlx::query_as(
        "SELECT o.id, o.name, m.role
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
