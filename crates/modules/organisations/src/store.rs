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

/// How many organisations one account may own at most: 10. A promotion
/// by the deletion handler can take it above.
pub const OWNER_LIMIT: u32 = 10;

/// The first key of every advisory lock of this module, "orgs" in ASCII.
const LOCK_CLASS: i32 = 0x6f72_6773;

/// The role integer for an owner.
pub(crate) const ROLE_OWNER: i16 = 3;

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

/// What [`create`] did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Created {
    /// The organisation was created now.
    New {
        /// The id.
        id: [u8; 16],
        /// The stored name.
        name: String,
        /// The stored description.
        description: String,
        /// Unix timestamp of the creation.
        created_at: i64,
    },
    /// The creation key was used before: the existing organisation.
    Existing {
        /// The id.
        id: [u8; 16],
        /// The stored name.
        name: String,
        /// The stored description.
        description: String,
        /// Unix timestamp of the creation.
        created_at: i64,
    },
}

/// A membership row for the list.
#[derive(Debug, Clone)]
pub(crate) struct Membership {
    pub(crate) org_id: [u8; 16],
    pub(crate) name: String,
    pub(crate) role: i16,
}

/// One page of a list: the memberships and the opaque cursor to read on.
#[derive(Debug, Clone)]
pub(crate) struct MembershipPage {
    pub(crate) memberships: Vec<Membership>,
    pub(crate) next: Option<String>,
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
    Failure::refuse(Code::AccountDeleted, "The hub deleted this account.")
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

/// Creates an organisation. The caller's account concatenated with the
/// client's 16 random bytes forms the creation key. A retry with the
/// same key returns the existing organisation and compares nothing of
/// the body.
///
/// Refuses when the caller already owns [`OWNER_LIMIT`] or more
/// organisations.
pub(crate) async fn create(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    client_key: &[u8; 16],
    name: &str,
    description: &str,
) -> Result<Created, Failure> {
    let mut tx = begin(pool).await?;

    let standings = standing
        .lock_standing(&mut tx, std::slice::from_ref(caller))
        .await
        .map_err(lookup_failure)?;
    if standings.contains(&ws_core::Standing::Deleted) {
        tx.rollback().await?;
        return Err(deleted());
    }

    // Advisory lock per account, so two creations by one account
    // commit in order. The key is 4 bytes of the account id.
    let [a, b, c, d, ..] = *caller.as_bytes();
    sqlx::query("SELECT pg_advisory_xact_lock($1, $2)")
        .bind(LOCK_CLASS)
        .bind(i32::from_be_bytes([a, b, c, d]))
        .execute(&mut *tx)
        .await?;

    // Check for a repeat.
    let existing: Option<(Vec<u8>, String, String, time::OffsetDateTime)> = sqlx::query_as(
        "SELECT ck.organisation, o.name, o.description, o.created_at
         FROM organisations.creation_keys ck
         JOIN organisations.organisations o ON o.id = ck.organisation
         WHERE ck.account = $1 AND ck.client_key = $2",
    )
    .bind(id(caller))
    .bind(&client_key[..])
    .fetch_optional(&mut *tx)
    .await?;
    if let Some((existing_id, existing_name, existing_description, created_at)) = existing {
        tx.rollback().await?;
        return Ok(Created::Existing {
            id: text::org_from_db(&existing_id)?,
            name: existing_name,
            description: existing_description,
            created_at: created_at.unix_timestamp(),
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
            "This account owns 10 or more organisations, the most it may create.",
        ));
    }

    let org_id = random_id()?;
    let created_at: time::OffsetDateTime = sqlx::query_scalar(
        "INSERT INTO organisations.organisations (id, name, description)
         VALUES ($1, $2, $3)
         RETURNING created_at",
    )
    .bind(&org_id[..])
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
    .bind(&org_id[..])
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
        created_at: created_at.unix_timestamp(),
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
    let row: Option<(String, String, time::OffsetDateTime, i16)> = sqlx::query_as(
        "SELECT o.name, o.description, o.created_at, m.role
         FROM organisations.organisations o
         JOIN organisations.members m ON m.organisation = o.id
         WHERE o.id = $1 AND m.account = $2",
    )
    .bind(&org_id[..])
    .bind(id(caller))
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    let Some((name, description, created_at, role)) = row else {
        return Ok(None);
    };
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

/// Encodes a cursor from joined_at and organisation id.
pub(crate) fn encode_cursor(joined_at: time::OffsetDateTime, org_id: &[u8; 16]) -> String {
    let micros = joined_at
        .unix_timestamp_nanos()
        .checked_div(1_000)
        .unwrap_or(0);
    format!("{}:{}", micros, text::hex(org_id))
}

/// Decodes a cursor into (OffsetDateTime, org_id). The first part is
/// one or more ASCII digits with no sign or space, and the microseconds
/// must convert to a valid `OffsetDateTime`.
pub(crate) fn decode_cursor(value: &[u8]) -> Option<(time::OffsetDateTime, [u8; 16])> {
    let text = std::str::from_utf8(value).ok()?;
    let (micros_str, hex_str) = text.split_once(':')?;
    if micros_str.is_empty() || !micros_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let micros: i64 = micros_str.parse().ok()?;
    let nanos = i128::from(micros).checked_mul(1_000)?;
    let ts = time::OffsetDateTime::from_unix_timestamp_nanos(nanos).ok()?;
    let org_id = text::parse_hex::<16>(hex_str.as_bytes())?;
    Some((ts, org_id))
}

/// Lists the organisations the caller is a member of, newest
/// membership first, in pages, with the keyset (joined_at, organisation)
/// for a strict total order.
pub(crate) async fn list(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    before: Option<(time::OffsetDateTime, [u8; 16])>,
    limit: u32,
) -> Result<MembershipPage, Failure> {
    let mut tx = begin_read(pool).await?;
    refuse_deleted_caller(&mut tx, standing, caller).await?;

    let fetch = i64::from(limit).saturating_add(1);

    let rows: Vec<(Vec<u8>, String, i16, time::OffsetDateTime)> = if let Some((ts, org_id)) = before
    {
        sqlx::query_as(
            "SELECT o.id, o.name, m.role, m.joined_at
                 FROM organisations.members m
                 JOIN organisations.organisations o ON o.id = m.organisation
                 WHERE m.account = $1
                   AND (m.joined_at, m.organisation) < ($2, $3)
                 ORDER BY m.joined_at DESC, m.organisation DESC
                 LIMIT $4",
        )
        .bind(id(caller))
        .bind(ts)
        .bind(&org_id[..])
        .bind(fetch)
        .fetch_all(&mut *tx)
        .await?
    } else {
        sqlx::query_as(
            "SELECT o.id, o.name, m.role, m.joined_at
                 FROM organisations.members m
                 JOIN organisations.organisations o ON o.id = m.organisation
                 WHERE m.account = $1
                 ORDER BY m.joined_at DESC, m.organisation DESC
                 LIMIT $2",
        )
        .bind(id(caller))
        .bind(fetch)
        .fetch_all(&mut *tx)
        .await?
    };

    tx.commit().await?;
    let more = i64::try_from(rows.len()).unwrap_or(i64::MAX) > i64::from(limit);
    let limit_usize = usize::try_from(limit).unwrap_or(usize::MAX);
    let mut memberships = Vec::with_capacity(rows.len().min(limit_usize));
    let mut last_cursor = None;
    for (org_id_bytes, name, role, joined_at) in rows.into_iter().take(limit_usize) {
        let org_id = text::org_from_db(&org_id_bytes)?;
        last_cursor = Some(encode_cursor(joined_at, &org_id));
        memberships.push(Membership { org_id, name, role });
    }
    Ok(MembershipPage {
        memberships,
        next: if more { last_cursor } else { None },
    })
}

/// How many rows one batch of [`erase`] handles at most.
pub(crate) const ERASE_BATCH: i64 = 100;

/// Removes the memberships of a deleted account. For organisations
/// where the account was the last owner and there is no admin, removes
/// the organisation entirely.
///
/// Works in batches, in `ORDER BY organisation` to avoid deadlocks with
/// another concurrent erasure. Locks organisation rows `FOR UPDATE` before
/// counting owners and admins. After all batches, a separate transaction
/// deletes the account's creation keys without holding any organisation
/// lock, so it cannot deadlock with another erasure's cascade.
/// Idempotent: if the rows are gone, does nothing.
pub(crate) async fn erase(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    let me = id(account);
    loop {
        let mut tx = begin(pool).await?;

        let orgs: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT organisation FROM organisations.members
             WHERE account = $1
             ORDER BY organisation
             LIMIT $2",
        )
        .bind(me)
        .bind(ERASE_BATCH)
        .fetch_all(&mut *tx)
        .await?;

        if orgs.is_empty() {
            tx.rollback().await?;
            break;
        }

        // Lock the organisation rows in order to prevent deadlocks.
        sqlx::query(
            "SELECT id FROM organisations.organisations
             WHERE id = ANY($1)
             ORDER BY id
             FOR UPDATE",
        )
        .bind(&orgs)
        .execute(&mut *tx)
        .await?;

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
                let admins: i64 = sqlx::query_scalar(
                    "SELECT count(*) FROM organisations.members
                     WHERE organisation = $1 AND role >= 2",
                )
                .bind(org_id)
                .fetch_one(&mut *tx)
                .await?;

                if admins > 0 {
                    sqlx::query(
                        "UPDATE organisations.members SET role = $2
                         WHERE organisation = $1 AND account = (
                             SELECT account FROM organisations.members
                             WHERE organisation = $1 AND role >= 2
                             ORDER BY joined_at ASC, account ASC
                             LIMIT 1
                         )",
                    )
                    .bind(org_id)
                    .bind(ROLE_OWNER)
                    .execute(&mut *tx)
                    .await?;
                } else {
                    sqlx::query("DELETE FROM organisations.organisations WHERE id = $1")
                        .bind(org_id)
                        .execute(&mut *tx)
                        .await?;
                }
            }
        }

        tx.commit().await?;
    }

    // Delete the creation keys in a transaction of their own, which
    // holds no organisation lock, and lock them by organisation first.
    // Another erasure that closes several organisations takes their
    // creation keys through the cascade in the same order, so the two
    // can wait for each other but never in a cycle.
    let mut tx = begin(pool).await?;
    sqlx::query(
        "SELECT 1 FROM organisations.creation_keys
         WHERE account = $1
         ORDER BY organisation
         FOR UPDATE",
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
