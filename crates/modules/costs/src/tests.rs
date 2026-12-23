//! The store against the model of `src/totals.rs`: whatever the order of
//! the deliveries and however often an event comes again, the tables hold
//! the model's totals. The cases come from the same proptest strategy as
//! the model's own property tests, drawn by a deterministic runner, each
//! on fresh tables of one test database.
//!
//! The rules of a ledger entry are kept twice, in `src/ledger/mod.rs` and
//! in the checks of the migration. The last test here takes an entry at
//! each bound of the code through `take_in`, and writes one step past each
//! bound by SQL, so the two cannot drift apart unnoticed.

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

/// Every entry the code accepts at its bounds is one the database stores,
/// and one step past each bound the database refuses as well: ids with
/// every byte the code allows, the longest id and note, the largest amount
/// either way, every currency and every category.
#[sqlx::test(migrations = false)]
async fn the_database_keeps_the_bounds_of_the_code(pool: PgPool) {
    use crate::ledger::{
        Category, Currency, EntryId, MAX_ENTRY_AMOUNT, MAX_ID_BYTES, MAX_NOTE_CHARS, Note,
        format_amount,
    };
    use serde_json::json;

    let site = Site::start(pool).await;
    let allowed: Vec<char> = (0u8..=127)
        .map(char::from)
        .filter(|c| EntryId::parse(&c.to_string()).is_some())
        .collect();
    // The longest id, then the bytes it has no room for in a second one.
    let longest: String = allowed.iter().cycle().take(MAX_ID_BYTES).collect();
    let rest: String = allowed.iter().skip(MAX_ID_BYTES).collect();
    let rest = if rest.is_empty() {
        "rest".to_owned()
    } else {
        rest
    };
    let note: String = "e\u{301}".chars().cycle().take(MAX_NOTE_CHARS).collect();
    assert!(Note::parse(&note).is_some());
    let max = format_amount(i128::from(MAX_ENTRY_AMOUNT), 2);
    let cost = |id: &str, category: Category, amount: &str, currency: Currency| {
        json!({"id": id, "month": "2029-11", "category": category.as_str(), "amount": amount,
               "currency": currency.code()})
    };
    let mut lines = vec![
        {
            let mut line = cost(&longest, Category::Infrastructure, &max, Currency::Eur);
            line["note"] = json!(note);
            line
        },
        json!({"id": rest, "corrects": longest, "amount": format!("-{max}"), "currency": "EUR"}),
    ];
    for category in Category::ALL {
        lines.push(cost(category.as_str(), category, "1.00", Currency::Eur));
    }
    let text: String = lines.iter().map(|line| format!("{line}\n")).collect();
    let taken = site
        .take_in(&text)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(taken.added, lines.len());

    // The ledger keeps one currency for good. Only the database owner can
    // remove it, past the triggers; the test does, to take in an entry in
    // each currency.
    let owner = |sql: &'static str| {
        let pool = site.pool.clone();
        async move {
            let mut tx = pool.begin().await?;
            sqlx::query("SET LOCAL session_replication_role = replica")
                .execute(&mut *tx)
                .await?;
            sqlx::query("DELETE FROM costs.ledger_currency")
                .execute(&mut *tx)
                .await?;
            if !sql.is_empty() {
                sqlx::query(sql).execute(&mut *tx).await?;
            }
            tx.commit().await
        }
    };
    for currency in Currency::ALL {
        owner("").await.unwrap_or_else(|err| panic!("{err}"));
        let line = cost(
            &format!("in-{}", currency.code()),
            Category::Other,
            "1.00",
            currency,
        );
        site.take_in(&format!("{line}\n"))
            .await
            .unwrap_or_else(|err| panic!("{}: {err}", currency.code()));
    }
    assert!(
        owner("INSERT INTO costs.ledger_currency (currency) VALUES ('JPY')")
            .await
            .is_err()
    );

    // One step past each bound, written by SQL: the database refuses each.
    let insert = |id: String,
                  category: &'static str,
                  amount: i64,
                  corrects: Option<String>,
                  note: String| {
        let pool = site.pool.clone();
        async move {
            sqlx::query(
                "INSERT INTO costs.ledger_entries \
                     (source, id, month, category, amount, corrects, note, entered_on) \
                 VALUES ('manual', $1, '2029-11-01', $2, $3, $4, $5, '2029-12-01')",
            )
            .bind(id)
            .bind(category)
            .bind(amount)
            .bind(corrects)
            .bind(note)
            .execute(&pool)
            .await
        }
    };
    let infra = Category::Infrastructure.as_str();
    assert!(
        insert("ok".to_owned(), infra, 1, None, String::new())
            .await
            .is_ok()
    );
    let mut past: Vec<(String, &'static str, i64, Option<String>, String)> = vec![
        ("a".repeat(MAX_ID_BYTES + 1), infra, 1, None, String::new()),
        ("past-note".to_owned(), infra, 1, None, format!("{note}e")),
        (
            "past-max".to_owned(),
            infra,
            MAX_ENTRY_AMOUNT + 1,
            None,
            String::new(),
        ),
        (
            "past-min".to_owned(),
            infra,
            -MAX_ENTRY_AMOUNT - 1,
            Some(longest.clone()),
            String::new(),
        ),
        ("past-category".to_owned(), "rent", 1, None, String::new()),
        ("xä".to_owned(), infra, 1, None, String::new()),
    ];
    for byte in 1u8..=127 {
        let c = char::from(byte);
        if !allowed.contains(&c) {
            past.push((format!("x{c}"), infra, 1, None, String::new()));
        }
    }
    for (id, category, amount, corrects, note) in past {
        let what = format!("{id:?} {category} {amount}");
        assert!(
            insert(id, category, amount, corrects, note).await.is_err(),
            "the database stored {what}"
        );
    }
}

/// The staff read lists one month, costs and corrections, the latest day
/// of a take-in first, and starts again after the entry it is given.
#[sqlx::test(migrations = false)]
async fn the_entries_of_a_month_come_newest_day_first(pool: PgPool) {
    use crate::ledger::{Month, store::entries};

    let site = Site::start(pool).await;
    let cost = |id: &str, month: &str| {
        format!(
            r#"{{"id": "{id}", "month": "{month}", "category": "other", "amount": "9.00", "currency": "EUR"}}"#
        )
    };
    let first = [
        cost("b", "2029-12"),
        cost("d", "2029-12"),
        cost("x", "2029-11"),
    ];
    let later = [
        r#"{"id": "c", "corrects": "d", "amount": "-1.00", "currency": "EUR"}"#.to_owned(),
        cost("a", "2029-12"),
    ];
    for (day, lines) in [("2029-12-03", &first[..]), ("2029-12-04", &later[..])] {
        site.take_in_on(common::day(day), &lines.join("\n"))
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }
    let month = Month::parse("2029-12").unwrap_or_else(|| panic!("a month"));
    for (after, expected) in [("", &["c", "a", "d", "b"][..]), ("a", &["d", "b"])] {
        let (_, page) = entries(&site.pool, month, after)
            .await
            .unwrap_or_else(|err| panic!("{err:?}"));
        let ids: Vec<&str> = page.iter().map(|entry| entry.id.as_str()).collect();
        assert_eq!(ids, expected, "after {after:?}");
    }
}
