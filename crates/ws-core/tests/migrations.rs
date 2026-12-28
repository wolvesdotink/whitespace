//! Migration runner tests against a real Postgres. Each test gets its own
//! database from `sqlx::test`.

use crate::common;

use common::{Ping, TestModule, count, counting, registry};
use sqlx::PgPool;
use ws_core::{Error, Migration, migrate};

const CREATE_POSTS: Migration = Migration::new(
    1,
    "create_posts",
    "CREATE TABLE posts (id int PRIMARY KEY);",
);
const SEED_POSTS: Migration = Migration::new(2, "seed_posts", "INSERT INTO posts VALUES (1), (2);");

async fn table_exists(pool: &PgPool, name: &str) -> bool {
    sqlx::query_scalar::<_, bool>("SELECT to_regclass($1) IS NOT NULL")
        .bind(name)
        .fetch_one(pool)
        .await
        .unwrap()
}

async fn applied(pool: &PgPool, module: &str) -> Vec<(i64, String)> {
    sqlx::query_as(
        "SELECT version, name FROM ws_core.schema_migrations WHERE module = $1 ORDER BY version",
    )
    .bind(module)
    .fetch_all(pool)
    .await
    .unwrap()
}

#[sqlx::test(migrations = false)]
async fn applies_once_into_the_module_schema(pool: PgPool) {
    let migrations = [CREATE_POSTS, SEED_POSTS];

    assert_eq!(migrate(&pool, "blog", &migrations).await.unwrap(), [1, 2]);
    assert_eq!(
        migrate(&pool, "blog", &migrations).await.unwrap(),
        Vec::<i64>::new()
    );

    assert!(table_exists(&pool, "blog.posts").await);
    assert!(!table_exists(&pool, "public.posts").await);
    assert_eq!(count(&pool, "SELECT count(*) FROM blog.posts").await, 2);
    assert_eq!(
        applied(&pool, "blog").await,
        [(1, "create_posts".to_owned()), (2, "seed_posts".to_owned())]
    );

    let checksum: Vec<u8> = sqlx::query_scalar(
        "SELECT checksum FROM ws_core.schema_migrations WHERE module = 'blog' AND version = 1",
    )
    .fetch_one(&pool)
    .await
    .unwrap();
    assert_eq!(checksum, CREATE_POSTS.checksum());
}

#[sqlx::test(migrations = false)]
async fn creates_the_schema_without_migrations(pool: PgPool) {
    assert_eq!(
        migrate(&pool, "empty", &[]).await.unwrap(),
        Vec::<i64>::new()
    );
    let exists: bool =
        sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM pg_namespace WHERE nspname = 'empty')")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert!(exists);
}

#[sqlx::test(migrations = false)]
async fn fails_when_an_applied_migration_changed(pool: PgPool) {
    migrate(&pool, "blog", &[CREATE_POSTS]).await.unwrap();

    let edited = Migration::new(
        1,
        "create_posts",
        "CREATE TABLE posts (id bigint PRIMARY KEY);",
    );
    let next = Migration::new(2, "next", "CREATE TABLE later (id int);");
    let err = migrate(&pool, "blog", &[edited, next]).await.unwrap_err();

    assert!(
        matches!(&err, Error::ChecksumMismatch { module, version: 1 } if module == "blog"),
        "{err}"
    );
    assert!(
        !table_exists(&pool, "blog.later").await,
        "nothing runs after a mismatch"
    );
}

#[sqlx::test(migrations = false)]
async fn modules_with_the_same_versions_do_not_collide(pool: PgPool) {
    let items = Migration::new(1, "create_items", "CREATE TABLE items (id int);");
    let other_items = Migration::new(1, "create_items", "CREATE TABLE items (name text);");

    assert_eq!(migrate(&pool, "alpha", &[items]).await.unwrap(), [1]);
    assert_eq!(migrate(&pool, "beta", &[other_items]).await.unwrap(), [1]);

    assert!(table_exists(&pool, "alpha.items").await);
    assert!(table_exists(&pool, "beta.items").await);
    assert_eq!(applied(&pool, "alpha").await.len(), 1);
    assert_eq!(applied(&pool, "beta").await.len(), 1);
}

#[sqlx::test(migrations = false)]
async fn fails_on_a_pending_migration_below_the_applied_version(pool: PgPool) {
    let first = Migration::new(1, "a", "SELECT 1;");
    let third = Migration::new(3, "c", "SELECT 3;");
    migrate(&pool, "blog", &[first, third]).await.unwrap();

    let second = Migration::new(2, "b", "SELECT 2;");
    let err = migrate(&pool, "blog", &[first, second, third])
        .await
        .unwrap_err();
    assert!(
        matches!(
            err,
            Error::MigrationOutOfOrder {
                version: 2,
                applied: 3,
                ..
            }
        ),
        "{err}"
    );
}

#[sqlx::test(migrations = false)]
async fn fails_when_an_applied_migration_is_missing(pool: PgPool) {
    migrate(&pool, "blog", &[CREATE_POSTS, SEED_POSTS])
        .await
        .unwrap();
    let err = migrate(&pool, "blog", &[CREATE_POSTS]).await.unwrap_err();
    assert!(
        matches!(err, Error::MissingMigration { version: 2, .. }),
        "{err}"
    );
}

#[sqlx::test(migrations = false)]
async fn a_failing_migration_rolls_back_and_can_be_fixed(pool: PgPool) {
    let broken = Migration::new(
        2,
        "broken",
        "CREATE TABLE half (id int); SELECT * FROM missing;",
    );
    let err = migrate(&pool, "blog", &[CREATE_POSTS, broken])
        .await
        .unwrap_err();
    assert!(
        matches!(err, Error::MigrationFailed { version: 2, .. }),
        "{err}"
    );

    assert!(
        table_exists(&pool, "blog.posts").await,
        "version 1 stays applied"
    );
    assert!(
        !table_exists(&pool, "blog.half").await,
        "version 2 rolled back"
    );
    assert_eq!(applied(&pool, "blog").await.len(), 1);

    let fixed = Migration::new(2, "fixed", "CREATE TABLE half (id int);");
    assert_eq!(
        migrate(&pool, "blog", &[CREATE_POSTS, fixed])
            .await
            .unwrap(),
        [2]
    );
}

#[sqlx::test(migrations = false)]
async fn concurrent_runs_apply_each_migration_once(pool: PgPool) {
    let create = Migration::new(1, "create", "CREATE TABLE runs (n int);");
    let insert = Migration::new(2, "insert", "INSERT INTO runs VALUES (1);");
    let migrations = [create, insert];

    let (a, b) = tokio::join!(
        migrate(&pool, "blog", &migrations),
        migrate(&pool, "blog", &migrations)
    );
    let mut all = a.unwrap();
    all.extend(b.unwrap());
    all.sort_unstable();

    assert_eq!(all, [1, 2]);
    assert_eq!(count(&pool, "SELECT count(*) FROM blog.runs").await, 1);
}

#[sqlx::test(migrations = false)]
async fn a_cancelled_run_releases_the_migration_lock(pool: PgPool) {
    const GATE: i64 = 42;
    // Advisory locks in this test's database, held by anyone. The check
    // runs on the server, so it does not matter which pooled connection
    // asks. A session lock is re-entrant, so a later migrate() on the same
    // connection would succeed even if that connection still held it.
    async fn held_advisory_locks(pool: &PgPool) -> i64 {
        sqlx::query_scalar(
            "SELECT count(*) FROM pg_locks l JOIN pg_database d ON d.oid = l.database \
             WHERE l.locktype = 'advisory' AND l.granted AND d.datname = current_database()",
        )
        .fetch_one(pool)
        .await
        .unwrap()
    }

    // Hold a gate the migration waits on, so the run is stuck inside its
    // migration, holding the migration lock, when the test cancels it.
    let mut gate = pool.acquire().await.unwrap();
    sqlx::query("SELECT pg_advisory_lock($1)")
        .bind(GATE)
        .execute(&mut *gate)
        .await
        .unwrap();
    let blocked = Migration::new(1, "blocked", "SELECT pg_advisory_xact_lock(42);");
    let run = tokio::spawn({
        let pool = pool.clone();
        async move { migrate(&pool, "blog", &[blocked]).await }
    });
    common::eventually("the migration waits on the gate", || async {
        count(
            &pool,
            "SELECT count(*) FROM pg_locks l JOIN pg_database d ON d.oid = l.database \
             WHERE l.locktype = 'advisory' AND NOT l.granted AND d.datname = current_database()",
        )
        .await
            == 1
    })
    .await;
    assert_eq!(
        held_advisory_locks(&pool).await,
        2,
        "the gate and the migration lock"
    );

    run.abort();
    assert!(run.await.unwrap_err().is_cancelled());
    // Postgres notices the closed client only after the blocked statement
    // ends, so open the gate.
    sqlx::query("SELECT pg_advisory_unlock($1)")
        .bind(GATE)
        .execute(&mut *gate)
        .await
        .unwrap();
    drop(gate);

    common::eventually("no advisory lock is held", || async {
        held_advisory_locks(&pool).await == 0
    })
    .await;
    assert!(applied(&pool, "blog").await.is_empty());
}

#[tokio::test]
async fn rejects_invalid_module_names() {
    let pool = sqlx::postgres::PgPoolOptions::new()
        .connect_lazy("postgres://unused@localhost/unused")
        .unwrap();
    for name in ["ws_core", "Blog", "pg_temp", "blog; DROP SCHEMA public"] {
        let err = migrate(&pool, name, &[]).await.unwrap_err();
        assert!(matches!(err, Error::InvalidName { .. }), "{name}: {err}");
    }
}

#[sqlx::test(migrations = false)]
async fn registry_migrates_core_and_modules_and_records_subscriptions(pool: PgPool) {
    let calls = common::Calls::default();
    let mut blog = TestModule::new("blog").subscribe(counting("on_ping", &calls));
    blog.migrations = vec![CREATE_POSTS];
    let registry = registry([blog, TestModule::new("feed")]);

    registry.migrate(&pool).await.unwrap();
    registry.migrate(&pool).await.unwrap();

    assert_eq!(
        applied(&pool, "ws_core").await,
        [
            (1, "outbox".to_owned()),
            (2, "erasure".to_owned()),
            (3, "programs".to_owned()),
            (4, "open_parts".to_owned())
        ]
    );
    assert!(table_exists(&pool, "ws_core.erasures").await);
    assert!(table_exists(&pool, "ws_core.events").await);
    assert!(table_exists(&pool, "blog.posts").await);
    let subscriptions: Vec<(String, String)> =
        sqlx::query_as("SELECT topic, handler FROM ws_core.subscriptions")
            .fetch_all(&pool)
            .await
            .unwrap();
    assert_eq!(
        subscriptions,
        [(
            <Ping as ws_core::Event>::TOPIC.to_owned(),
            "blog.on_ping".to_owned()
        )]
    );
}

/// `check_migrated` passes only on a database at the code's version, and
/// changes nothing: one behind, one ahead and one with a changed migration
/// each fail.
#[sqlx::test(migrations = false)]
async fn check_migrated_passes_only_at_the_codes_version(pool: PgPool) {
    let at = |migrations: Vec<Migration>| {
        let mut blog = TestModule::new("blog");
        blog.migrations = migrations;
        registry([blog])
    };
    // An empty database is behind, and the check creates nothing in it.
    let err = at(vec![CREATE_POSTS])
        .check_migrated(&pool)
        .await
        .unwrap_err();
    assert!(
        matches!(&err, Error::PendingMigration { module, version: 1 } if module == "ws_core"),
        "{err}"
    );
    assert!(!table_exists(&pool, "ws_core.schema_migrations").await);

    at(vec![CREATE_POSTS]).migrate(&pool).await.unwrap();
    at(vec![CREATE_POSTS]).check_migrated(&pool).await.unwrap();

    // Behind: the code has a migration the database lacks.
    let err = at(vec![CREATE_POSTS, SEED_POSTS])
        .check_migrated(&pool)
        .await
        .unwrap_err();
    assert!(
        matches!(&err, Error::PendingMigration { module, version: 2 } if module == "blog"),
        "{err}"
    );
    assert_eq!(applied(&pool, "blog").await.len(), 1);
    assert_eq!(count(&pool, "SELECT count(*) FROM blog.posts").await, 0);

    // Ahead: the database has a migration the code lacks.
    at(vec![CREATE_POSTS, SEED_POSTS])
        .migrate(&pool)
        .await
        .unwrap();
    let err = at(vec![CREATE_POSTS])
        .check_migrated(&pool)
        .await
        .unwrap_err();
    assert!(
        matches!(&err, Error::MissingMigration { version: 2, .. }),
        "{err}"
    );

    // Changed: an applied migration's SQL differs from the code's.
    let edited = Migration::new(2, "seed_posts", "INSERT INTO posts VALUES (3);");
    let err = at(vec![CREATE_POSTS, edited])
        .check_migrated(&pool)
        .await
        .unwrap_err();
    assert!(
        matches!(&err, Error::ChecksumMismatch { version: 2, .. }),
        "{err}"
    );
    at(vec![CREATE_POSTS, SEED_POSTS])
        .check_migrated(&pool)
        .await
        .unwrap();
}
