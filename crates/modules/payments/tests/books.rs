//! The accounts of a month as an accountant gets them, against the provider
//! double.

use crate::common;

use std::collections::BTreeMap;

use common::{PAYEE, Site, ask_staff, eur, member};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::PaymentProvider;
use ws_payments::{Recipient, Seen, apply};
use ws_protocol::{AccountId, UnixTime};

const APRIL: u64 = 1_743_465_600;
const PROJECT: [u8; 16] = [9; 16];

async fn see(site: &Site, seen: Seen, at: u64) {
    let at = UnixTime::from_secs(at);
    let applied = apply(&site.pool, &site.service, None, &seen, at);
    applied.await.unwrap();
}

/// A payment that the hub enters `at`, with a fee of 0.55.
async fn charged(site: &Site, recipient: Recipient, amount: u64, at: u64) -> common::Paid {
    let paid = site.pay_to(recipient, eur(amount)).await;
    site.provider.settle_charge(&paid.charge, eur(55)).unwrap();
    let charge = site.provider.read_charge(&paid.charge).await.unwrap();
    see(site, Seen::Charge(charge), at).await;
    paid
}

async fn books(site: &Site, month: &str) -> Value {
    let (status, books) = ask_staff(&site.pool, 1, &format!("/books/{month}"), None).await;
    assert_eq!(status, 200, "{books:#}");
    books
}

/// The debits of a month, each account's, less its credits.
fn moved(books: &Value) -> BTreeMap<String, i64> {
    let accounts = books["accounts"].as_array().unwrap().iter();
    let accounts = accounts.map(|account| {
        let sums = account["moved"].as_array().unwrap().iter();
        let sum = |m: &Value| m["debit"].as_i64().unwrap() - m["credit"].as_i64().unwrap();
        (
            account["account"].as_str().unwrap().to_owned(),
            sums.map(sum).sum(),
        )
    });
    accounts.collect()
}

fn balances(books: &Value, which: &str) -> BTreeMap<String, i64> {
    let accounts = books["accounts"].as_array().unwrap().iter();
    let accounts = accounts.map(|account| {
        let name = account["account"].as_str().unwrap().to_owned();
        (name, account[which].as_i64().unwrap())
    });
    accounts.collect()
}

#[sqlx::test(migrations = false)]
async fn a_month_holds_its_own_entries_and_the_balances_around_them(pool: PgPool) {
    let site = Site::start(pool).await;
    site.team.set(PROJECT, vec![member(1, 0)]);
    let french = Recipient::Account(AccountId::from_bytes([2; 16]));
    let last = APRIL - 1;
    charged(&site, Recipient::Account(PAYEE), 1000, last).await;
    let back = charged(&site, french, 2000, last).await;
    charged(&site, Recipient::Project(PROJECT), 3000, last).await;
    charged(&site, Recipient::Platform, 500, last).await;
    for (account, country) in [([1_u8; 16], "DE"), ([2; 16], "FR")] {
        let state = "UPDATE payments.payees SET stated_at = 0, words = 1, country = $2 \
                     WHERE account = $1";
        let state = sqlx::query(state).bind(&account[..]).bind(country);
        state.execute(&site.pool).await.unwrap();
    }
    charged(&site, Recipient::Account(PAYEE), 1000, APRIL).await;
    let refund = site.provider.create_refund(&back.charge, "refund").await;
    see(&site, Seen::Refund(refund.unwrap()), APRIL).await;

    let march = books(&site, "2025-03").await;
    assert_eq!(
        march["commission"],
        json!([
            {"country": "DE", "kept": 100, "given_back": 0},
            {"country": "FR", "kept": 200, "given_back": 0},
            {"country": null, "kept": 300, "given_back": 0},
        ])
    );
    let sums = [
        ("commission_earned", -600),
        ("fees_platform", 55),
        ("fund", -2645),
        ("payable", -845 - 1745),
        ("provider_balance", 6500 - 4 * 55),
        ("split", 0),
        ("support_platform", -500),
    ];
    let sums = BTreeMap::from(sums.map(|(account, sum)| (account.to_owned(), sum)));
    assert_eq!(moved(&march), sums);
    assert_eq!(balances(&march, "closing"), sums);
    assert!(balances(&march, "opening").values().all(|sum| *sum == 0));
    let balance = &march["accounts"][4]["moved"];
    assert_eq!(
        *balance,
        json!([
            {"kind": "charge", "debit": 6500, "credit": 0},
            {"kind": "fee", "debit": 0, "credit": 220},
        ])
    );

    let april = books(&site, "2025-04").await;
    assert_eq!(
        april["commission"],
        json!([
            {"country": "DE", "kept": 100, "given_back": 0},
            {"country": "FR", "kept": 0, "given_back": 200},
        ])
    );
    assert_eq!(balances(&april, "opening"), sums);
    let mut closing = sums;
    for (account, sum) in moved(&april) {
        *closing.entry(account).or_default() += sum;
    }
    assert_eq!(balances(&april, "closing"), closing);
    assert_eq!(moved(&april)["commission_earned"], 100);
}

/// The hub keeps the balances at the end of a month that was read.
#[sqlx::test(migrations = false)]
async fn a_month_says_the_same_whichever_was_read_before_and_after_a_late_entry(pool: PgPool) {
    const MONTHS: [&str; 4] = ["2025-02", "2025-03", "2025-04", "2025-06"];
    let site = Site::start(pool).await;
    let payable = |books: &Value| {
        ["opening", "closing"].map(|which| balances(books, which).get("payable").copied())
    };
    let read = async |months: [&'static str; 4]| {
        let mut read = BTreeMap::new();
        for month in months {
            read.insert(month, books(&site, month).await);
        }
        read
    };
    let pay = async |at: u64| charged(&site, Recipient::Account(PAYEE), 1000, at).await;
    pay(APRIL - 1).await;
    pay(APRIL).await;
    let last_first = read(["2025-06", "2025-04", "2025-03", "2025-02"]).await;
    assert_eq!(last_first["2025-02"]["accounts"], json!([]));
    let was = MONTHS.map(|month| payable(&last_first[month]));
    let one = Some(-845);
    let two = Some(-2 * 845);
    assert_eq!(was, [[None, None], [Some(0), one], [one, two], [two, two]]);
    assert_eq!(read(MONTHS).await, last_first);

    pay(APRIL + 1).await;
    let late = read(MONTHS).await;
    assert_eq!(late["2025-03"], last_first["2025-03"]);
    let three = Some(-3 * 845);
    let now = MONTHS.map(|month| payable(&late[month]));
    assert_eq!(
        now,
        [[None, None], [Some(0), one], [one, three], [three, three]]
    );
}

#[sqlx::test(migrations = false)]
async fn a_month_that_is_over_is_read_with_an_entry_in_the_log(pool: PgPool) {
    let site = Site::start(pool).await;
    let running = "SELECT to_char(now() AT TIME ZONE 'UTC', 'YYYY-MM')";
    let running: String = sqlx::query_scalar(running)
        .fetch_one(&site.pool)
        .await
        .unwrap();
    for (member, month, status, code) in [
        (3, "2025-03", 403, Value::Null),
        // Lost the permission after the request was verified.
        (8, "2025-03", 401, Value::Null),
        (1, "2025-3", 400, json!("malformed")),
        (1, &running, 409, json!("month_not_over")),
    ] {
        let answer = ask_staff(&site.pool, member, &format!("/books/{month}"), None).await;
        assert_eq!((answer.0, &answer.1["code"]), (status, &code));
        assert_eq!(answer.1["accounts"], Value::Null);
    }
    assert_eq!(books(&site, "2025-03").await["accounts"], json!([]));
    let log = sqlx::query_scalar("SELECT entry FROM log").fetch_all(&site.pool);
    let log: Vec<String> = log.await.unwrap();
    assert_eq!(log, ["1 books_read 202503"]);
}
