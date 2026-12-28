//! Per-module schema migrations.
//!
//! Each module owns the Postgres schema named after it, and its migrations
//! run with `search_path` set to that schema. Two modules can use the same
//! version numbers and table names without colliding.
//!
//! We do not use sqlx's migrator because it keeps one version sequence per
//! database, which would force every module to share one numbering.

use std::collections::{HashMap, HashSet};

use sha2::{Digest, Sha256};
use sqlx::pool::PoolConnection;
use sqlx::{AssertSqlSafe, Connection, PgPool, Postgres};
use tracing::{info, warn};

use crate::Error;
use crate::name::{CORE_SCHEMA, validate_module_name};

/// Key for the session advisory lock that serialises migration runs. Any
/// constant works as long as nothing else in the database uses it.
const MIGRATION_LOCK_KEY: i64 = 0x7773_5f63_6f72_6501;

/// Creates the bookkeeping table. It cannot record itself, so it is the one
/// piece of ws-core schema that is not a versioned migration. It must stay
/// idempotent and must never change shape; later changes go into
/// versioned ws-core migrations.
const BOOTSTRAP_SQL: &str = "
CREATE SCHEMA IF NOT EXISTS ws_core;
CREATE TABLE IF NOT EXISTS ws_core.schema_migrations (
    module text NOT NULL,
    version bigint NOT NULL,
    name text NOT NULL,
    checksum bytea NOT NULL,
    applied_at timestamptz NOT NULL DEFAULT now(),
    PRIMARY KEY (module, version)
);
";

/// One schema change, embedded in the binary as SQL text.
///
/// Use `include_str!` to keep the SQL in a `.sql` file next to the module.
/// Once a migration has run anywhere, its SQL must never change: the runner
/// compares checksums and refuses to continue if it did.
///
/// The SQL must not contain transaction control statements such as
/// `COMMIT` or `ROLLBACK`. The runner owns the transaction around each
/// migration. Ending it early would apply the SQL without recording the
/// migration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Migration {
    version: i64,
    name: &'static str,
    sql: &'static str,
}

impl Migration {
    /// Creates a migration.
    ///
    /// Versions must be positive and strictly increasing within a module.
    /// Gaps are allowed. The name is for people reading the bookkeeping
    /// table and is not part of the checksum.
    pub const fn new(version: i64, name: &'static str, sql: &'static str) -> Self {
        Self { version, name, sql }
    }

    /// The version number.
    pub fn version(&self) -> i64 {
        self.version
    }

    /// The human-readable name.
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// The SQL text.
    pub fn sql(&self) -> &'static str {
        self.sql
    }

    /// SHA-256 of the SQL text with CRLF line endings turned into LF.
    ///
    /// The normalisation keeps the checksum stable when a checkout on
    /// Windows converts line endings. Any other change, whitespace
    /// included, changes the checksum.
    pub fn checksum(&self) -> [u8; 32] {
        let mut hasher = Sha256::new();
        for (i, part) in self.sql.split("\r\n").enumerate() {
            if i > 0 {
                hasher.update(b"\n");
            }
            hasher.update(part.as_bytes());
        }
        hasher.finalize().into()
    }
}

/// Applies the pending migrations of one module and returns the versions it
/// applied, in order. An empty result means the schema was already current.
///
/// The runner:
///
/// - holds a Postgres advisory lock for the whole run, so concurrent runs
///   from several processes apply each migration once;
/// - creates the schema named `module` if it is missing;
/// - runs each pending migration in its own transaction with `search_path`
///   set to that schema, and records it in `ws_core.schema_migrations` in
///   the same transaction;
/// - fails before applying anything if an applied migration's checksum
///   changed, if an applied migration is missing from `migrations`, or if a
///   pending migration has a lower version than one already applied.
///
/// A failing migration rolls back and stops the run. Earlier migrations of
/// the same run stay applied.
///
/// Statements that Postgres refuses to run inside a transaction, such as
/// `CREATE INDEX CONCURRENTLY`, are not supported. Neither are transaction
/// control statements such as `COMMIT` or `ROLLBACK`: the runner owns the
/// transaction, and ending it early would apply the SQL without recording
/// the migration.
pub async fn migrate(
    pool: &PgPool,
    module: &str,
    migrations: &[Migration],
) -> Result<Vec<i64>, Error> {
    validate_module_name(module)?;
    run(pool, module, migrations).await
}

/// Same as [`migrate`] but also accepts ws-core's own schema name.
pub(crate) async fn run(
    pool: &PgPool,
    module: &str,
    migrations: &[Migration],
) -> Result<Vec<i64>, Error> {
    validate_migrations(module, migrations)?;

    let mut conn = pool.acquire().await?;
    // A pooled connection that still holds the lock would block every later
    // run. If this future is dropped while it holds the lock, the explicit
    // unlock below never runs. So the connection never goes back to the
    // pool: closing it ends the session, and that releases the lock.
    conn.close_on_drop();
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(MIGRATION_LOCK_KEY)
        .execute(&mut *conn)
        .await?;

    let result = apply_locked(&mut conn, module, migrations).await;

    // Release the lock now rather than when the connection has closed.
    let unlocked = sqlx::query_scalar::<_, bool>("SELECT pg_advisory_unlock($1)")
        .bind(MIGRATION_LOCK_KEY)
        .fetch_one(&mut *conn)
        .await;
    if !matches!(unlocked, Ok(true)) {
        warn!(?unlocked, "could not release migration lock");
    }
    result
}

async fn apply_locked(
    conn: &mut PoolConnection<Postgres>,
    module: &str,
    migrations: &[Migration],
) -> Result<Vec<i64>, Error> {
    sqlx::raw_sql(BOOTSTRAP_SQL).execute(&mut **conn).await?;

    let applied: Vec<(i64, Vec<u8>)> = sqlx::query_as(
        "SELECT version, checksum FROM ws_core.schema_migrations WHERE module = $1 ORDER BY version",
    )
    .bind(module)
    .fetch_all(&mut **conn)
    .await?;

    let known: HashMap<i64, &Migration> = migrations.iter().map(|m| (m.version, m)).collect();
    for (version, checksum) in &applied {
        let Some(migration) = known.get(version) else {
            return Err(Error::MissingMigration {
                module: module.to_owned(),
                version: *version,
            });
        };
        if migration.checksum().as_slice() != checksum.as_slice() {
            return Err(Error::ChecksumMismatch {
                module: module.to_owned(),
                version: *version,
            });
        }
    }

    let applied_versions: HashSet<i64> = applied.iter().map(|(v, _)| *v).collect();
    let pending: Vec<&Migration> = migrations
        .iter()
        .filter(|m| !applied_versions.contains(&m.version))
        .collect();
    if let (Some((latest, _)), Some(first)) = (applied.last(), pending.first())
        && first.version < *latest
    {
        return Err(Error::MigrationOutOfOrder {
            module: module.to_owned(),
            version: first.version,
            applied: *latest,
        });
    }

    // The name passed validation, so it cannot contain a quote.
    sqlx::raw_sql(AssertSqlSafe(format!(
        "CREATE SCHEMA IF NOT EXISTS \"{module}\""
    )))
    .execute(&mut **conn)
    .await?;

    let mut done = Vec::with_capacity(pending.len());
    for migration in pending {
        apply_one(conn, module, migration).await?;
        info!(
            module,
            version = migration.version,
            name = migration.name,
            "applied migration"
        );
        done.push(migration.version);
    }
    Ok(done)
}

async fn apply_one(
    conn: &mut PoolConnection<Postgres>,
    module: &str,
    migration: &Migration,
) -> Result<(), Error> {
    let failed = |source| Error::MigrationFailed {
        module: module.to_owned(),
        version: migration.version,
        source,
    };

    let mut tx = conn.begin().await?;
    sqlx::raw_sql(AssertSqlSafe(format!(
        "SET LOCAL search_path TO \"{module}\""
    )))
    .execute(&mut *tx)
    .await?;
    sqlx::raw_sql(migration.sql)
        .execute(&mut *tx)
        .await
        .map_err(failed)?;
    sqlx::query(
        "INSERT INTO ws_core.schema_migrations (module, version, name, checksum) VALUES ($1, $2, $3, $4)",
    )
    .bind(module)
    .bind(migration.version)
    .bind(migration.name)
    .bind(migration.checksum().as_slice())
    .execute(&mut *tx)
    .await?;
    tx.commit().await?;
    Ok(())
}

/// Fails unless the database holds exactly `migrations` of `module`:
/// every one applied with its checksum, and none applied that the code
/// lacks. It reads and writes nothing else, takes no lock and creates
/// nothing, so a command can check that the database is at its own version
/// without migrating it.
pub(crate) async fn check_applied(
    pool: &PgPool,
    module: &str,
    migrations: &[Migration],
) -> Result<(), Error> {
    validate_migrations(module, migrations)?;
    let bookkept: bool =
        sqlx::query_scalar("SELECT to_regclass('ws_core.schema_migrations') IS NOT NULL")
            .fetch_one(pool)
            .await?;
    let applied: Vec<(i64, Vec<u8>)> = if bookkept {
        sqlx::query_as(
            "SELECT version, checksum FROM ws_core.schema_migrations WHERE module = $1 \
             ORDER BY version",
        )
        .bind(module)
        .fetch_all(pool)
        .await?
    } else {
        Vec::new()
    };
    let known: HashMap<i64, &Migration> = migrations.iter().map(|m| (m.version, m)).collect();
    for (version, checksum) in &applied {
        let Some(migration) = known.get(version) else {
            return Err(Error::MissingMigration {
                module: module.to_owned(),
                version: *version,
            });
        };
        if migration.checksum().as_slice() != checksum.as_slice() {
            return Err(Error::ChecksumMismatch {
                module: module.to_owned(),
                version: *version,
            });
        }
    }
    let applied: HashSet<i64> = applied.iter().map(|(v, _)| *v).collect();
    match migrations.iter().find(|m| !applied.contains(&m.version)) {
        Some(pending) => Err(Error::PendingMigration {
            module: module.to_owned(),
            version: pending.version,
        }),
        None => Ok(()),
    }
}

/// Fails unless the database holds exactly ws-core's own migrations.
pub(crate) async fn check_core(pool: &PgPool) -> Result<(), Error> {
    check_applied(pool, CORE_SCHEMA, CORE_MIGRATIONS).await
}

/// Checks the static shape of a module's migration list.
pub(crate) fn validate_migrations(module: &str, migrations: &[Migration]) -> Result<(), Error> {
    let invalid = |reason: String| Error::InvalidMigrations {
        module: module.to_owned(),
        reason,
    };
    let mut previous: Option<i64> = None;
    for migration in migrations {
        if migration.version < 1 {
            return Err(invalid(format!(
                "version {} is not positive",
                migration.version
            )));
        }
        if migration.name.trim().is_empty() {
            return Err(invalid(format!(
                "version {} has an empty name",
                migration.version
            )));
        }
        if let Some(previous) = previous
            && migration.version <= previous
        {
            return Err(invalid(format!(
                "version {} follows {previous}, versions must strictly increase",
                migration.version
            )));
        }
        previous = Some(migration.version);
    }
    Ok(())
}

/// ws-core's own migrations, applied to the `ws_core` schema.
pub(crate) const CORE_MIGRATIONS: &[Migration] = &[
    Migration::new(1, "outbox", include_str!("../migrations/0001_outbox.sql")),
    Migration::new(2, "erasure", include_str!("../migrations/0002_erasure.sql")),
    Migration::new(
        3,
        "programs",
        include_str!("../migrations/0003_programs.sql"),
    ),
    Migration::new(
        4,
        "open_parts",
        include_str!("../migrations/0004_open_parts.sql"),
    ),
];

/// ws-core's own migrations, for tests that keep a migrated database and
/// have to know when it is out of date.
#[cfg(any(test, feature = "testing"))]
#[doc(hidden)]
pub fn core_migrations() -> &'static [Migration] {
    CORE_MIGRATIONS
}

/// Applies ws-core's own migrations.
pub(crate) async fn migrate_core(pool: &PgPool) -> Result<Vec<i64>, Error> {
    run(pool, CORE_SCHEMA, CORE_MIGRATIONS).await
}

/// Applies ws-core's own migrations up to and including `version`, and
/// returns the versions it applied.
///
/// For tests that build the schema of an earlier release and then upgrade
/// it with [`ModuleRegistry::migrate`](crate::ModuleRegistry::migrate).
/// A running hub always applies every migration.
#[doc(hidden)]
pub async fn migrate_core_through(pool: &PgPool, version: i64) -> Result<Vec<i64>, Error> {
    let end = CORE_MIGRATIONS.partition_point(|m| m.version <= version);
    // partition_point returns at most the length, so this never fails.
    let through = CORE_MIGRATIONS
        .get(..end)
        .ok_or_else(|| Error::InvalidMigrations {
            module: CORE_SCHEMA.to_owned(),
            reason: format!("no migrations through {version}"),
        })?;
    run(pool, CORE_SCHEMA, through).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_is_stable_and_detects_changes() {
        let a = Migration::new(1, "a", "CREATE TABLE t (id int);");
        let same = Migration::new(1, "renamed", "CREATE TABLE t (id int);");
        let changed = Migration::new(1, "a", "CREATE TABLE t (id bigint);");
        let spaced = Migration::new(1, "a", "CREATE TABLE t (id int); ");
        assert_eq!(
            a.checksum(),
            same.checksum(),
            "name is not part of the checksum"
        );
        assert_ne!(a.checksum(), changed.checksum());
        assert_ne!(a.checksum(), spaced.checksum());
    }

    #[test]
    fn checksum_matches_plain_sha256() {
        let m = Migration::new(1, "a", "abc");
        let expected: [u8; 32] = Sha256::digest(b"abc").into();
        assert_eq!(m.checksum(), expected);
    }

    #[test]
    fn checksum_ignores_crlf_line_endings() {
        let lf = Migration::new(1, "a", "SELECT 1;\nSELECT 2;\n");
        let crlf = Migration::new(1, "a", "SELECT 1;\r\nSELECT 2;\r\n");
        let cr = Migration::new(1, "a", "SELECT 1;\rSELECT 2;\r");
        assert_eq!(lf.checksum(), crlf.checksum());
        assert_ne!(
            lf.checksum(),
            cr.checksum(),
            "a lone CR is content, not a line ending"
        );
    }

    #[test]
    fn accepts_increasing_versions_with_gaps() {
        let list = [Migration::new(1, "a", ""), Migration::new(5, "b", "")];
        assert!(validate_migrations("m", &list).is_ok());
        assert!(validate_migrations("m", &[]).is_ok());
    }

    #[test]
    fn rejects_bad_migration_lists() {
        let cases: [&[Migration]; 4] = [
            &[Migration::new(0, "a", "")],
            &[Migration::new(1, "a", ""), Migration::new(1, "b", "")],
            &[Migration::new(2, "a", ""), Migration::new(1, "b", "")],
            &[Migration::new(1, " ", "")],
        ];
        for list in cases {
            assert!(
                matches!(
                    validate_migrations("m", list),
                    Err(Error::InvalidMigrations { .. })
                ),
                "{list:?} should be rejected"
            );
        }
    }
}
