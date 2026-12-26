//! Reports, the queue and the case read.

use crate::common;

use axum::http::StatusCode;
use common::{
    MODERATOR, Site, account, decide_complaint, guideline, hex, illegal, post, removal,
    reversal_removing, send_complaint_decision, unhex,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_moderation::{ContactRetention, clear_contacts_now};
use ws_protocol::AccountId;

#[sqlx::test(migrations = false)]
async fn reports_of_a_post_gather_in_one_open_case_and_a_reporter_converges(pool: PgPool) {
    let site = Site::start(pool).await;
    let (first, second) = (post("first"), post("second"));
    site.publish(first, account(1)).await;
    site.publish(second, account(1)).await;
    let (status, ada) = site.report(account(10), &guideline(first)).await;
    assert_eq!(status, StatusCode::CREATED, "{ada}");
    assert_eq!(
        ada.as_object()
            .map(|o| o.keys().cloned().collect::<Vec<_>>()),
        Some(vec!["received_at".to_owned(), "report_id".to_owned()])
    );
    let (status, bob) = site.report(account(11), &illegal(first)).await;
    assert_eq!(status, StatusCode::CREATED, "{bob}");
    assert_ne!(bob["report_id"], ada["report_id"]);
    // Ada again, with another body: her first report, unchanged.
    assert_eq!(
        site.report(account(10), &illegal(first)).await,
        (StatusCode::OK, ada.clone())
    );
    // Two reports of the second post at the same moment.
    let body = guideline(second);
    let (c, d) = tokio::join!(
        site.report(account(12), &body),
        site.report(account(13), &body),
    );
    assert_eq!((c.0, d.0), (StatusCode::CREATED, StatusCode::CREATED));
    let summary: Vec<(Value, Value, Value)> = site
        .queue()
        .await
        .into_iter()
        .map(|case| {
            (
                case["content"]["post_id"].clone(),
                case["report_count"].clone(),
                case["illegal"].clone(),
            )
        })
        .collect();
    assert_eq!(
        summary,
        [
            (json!(first.to_text()), json!(2), json!(true)),
            (json!(second.to_text()), json!(2), json!(false)),
        ]
    );
}

#[sqlx::test(migrations = false)]
async fn a_report_that_breaks_a_rule_is_refused_and_its_edges_pass(pool: PgPool) {
    let site = Site::start(pool).await;
    let published = post("published");
    site.publish(published, account(1)).await;
    let with = |change: Value| {
        let mut body = illegal(published);
        for (key, value) in change.as_object().into_iter().flatten() {
            match value {
                Value::Null => body.as_object_mut().map(|o| o.remove(key)),
                _ => body
                    .as_object_mut()
                    .map(|o| o.insert(key.clone(), value.clone())),
            };
        }
        body
    };
    let csam = json!({"category": "child_sexual_abuse", "name": null, "email": null});
    let guideline = json!({"ground": "guideline", "good_faith": null, "name": null, "email": null});
    // A label, the body, and the status, code and pointer of the answer.
    type Case<'a> = (&'a str, Value, StatusCode, Option<&'a str>, Option<&'a str>);
    let cases: Vec<Case> = vec![
        (
            "not an object",
            json!([1]),
            StatusCode::BAD_REQUEST,
            Some("malformed"),
            None,
        ),
        (
            "unknown member",
            with(json!({"extra": 1})),
            StatusCode::BAD_REQUEST,
            Some("malformed"),
            None,
        ),
        (
            "unknown category",
            with(json!({"category": "rude"})),
            StatusCode::BAD_REQUEST,
            Some("malformed"),
            None,
        ),
        (
            "post id not hex",
            with(json!({"post_id": "zz"})),
            StatusCode::BAD_REQUEST,
            Some("malformed"),
            None,
        ),
        (
            "comment id not hex",
            with(json!({"comment_id": "zz"})),
            StatusCode::BAD_REQUEST,
            Some("malformed"),
            None,
        ),
        (
            "post not published",
            with(json!({"post_id": post("never").to_text()})),
            StatusCode::NOT_FOUND,
            Some("post_not_found"),
            None,
        ),
        (
            "empty explanation",
            with(json!({"explanation": " \n "})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/explanation"),
        ),
        (
            "explanation of 2001",
            with(json!({"explanation": "a".repeat(2001)})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/explanation"),
        ),
        (
            "control character",
            with(json!({"explanation": "a\u{7}b"})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/explanation"),
        ),
        (
            "no good faith",
            with(json!({"good_faith": null})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/good_faith"),
        ),
        (
            "good faith false",
            with(json!({"good_faith": false})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/good_faith"),
        ),
        (
            "good faith on guideline",
            with(json!({"ground": "guideline", "name": null, "email": null})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/good_faith"),
        ),
        (
            "no name",
            with(json!({"name": null})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/name"),
        ),
        (
            "name of two lines",
            with(json!({"name": "Rowan\nReporter"})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/name"),
        ),
        (
            "name with a line separator",
            with(json!({"name": "Rowan\u{2028}Reporter"})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/name"),
        ),
        (
            "name of 201",
            with(json!({"name": "n".repeat(201)})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/name"),
        ),
        (
            "no email",
            with(json!({"email": null})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/email"),
        ),
        (
            "two at signs",
            with(json!({"email": "a@b@c"})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/email"),
        ),
        (
            "nothing after at",
            with(json!({"email": "a@"})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/email"),
        ),
        (
            "name on csam",
            with(json!({"category": "child_sexual_abuse"})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/name"),
        ),
        (
            "name on guideline",
            with(json!({"ground": "guideline", "good_faith": null})),
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_report"),
            Some("/name"),
        ),
        (
            "explanation of 2000",
            with(json!({"explanation": "ä".repeat(2000)})),
            StatusCode::CREATED,
            None,
            None,
        ),
        (
            "csam without a name",
            with(csam),
            StatusCode::CREATED,
            None,
            None,
        ),
        (
            "guideline",
            with(guideline),
            StatusCode::CREATED,
            None,
            None,
        ),
    ];
    let mut seed = 20;
    for (label, body, status, code, pointer) in cases {
        seed += 1;
        let (got, answer) = site.report(account(seed), &body).await;
        assert_eq!(got, status, "{label}: {answer}");
        assert_eq!(answer["code"].as_str(), code, "{label}: {answer}");
        assert_eq!(answer["pointer"].as_str(), pointer, "{label}: {answer}");
    }
    sqlx::query("INSERT INTO test_identity.deleted (account) VALUES ($1)")
        .bind(&account(2).as_bytes()[..])
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let (got, answer) = site.report(account(2), &illegal(published)).await;
    assert_eq!(
        (got, &answer["code"]),
        (StatusCode::GONE, &json!("account_deleted"))
    );
}

#[sqlx::test(migrations = false)]
async fn the_queue_puts_urgent_then_illegal_first_and_a_new_case_disturbs_no_pass(pool: PgPool) {
    let site = Site::start(pool).await;
    let urgent = |id, category: &str| {
        let mut body = guideline(id);
        body["category"] = json!(category);
        body
    };
    // In turns, so one page ends among the illegal ones and one among the
    // others.
    let (mut first, mut second, mut third) = (Vec::new(), Vec::new(), Vec::new());
    for i in 0..102 {
        let id = post(&format!("post {i}"));
        site.publish(id, account(1)).await;
        let (body, list) = match i % 6 {
            0 | 3 => (guideline(id), &mut third),
            1 | 4 => (illegal(id), &mut second),
            2 => (urgent(id, "self_harm"), &mut first),
            _ => (urgent(id, "child_sexual_abuse"), &mut first),
        };
        site.report(account(10), &body).await;
        list.push(json!(id.to_text()));
    }
    // Later reports make the oldest case urgent.
    for (by, category) in [(11, "violence_or_threat"), (12, "spam")] {
        let body = urgent(post("post 0"), category);
        site.report(account(by), &body).await;
    }
    first.insert(0, third.remove(0));
    second.append(&mut third);

    let ids = |cases: Vec<Value>| -> Vec<Value> {
        let id = |case: &Value| case["content"]["post_id"].clone();
        cases.iter().map(id).collect()
    };
    let from = |cursor: &Value| {
        let cursor = cursor.as_str().unwrap_or_default();
        site.queue_from(format!("/moderation/cases?cursor={cursor}"))
    };
    let (_, page) = site.staff_get("/moderation/cases", "staff moderate").await;
    assert_eq!(
        json!([
            page["open_count"],
            page["urgent_count"],
            page["cases"][0]["categories"]
        ]),
        json!([102, 35, ["violence_or_threat", "spam"]])
    );
    // An urgent case arrives while a moderator reads the first page.
    let id = post("new");
    site.publish(id, account(1)).await;
    site.report(account(10), &urgent(id, "self_harm")).await;
    let mut pass = ids(page["cases"].as_array().cloned().unwrap_or_default());
    pass.extend(ids(from(&page["next_cursor"]).await));
    assert_eq!(pass, [first, second.clone()].concat());
    // However many are urgent, one read reaches the others.
    assert_eq!(ids(from(&page["after_urgent"]).await), second);
    for (signature, status, code) in [
        ("staff none", StatusCode::FORBIDDEN, "missing_permission"),
        (
            &*format!("test {}", hex(account(10).as_bytes())),
            StatusCode::UNAUTHORIZED,
            "not_staff",
        ),
    ] {
        let (got, answer) = site.staff_get("/moderation/cases", signature).await;
        assert_eq!(
            (got, answer["code"].as_str()),
            (status, Some(code)),
            "{signature}"
        );
    }
    let (got, answer) = site
        .staff_get(
            "/moderation/cases?cursor=7fffffffffffffff0002ffffffffffffffff",
            "staff moderate",
        )
        .await;
    assert_eq!(
        (got, answer["code"].as_str()),
        (StatusCode::BAD_REQUEST, Some("invalid_cursor"))
    );
}

#[sqlx::test(migrations = false)]
async fn a_case_read_shows_the_notice_never_the_reporter_and_writes_the_log(pool: PgPool) {
    let site = Site::start(pool).await;
    let reported = post("reported");
    let (author, reporter) = (account(1), account(10));
    site.publish(reported, author).await;
    site.report(reporter, &illegal(reported)).await;
    site.report(account(11), &guideline(reported)).await;
    let case_id = site.queue().await[0]["case_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    let path = format!("/moderation/cases/{case_id}");
    let comment_path = format!("{path}/comment");
    let post_path = format!("{path}/post");
    // Nobody but staff with `moderate` reads it or the content it names,
    // and a refused read logs nothing.
    for read in [&path, &comment_path, &post_path] {
        for (signature, status) in [
            ("staff none", StatusCode::FORBIDDEN),
            (
                &*format!("test {}", hex(reporter.as_bytes())),
                StatusCode::UNAUTHORIZED,
            ),
            (
                &*format!("test {}", hex(author.as_bytes())),
                StatusCode::UNAUTHORIZED,
            ),
        ] {
            assert_eq!(
                site.staff_get(read, signature).await.0,
                status,
                "{read} {signature}"
            );
        }
    }
    let unknown = format!("/moderation/cases/{}", hex(&[7; 16]));
    for (read, status, code) in [
        (unknown.clone(), StatusCode::NOT_FOUND, "case_not_found"),
        (
            format!("{unknown}/comment"),
            StatusCode::NOT_FOUND,
            "case_not_found",
        ),
        // A case of a post names no comment.
        (comment_path, StatusCode::NOT_FOUND, "comment_not_found"),
        (
            "/moderation/cases/07/comment".to_owned(),
            StatusCode::BAD_REQUEST,
            "malformed",
        ),
    ] {
        let (got, answer) = site.staff_get(&read, "staff moderate").await;
        assert_eq!(
            (got, answer["code"].as_str()),
            (status, Some(code)),
            "{read}"
        );
    }
    assert_eq!(site.logged().await, []);

    let (status, case) = site.staff_get(&path, "staff moderate").await;
    assert_eq!(status, StatusCode::OK, "{case}");
    assert_eq!(case["read_by_other"], Value::Null);
    assert_eq!(
        (&case["content"], &case["state"]),
        (
            &json!({"kind": "post", "author": hex(author.as_bytes()), "post_id": reported.to_text()}),
            &json!("open")
        )
    );
    let reports: Vec<Value> = case["reports"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|report| {
            json!([
                report["category"],
                report["ground"],
                report["explanation"],
                report["contact"]
            ])
        })
        .collect();
    assert_eq!(
        reports,
        [
            json!(["hate", "illegal", "Calls for violence against a group.",
                   {"name": "Rowan Reporter", "email": "rowan@example.org"}]),
            json!([
                "spam",
                "guideline",
                "Sells the same thing ten times a day.",
                null
            ]),
        ]
    );
    let text = case.to_string();
    for who in [reporter, account(11)] {
        assert!(!text.contains(&hex(who.as_bytes())), "{text}");
    }
    assert_eq!(
        site.logged().await,
        [(
            MODERATOR.to_vec(),
            "case_read".to_owned(),
            unhex(&case_id).unwrap_or_default()
        )]
    );
    // The next moderator learns who has the case open, and reads it all the same.
    let (status, case) = site.staff_get(&path, "staff second").await;
    assert_eq!(
        (status, &case["read_by_other"]),
        (
            StatusCode::OK,
            &json!({"staff": hex(&MODERATOR), "read_at": 240})
        )
    );
}

/// The report keeps its contact data while its case is open, while the last
/// decision, of the case or of a complaint, is within the time, and while a
/// complaint is open. Then only the name and the email address go.
#[sqlx::test(migrations = false)]
async fn a_reporters_contact_data_goes_once_nobody_can_contest_the_decision(pool: PgPool) {
    let site = Site::start(pool).await;
    let (reporter, reported) = (account(10), post("reported"));
    site.publish(reported, account(1)).await;
    let (_, report) = site.report(reporter, &illegal(reported)).await;
    let case_id = site.first_case().await;
    let read = async || {
        let path = format!("/moderation/cases/{case_id}");
        let (_, mut case) = site.staff_get(&path, "staff moderate").await;
        let mut report = case["reports"][0].take();
        // It goes with the decision, whatever becomes of the contact data.
        report.as_object_mut().map(|r| r.remove("reporter_record"));
        report
    };
    let before = read().await;
    // Moves the decision of `table` to `days` ago.
    let decided = async |table: &str, days: i64| {
        sqlx::query(sqlx::AssertSqlSafe(format!(
            "UPDATE moderation.{table}
             SET decided_at = floor(extract(epoch FROM now()))::bigint - $1 * 86400"
        )))
        .bind(days)
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    };
    let kept = async |why: &str| {
        assert_eq!(clear_contacts_now(&site.state).await, Ok(0), "{why}");
        assert_eq!(read().await, before, "{why}");
    };

    kept("an open case").await;
    site.decide(&case_id, "staff moderate", &removal()).await;
    decided("decisions", 183).await;
    kept("a decision within the time").await;
    decided("decisions", 185).await;
    let body = json!({"report_id": report["report_id"], "explanation": "Too little."});
    let (_, complaint) = site.complain(reporter, &body).await;
    kept("an open complaint").await;
    let id = complaint["complaint_id"].as_str().unwrap_or_default();
    decide_complaint(&site, id, "staff moderate", "upheld", "It stands.").await;
    decided("complaints", 183).await;
    kept("a complaint decided within the time").await;
    decided("complaints", 185).await;
    let longer = ContactRetention::from_days(186).unwrap_or_default();
    let state = site.state.clone().with_extension(longer);
    assert_eq!(clear_contacts_now(&state).await, Ok(0), "a longer setting");

    assert_eq!(clear_contacts_now(&site.state).await, Ok(1));
    let mut cleared = before.clone();
    cleared["contact"] = Value::Null;
    assert_eq!(read().await, cleared);
}

/// A reporter's complaint can bring a removal in a case of its own, which
/// rests on that reporter's notice. The author's complaint against it holds
/// the contact data too.
#[sqlx::test(migrations = false)]
async fn a_complaint_against_a_reversals_removal_keeps_the_contact_data(pool: PgPool) {
    let site = Site::start(pool).await;
    let (author, reporter, reported) = (account(1), account(10), post("reported"));
    site.publish(reported, author).await;
    let (_, report) = site.report(reporter, &illegal(reported)).await;
    let case_id = site.first_case().await;
    let fine = json!({"outcome": "no_action", "explanation": "Satire."});
    site.decide(&case_id, "staff moderate", &fine).await;
    let complain = async |by: AccountId, body: Value| {
        let (_, complaint) = site.complain(by, &body).await;
        complaint["complaint_id"].as_str().map(str::to_owned)
    };
    let body = json!({"report_id": report["report_id"], "explanation": "Too little."});
    let first = complain(reporter, body).await.unwrap_or_default();
    let (_, reversed) =
        send_complaint_decision(&site, &first, "staff second", &reversal_removing()).await;
    let body = json!({"case_id": reversed["removal_case_id"], "explanation": "It is satire."});
    let second = complain(author, body).await.unwrap_or_default();
    let long_ago = async || {
        for table in ["decisions", "complaints"] {
            sqlx::query(sqlx::AssertSqlSafe(format!(
                "UPDATE moderation.{table} SET decided_at = 0 WHERE decided_at IS NOT NULL"
            )))
            .execute(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        }
    };

    long_ago().await;
    assert_eq!(clear_contacts_now(&site.state).await, Ok(0), "it is open");
    decide_complaint(&site, &second, "staff moderate", "upheld", "It stands.").await;
    assert_eq!(clear_contacts_now(&site.state).await, Ok(0), "just decided");
    long_ago().await;
    assert_eq!(clear_contacts_now(&site.state).await, Ok(1));
}
