//! What the owner says the fund of a project is for and was spent on. Who
//! reads it beside the split is in `bins/ws-api/tests/organisation_accounts.rs`.

use crate::common::{Reply, Site, TestStanding, account, hex};
use axum::http::StatusCode;
use serde_json::{Value, json};
use sqlx::PgPool;

async fn say(site: &Site, who: u8, project: &str, purpose: &str, replaces: &str) -> Reply {
    let body = json!({"purpose": purpose, "replaces": replaces});
    let path = format!("/{project}/fund");
    site.tell("PUT", account(who), &path, body).await
}

fn entry(project: &str, id: u8) -> String {
    format!("/{project}/fund/entries/{}", hex(&[id; 16]))
}

async fn spend(site: &Site, who: u8, project: &str, id: u8, day: &str, words: &str) -> Reply {
    let body = json!({"spent_on": day, "amount": 4200, "words": words});
    site.tell("PUT", account(who), &entry(project, id), body)
        .await
}

fn row(id: u8, day: &str, words: Value) -> Value {
    json!({"id": hex(&[id; 16]), "spent_on": day, "amount": 4200, "words": words})
}

#[sqlx::test]
async fn only_the_owner_speaks_of_the_fund_and_replaces_only_what_they_read(pool: PgPool) {
    let site = Site::start(pool).await;
    let project = site.project_of(1).await;
    site.join(&project, 2, 1).await;
    site.person(9).await;
    for (who, status, code) in [
        (2, StatusCode::FORBIDDEN, "forbidden"),
        (9, StatusCode::NOT_FOUND, "not_found"),
    ] {
        say(&site, who, &project, "Paint", "")
            .await
            .assert_refused(status, code);
        let spent = spend(&site, who, &project, 1, "2026-05-31", "Paint").await;
        spent.assert_refused(status, code);
        let taken = site.ask("DELETE", account(who), &entry(&project, 1)).await;
        taken.assert_refused(status, code);
    }
    let said = say(&site, 1, &project, " Paint ", "").await;
    let record = json!({"purpose": "Paint", "entries": []});
    assert_eq!(said.assert_status(StatusCode::OK), &record);
    let again = say(&site, 1, &project, "Paint", "").await;
    assert_eq!(
        again.assert_status(StatusCode::OK),
        &record,
        "a lost answer"
    );
    let late = say(&site, 1, &project, "Boats", "").await;
    late.assert_refused(StatusCode::CONFLICT, "words_changed");
    let emptied = say(&site, 1, &project, " ", "Paint").await;
    emptied.assert_refused(StatusCode::BAD_REQUEST, "malformed");
}

/// An entry stays as it was written. Taken back, it still shows that it was
/// there. The next owner goes on with the list, also in an archived project.
#[sqlx::test]
async fn an_entry_stands_as_written_until_an_owner_takes_it_back(pool: PgPool) {
    let site = Site::start(pool).await;
    let project = site.project_of(1).await;
    site.join(&project, 2, 1).await;
    spend(&site, 1, &project, 1, "2026-05-30", "Brushes").await;
    spend(&site, 1, &project, 2, "2026-05-31", "Paint").await;
    let repeat = spend(&site, 1, &project, 1, "2026-01-01", "Something else").await;
    let paint = row(2, "2026-05-31", json!("Paint"));
    let brushes = row(1, "2026-05-30", json!("Brushes"));
    let entries = &repeat.assert_status(StatusCode::OK)["entries"];
    assert_eq!(entries, &json!([paint, brushes]));

    site.set_role(1, &project, 2, "owner").await;
    let archive = format!("/{project}/archive");
    let archived = site.ask("POST", account(2), &archive).await;
    assert_eq!(archived.status, StatusCode::NO_CONTENT);
    for _ in 0..2 {
        let taken = site.ask("DELETE", account(2), &entry(&project, 1)).await;
        let entries = &taken.assert_status(StatusCode::OK)["entries"];
        let gone = row(1, "2026-05-30", Value::Null);
        assert_eq!(entries, &json!([paint, gone]));
    }
    let back = spend(&site, 2, &project, 1, "2026-05-30", "Brushes").await;
    let entries = &back.assert_status(StatusCode::OK)["entries"];
    assert_eq!(entries[1]["words"], Value::Null, "it does not come back");
}

#[sqlx::test]
async fn an_entry_names_a_day_that_was_an_amount_and_what_for(pool: PgPool) {
    let site = Site::start(pool).await;
    let project = site.project_of(1).await;
    let path = entry(&project, 1);
    let good = json!({"spent_on": "2026-05-31", "amount": 1, "words": "Paint"});
    for (member, value, code) in [
        ("spent_on", json!("2026-02-30"), "malformed"),
        ("spent_on", json!("2026-5-31"), "malformed"),
        ("spent_on", json!("9999-01-01"), "malformed"),
        ("spent_on", json!("0000-01-01"), "malformed"),
        ("amount", json!(0), "malformed"),
        ("amount", json!(10_000_000_001_i64), "malformed"),
        ("words", json!(" "), "malformed"),
        ("words", json!("a\nb"), "too_many_line_breaks"),
        ("words", json!("a".repeat(201)), "description_too_long"),
    ] {
        let mut body = good.clone();
        body[member] = value;
        let refused = site.tell("PUT", account(1), &path, body).await;
        refused.assert_refused(StatusCode::BAD_REQUEST, code);
    }
    let fill = "INSERT INTO projects.fund_entries (project, id, spent_on, amount, words)
                SELECT id, decode(md5(n::text), 'hex'), '2026-01-01', 1, 'Paint'
                FROM projects.projects, generate_series(1, 100) n";
    let age = "UPDATE projects.fund_entries SET written_at = now() - interval '25 hours'";
    let more =
        "INSERT INTO projects.fund_entries (project, id, spent_on, amount, words, written_at)
                SELECT id, decode(md5(n::text), 'hex'), '2026-01-01', 1, 'Paint', '2026-01-01'
                FROM projects.projects, generate_series(101, 499) n";
    let send = || site.tell("PUT", account(1), &path, good.clone());
    site.run(&[fill]).await;
    let today = send().await;
    today.assert_refused(StatusCode::CONFLICT, "entry_limit_reached");
    site.run(&[age, more]).await;
    assert_eq!(send().await.status, StatusCode::OK, "the last that fits");
    let other = entry(&project, 2);
    let full = site.tell("PUT", account(1), &other, good.clone()).await;
    full.assert_refused(StatusCode::CONFLICT, "entry_limit_reached");
}

#[sqlx::test]
async fn the_export_holds_what_an_account_wrote_and_a_deletion_forgets_who_did(pool: PgPool) {
    let site = Site::start(pool).await;
    let project = site.project_of(1).await;
    site.join(&project, 2, 1).await;
    spend(&site, 1, &project, 1, "2026-05-31", "Paint").await;
    TestStanding::add(&site.pool, account(1)).await;
    let records = site.export(account(1)).await;
    let mut data = row(1, "2026-05-31", json!("Paint"));
    data["project"] = json!(project);
    assert_eq!(records[1]["kind"], "fund_entry");
    assert_eq!(records[1]["data"], data);
    site.erase(1).await;
    let kept =
        "SELECT count(*) FROM projects.fund_entries WHERE words = 'Paint' AND written_by IS NULL";
    assert_eq!(site.count(kept).await, 1);
}
