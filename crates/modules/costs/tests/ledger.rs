//! The cost ledger against a real Postgres: taking the operator's file in
//! (twice, two at once, a bad file, a correction), the public read as a
//! stranger without a signature, and the number of accounts when a month
//! closes.

mod common;

use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_costs::{Closing, TakeInError};

use common::{Site, TestNodes, TestStanding, WAIT_LIMIT, account, day, until_statements_wait};

/// 2029-12-03T00:00:00Z.
const DEC_3: u64 = 1_890_950_400;
/// 2030-01-01T00:00:00Z, the first second of January 2030.
const JAN_1: u64 = 1_893_456_000;
/// 2030-02-01T00:00:00Z.
const FEB_1: u64 = 1_896_134_400;
/// 2030-02-14T00:00:00Z.
const FEB_14: u64 = 1_897_257_600;

/// A cost line of the operator's file.
fn cost(id: &str, month: &str, category: &str, amount: &str) -> String {
    json!({"id": id, "month": month, "category": category, "amount": amount, "currency": "EUR"})
        .to_string()
}

/// A correction line of the operator's file.
fn correction(id: &str, corrects: &str, amount: &str) -> String {
    json!({"id": id, "corrects": corrects, "amount": amount, "currency": "EUR"}).to_string()
}

fn file(lines: &[String]) -> String {
    lines.join("\n") + "\n"
}

fn refusals(result: Result<ws_costs::TakenIn, TakeInError>) -> Vec<String> {
    match result {
        Err(TakeInError::Refused(refusals)) => refusals.iter().map(ToString::to_string).collect(),
        other => panic!("not refused: {other:?}"),
    }
}

fn taken(result: Result<ws_costs::TakenIn, TakeInError>) -> (usize, usize) {
    let taken = result.unwrap_or_else(|err| panic!("{err}"));
    (taken.added, taken.already)
}

#[sqlx::test(migrations = false)]
async fn a_file_taken_in_twice_changes_the_ledger_once(pool: PgPool) {
    let site = Site::start(pool).await;
    let text = file(&[
        cost("nov-servers", "2029-11", "infrastructure", "182.40"),
        cost("nov-pay", "2029-11", "salaries", "3000.00"),
        correction("nov-servers-credit", "nov-servers", "-20.00"),
    ]);
    assert_eq!(taken(site.take_in(&text).await), (3, 0));
    let after_first = site.ledger().await;
    assert_eq!(taken(site.take_in(&text).await), (0, 3));
    assert_eq!(site.ledger().await, after_first);
    // The correction took its cost's month and category.
    assert_eq!(
        after_first,
        [
            [
                "manual",
                "nov-pay",
                "2029-11-01",
                "salaries",
                "300000",
                "",
                "",
                "2030-01-01"
            ],
            [
                "manual",
                "nov-servers",
                "2029-11-01",
                "infrastructure",
                "18240",
                "",
                "",
                "2030-01-01"
            ],
            [
                "manual",
                "nov-servers-credit",
                "2029-11-01",
                "infrastructure",
                "-2000",
                "nov-servers",
                "",
                "2030-01-01"
            ],
        ]
    );
}

#[sqlx::test(migrations = false)]
async fn two_take_ins_at_once_store_each_entry_once(pool: PgPool) {
    let site = Site::start(pool).await;
    let text = file(&[
        cost("a", "2029-11", "infrastructure", "1.00"),
        cost("b", "2029-12", "other", "2.00"),
    ]);
    let (first, second) = tokio::join!(site.take_in(&text), site.take_in(&text));
    let mut both = [taken(first), taken(second)];
    both.sort_unstable();
    assert_eq!(both, [(0, 2), (2, 0)]);
    assert_eq!(site.ledger().await.len(), 2);
}

/// Another take-in that holds the ledger's lock and has stored the same
/// entry without committing: this one waits, then finds the entry, and
/// neither fails.
#[sqlx::test(migrations = false)]
async fn a_take_in_waits_for_one_in_progress_and_finds_its_entries(pool: PgPool) {
    let site = Site::start(pool).await;
    let mut other = site
        .pool
        .begin()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    for sql in [
        "LOCK TABLE costs.ledger_entries IN SHARE ROW EXCLUSIVE MODE",
        "INSERT INTO costs.ledger_currency (currency) VALUES ('EUR')",
        "INSERT INTO costs.ledger_entries (source, id, month, category, amount, note, entered_on) \
         VALUES ('manual', 'a', '2029-11-01', 'infrastructure', 100, '', '2030-01-01')",
    ] {
        sqlx::query(sql)
            .execute(&mut *other)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }
    let waiting = tokio::spawn({
        let site = site.clone();
        async move {
            site.take_in(&cost("a", "2029-11", "infrastructure", "1.00"))
                .await
        }
    });
    until_statements_wait(&site.pool, 1).await;
    other.commit().await.unwrap_or_else(|err| panic!("{err}"));
    let result = waiting.await.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(taken(result), (0, 1));
}

#[sqlx::test(migrations = false)]
async fn a_file_with_one_bad_entry_takes_in_nothing_and_names_the_line(pool: PgPool) {
    let site = Site::start(pool).await;
    let text = file(&[
        cost("a", "2029-11", "infrastructure", "1.00"),
        cost("b", "2029-11", "rent", "1.00"),
        cost("c", "2029-11", "other", "1.00"),
    ]);
    let refused = refusals(site.take_in(&text).await);
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert!(
        refused[0].starts_with("line 2: category is one of"),
        "{refused:?}"
    );
    assert!(site.ledger().await.is_empty());

    // A file whose lines parse but break a ledger rule takes in nothing
    // either: here a month that has not begun and a currency that is not
    // the ledger's.
    assert_eq!(
        taken(site.take_in(&cost("a", "2029-11", "other", "1.00")).await),
        (1, 0)
    );
    let text = file(&[
        cost("d", "2029-12", "other", "1.00"),
        cost("e", "2030-02", "other", "1.00"),
        json!({"id": "f", "month": "2029-12", "category": "other", "amount": "1.00", "currency": "USD"})
            .to_string(),
    ]);
    let refused = refusals(site.take_in(&text).await);
    let lines: Vec<&str> = refused.iter().map(|r| &r[..6]).collect();
    assert_eq!(lines, ["line 2", "line 3"], "{refused:?}");
    assert_eq!(site.ledger().await.len(), 1);

    // The ledger's currency decides, not the file's first line.
    let text = file(&[
        json!({"id": "g", "month": "2029-12", "category": "other", "amount": "1.00", "currency": "USD"})
            .to_string(),
        cost("h", "2029-12", "other", "1.00"),
    ]);
    let refused = refusals(site.take_in(&text).await);
    assert_eq!(refused.len(), 1, "{refused:?}");
    assert!(
        refused[0].starts_with("line 1: the ledger keeps its amounts in EUR"),
        "{refused:?}"
    );
    assert_eq!(site.ledger().await.len(), 1);
}

#[sqlx::test(migrations = false)]
async fn an_entry_cannot_change_and_a_correction_shows_in_the_public_read(pool: PgPool) {
    let site = Site::start(pool).await;
    site.clock.set(DEC_3);
    let first = file(&[
        cost("servers", "2029-11", "infrastructure", "100.00"),
        cost("review", "2029-11", "comment_review", "40.00"),
    ]);
    assert_eq!(taken(site.take_in(&first).await), (2, 0));
    // The same id with another amount is refused: an entry cannot change.
    let changed = refusals(
        site.take_in(&cost("servers", "2029-11", "infrastructure", "90.00"))
            .await,
    );
    assert!(changed[0].contains("cannot change"), "{changed:?}");
    // So is the same entry with a note it did not have.
    let noted = refusals(
        site.take_in(
            &json!({"id": "servers", "month": "2029-11", "category": "infrastructure",
                    "amount": "100.00", "currency": "EUR", "note": "invoice R-1"})
            .to_string(),
        )
        .await,
    );
    assert!(noted[0].contains("cannot change"), "{noted:?}");
    // The database refuses it too, for every statement of the hub.
    let update = sqlx::query("UPDATE costs.ledger_entries SET amount = 1 WHERE id = 'servers'")
        .execute(&site.pool)
        .await;
    assert!(update.is_err());
    let delete = sqlx::query("DELETE FROM costs.ledger_entries WHERE id = 'servers'")
        .execute(&site.pool)
        .await;
    assert!(delete.is_err());

    site.clock.set(JAN_1);
    let before = site.months("").await;
    let body = before.assert_status(StatusCode::OK);
    assert_eq!(body["months"][0]["total_cost_minor"], "14000");
    assert_eq!(
        body["months"][0]["entered"],
        json!([
            {"category": "infrastructure", "kind": "cost", "entered_on": "2029-12-03",
             "amount_minor": "10000", "entries": 1},
            {"category": "comment_review", "kind": "cost", "entered_on": "2029-12-03",
             "amount_minor": "4000", "entries": 1},
        ])
    );
    assert_eq!(body["months"][0]["last_entered_on"], "2029-12-03");

    // A correction a month later: the month's numbers change, and the
    // public read says when and by how much.
    site.clock.set(FEB_14);
    assert_eq!(
        taken(
            site.take_in(&correction("servers-credit", "servers", "-10.00"))
                .await
        ),
        (1, 0)
    );
    let after = site.months("").await;
    let month = &after.assert_status(StatusCode::OK)["months"][0];
    assert_eq!(month["month"], "2029-11");
    assert_eq!(month["total_cost_minor"], "13000");
    assert_eq!(
        month["categories"],
        json!([
            {"category": "infrastructure", "amount_minor": "9000"},
            {"category": "comment_review", "amount_minor": "4000"},
        ])
    );
    assert_eq!(
        month["entered"],
        json!([
            {"category": "infrastructure", "kind": "cost", "entered_on": "2029-12-03",
             "amount_minor": "10000", "entries": 1},
            {"category": "comment_review", "kind": "cost", "entered_on": "2029-12-03",
             "amount_minor": "4000", "entries": 1},
            {"category": "infrastructure", "kind": "correction", "entered_on": "2030-02-14",
             "amount_minor": "-1000", "entries": 1},
        ])
    );
    assert_eq!(month["last_entered_on"], "2030-02-14");
}

/// A cost entered after its month was served changes the month's total,
/// and `entered` shows it on the day of its take-in. A second take-in on a
/// day already listed changes that day's row or adds one, and a correction
/// that raises a cost is still a correction. The rows up to a day sum to
/// the month as it stood at the end of that day.
#[sqlx::test(migrations = false)]
async fn a_late_cost_shows_in_entered_on_its_day(pool: PgPool) {
    let site = Site::start(pool).await;
    site.clock.set(DEC_3);
    assert_eq!(
        taken(
            site.take_in(&file(&[
                cost("servers", "2029-11", "infrastructure", "100.00"),
                cost("fees", "2029-11", "payment_fees", "5.00"),
            ]))
            .await
        ),
        (2, 0)
    );
    site.clock.set(FEB_1);
    let served = site.months("").await;
    let before = served.assert_status(StatusCode::OK)["months"][0].clone();
    assert_eq!(before["total_cost_minor"], "10500");
    assert_eq!(before["last_entered_on"], "2029-12-03");

    // A correction on the day of that read, then two late invoices for
    // November, taken in on 14 February in two files.
    assert_eq!(
        taken(
            site.take_in(&correction("fees-credit", "fees", "-1.00"))
                .await
        ),
        (1, 0)
    );
    site.clock.set(FEB_14);
    let row = |amount: &str, entries: u64| {
        json!({"category": "infrastructure", "kind": "cost", "entered_on": "2030-02-14",
               "amount_minor": amount, "entries": entries})
    };
    assert_eq!(
        taken(
            site.take_in(&cost("late-a", "2029-11", "infrastructure", "900.00"))
                .await
        ),
        (1, 0)
    );
    let first = site.months("").await;
    let month = &first.assert_status(StatusCode::OK)["months"][0];
    assert_eq!(month["total_cost_minor"], "100400");
    assert_eq!(month["entered"][3], row("90000", 1));
    // The second take-in of the day changes that day's row, and adds one
    // for a correction that raises a cost: a correction by its kind, not
    // by its sign.
    assert_eq!(
        taken(
            site.take_in(&file(&[
                cost("late-b", "2029-11", "infrastructure", "50.00"),
                correction("servers-more", "servers", "3.00"),
            ]))
            .await
        ),
        (2, 0)
    );
    let reply = site.months("").await;
    let month = &reply.assert_status(StatusCode::OK)["months"][0];
    assert_eq!(month["total_cost_minor"], "105700");
    assert_eq!(month["last_entered_on"], "2030-02-14");
    let entered = json!([
        {"category": "infrastructure", "kind": "cost", "entered_on": "2029-12-03",
         "amount_minor": "10000", "entries": 1},
        {"category": "payment_fees", "kind": "cost", "entered_on": "2029-12-03",
         "amount_minor": "500", "entries": 1},
        {"category": "payment_fees", "kind": "correction", "entered_on": "2030-02-01",
         "amount_minor": "-100", "entries": 1},
        row("95000", 2),
        {"category": "infrastructure", "kind": "correction", "entered_on": "2030-02-14",
         "amount_minor": "300", "entries": 1},
    ]);
    assert_eq!(month["entered"], entered);
    // The rows up to 3 December sum to the total that was served then.
    let rows: Vec<&Value> = month["entered"].as_array().into_iter().flatten().collect();
    let sum_to = |day: &str| -> i64 {
        rows.iter()
            .filter(|row| row["entered_on"].as_str().is_some_and(|on| on <= day))
            .map(|row| {
                row["amount_minor"]
                    .as_str()
                    .and_then(|n| n.parse::<i64>().ok())
                    .unwrap_or_else(|| panic!("{row}"))
            })
            .sum()
    };
    assert_eq!(sum_to("2029-12-03").to_string(), before["total_cost_minor"]);
    assert_eq!(sum_to("2030-02-01"), 10400);
    assert_eq!(sum_to("2030-02-14").to_string(), month["total_cost_minor"]);
}

/// The UTC day the database's clock reads now, as text.
const UTC_DAY: &str = "SELECT (clock_timestamp() AT TIME ZONE 'UTC')::date::text";

/// The day of a take-in is the UTC day of the database's clock: with the
/// function the migration made, an entry lands on a day between the day the
/// database reads before the take-in and the day it reads after it.
#[sqlx::test(migrations = false)]
async fn a_take_in_lands_on_the_utc_day_of_the_databases_clock(pool: PgPool) {
    let site = Site::start(pool).await;
    let utc_day = || async {
        sqlx::query_scalar::<_, String>(UTC_DAY)
            .fetch_one(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
    };
    let before = utc_day().await;
    let text = cost("c", "2020-01", "other", "10.00");
    let source = ws_costs::ManualFile::new(text.into_bytes());
    assert_eq!(taken(ws_costs::take_in(&site.pool, &source).await), (1, 0));
    let after = utc_day().await;
    let entered: String =
        sqlx::query_scalar("SELECT entered_on::text FROM costs.ledger_entries WHERE id = 'c'")
            .fetch_one(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    assert!(
        before <= entered && entered <= after,
        "entered on {entered}, between {before} and {after}"
    );
}

/// The ledger's day does not follow the time zone of the session that asks.
/// One of the two zones here is on another day than UTC at every moment:
/// the first from 10:00 UTC on, the second before 12:00 UTC.
#[sqlx::test(migrations = false)]
async fn the_ledgers_day_is_the_utc_day_in_a_session_of_any_time_zone(pool: PgPool) {
    let site = Site::start(pool).await;
    for zone in ["Pacific/Kiritimati", "Etc/GMT+12"] {
        let mut session = site
            .pool
            .begin()
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        sqlx::query(sqlx::AssertSqlSafe(format!("SET LOCAL TIME ZONE '{zone}'")))
            .execute(&mut *session)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let mut read = async |statement: &'static str| {
            sqlx::query_scalar::<_, String>(statement)
                .fetch_one(&mut *session)
                .await
                .unwrap_or_else(|err| panic!("{err}"))
        };
        let before = read(UTC_DAY).await;
        let today = read("SELECT costs.ledger_today()::text").await;
        let after = read(UTC_DAY).await;
        assert!(
            before <= today && today <= after,
            "{zone}: {today}, between {before} and {after}"
        );
    }
}

/// A take-in never lands on a day before an earlier one: one whose clock
/// is behind takes the latest day the ledger holds, so `last_entered_on`
/// never goes back and the rows up to a day stay the month at its end.
#[sqlx::test(migrations = false)]
async fn a_take_in_whose_clock_is_behind_lands_on_the_latest_day(pool: PgPool) {
    let site = Site::start(pool).await;
    site.clock.set(FEB_14);
    let served = || async {
        let reply = site.months("").await;
        reply.assert_status(StatusCode::OK)["months"][0].clone()
    };
    assert_eq!(
        taken(
            site.take_in_on(day("2030-02-14"), &cost("c", "2030-01", "other", "10.00"))
                .await
        ),
        (1, 0)
    );
    assert_eq!(served().await["last_entered_on"], "2030-02-14");
    // A cost and a correction from a clock at 1 February.
    assert_eq!(
        taken(
            site.take_in_on(day("2030-02-01"), &cost("late", "2030-01", "other", "5.00"))
                .await
        ),
        (1, 0)
    );
    assert_eq!(served().await["last_entered_on"], "2030-02-14");
    assert_eq!(
        taken(
            site.take_in_on(day("2030-02-01"), &correction("fix", "c", "-10.00"))
                .await
        ),
        (1, 0)
    );
    let month = served().await;
    assert_eq!(month["total_cost_minor"], "500");
    assert_eq!(month["last_entered_on"], "2030-02-14");
    assert_eq!(
        month["entered"],
        json!([
            {"category": "other", "kind": "cost", "entered_on": "2030-02-14",
             "amount_minor": "1500", "entries": 2},
            {"category": "other", "kind": "correction", "entered_on": "2030-02-14",
             "amount_minor": "-1000", "entries": 1},
        ])
    );
    let days: Vec<String> = site
        .ledger()
        .await
        .into_iter()
        .map(|row| row[7].clone())
        .collect();
    assert_eq!(days, ["2030-02-14"; 3]);
}

/// A take-in takes its day once it holds the ledger's lock: one that waits
/// for the lock across midnight lands on the day it gets the lock.
#[sqlx::test(migrations = false)]
async fn a_take_in_that_waits_across_midnight_lands_on_the_next_day(pool: PgPool) {
    let site = Site::start(pool).await;
    let mut other = site
        .pool
        .begin()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("LOCK TABLE costs.ledger_entries IN SHARE ROW EXCLUSIVE MODE")
        .execute(&mut *other)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let taking = tokio::spawn({
        let site = site.clone();
        async move {
            site.take_in_on(day("2030-02-01"), &cost("a", "2030-01", "other", "1.00"))
                .await
        }
    });
    until_statements_wait(&site.pool, 1).await;
    site.set_ledger_day(day("2030-02-02")).await;
    other.rollback().await.unwrap_or_else(|err| panic!("{err}"));
    let result = taking.await.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(taken(result), (1, 0));
    let days: Vec<String> = site
        .ledger()
        .await
        .into_iter()
        .map(|row| row[7].clone())
        .collect();
    assert_eq!(days, ["2030-02-02"]);
}

/// A take-in reads only the entries its file names, but a correction still
/// counts every stored correction of its cost: two falls of 6.00 of a cost
/// of 10.00, in two files, would sum to -2.00, and the second is refused.
#[sqlx::test(migrations = false)]
async fn a_correction_counts_the_stored_corrections_of_its_cost(pool: PgPool) {
    let site = Site::start(pool).await;
    let first = file(&[
        cost("c", "2029-11", "other", "10.00"),
        cost("other", "2029-11", "other", "1.00"),
    ]);
    assert_eq!(taken(site.take_in(&first).await), (2, 0));
    assert_eq!(
        taken(site.take_in(&correction("fall-1", "c", "-6.00")).await),
        (1, 0)
    );
    let refused = refusals(site.take_in(&correction("fall-2", "c", "-6.00")).await);
    assert_eq!(
        refused,
        [
            "line 1: with its corrections, c would sum to -2.00 EUR. A cost and its corrections \
          never sum to less than zero"
        ]
    );
    assert_eq!(
        taken(site.take_in(&correction("fall-3", "c", "-4.00")).await),
        (1, 0)
    );
    assert_eq!(site.ledger().await.len(), 4);
}

/// No statement of the hub can change or remove a row of the ledger's
/// three tables: an entry, the currency or a month's number of accounts.
#[sqlx::test(migrations = false)]
async fn the_ledger_tables_refuse_every_update_delete_and_truncate(pool: PgPool) {
    let site = Site::start(pool).await;
    site.clock.set(DEC_3);
    assert_eq!(
        taken(
            site.take_in(&cost("servers", "2029-11", "infrastructure", "1.00"))
                .await
        ),
        (1, 0)
    );
    ws_costs::close_month(
        &site.pool,
        &TestStanding,
        &TestNodes::default(),
        ws_protocol::UnixTime::from_secs(DEC_3),
    )
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let before = site.ledger_tables().await;
    for sql in [
        "UPDATE costs.ledger_entries SET note = 'x'",
        "DELETE FROM costs.ledger_entries",
        "TRUNCATE costs.ledger_entries CASCADE",
        "UPDATE costs.ledger_currency SET currency = 'USD'",
        "DELETE FROM costs.ledger_currency",
        "TRUNCATE costs.ledger_currency",
        "UPDATE costs.month_accounts SET accounts = accounts + 1",
        "DELETE FROM costs.month_accounts",
        "TRUNCATE costs.month_accounts",
    ] {
        let refused = sqlx::query(sql).execute(&site.pool).await;
        let message = refused.err().map(|err| err.to_string()).unwrap_or_default();
        assert!(message.contains("cannot change or go"), "{sql}: {message}");
    }
    assert_eq!(site.ledger_tables().await, before);
}

#[sqlx::test(migrations = false)]
async fn a_stranger_reads_finished_months_newest_first_in_pages(pool: PgPool) {
    let site = Site::start(pool).await;
    let empty = site.months("").await;
    assert_eq!(empty.header("cache-control"), Some("public, max-age=3600"));
    assert_eq!(
        *empty.assert_status(StatusCode::OK),
        json!({"currency": null, "currency_digits": null, "months": [], "next_before": null, "commission": null, "hosting": null, "prices": null})
    );

    site.clock.set(FEB_14);
    let text = file(&[
        cost("sep", "2029-09", "other", "1.00"),
        cost("nov", "2029-11", "other", "2.00"),
        cost("dec-a", "2029-12", "infrastructure", "3.00"),
        cost("dec-b", "2029-12", "salaries", "4.00"),
        cost("feb", "2030-02", "other", "5.00"),
    ]);
    assert_eq!(taken(site.take_in(&text).await), (5, 0));

    // February is not over: it stays out, also when `before` names a later
    // month. October has no entry and is left out, not served as zero.
    let page = site.months("limit=2&before=2031-01").await;
    let body = page.assert_status(StatusCode::OK);
    assert_eq!(body["currency"], "EUR");
    assert_eq!(body["currency_digits"], 2);
    let months: Vec<&Value> = body["months"].as_array().into_iter().flatten().collect();
    assert_eq!(
        months
            .iter()
            .map(|m| m["month"].clone())
            .collect::<Vec<_>>(),
        ["2029-12", "2029-11"]
    );
    assert_eq!(months[0]["total_cost_minor"], "700");
    assert_eq!(body["next_before"], "2029-11");
    let rest = site.months("limit=2&before=2029-11").await;
    let body = rest.assert_status(StatusCode::OK);
    assert_eq!(body["months"][0]["month"], "2029-09");
    assert_eq!(body["months"].as_array().map(Vec::len), Some(1));
    assert_eq!(body["next_before"], Value::Null);
    // A last page of exactly `limit` months has no next page either.
    let exact = site.months("limit=3").await;
    let body = exact.assert_status(StatusCode::OK);
    assert_eq!(body["months"].as_array().map(Vec::len), Some(3));
    assert_eq!(body["next_before"], Value::Null);

    // Once February is over, it is served.
    site.clock.set(1_898_553_600); // 2030-03-01T00:00:00Z
    let march = site.months("limit=1").await;
    assert_eq!(
        march.assert_status(StatusCode::OK)["months"][0]["month"],
        "2030-02"
    );

    // No single entry, id or note is served.
    let text = page.body.to_string();
    for private in ["dec-a", "dec-b", "\"id\"", "note", "manual"] {
        assert!(!text.contains(private), "{private} in {text}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_query_that_does_not_parse_is_refused(pool: PgPool) {
    let site = Site::start(pool).await;
    for (query, code) in [
        ("before=2029-13", "invalid_month"),
        ("before=2029-11-01", "invalid_month"),
        ("limit=0", "invalid_limit"),
        ("limit=121", "invalid_limit"),
        ("limit=1&limit=2", "malformed"),
        ("account=00", "malformed"),
        ("before=%zz", "malformed"),
    ] {
        site.months(query)
            .await
            .assert_refused(StatusCode::BAD_REQUEST, code);
    }
}

#[sqlx::test(migrations = false)]
async fn a_closed_month_keeps_its_number_of_accounts(pool: PgPool) {
    let site = Site::start(pool).await;
    for seed in [1, 2, 3] {
        TestStanding::add(&site.pool, account(seed)).await;
    }
    TestStanding::delete(&site.pool, account(3)).await;
    site.clock.set(DEC_3);
    assert_eq!(
        taken(
            site.take_in(&file(&[
                cost("nov", "2029-11", "other", "10.00"),
                cost("dec", "2029-12", "other", "10.01"),
            ]))
            .await
        ),
        (2, 0)
    );

    // On 3 December the hub closes November with the two accounts that
    // exist then; a second call changes nothing.
    let nodes = TestNodes::default();
    let close = |at: u64| {
        ws_costs::close_month(
            &site.pool,
            &TestStanding,
            &nodes,
            ws_protocol::UnixTime::from_secs(at),
        )
    };
    let closed = close(DEC_3).await.unwrap_or_else(|err| panic!("{err}"));
    assert!(
        matches!(closed, Closing::Closed { accounts: 2, .. }),
        "{closed:?}"
    );

    // An account created and one deleted afterwards do not change it.
    TestStanding::add(&site.pool, account(4)).await;
    TestStanding::add(&site.pool, account(5)).await;
    TestStanding::delete(&site.pool, account(1)).await;
    assert_eq!(close(DEC_3).await.ok(), Some(Closing::Already));
    // December closes on the first of January with three accounts.
    assert!(matches!(
        close(JAN_1).await,
        Ok(Closing::Closed { accounts: 3, .. })
    ));
    TestStanding::delete(&site.pool, account(2)).await;
    assert_eq!(close(JAN_1 + 60).await.ok(), Some(Closing::Already));

    site.clock.set(FEB_1);
    let reply = site.months("").await;
    let body = reply.assert_status(StatusCode::OK);
    let picked: Vec<Value> = body["months"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|m| {
            json!([
                m["month"],
                m["accounts_at_close"],
                m["accounts_counted_on"],
                m["cost_per_account_minor"]
            ])
        })
        .collect();
    // 1001 / 3 = 333.67, rounded to 334; 1000 / 2 = 500.
    assert_eq!(
        picked,
        [
            json!(["2029-12", 3, "2030-01-01", "334"]),
            json!(["2029-11", 2, "2029-12-03", "500"]),
        ]
    );
}

#[sqlx::test(migrations = false)]
async fn a_month_the_hub_did_not_close_has_no_number_of_accounts(pool: PgPool) {
    let site = Site::start(pool).await;
    TestStanding::add(&site.pool, account(1)).await;
    site.clock.set(FEB_14);
    assert_eq!(
        taken(
            site.take_in(&file(&[cost("nov", "2029-11", "other", "1.00")]))
                .await
        ),
        (1, 0)
    );
    // The hub ran for the first time in February: it closes January, and
    // never November, whose number it can no longer know.
    let closed = ws_costs::close_month(
        &site.pool,
        &TestStanding,
        &TestNodes::default(),
        ws_protocol::UnixTime::from_secs(FEB_14),
    )
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    assert!(
        matches!(closed, Closing::Closed { accounts: 1, .. }),
        "{closed:?}"
    );
    let reply = site.months("").await;
    let month = &reply.assert_status(StatusCode::OK)["months"][0];
    assert_eq!(month["month"], "2029-11");
    assert_eq!(month["accounts_at_close"], Value::Null);
    assert_eq!(month["accounts_counted_on"], Value::Null);
    assert_eq!(month["cost_per_account_minor"], Value::Null);
}

/// Only the people among those with a node count: an organisation is no
/// account of the month either.
#[sqlx::test(migrations = false)]
async fn a_closed_month_serves_the_share_of_its_accounts_with_a_node(pool: PgPool) {
    let site = Site::start(pool).await;
    for seed in 1..=12 {
        TestStanding::add(&site.pool, account(seed)).await;
    }
    let text = [
        cost("nov", "2029-11", "other", "1.00"),
        cost("dec", "2029-12", "other", "1.00"),
    ];
    site.clock.set(FEB_1);
    assert_eq!(taken(site.take_in(&file(&text)).await), (2, 0));
    let organisation = 99;
    for (at, with_node) in [(DEC_3, 4), (JAN_1, 5)] {
        let nodes = (1..=with_node).chain([organisation]).map(account);
        let nodes = TestNodes(nodes.collect());
        let closed = ws_costs::close_month(
            &site.pool,
            &TestStanding,
            &nodes,
            ws_protocol::UnixTime::from_secs(at),
        );
        assert!(matches!(closed.await, Ok(Closing::Closed { .. })));
    }
    let reply = site.months("").await;
    let months = &reply.assert_status(StatusCode::OK)["months"];
    assert_eq!(months[0]["node_share_basis_points"], 4167);
    // Four could point at a person.
    assert_eq!(months[1]["node_share_basis_points"], Value::Null);
}

/// Prices are in the ledger's currency, so without one there are none.
#[sqlx::test(migrations = false)]
async fn a_stranger_reads_what_the_operator_states_of_the_hosting(pool: PgPool) {
    let mut site = Site::start(pool).await;
    site.state(ws_costs::Stated {
        hosting: ws_costs::Hosting::new("Example Hosting", "https://hosting.example/energy").ok(),
        prices: ws_costs::UnitPrices::new("0.044", "0.001").ok(),
    });
    let empty = site.months("").await;
    let body = empty.assert_status(StatusCode::OK);
    let hosting = json!({
        "provider": "Example Hosting", "energy_statement": "https://hosting.example/energy",
    });
    assert_eq!(
        (&body["hosting"], &body["prices"]),
        (&hosting, &Value::Null)
    );
    let text = cost("nov", "2029-11", "other", "1.00");
    assert_eq!(taken(site.take_in(&text).await), (1, 0));
    let page = site.months("").await;
    let prices = json!({"stored_gb_month": "0.044", "served_gb": "0.001"});
    assert_eq!(page.assert_status(StatusCode::OK)["prices"], prices);
}

/// A month whose entries sum to less than zero breaks the ledger's rules:
/// the read fails rather than serve it, or serve its cost per account as
/// if no accounts were counted.
#[sqlx::test(migrations = false)]
async fn a_month_that_sums_to_less_than_zero_fails_the_read(pool: PgPool) {
    let site = Site::start(pool).await;
    site.clock.set(DEC_3);
    assert_eq!(
        taken(
            site.take_in(&cost("servers", "2029-11", "infrastructure", "1.00"))
                .await
        ),
        (1, 0)
    );
    ws_costs::close_month(
        &site.pool,
        &TestStanding,
        &TestNodes::default(),
        ws_protocol::UnixTime::from_secs(DEC_3),
    )
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    site.clock.set(JAN_1);
    site.months("").await.assert_status(StatusCode::OK);
    // A correction no take-in would store, written past the rules.
    sqlx::query(
        "INSERT INTO costs.ledger_entries \
             (source, id, month, category, amount, corrects, note, entered_on) \
         VALUES ('manual', 'broken', '2029-11-01', 'infrastructure', -500, 'servers', '', \
                 '2029-12-04')",
    )
    .execute(&site.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let reply = site.months("").await;
    assert_eq!(
        reply.status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "{}",
        reply.body
    );
    assert!(!reply.body.to_string().contains("broken"), "{}", reply.body);
}

/// A category that sums to less than zero breaks the ledger's rules too,
/// also when the month's total stays above zero: the read fails rather
/// than serve it.
#[sqlx::test(migrations = false)]
async fn a_category_that_sums_to_less_than_zero_fails_the_read(pool: PgPool) {
    let site = Site::start(pool).await;
    site.clock.set(DEC_3);
    assert_eq!(
        taken(
            site.take_in(&file(&[
                cost("servers", "2029-11", "infrastructure", "1.00"),
                cost("fees", "2029-11", "payment_fees", "10.00"),
            ]))
            .await
        ),
        (2, 0)
    );
    site.clock.set(JAN_1);
    site.months("").await.assert_status(StatusCode::OK);
    // A correction no take-in would store, written past the rules: the
    // infrastructure of November sums to -4.00, the month to 6.00.
    sqlx::query(
        "INSERT INTO costs.ledger_entries \
             (source, id, month, category, amount, corrects, note, entered_on) \
         VALUES ('manual', 'broken', '2029-11-01', 'infrastructure', -500, 'servers', '', \
                 '2029-12-04')",
    )
    .execute(&site.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let reply = site.months("").await;
    assert_eq!(
        reply.status,
        StatusCode::INTERNAL_SERVER_ERROR,
        "{}",
        reply.body
    );
    assert!(!reply.body.to_string().contains("broken"), "{}", reply.body);
}

/// A take-in that holds the ledger's lock does not hold up the public
/// read: here the take-in waits, under its lock, for the test's own
/// uncommitted currency, and a read answers meanwhile.
#[sqlx::test(migrations = false)]
async fn a_read_answers_while_a_take_in_holds_its_lock(pool: PgPool) {
    let site = Site::start(pool).await;
    let mut other = site
        .pool
        .begin()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("INSERT INTO costs.ledger_currency (currency) VALUES ('EUR')")
        .execute(&mut *other)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let taking = tokio::spawn({
        let site = site.clone();
        async move {
            site.take_in(&cost("a", "2029-11", "infrastructure", "1.00"))
                .await
        }
    });
    until_statements_wait(&site.pool, 1).await;
    let read = tokio::time::timeout(WAIT_LIMIT, site.months("")).await;
    let reply = read.unwrap_or_else(|_| panic!("the read waited for the take-in"));
    assert_eq!(reply.assert_status(StatusCode::OK)["months"], json!([]));
    other.rollback().await.unwrap_or_else(|err| panic!("{err}"));
    let result = taking.await.unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(taken(result), (1, 0));
}

/// An account count that, once it has counted, waits until the test lets
/// it go, so its closing holds its transaction open.
#[derive(Default)]
struct HeldCount {
    counted: tokio::sync::Notify,
    release: tokio::sync::Notify,
}

impl ws_core::AccountCount for HeldCount {
    fn count_accounts<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
    ) -> ws_core::LookupFuture<'a, u64> {
        Box::pin(async move {
            let count = ws_core::AccountCount::count_accounts(&TestStanding, conn).await?;
            self.counted.notify_one();
            self.release.notified().await;
            Ok(count)
        })
    }

    fn count_among<'a>(
        &'a self,
        conn: &'a mut sqlx::PgConnection,
        accounts: &'a [ws_protocol::AccountId],
    ) -> ws_core::LookupFuture<'a, u64> {
        ws_core::AccountCount::count_among(&TestStanding, conn, accounts)
    }
}

/// Two closings of the same month at once store one count: the first
/// counts and holds its transaction open, the second counts one account
/// more and stores its count, and the first then stores nothing.
#[sqlx::test(migrations = false)]
async fn two_closings_at_once_store_one_count(pool: PgPool) {
    let site = Site::start(pool).await;
    TestStanding::add(&site.pool, account(1)).await;
    let held = std::sync::Arc::new(HeldCount::default());
    let close = |counter: std::sync::Arc<dyn ws_core::AccountCount>| {
        let pool = site.pool.clone();
        tokio::spawn(async move {
            let now = ws_protocol::UnixTime::from_secs(DEC_3);
            ws_costs::close_month(&pool, &*counter, &TestNodes::default(), now).await
        })
    };
    let first = close(held.clone());
    held.counted.notified().await;
    TestStanding::add(&site.pool, account(2)).await;
    let second = close(std::sync::Arc::new(TestStanding))
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    held.release.notify_one();
    let first = first.await.unwrap_or_else(|err| panic!("{err}"));
    assert!(
        matches!(second, Ok(Closing::Closed { accounts: 2, .. })),
        "{second:?}"
    );
    assert!(matches!(first, Ok(Closing::Already)), "{first:?}");
    let stored: Vec<(String, i64)> =
        sqlx::query_as("SELECT month::text, accounts FROM costs.month_accounts")
            .fetch_all(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(stored, [("2029-11-01".to_owned(), 2)]);
}
