//! The module's records: projects and their memberships.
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

/// How many projects one account may own at most: 25. A person may run
/// more projects than organisations (which allows 10), since projects
/// are lighter: a photographer, a musician or a studio may have many
/// active ones at once. 25 is generous without being unbounded.
pub const OWNER_LIMIT: u32 = 25;

/// The first key of every advisory lock of this module, "proj" in ASCII.
const LOCK_CLASS: i32 = 0x7072_6f6a;

/// The role integer for an admin.
pub(crate) const ROLE_ADMIN: i16 = 1;

/// The role integer for an owner.
pub(crate) const ROLE_OWNER: i16 = 2;

/// The role of an integer as a string.
pub(crate) fn role_name(role: i16) -> &'static str {
    match role {
        0 => "contributor",
        1 => "admin",
        2 => "owner",
        _ => "unknown",
    }
}

/// The role integer for a name, or `None`.
pub(crate) fn parse_role(name: &str) -> Option<i16> {
    match name {
        "contributor" => Some(0),
        "admin" => Some(ROLE_ADMIN),
        "owner" => Some(ROLE_OWNER),
        _ => None,
    }
}

/// What [`create`] returned: the stored project and whether it was new.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Created {
    /// The id.
    pub(crate) id: [u8; 16],
    /// The stored name.
    pub(crate) name: String,
    /// The stored description.
    pub(crate) description: String,
    /// Unix timestamp of the creation.
    pub(crate) created_at: i64,
    /// Whether the project is private.
    pub(crate) is_private: bool,
    /// The caller's role.
    pub(crate) role: i16,
    /// True when the project was created now; false for a repeat.
    pub(crate) new: bool,
}

/// A membership row for the list.
#[derive(Debug, Clone)]
pub(crate) struct Membership {
    pub(crate) project_id: [u8; 16],
    pub(crate) name: String,
    pub(crate) role: i16,
}

/// One page of a list: the memberships and the opaque cursor to read on.
#[derive(Debug, Clone)]
pub(crate) struct MembershipPage {
    pub(crate) memberships: Vec<Membership>,
    pub(crate) next: Option<String>,
}

pub(crate) fn id(account: &AccountId) -> &[u8] {
    &account.as_bytes()[..]
}

pub(crate) fn lookup_failure(error: ws_core::LookupError) -> Failure {
    match error {
        ws_core::LookupError::Database(err) => Failure::Database(err),
        ws_core::LookupError::Internal(what) => Failure::Internal(what),
        ws_core::LookupError::HubKeyUnusable(_) => {
            Failure::Internal("a lookup of another module found a hub key unusable")
        }
        ws_core::LookupError::Busy => Failure::Internal("a lookup of another module was busy"),
    }
}

pub(crate) fn deleted() -> Failure {
    Failure::refuse(Code::AccountDeleted, "The hub deleted this account.")
}

/// Refuses a read by a deleted `caller`.
pub(crate) async fn refuse_deleted_caller(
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
pub(crate) async fn begin(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL READ COMMITTED")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// Begins a reading transaction: one snapshot for every query in it.
pub(crate) async fn begin_read(pool: &PgPool) -> Result<Transaction<'static, Postgres>, Failure> {
    let mut tx = pool.begin().await?;
    sqlx::query("SET TRANSACTION ISOLATION LEVEL REPEATABLE READ READ ONLY")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// 16 random bytes from the operating system.
pub(crate) fn random_id() -> Result<[u8; 16], Failure> {
    let mut bytes = [0u8; 16];
    getrandom::fill(&mut bytes).map_err(|_| Failure::Internal("the random source failed"))?;
    Ok(bytes)
}

/// Creates a project. The caller's account concatenated with the
/// client's 16 random bytes forms the creation key. A retry with the
/// same key returns the existing project and compares nothing of
/// the body.
///
/// Refuses when the caller already owns [`OWNER_LIMIT`] or more
/// projects.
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
    let existing: Option<(Vec<u8>, String, String, time::OffsetDateTime, bool, i16)> =
        sqlx::query_as(
            "SELECT ck.project, p.name, p.description, p.created_at, p.is_private, m.role
             FROM projects.creation_keys ck
             JOIN projects.projects p ON p.id = ck.project
             JOIN projects.members m
               ON m.project = p.id AND m.member = $1 AND m.member_kind = 0
             WHERE ck.account = $1 AND ck.client_key = $2",
        )
        .bind(id(caller))
        .bind(&client_key[..])
        .fetch_optional(&mut *tx)
        .await?;
    if let Some((existing_id, existing_name, existing_description, created_at, is_private, role)) =
        existing
    {
        tx.rollback().await?;
        return Ok(Created {
            id: text::project_from_db(&existing_id)?,
            name: existing_name,
            description: existing_description,
            created_at: created_at.unix_timestamp(),
            is_private,
            role,
            new: false,
        });
    }

    // Count how many projects the caller owns.
    let owned: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM projects.members
         WHERE member = $1 AND member_kind = 0 AND role = $2",
    )
    .bind(id(caller))
    .bind(ROLE_OWNER)
    .fetch_one(&mut *tx)
    .await?;
    if owned >= i64::from(OWNER_LIMIT) {
        tx.rollback().await?;
        return Err(Failure::refuse(
            Code::ProjectLimitReached,
            "This account owns 25 or more projects, the most it may create.",
        ));
    }

    let project_id = random_id()?;
    let (created_at, is_private): (time::OffsetDateTime, bool) = sqlx::query_as(
        "INSERT INTO projects.projects (id, name, description)
         VALUES ($1, $2, $3)
         RETURNING created_at, is_private",
    )
    .bind(&project_id[..])
    .bind(name)
    .bind(description)
    .fetch_one(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT INTO projects.creation_keys (account, client_key, project)
         VALUES ($1, $2, $3)",
    )
    .bind(id(caller))
    .bind(&client_key[..])
    .bind(&project_id[..])
    .execute(&mut *tx)
    .await?;

    sqlx::query(
        "INSERT INTO projects.members (project, member_kind, member, role)
         VALUES ($1, 0, $2, $3)",
    )
    .bind(&project_id[..])
    .bind(id(caller))
    .bind(ROLE_OWNER)
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;
    Ok(Created {
        id: project_id,
        name: name.to_owned(),
        description: description.to_owned(),
        created_at: created_at.unix_timestamp(),
        is_private,
        role: ROLE_OWNER,
        new: true,
    })
}

/// Reads one project for a member. Returns None if the caller is
/// not a member or the project does not exist: both get the same
/// 404.
pub(crate) async fn get(
    pool: &PgPool,
    standing: &dyn AccountStanding,
    caller: &AccountId,
    project_id: &[u8; 16],
) -> Result<Option<ProjectView>, Failure> {
    let mut tx = begin_read(pool).await?;
    refuse_deleted_caller(&mut tx, standing, caller).await?;
    let row: Option<(String, String, time::OffsetDateTime, bool, i16)> = sqlx::query_as(
        "SELECT p.name, p.description, p.created_at, p.is_private, m.role
         FROM projects.projects p
         JOIN projects.members m ON m.project = p.id
         WHERE p.id = $1 AND m.member = $2 AND m.member_kind = 0",
    )
    .bind(&project_id[..])
    .bind(id(caller))
    .fetch_optional(&mut *tx)
    .await?;
    tx.commit().await?;
    let Some((name, description, created_at, is_private, role)) = row else {
        return Ok(None);
    };
    Ok(Some(ProjectView {
        id: *project_id,
        name,
        description,
        created_at,
        is_private,
        role,
    }))
}

/// The view of one project for a member.
#[derive(Debug, Clone)]
pub(crate) struct ProjectView {
    pub(crate) id: [u8; 16],
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) created_at: time::OffsetDateTime,
    pub(crate) is_private: bool,
    pub(crate) role: i16,
}

/// The cursor prefix of the caller's projects.
pub(crate) const CURSOR_PROJECTS: char = 'p';

/// Encodes a cursor from the prefix of its list and the time and id of a
/// row.
pub(crate) fn encode_cursor(prefix: char, at: time::OffsetDateTime, key: &[u8; 16]) -> String {
    let micros = at.unix_timestamp_nanos().checked_div(1_000).unwrap_or(0);
    format!("{prefix}{micros}:{}", text::hex(key))
}

/// Decodes a cursor of the list with this `prefix` into its time and id.
/// The time is one or more ASCII digits with no sign or space, and the
/// microseconds must convert to a valid `OffsetDateTime`.
pub(crate) fn decode_cursor(
    prefix: char,
    value: &[u8],
) -> Option<(time::OffsetDateTime, [u8; 16])> {
    let text = std::str::from_utf8(value).ok()?.strip_prefix(prefix)?;
    let (micros_str, hex_str) = text.split_once(':')?;
    if micros_str.is_empty() || !micros_str.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let micros: i64 = micros_str.parse().ok()?;
    let nanos = i128::from(micros).checked_mul(1_000)?;
    let ts = time::OffsetDateTime::from_unix_timestamp_nanos(nanos).ok()?;
    let key = text::parse_hex::<16>(hex_str.as_bytes())?;
    Some((ts, key))
}

/// Lists the projects the caller is a member of, newest
/// membership first, in pages, with the keyset (joined_at, project)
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

    let rows: Vec<(Vec<u8>, String, i16, time::OffsetDateTime)> =
        if let Some((ts, proj_id)) = before {
            sqlx::query_as(
                "SELECT p.id, p.name, m.role, m.joined_at
                 FROM projects.members m
                 JOIN projects.projects p ON p.id = m.project
                 WHERE m.member = $1 AND m.member_kind = 0
                   AND (m.joined_at, m.project) < ($2, $3)
                 ORDER BY m.joined_at DESC, m.project DESC
                 LIMIT $4",
            )
            .bind(id(caller))
            .bind(ts)
            .bind(&proj_id[..])
            .bind(fetch)
            .fetch_all(&mut *tx)
            .await?
        } else {
            sqlx::query_as(
                "SELECT p.id, p.name, m.role, m.joined_at
                 FROM projects.members m
                 JOIN projects.projects p ON p.id = m.project
                 WHERE m.member = $1 AND m.member_kind = 0
                 ORDER BY m.joined_at DESC, m.project DESC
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
    for (proj_id_bytes, name, role, joined_at) in rows.into_iter().take(limit_usize) {
        let proj_id = text::project_from_db(&proj_id_bytes)?;
        last_cursor = Some(encode_cursor(CURSOR_PROJECTS, joined_at, &proj_id));
        memberships.push(Membership {
            project_id: proj_id,
            name,
            role,
        });
    }
    Ok(MembershipPage {
        memberships,
        next: if more { last_cursor } else { None },
    })
}

/// How many rows one batch of [`erase`] handles at most.
pub(crate) const ERASE_BATCH: i64 = 100;

/// Removes the memberships of a deleted account. When a project has
/// no members left, its rows go. When the owner goes and others remain,
/// the longest-serving admin becomes the owner; with no admin the project
/// stays without an owner.
///
/// Works in batches, in `ORDER BY project` to avoid deadlocks with
/// another concurrent erasure. Locks project rows `FOR UPDATE` before
/// counting members. After all batches, a separate transaction
/// deletes the account's creation keys without holding any project
/// lock, so it cannot deadlock with another erasure's cascade.
/// Idempotent: if the rows are gone, does nothing.
pub(crate) async fn erase(pool: &PgPool, account: &AccountId) -> Result<(), Failure> {
    let me = id(account);
    loop {
        let mut tx = begin(pool).await?;

        let projects: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT project FROM projects.members
             WHERE member = $1 AND member_kind = 0
             ORDER BY project
             LIMIT $2",
        )
        .bind(me)
        .bind(ERASE_BATCH)
        .fetch_all(&mut *tx)
        .await?;

        if projects.is_empty() {
            tx.rollback().await?;
            break;
        }

        // Lock the project rows in order to prevent deadlocks.
        sqlx::query(
            "SELECT id FROM projects.projects
             WHERE id = ANY($1)
             ORDER BY id
             FOR UPDATE",
        )
        .bind(&projects)
        .execute(&mut *tx)
        .await?;

        let owned: Vec<Vec<u8>> = sqlx::query_scalar(
            "WITH gone AS (
                 DELETE FROM projects.members
                 WHERE member = $1 AND member_kind = 0 AND project = ANY($2)
                 RETURNING project, role)
             SELECT project FROM gone WHERE role = $3",
        )
        .bind(me)
        .bind(&projects)
        .bind(ROLE_OWNER)
        .fetch_all(&mut *tx)
        .await?;
        for project_id in &owned {
            sqlx::query(
                "UPDATE projects.members SET role = $2
                 WHERE project = $1 AND member_kind = 0 AND member = (
                     SELECT member FROM projects.members
                     WHERE project = $1 AND member_kind = 0 AND role = $3
                     ORDER BY joined_at, member
                     LIMIT 1)",
            )
            .bind(project_id)
            .bind(ROLE_OWNER)
            .bind(ROLE_ADMIN)
            .execute(&mut *tx)
            .await?;
        }
        // One at a time in ascending id order: the cascade then takes the
        // creation keys in the order that the end of this function does.
        let empty: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT p.id FROM projects.projects p
             WHERE p.id = ANY($1) AND NOT EXISTS (
                 SELECT 1 FROM projects.members m WHERE m.project = p.id)
             ORDER BY p.id",
        )
        .bind(&projects)
        .fetch_all(&mut *tx)
        .await?;
        for project_id in &empty {
            sqlx::query("DELETE FROM projects.projects WHERE id = $1")
                .bind(project_id)
                .execute(&mut *tx)
                .await?;
        }

        tx.commit().await?;
    }

    // Delete the creation keys in a transaction of their own, which
    // holds no project lock, and lock them by project first.
    // Another erasure that closes several projects takes their
    // creation keys through the cascade in the same order, so the two
    // can wait for each other but never in a cycle.
    let mut tx = begin(pool).await?;
    sqlx::query(
        "SELECT 1 FROM projects.creation_keys
         WHERE account = $1
         ORDER BY project
         FOR UPDATE",
    )
    .bind(me)
    .execute(&mut *tx)
    .await?;
    sqlx::query("DELETE FROM projects.creation_keys WHERE account = $1")
        .bind(me)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;

    Ok(())
}

/// How many rows one export query reads at most.
pub(crate) const EXPORT_PAGE: i64 = 100;

/// One page of the account's memberships for the export: up to
/// [`EXPORT_PAGE`] memberships after `after_project`, by project id.
pub(crate) async fn export_page(
    conn: &mut PgConnection,
    account: &AccountId,
    after_project: Option<[u8; 16]>,
) -> Result<Vec<ExportRow>, Failure> {
    let after = after_project.map(|id| id.to_vec()).unwrap_or_default();
    let rows: Vec<(Vec<u8>, String, i16)> = sqlx::query_as(
        "SELECT p.id, p.name, m.role
         FROM projects.members m
         JOIN projects.projects p ON p.id = m.project
         WHERE m.member = $1 AND m.member_kind = 0 AND p.id > $2
         ORDER BY p.id
         LIMIT $3",
    )
    .bind(id(account))
    .bind(after)
    .bind(EXPORT_PAGE)
    .fetch_all(&mut *conn)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for (proj_id, name, role) in rows {
        out.push(ExportRow {
            project_id: text::project_from_db(&proj_id)?,
            name,
            role,
        });
    }
    Ok(out)
}

/// One row of the export.
#[derive(Debug, Clone)]
pub(crate) struct ExportRow {
    pub(crate) project_id: [u8; 16],
    pub(crate) name: String,
    pub(crate) role: i16,
}
