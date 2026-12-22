//! The module's records: organisations and their memberships.
//!
//! Every transaction that writes runs at `READ COMMITTED`, set explicitly
//! by [`begin`]. Every read runs in a `REPEATABLE READ READ ONLY`
//! transaction, set by [`begin_read`], so a read that takes more than one
//! query sees one snapshot.

use sqlx::{PgConnection, PgPool, Postgres, Transaction};
use ws_core::AccountStanding;
use ws_protocol::AccountId;

use crate::error::{Code, Failure};
use crate::text;

/// How many organisations one account may own at most: 10.
///
/// An owner can do everything for an organisation, and an organisation
/// that loses its last owner closes. Ten is enough for a person with
/// several businesses and low enough to bound the work of closing them
/// all when the account goes.
pub const OWNER_LIMIT: u32 = 10;

/// The role integer for an owner.
pub(crate) const ROLE_OWNER: i16 = 3;

/// What [`create`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Created {
    /// The organisation was created now.
    New {
        id: [u8; 16],
        name: String,
        description: String,
    },
    /// The creation key was used before: the existing organisation.
    Existing {
        id: [u8; 16],
        name: String,
        description: String,
    },
}

/// A membership row.
#[derive(Debug, Clone)]
pub(crate) struct Membership {
    pub(crate) org_id: [u8; 16],
    pub(crate) name: String,
    pub(crate) role: i16,
}

/// One page of a list: the memberships and the position to read on from.
#[derive(Debug, Clone)]
pub(crate) struct MembershipPage {
    pub(crate) memberships: Vec<Membership>,
    pub(crate) next: Option<i64>,
}

fn id(account: &AccountId) -> &[u8] {
    &account.as_bytes()[..]
}

fn lookup_failure(error: ws_core::LookupError) -> Failure {
    match error {
        ws_core::LookupError::Database(err) => Failure::Database(err),
        ws_core::LookupError::Internal(what) => Failure::Internal(what),
        ws_core::LookupError::HubKeyUnusable(_) => {
            Failure::Internal("a lookup of another module found a hub key unusable")
        }
        ws_core::LookupError::Busy => Failure::Internal("a lookup of another module was busy"),
    }
}

fn deleted() -> Failure {
    Failure::refuse(Code::Malformed, "The hub deleted this account.")
}

/// Refuses a read by a deleted `caller`.
async fn refuse_deleted_caller(
    conn: &mut PgConnection,
    standing: &dyn AccountStanding,
    caller: &AccountId,
) -> Result<(), Failure> {
    let gone = standing
        .deleted(conn, std::slice::from_ref(caller))
        .await
        .map_err(lookup_failure)?;
    if gone.is_empty() {
        Ok(())
    } else {
        Err(deleted())
    }
}

/// Begins a writing transaction at `READ COMMITTED`.
async fn begin(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// Begins a reading transaction: one snapshot for every query in it.
async fn begin_read(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// 16 random bytes from the operating system.
fn random_id() -> Result<[u8; 16], Failure> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| Failure::Internal("the random source failed"))?;
    Ok(bytes)
}

/// Creates an organisation. The `creation_key` is the caller's account
/// concatenated with 16 random bytes the client chose, so a retry with
/// the same key returns the existing organisation. Returns what happened.
///
/// Refuses when the caller already owns [`OWNER_LIMIT`] organisations.
pub(crate) async fn create(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    creation_key: &[u8],
    name: &str,
    description: &str,
) -> Result<Created, Failure> {
    let mut tx = begin(pool).await?;

    // Refuse a deleted caller.
    let standings = standing
        .lock_standing(&mut tx, std::slice::from_ref(caller))
        .await
        .map_err(lookup_failure)?;
    if standings.contains(&ws_core::Standing::Deleted) {
        tx.rollback().await?;
        return Err(deleted());
    }

    // Check for a repeat: the same creation key was used before.
    let existing: Option<(Vec<u8>, String, String)> = sqlx::query_as(
        "SELECT id, name, description FROM organisations.organisations
         WHERE creation_key = $1",
    )
    .bind(creation_key)
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((existing_id, existing_name, existing_description)) = existing {
        tx.rollback().await?;
        return Ok(Created::Existing {
            id: text::org_from_db(&existing_id)?,
            name: existing_name,
            description: existing_description,
        });
    }

    // Count how many organisations the caller owns.
    let owned: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM organisations.members
         WHERE account = $1 AND role = $2",
    )
    .bind(id(caller))
    .bind(ROLE_OWNER)
    .fetch_one(&mut *tx)
    .await?;
    if owned >= i64::from(OWNER_LIMIT) {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::OrganisationLimitReached,
            "This account owns 10 organisations, the most it may.",
        ));
    }

    let org_id = random_id()?;
    sqlx::query(
        "INSERT INTO organisations.organisations (id, name, description, creation_key)
         VALUES ($1, $2, $3, $4)",
    )
    .bind(&org_id[..])
    .bind(name)
    .bind(description)
    .bind(creation_key)
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT INTO organisations.members (organisation, account, role)
         VALUES ($1, $2, $3)",
    )
    .bind(&org_id[..])
    .bind(id(caller))
    .bind(ROLE_OWNER)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(Created::New {
        id: org_id,
        name: name.to_owned(),
        description: description.to_owned(),
    })
}

/// Reads one organisation for a member. Returns None if the caller is
/// not a member or the organisation does not exist: both get the same
/// 404.
pub(crate) async fn get(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    org_id: &[u8; 16],
) -> Result<Option<OrgView>, Failure> {
    let mut tx = begin_read(pool).await?;
    refuse_deleted_caller(&mut tx, standing, caller).await?;
    let row: Option<(String, String, time::OffsetDateTime)> = sqlx::query_as(
        "SELECT o.name, o.description, o.created_at
         FROM organisations.organisations o
         JOIN organisations.members m ON m.organisation = o.id
         WHERE o.id = $1 AND m.account = $2",
    )
    .bind(&org_id[..])
    .bind(id(caller))
    .fetch_optional(&mut *tx)
    .await?;
    let Some((name, description, created_at)) = row else {
        tx.commit().await?;
        return Ok(None);
    };
    let role: i16 = sqlx::query_scalar(
        "SELECT role FROM organisations.members
         WHERE organisation = $1 AND account = $2",
    )
    .bind(&org_id[..])
    .bind(id(caller))
    .fetch_one(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(Some(OrgView {
        id: *org_id,
        name,
        description,
        created_at,
        verified: false,
        role,
    }))
}

/// The view of one organisation for a member.
#[derive(Debug, Clone)]
pub(crate) struct OrgView {
    pub(crate) id: [u8; 16],
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) created_at: time::OffsetDateTime,
    pub(crate) verified: bool,
    pub(crate) role: i16,
}

/// Lists the organisations the caller is a member of, newest
/// membership first, in pages.
pub(crate) async fn list(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    before: Option<i64>,
    limit: u32,
) -> Result<MembershipPage, Failure> {
    let mut tx = begin_read(pool).await?;
    refuse_deleted_caller(&mut tx, standing, caller).await?;
    let upto = before.unwrap_or(i64::MAX);
    let fetch = i64::from(limit) + 1;
    let rows: Vec<(Vec<u8>, String, i16, i64)> = sqlx::query_as(
        "SELECT o.id, o.name, m.role,
                EXTRACT(EPOCH FROM m.joined_at)::bigint AS epoch
         FROM organisations.members m
         JOIN organisations.organisations o ON o.id = m.organisation
         WHERE m.account = $1
           AND EXTRACT(EPOCH FROM m.joined_at)::bigint < $2
         ORDER BY m.joined_at DESC
         LIMIT $3",
    )
    .bind(id(caller))
    .bind(upto)
    .bind(fetch)
    .fetch_all(&mut *tx)
    .await?;
    tx.commit().await?;
    let more = i64::try_from(rows.len()).unwrap_or(i64::MAX) > i64::from(limit);
    let mut memberships = Vec::with_capacity(rows.len().min(limit as usize));
    let mut last_epoch = None;
    for (org_id, name, role, epoch) in rows.into_iter().take(limit as usize) {
        memberships.push(Membership {
            org_id: text::org_from_db(&org_id)?,
            name,
            role,
        });
        last_epoch = Some(epoch);
    }
    Ok(MembershipPage {
        memberships,
        next: if more { last_epoch } else { None },
    })
}

/// How many rows one batch of [`erase`] handles at most.
pub(crate) const ERASE_BATCH: i64 = 100;

/// Removes the memberships of a deleted account. For organisations
/// where the account was the last owner and there is no admin, removes
/// the organisation entirely.
///
/// Works in batches. Idempotent: if the rows are gone, does nothing.
pub(crate) async fn erase(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    let me = id(account);
    loop {
        let mut tx = begin(pool).await?;

        // Find organisations where this account is a member, in batches.
        let orgs: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT organisation FROM organisations.members
             WHERE account = $1 LIMIT $2",
        )
        .bind(me)
        .bind(ERASE_BATCH)
        .fetch_all(&mut *tx)
        .await?;

        if orgs.is_empty() {
            tx.rollback().await?;
            return Ok(());
        }

        for org_id in &orgs {
            // Remove this account's membership.
            sqlx::query(
                "DELETE FROM organisations.members
                 WHERE organisation = $1 AND account = $2",
            )
            .bind(org_id)
            .bind(me)
            .execute(&mut *tx)
            .await?;

            // Check whether any owner remains.
            let owners: i64 = sqlx::query_scalar(
                "SELECT count(*) FROM organisations.members
                 WHERE organisation = $1 AND role = $2",
            )
            .bind(org_id)
            .bind(ROLE_OWNER)
            .fetch_one(&mut *tx)
            .await?;

            if owners == 0 {
                // The plan: "With no admin, the organisation closes."
                // Today there is no admin role in use, so check for one.
                let admins: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM organisations.members
                     WHERE organisation = $1 AND role >= 2",
                )
                .bind(org_id)
                .fetch_one(&mut *tx)
                .await?;

                if admins > 0 {
                    // Promote the longest-serving admin to owner.
                    sqlx::query(
                        "UPDATE organisations.members SET role = $3
                         WHERE organisation = $1 AND account = (
                             SELECT account FROM organisations.members
                             WHERE organisation = $1 AND role >= 2
                             ORDER BY joined_at ASC LIMIT 1
                         )",
                    )
                    .bind(org_id)
                    .bind(me)
                    .bind(ROLE_OWNER)
                    .execute(&mut *tx)
                    .await?;
                } else {
                    // No owner, no admin: close the organisation.
                    // CASCADE on members FK removes the memberships.
                    sqlx::query(
                        "DELETE FROM organisations.organisations WHERE id = $1",
                    )
                    .bind(org_id)
                    .execute(&mut *tx)
                    .await?;
                }
            }
        }

        tx.commit().await?;
    }
}

/// How many rows one export query reads at most.
pub(crate) const EXPORT_PAGE: i64 = 100;

/// One page of the account's memberships for the export: up to
/// [`EXPORT_PAGE`] memberships after `after_org`, by organisation id.
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    account: &AccountId,
    after_org: Option<[u8; 16]>,
) -> Result<Vec<ExportRow>, Failure> {
    let after = after_org.map(|id| id.to_vec()).unwrap_or_default();
    let rows: Vec<(Vec<u8>, String, i16)> = sqlx::query_as(
        "SELECT o.id, o.name, m.role
         FROM organisations.members m
         JOIN organisations.organisations o ON o.id = m.organisation
         WHERE m.account = $1 AND o.id > $2
         ORDER BY o.id
         LIMIT $3",
    )
    .bind(id(account))
    .bind(after)
    .bind(EXPORT_PAGE)
    .fetch_all(&mut *conn)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for (org_id, name, role) in rows {
        out.push(ExportRow {
            org_id: text::org_from_db(&org_id)?,
            name,
            role,
        });
    }
    Ok(out)
}

/// One row of the export.
#[derive(Debug, Clone)]
pub(crate) struct ExportRow {
    pub(crate) org_id: [u8; 16],
    pub(crate) name: String,
    pub(crate) role: i16,
}
