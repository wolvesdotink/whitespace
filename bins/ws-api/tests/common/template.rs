//! A database of `sqlx::test` with the hub's whole schema, copied from a
//! template instead of migrated.
//!
//! The migrations of every module take 1 to 3 seconds and most tests of this
//! package need them all. The first test on a server that finds no template
//! for these migrations makes one. Every other test copies it, which takes a
//! tenth of the time. Four suites with 122 tests took 31 s instead of 71 s,
//! and Postgres half the processor time.
//!
//! Rejected: the schema in `template1`, from which Postgres makes every new
//! database, so tests that need an empty one would not get it; one database
//! for all tests with a transaction for each, which a hub with several
//! connections cannot share.

use std::hash::{DefaultHasher, Hash, Hasher};

use sqlx::postgres::{PgConnectOptions, PgPoolOptions};
use sqlx::{AssertSqlSafe, Connection, Executor, PgConnection, PgPool};
use ws_core::ModuleRegistry;

/// The key of the advisory lock that lets one process make a template.
const LOCK: i64 = 0x7773_7465_6d70_6c01;

/// How many templates a server keeps: those of the checkouts at work on it.
const KEPT: i64 = 6;

/// Brings the empty database of a test to where
/// [`ModuleRegistry::migrate`] brings it.
///
/// A database that holds something already is migrated in place, so a test
/// that prepares an earlier schema upgrades it as before.
///
/// Postgres copies a template only into a new database, so this one is
/// dropped and made again under its name. The pool notices that its
/// connections ended and opens new ones.
pub async fn migrate(registry: &ModuleRegistry, pool: &PgPool) -> Result<(), ws_core::Error> {
    // What a user made has an oid from 16384 on.
    let (name, used): (String, bool) = sqlx::query_as(
        "SELECT current_database()::text,
             EXISTS (SELECT FROM pg_namespace WHERE oid >= 16384)
                 OR EXISTS (SELECT FROM pg_class WHERE oid >= 16384)",
    )
    .fetch_one(pool)
    .await?;
    // Never drops a database that sqlx::test did not make.
    if used || !name.starts_with("_sqlx_test_") {
        return registry.migrate(pool).await;
    }
    let template = format!("ws_template_{}", fingerprint(registry));
    let options = pool.connect_options().as_ref().clone();
    let mut server = PgConnection::connect_with(&options.clone().database("postgres")).await?;
    // Shared while copying, so that nobody drops the template meanwhile.
    execute(
        &mut server,
        format!("SELECT pg_advisory_lock_shared({LOCK})"),
    )
    .await?;
    if !exists(&mut server, &template).await? {
        execute(
            &mut server,
            format!("SELECT pg_advisory_unlock_shared({LOCK})"),
        )
        .await?;
        execute(&mut server, format!("SELECT pg_advisory_lock({LOCK})")).await?;
        // Another process may have made it while this one waited.
        if !exists(&mut server, &template).await? {
            make(registry, &mut server, options, &template).await?;
        }
    }
    execute(
        &mut server,
        format!("DROP DATABASE \"{name}\" WITH (FORCE)"),
    )
    .await?;
    execute(
        &mut server,
        format!("CREATE DATABASE \"{name}\" TEMPLATE {template}"),
    )
    .await?;
    // The end of the session lets go of the lock, as it does after an error.
    server.close().await?;
    Ok(())
}

async fn execute(server: &mut PgConnection, statement: String) -> Result<(), ws_core::Error> {
    server.execute(AssertSqlSafe(statement)).await?;
    Ok(())
}

async fn exists(server: &mut PgConnection, database: &str) -> Result<bool, ws_core::Error> {
    let found = "SELECT EXISTS (SELECT FROM pg_database WHERE datname = $1)";
    Ok(sqlx::query_scalar(found)
        .bind(database)
        .fetch_one(server)
        .await?)
}

/// Makes the template, and drops the oldest ones.
async fn make(
    registry: &ModuleRegistry,
    server: &mut PgConnection,
    options: PgConnectOptions,
    template: &str,
) -> Result<(), ws_core::Error> {
    // Under another name until it is complete: a process that ends halfway
    // leaves no template that lacks a migration.
    let unfinished = "ws_template_unfinished";
    execute(
        server,
        format!("DROP DATABASE IF EXISTS {unfinished} WITH (FORCE)"),
    )
    .await?;
    execute(server, format!("CREATE DATABASE {unfinished}")).await?;
    let inside = PgPoolOptions::new()
        .connect_with(options.database(unfinished))
        .await?;
    registry.migrate(&inside).await?;
    inside.close().await;
    execute(
        server,
        format!("ALTER DATABASE {unfinished} RENAME TO {template}"),
    )
    .await?;
    let old: Vec<String> = sqlx::query_scalar(
        "SELECT datname::text FROM pg_database WHERE datname LIKE 'ws\\_template\\_%'
         ORDER BY oid DESC OFFSET $1",
    )
    .bind(KEPT)
    .fetch_all(&mut *server)
    .await?;
    for old in old {
        execute(
            server,
            format!("DROP DATABASE IF EXISTS {old} WITH (FORCE)"),
        )
        .await?;
    }
    Ok(())
}

/// Sixteen hex digits that change with every migration and subscription.
fn fingerprint(registry: &ModuleRegistry) -> String {
    let mut hasher = DefaultHasher::new();
    let core = ("ws_core", ws_core::core_migrations());
    for (module, migrations) in std::iter::once(core).chain(registry.migrations()) {
        for migration in migrations {
            (module, migration.version(), migration.checksum()).hash(&mut hasher);
        }
    }
    for (module, subscription) in registry.subscriptions() {
        (module, subscription.topic(), subscription.handler()).hash(&mut hasher);
    }
    format!("{:016x}", hasher.finish())
}
