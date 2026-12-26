//! Upgrading a database from an earlier release.
//!
//! The test of the release before account deletion builds the schema of that
//! release: ws-core's first migration and the first migration of every
//! module. It stores events of all ten topics that release published, the way
//! its `publish` stored them, without the accounts they name, and gives them
//! deliveries in every state. Then it upgrades with the registry, as a new
//! process does when it starts. The test of profile removals does the same
//! with the moderation module as it was before removals named fields.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::{Value, json};
use sqlx::PgPool;
use uuid::Uuid;
use ws_core::{Dispatcher, DispatcherConfig, Migration};
use ws_protocol::AccountId;

const GONE: AccountId = AccountId::from_bytes([0xa1; 16]);
const STAYS: AccountId = AccountId::from_bytes([0xb2; 16]);

/// The handler that held the deliveries of the earlier events. No module
/// of this release has it, so no dispatcher claims its deliveries.
const LEGACY_HANDLER: &str = "legacy.copy";

fn hex(account: &AccountId) -> String {
    account
        .as_bytes()
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

/// Every topic of the earlier release, with a payload of the shape it
/// published and the accounts the payload names.
fn earlier_events() -> Vec<(&'static str, Value, BTreeSet<Vec<u8>>)> {
    let (gone, stays) = (hex(&GONE), hex(&STAYS));
    let post_id = "01".repeat(33);
    let only = |a: &AccountId| BTreeSet::from([a.as_bytes().to_vec()]);
    let both = BTreeSet::from([GONE.as_bytes().to_vec(), STAYS.as_bytes().to_vec()]);
    vec![
        (
            "profiles.profile_created",
            json!({"account": gone, "handle": "gone.account", "changed": ["handle"]}),
            only(&GONE),
        ),
        (
            "profiles.profile_updated",
            json!({"account": gone, "handle": "gone.account", "changed": ["bio"]}),
            only(&GONE),
        ),
        (
            "profiles.profile_deleted",
            json!({"account": stays}),
            only(&STAYS),
        ),
        (
            "posts.post_published",
            json!({"post_id": post_id, "account": gone}),
            only(&GONE),
        ),
        (
            "posts.post_deleted",
            json!({"post_id": post_id, "account": stays}),
            only(&STAYS),
        ),
        (
            "social.followed",
            json!({"follower": gone, "followee": stays}),
            both.clone(),
        ),
        (
            "social.unfollowed",
            json!({"follower": stays, "followee": gone}),
            both.clone(),
        ),
        (
            "social.follower_removed",
            json!({"follower": gone, "followee": stays}),
            both,
        ),
        (
            "media.manifest_registered",
            json!({"manifest_id": "02".repeat(33), "account": gone}),
            only(&GONE),
        ),
        (
            "media.manifest_deleted",
            json!({"manifest_id": "03".repeat(33), "account": stays}),
            only(&STAYS),
        ),
    ]
}

/// The schema of the earlier release.
async fn earlier_schema(pool: &PgPool) {
    ws_core::migrate_core_through(pool, 1)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    for (module, migrations) in registry.migrations() {
        let first: Vec<Migration> = migrations
            .iter()
            .filter(|m| m.version() == 1)
            .copied()
            .collect();
        ws_core::migrate(pool, module, &first)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }
}

/// Stores an event the way the earlier `publish` did: without the column
/// this release added.
async fn store_earlier(pool: &PgPool, topic: &str, payload: &Value) -> Result<Uuid, sqlx::Error> {
    let id = Uuid::now_v7();
    sqlx::query(
        "INSERT INTO ws_core.events (id, topic, payload, occurred_at) VALUES ($1, $2, $3, now())",
    )
    .bind(id)
    .bind(topic)
    .bind(payload)
    .execute(pool)
    .await?;
    Ok(id)
}

type DeliveryRow = (Uuid, String, String, i32, String, Option<String>);

async fn deliveries(pool: &PgPool) -> Vec<DeliveryRow> {
    sqlx::query_as(
        "SELECT event_id, handler, status, attempts, next_attempt_at::text, last_error
         FROM ws_core.deliveries ORDER BY event_id, handler",
    )
    .fetch_all(pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"))
}

async fn recorded_accounts(pool: &PgPool) -> BTreeMap<Uuid, BTreeSet<Vec<u8>>> {
    let rows: Vec<(Uuid, Vec<u8>)> =
        sqlx::query_as("SELECT event_id, account FROM ws_core.event_accounts")
            .fetch_all(pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    let mut map: BTreeMap<Uuid, BTreeSet<Vec<u8>>> = BTreeMap::new();
    for (event, account) in rows {
        map.entry(event).or_default().insert(account);
    }
    map
}

async fn run_outbox(pool: &PgPool) {
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    Dispatcher::new(
        ws_app::handler_state(pool.clone()),
        &registry,
        DispatcherConfig::default(),
    )
    .unwrap_or_else(|err| panic!("{err}"))
    .run_until_idle()
    .await
    .unwrap_or_else(|err| panic!("{err}"));
}

async fn erasure_pending(pool: &PgPool, account: &AccountId) -> bool {
    let mut conn = pool.acquire().await.unwrap_or_else(|err| panic!("{err}"));
    ws_core::erasure_pending(&mut conn, account)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
}

async fn events_naming(pool: &PgPool, account: &AccountId) -> i64 {
    sqlx::query_scalar("SELECT count(*) FROM ws_core.events WHERE payload::text LIKE $1")
        .bind(format!("%{}%", hex(account)))
        .fetch_one(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"))
}

#[sqlx::test(migrations = false)]
async fn an_earlier_removal_of_a_profile_names_the_handle_it_took(pool: PgPool) {
    ws_core::migrate_core_through(&pool, 1)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    let (module, migrations) = registry
        .migrations()
        .find(|(module, _)| *module == "moderation")
        .unwrap_or_else(|| panic!("no moderation module"));
    let earlier = migrations.partition_point(|m| m.version() < 16);
    ws_core::migrate(&pool, module, &migrations[..earlier])
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    sqlx::raw_sql(
        "CREATE TEMP TABLE old (n int, kind text, outcome text, withheld boolean);
         INSERT INTO old VALUES (1, 'profile', 'removed', true), (2, 'profile', 'removed', false),
             (3, 'profile', 'no_action', false), (4, 'post', 'removed', true);
         INSERT INTO moderation.cases
             (case_id, kind, author, content_id, state, opened_at, handle, display_name)
             SELECT decode(repeat('0' || n, 16), 'hex'), kind, decode(repeat('a1', 16), 'hex'),
                 decode(repeat('0' || n, 33), 'hex'), 'closed', 1,
                 CASE kind WHEN 'profile' THEN 'moss' END, CASE kind WHEN 'profile' THEN 'Moss' END
             FROM old;
         INSERT INTO moderation.decisions
             (case_id, outcome, ground, rule, explanation, started_by, automated, reach, staff,
              decided_at, withheld)
             SELECT decode(repeat('0' || n, 16), 'hex'), outcome,
                 CASE outcome WHEN 'removed' THEN 'guideline' END,
                 CASE outcome WHEN 'removed' THEN 'spam' END,
                 'Spam.', 'report', false, 'platform', decode(repeat('b2', 16), 'hex'), 1, withheld
             FROM old;
         DROP TABLE old",
    )
    .execute(&pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    ws_core::migrate(&pool, module, migrations)
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    let fields: Vec<(Vec<String>, Vec<String>)> =
        sqlx::query_as("SELECT fields, withheld_fields FROM moderation.decisions ORDER BY case_id")
            .fetch_all(&pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    let handle = || vec!["handle".to_owned()];
    assert_eq!(
        fields,
        [
            (handle(), handle()),
            (handle(), vec![]),
            (vec![], vec![]),
            (vec![], vec![])
        ]
    );
}

#[sqlx::test(migrations = false)]
async fn an_upgrade_records_the_accounts_of_earlier_events_and_keeps_their_deliveries(
    pool: PgPool,
) {
    earlier_schema(&pool).await;
    let mut expected = BTreeMap::new();
    for (i, (topic, payload, accounts)) in earlier_events().into_iter().enumerate() {
        let id = store_earlier(&pool, topic, &payload)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        // Every state a delivery can be in, across the topics.
        let (status, attempts) = [("done", 1), ("pending", 3), ("dead", 20)][i % 3];
        sqlx::query(
            "INSERT INTO ws_core.deliveries (event_id, handler, status, attempts, last_error)
             VALUES ($1, $2, $3, $4, CASE WHEN $3 = 'done' THEN NULL ELSE 'failed' END)",
        )
        .bind(id)
        .bind(LEGACY_HANDLER)
        .bind(status)
        .bind(attempts)
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        expected.insert(id, accounts);
    }
    let before = deliveries(&pool).await;
    assert_eq!(before.len(), 10);

    let registry = ws_app::registry().unwrap_or_else(|err| panic!("{err}"));
    registry
        .migrate(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));

    // Every account of every earlier event is recorded, both ends of each
    // follow event included, and no delivery changed.
    assert_eq!(recorded_accounts(&pool).await, expected);
    assert_eq!(deliveries(&pool).await, before);

    // A process of the earlier release that is still running cannot store
    // an event without its accounts any more.
    let refused = store_earlier(
        &pool,
        "profiles.profile_updated",
        &json!({"account": hex(&GONE)}),
    )
    .await
    .err()
    .and_then(|err| {
        err.as_database_error()
            .and_then(|e| e.code())
            .map(|c| c.into_owned())
    });
    assert_eq!(refused.as_deref(), Some("23502"), "not_null_violation");

    // The deletion of GONE waits for the earlier deliveries that are not
    // done: they name GONE now.
    let mut tx = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    ws_core::erase_account(&mut tx, &GONE)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    run_outbox(&pool).await;
    assert!(erasure_pending(&pool, &GONE).await);
    assert_eq!(
        events_naming(&pool, &GONE).await,
        8,
        "seven earlier ones and the deletion"
    );

    // Once an operator settled them, the erasure removes every event that
    // names GONE with all its deliveries, done ones included, and keeps the
    // events that name only STAYS.
    sqlx::query("UPDATE ws_core.deliveries SET status = 'done' WHERE handler = $1")
        .bind(LEGACY_HANDLER)
        .execute(&pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    run_outbox(&pool).await;
    assert!(!erasure_pending(&pool, &GONE).await);
    assert_eq!(events_naming(&pool, &GONE).await, 0);
    let left: BTreeSet<Uuid> = deliveries(&pool).await.iter().map(|d| d.0).collect();
    let stays_only: BTreeSet<Uuid> = expected
        .iter()
        .filter(|(_, accounts)| !accounts.contains(GONE.as_bytes().as_slice()))
        .map(|(id, _)| *id)
        .collect();
    assert_eq!(left, stays_only);
    assert_eq!(events_naming(&pool, &STAYS).await, 3);
}
