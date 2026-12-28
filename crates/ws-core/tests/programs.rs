//! The table of programs and their versions, against a real Postgres.

use sqlx::PgPool;
use time::{Duration, OffsetDateTime};
use ws_core::{ModuleRegistry, Program, running_programs};

fn program(name: &'static str, host: &str, version: Option<&'static str>) -> Program {
    Program {
        name,
        host: host.to_owned(),
        version,
        started: OffsetDateTime::UNIX_EPOCH + Duration::days(20_000),
        open_parts: Vec::new(),
    }
}

/// Lets `minutes` pass since the last report of `name`.
async fn pass(pool: &PgPool, name: &str, minutes: i32) {
    sqlx::query(
        "UPDATE ws_core.programs SET last_seen = last_seen - make_interval(mins => $2) \
         WHERE name = $1",
    )
    .bind(name)
    .bind(minutes)
    .execute(pool)
    .await
    .unwrap();
}

/// What the table says: name, host, version and whether it is silent.
async fn seen(pool: &PgPool) -> Vec<(String, String, Option<String>, bool)> {
    let programs = running_programs(pool).await.unwrap();
    programs
        .into_iter()
        .map(|p| (p.name, p.host, p.version, p.silent))
        .collect()
}

fn row(
    name: &str,
    host: &str,
    version: Option<&str>,
    silent: bool,
) -> (String, String, Option<String>, bool) {
    (
        name.to_owned(),
        host.to_owned(),
        version.map(str::to_owned),
        silent,
    )
}

#[sqlx::test(migrations = false)]
async fn each_program_has_one_row_with_its_version_until_nobody_renews_it(pool: PgPool) {
    ModuleRegistry::new().migrate(&pool).await.unwrap();
    let worker = program("ws-worker", "hub-1", None);
    worker.report(&pool).await.unwrap();
    let old = program("ws-api", "hub-1", Some("20261201-aaaaaaaaaaaa"));
    old.report(&pool).await.unwrap();
    assert_eq!(
        seen(&pool).await,
        [
            row("ws-api", "hub-1", old.version, false),
            row("ws-worker", "hub-1", None, false),
        ]
    );

    // An update of the hub alone: the same row, with the new version and start.
    pass(&pool, "ws-api", 4).await;
    pass(&pool, "ws-worker", 4).await;
    let new = Program {
        started: old.started + Duration::days(1),
        ..program("ws-api", "hub-1", Some("20261224-bbbbbbbbbbbb"))
    };
    new.report(&pool).await.unwrap();
    assert_eq!(
        seen(&pool).await,
        [
            row("ws-api", "hub-1", new.version, false),
            row("ws-worker", "hub-1", None, true),
        ]
    );
    let hub = running_programs(&pool).await.unwrap().remove(0);
    assert_eq!(hub.started, new.started);

    // The worker's server was given back a month ago, and the hub itself
    // comes back after as long.
    for name in ["ws-api", "ws-worker"] {
        pass(&pool, name, 31 * 24 * 60).await;
    }
    new.report(&pool).await.unwrap();
    assert_eq!(
        seen(&pool).await,
        [row("ws-api", "hub-1", new.version, false)]
    );
}
