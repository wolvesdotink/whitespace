//! The store against the model of `src/totals.rs`: whatever the order of
//! the deliveries and however often an event comes again, the tables hold
//! the model's totals. The cases come from the same proptest strategy as
//! the model's own property tests, drawn by a deterministic runner, each
//! on fresh tables of one test database.

#[path = "../tests/common/mod.rs"]
mod common;

use std::collections::{BTreeMap, BTreeSet};

use proptest::strategy::{Strategy, ValueTree};
use proptest::test_runner::{Config, TestRunner};
use sqlx::PgPool;
use time::Date;
use uuid::Uuid;
use ws_core::UsageKind;
use ws_protocol::AccountId;

use crate::store::{self, Recorded};
use crate::totals::Batch;
use crate::totals::model::Ledger;
use crate::totals::strategies::deliveries;
use common::{Site, TestStanding};

/// How many cases each test draws.
const CASES: u32 = 24;

async fn tables(pool: &PgPool) -> Ledger {
    let accounts: Vec<(Vec<u8>, Date, String, String)> =
        sqlx::query_as("SELECT account, day, kind, amount::text FROM costs.account_days")
            .fetch_all(pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    let platform: Vec<(Date, String, String)> =
        sqlx::query_as("SELECT day, kind, amount::text FROM costs.platform_days")
            .fetch_all(pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    let applied: Vec<Uuid> = sqlx::query_scalar("SELECT event_id FROM costs.applied_events")
        .fetch_all(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let kind = |text: &str| UsageKind::parse(text).unwrap_or_else(|| panic!("{text}"));
    let amount = |text: &str| ws_core::parse_amount(text).unwrap_or_else(|| panic!("{text}"));
    Ledger {
        applied: applied.into_iter().collect(),
        accounts: accounts
            .into_iter()
            .map(|(a, d, k, n)| {
                let a = AccountId::from_bytes(<[u8; 16]>::try_from(a).unwrap_or_default());
                ((a, d, kind(&k)), amount(&n))
            })
            .collect::<BTreeMap<_, _>>(),
        platform: platform
            .into_iter()
            .map(|(d, k, n)| ((d, kind(&k)), amount(&n)))
            .collect(),
    }
}

async fn clear(pool: &PgPool) {
    sqlx::raw_sql("TRUNCATE costs.account_days, costs.platform_days, costs.applied_events")
        .execute(pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
}

#[sqlx::test(migrations = false)]
async fn the_tables_hold_the_sums_in_any_order_and_with_any_redelivery(pool: PgPool) {
    let site = Site::start(pool).await;
    // Accounts 1 to 4 of the strategy; 1 is deleted, 4 was never created.
    for seed in [1, 2, 3] {
        TestStanding::add(&site.pool, AccountId::from_bytes([seed; 16])).await;
    }
    TestStanding::delete(&site.pool, AccountId::from_bytes([1; 16])).await;
    let deleted = BTreeSet::from([
        AccountId::from_bytes([1; 16]),
        AccountId::from_bytes([4; 16]),
    ]);
    let mut runner = TestRunner::new_with_rng(
        Config::default(),
        proptest::test_runner::TestRng::deterministic_rng(
            proptest::test_runner::RngAlgorithm::ChaCha,
        ),
    );
    let strategy = deliveries();
    for _ in 0..CASES {
        let (events, order) = strategy
            .new_tree(&mut runner)
            .unwrap_or_else(|err| panic!("{err}"))
            .current();
        clear(&site.pool).await;
        let ids: Vec<Uuid> = events.iter().map(|_| Uuid::now_v7()).collect();
        let mut model = Ledger::default();
        let mut seen = BTreeSet::new();
        for &i in &order {
            let batch = Batch::of(&events[i]).unwrap_or_else(|err| panic!("{err}"));
            let recorded = store::record(&site.pool, &TestStanding, ids[i], &batch)
                .await
                .unwrap_or_else(|err| panic!("{err:?}"));
            let first = seen.insert(i);
            assert_eq!(recorded == Recorded::Added, first);
            model.apply(ids[i], &batch, &deleted);
        }
        assert_eq!(tables(&site.pool).await, model);
    }
}

#[sqlx::test(migrations = false)]
async fn an_erasure_removes_the_accounts_rows_and_keeps_the_platform(pool: PgPool) {
    let site = Site::start(pool).await;
    let (kept, gone) = (
        AccountId::from_bytes([2; 16]),
        AccountId::from_bytes([3; 16]),
    );
    TestStanding::add(&site.pool, kept).await;
    TestStanding::add(&site.pool, gone).await;
    let mut runner = TestRunner::deterministic();
    let (events, order) = deliveries()
        .new_tree(&mut runner)
        .unwrap_or_else(|err| panic!("{err}"))
        .current();
    let mut model = Ledger::default();
    for &i in &order {
        let id = Uuid::from_u128(i as u128 + 1);
        let batch = Batch::of(&events[i]).unwrap_or_else(|err| panic!("{err}"));
        store::record(&site.pool, &TestStanding, id, &batch)
            .await
            .unwrap_or_else(|err| panic!("{err:?}"));
        model.apply(
            id,
            &batch,
            &BTreeSet::from([
                AccountId::from_bytes([1; 16]),
                AccountId::from_bytes([4; 16]),
            ]),
        );
    }
    store::erase(&site.pool, &gone)
        .await
        .unwrap_or_else(|err| panic!("{err:?}"));
    store::erase(&site.pool, &gone)
        .await
        .unwrap_or_else(|err| panic!("{err:?}"));
    model.erase(&gone);
    assert_eq!(tables(&site.pool).await, model);
    assert!(model.accounts.keys().all(|key| key.0 != gone));
}
