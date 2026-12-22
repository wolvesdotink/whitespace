//! Reports without an account, and what their code reads.

mod common;

use axum::http::StatusCode;
use common::{Site, account, guideline, illegal, post, removal};
use serde_json::{Value, json};
use sqlx::PgPool;

/// Sends `body` to `/moderation/open-reports` and `path` below it.
async fn open(site: &Site, path: &str, body: &Value) -> (StatusCode, Value) {
    let path = format!("/moderation/open-reports{path}");
    site.send("POST", &path, "", body.to_string().into_bytes())
        .await
}

/// `report` with the request id of 32 bytes `seed`.
fn asked(mut report: Value, seed: u8) -> Value {
    report["request_id"] = json!(format!("{seed:02x}").repeat(32));
    report
}

#[sqlx::test(migrations = false)]
async fn a_report_without_an_account_is_read_with_its_code_alone(pool: PgPool) {
    let site = Site::start(pool).await;
    let reported = post("reported");
    site.publish(reported, account(1)).await;
    site.report(account(10), &guideline(reported)).await;
    let (status, sent) = open(&site, "", &asked(illegal(reported), 1)).await;
    assert_eq!(status, StatusCode::CREATED, "{sent}");
    let code = json!({"code": sent["code"]});
    // The derivation is a contract: another one would strand a lost answer.
    assert_eq!(sent["code"], "194103def6b777bfaf9bd08686e0ee53");
    let stored: String =
        sqlx::query_scalar("SELECT string_agg(r::text, '') FROM moderation.reports r")
            .fetch_one(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    for secret in [sent["code"].as_str().unwrap_or(""), &"01".repeat(32)] {
        assert!(!stored.contains(secret), "{stored}");
    }

    let mut entry = json!({"report_id": sent["report_id"], "received_at": sent["received_at"],
                           "post_id": reported.to_text(), "decision": null});
    let state = |entry: &Value| {
        json!({"reports": [entry], "comment_reports": [], "story_reports": [],
               "profile_reports": [], "organisation_reports": [], "next_cursor": null})
    };
    assert_eq!(
        open(&site, "/state", &code).await,
        (StatusCode::OK, state(&entry))
    );

    // Staff see that one of the two reports came without an account.
    let case_id = site.first_case().await;
    let path = format!("/moderation/cases/{case_id}");
    let (_, case) = site.staff_get(&path, "staff moderate").await;
    let without = |i: usize| case["reports"][i]["without_account"].clone();
    assert_eq!((without(0), without(1)), (json!(false), json!(true)));

    let (_, decided) = site.decide(&case_id, "staff moderate", &removal()).await;
    entry["decision"] = json!({"decided_at": decided["decided_at"], "outcome": "removed",
                               "ground": "illegal", "automated": false, "complaint": {"state": "by_contact"},
                               "reversed_at": null, "replaced_by": null});
    assert_eq!(open(&site, "/state", &code).await.1, state(&entry));

    // A repeat after a lost answer, now that the post is gone.
    assert_eq!(
        open(&site, "", &asked(illegal(reported), 1)).await,
        (StatusCode::OK, sent.clone())
    );
}

#[sqlx::test(migrations = false)]
async fn a_repeat_makes_one_report_and_one_case_also_at_the_same_moment(pool: PgPool) {
    let site = Site::start(pool).await;
    let (first, second) = (post("first"), post("second"));
    site.publish(first, account(1)).await;
    site.publish(second, account(1)).await;
    let (a, b) = (asked(guideline(first), 1), asked(guideline(second), 1));
    // Both find no earlier report, then wait for this lock to open a case.
    let mut lock = site
        .pool
        .begin()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    sqlx::raw_sql("LOCK TABLE moderation.cases IN SHARE MODE")
        .execute(&mut *lock)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let release = async {
        let waiting = "SELECT count(*) = 2 FROM pg_locks l JOIN pg_database d ON d.oid = l.database
                       WHERE d.datname = current_database() AND NOT l.granted";
        while !sqlx::query_scalar::<_, bool>(waiting)
            .fetch_one(&mut *lock)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
        {}
        lock.commit().await.unwrap_or_else(|err| panic!("{err}"));
    };
    let (a, b, ()) = tokio::join!(open(&site, "", &a), open(&site, "", &b), release);
    assert_eq!(a.1, b.1);
    assert_eq!(a.0.as_u16() + b.0.as_u16(), 401, "{a:?} {b:?}");
    let queue = site.queue().await;
    assert_eq!(queue.len(), 1, "{queue:?}");
    assert_eq!(queue[0]["report_count"], json!(1));
}

#[sqlx::test(migrations = false)]
async fn what_an_open_route_refuses(pool: PgPool) {
    let site = Site::start(pool).await;
    let published = post("published");
    site.publish(published, account(1)).await;
    let mut nameless = asked(illegal(published), 1);
    nameless["name"] = Value::Null;
    let unknown = json!({"code": "0".repeat(32)});
    for (path, body, status, code) in [
        ("", guideline(published), 400, "malformed"),
        ("", nameless, 422, "invalid_report"),
        ("/state", json!({"code": "zz"}), 400, "malformed"),
        ("/state", unknown, 404, "report_not_found"),
    ] {
        let (got, answer) = open(&site, path, &body).await;
        assert_eq!((got.as_u16(), &answer["code"]), (status, &json!(code)));
    }
    // Every character as two escapes is the longest way to write a report.
    let mut longest = asked(illegal(published), 1);
    longest["explanation"] = json!("\u{1f98a}".repeat(2000));
    longest["name"] = json!("\u{1f98a}".repeat(200));
    longest["email"] = json!(format!("{}@a", "\u{1f98a}".repeat(252)));
    let longest = longest.to_string().replace('\u{1f98a}', "\\ud83e\\udd8a");
    for (path, body, status) in [
        ("", longest, 201),
        ("", " ".repeat(33_000), 413),
        ("/state", " ".repeat(300), 413),
    ] {
        let path = format!("/moderation/open-reports{path}");
        let (got, _) = site.send("POST", &path, "", body.into_bytes()).await;
        assert_eq!(got.as_u16(), status);
    }
    let signed = asked(guideline(published), 1);
    let (status, _) = site.report(account(10), &signed).await;
    assert_eq!(status, StatusCode::BAD_REQUEST);
}
