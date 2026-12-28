//! Decisions of cases, and what races them.

use crate::common;

use axum::http::StatusCode;
use common::site::lock_waiters;
use common::{
    MODERATOR, Site, account, delisting, export, guideline, hex, illegal, of_comment, own_reports,
    post, removal, statements, unhex,
};
use serde_json::{Value, json};
use sqlx::PgPool;

#[sqlx::test(migrations = false)]
async fn a_decision_closes_its_case_once_withholds_the_post_and_logs(pool: PgPool) {
    let site = Site::start(pool).await;
    let (reported, author) = (post("reported"), account(1));
    site.publish(reported, author).await;
    site.report(account(10), &illegal(reported)).await;
    let case_id = site.first_case().await;
    // Refused callers change nothing, also one the log refuses as revoked
    // after the request was accepted.
    for (signature, status) in [
        ("staff none", StatusCode::FORBIDDEN),
        ("staff revoked", StatusCode::UNAUTHORIZED),
        (
            &*format!("test {}", hex(author.as_bytes())),
            StatusCode::UNAUTHORIZED,
        ),
    ] {
        let (got, answer) = site.decide(&case_id, signature, &delisting()).await;
        assert_eq!(got, status, "{signature}: {answer}");
    }
    assert_eq!(site.queue().await.len(), 1);
    assert_eq!((site.events().await, site.logged().await), (vec![], vec![]));
    assert_eq!(site.withheld(reported).await, None);
    // A decision that does not commit lists nothing.
    assert_eq!(site.delisted().await, Vec::<Vec<u8>>::new());

    let (status, decided) = site.decide(&case_id, "staff moderate", &delisting()).await;
    assert_eq!(status, StatusCode::CREATED, "{decided}");
    let decided_at = decided["decided_at"].clone();
    assert!(decided_at.as_i64().is_some_and(|at| at > 0), "{decided}");
    assert_eq!(
        decided,
        json!({"outcome": "removed", "ground": "illegal",
               "law": "Section 130 of the Criminal Code", "rule": null, "delist_media": true,
               "terrorist": false, "withheld": true, "explanation": "The post calls for violence against a group.",
               "started_by": "report", "automated": false, "reach": "platform",
               "ends_at": null, "staff": hex(&MODERATOR), "decided_at": decided_at})
    );
    // The same decision again converges; any other is refused.
    let (status, again) = site.decide(&case_id, "staff moderate", &delisting()).await;
    assert_eq!((status, &again), (StatusCode::OK, &decided));
    let no_action = json!({"outcome": "no_action", "explanation": "Satire."});
    for (signature, body) in [
        ("staff moderate", &no_action),
        ("staff moderate", &removal()),
        ("staff second", &delisting()),
    ] {
        let (status, answer) = site.decide(&case_id, signature, body).await;
        assert_eq!(
            (status, answer["code"].as_str()),
            (StatusCode::CONFLICT, Some("case_closed")),
            "{signature}"
        );
    }
    assert!(site.queue().await.is_empty());
    // The decision listed the post's media on its own transaction, once.
    assert_eq!(site.delisted().await, [reported.to_bytes().to_vec()]);
    let (_, case) = site
        .staff_get(&format!("/moderation/cases/{case_id}"), "staff moderate")
        .await;
    assert_eq!(
        (&case["state"], &case["decision"]),
        (&json!("closed"), &decided)
    );
    let case_bytes = unhex(&case_id).unwrap_or_default();
    // The answer came after the post was withheld, so a report of it is
    // refused as of any post that is not published.
    assert_eq!(site.withheld(reported).await, Some(case_bytes.clone()));
    let (status, refused) = site.report(account(11), &guideline(reported)).await;
    assert_eq!(
        (status, refused["code"].as_str()),
        (StatusCode::NOT_FOUND, Some("post_not_found"))
    );
    assert_eq!(
        site.logged().await,
        [
            (
                MODERATOR.to_vec(),
                "case_decide".to_owned(),
                case_bytes.clone()
            ),
            (
                MODERATOR.to_vec(),
                "media_delist".to_owned(),
                case_bytes.clone()
            ),
            (MODERATOR.to_vec(), "case_read".to_owned(), case_bytes),
        ]
    );
    assert_eq!(
        site.events().await,
        [json!({"case_id": case_id, "post_id": reported.to_text(),
                "account": hex(author.as_bytes()), "delist_media": true})]
    );

    // A removal of a post that its author deleted after the report still
    // decides the case, but withholds, tells and lists nothing.
    let gone = post("gone");
    site.publish(gone, author).await;
    site.report(account(10), &illegal(gone)).await;
    let gone_case = site.first_case().await;
    sqlx::query("DELETE FROM test_posts.posts WHERE post_id = $1")
        .bind(&gone.to_bytes()[..])
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let (status, decided) = site
        .decide(&gone_case, "staff moderate", &delisting())
        .await;
    assert_eq!(
        (status, &decided["delist_media"], &decided["withheld"]),
        (StatusCode::CREATED, &json!(true), &json!(false)),
        "{decided}"
    );
    let logged: Vec<_> = site.logged().await.into_iter().skip(3).collect();
    assert_eq!(site.events().await.len(), 1);
    assert_eq!(site.delisted().await.len(), 1);
    assert_eq!(
        logged,
        [(
            MODERATOR.to_vec(),
            "case_decide".to_owned(),
            unhex(&gone_case).unwrap_or_default()
        )]
    );
}

#[sqlx::test(migrations = false)]
async fn a_decision_that_breaks_a_rule_is_refused_and_its_edges_pass(pool: PgPool) {
    let site = Site::start(pool).await;
    let with = |change: Value| {
        let mut body = removal();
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
    let by_rule = json!({"ground": "guideline", "law": null, "rule": "spam"});
    let none = json!({"outcome": "no_action", "ground": null, "law": null});
    // A label, the body, and the status, code and pointer of the answer.
    type Case<'a> = (&'a str, Value, StatusCode, Option<&'a str>, Option<&'a str>);
    let invalid = StatusCode::UNPROCESSABLE_ENTITY;
    let cases: Vec<Case> = vec![
        (
            "unknown member",
            with(json!({"extra": 1})),
            StatusCode::BAD_REQUEST,
            Some("malformed"),
            None,
        ),
        (
            "unknown outcome",
            with(json!({"outcome": "ban"})),
            StatusCode::BAD_REQUEST,
            Some("malformed"),
            None,
        ),
        (
            "unknown rule",
            with(json!({"ground": "guideline", "law": null, "rule": "rude"})),
            StatusCode::BAD_REQUEST,
            Some("malformed"),
            None,
        ),
        (
            "empty explanation",
            with(json!({"explanation": " "})),
            invalid,
            Some("invalid_decision"),
            Some("/explanation"),
        ),
        (
            "explanation of 2001",
            with(json!({"explanation": "a".repeat(2001)})),
            invalid,
            Some("invalid_decision"),
            Some("/explanation"),
        ),
        (
            "no action with a ground",
            with(json!({"outcome": "no_action", "law": null})),
            invalid,
            Some("invalid_decision"),
            Some("/ground"),
        ),
        (
            "removal without a ground",
            with(json!({"ground": null})),
            invalid,
            Some("invalid_decision"),
            Some("/ground"),
        ),
        (
            "illegal without a law",
            with(json!({"law": null})),
            invalid,
            Some("invalid_decision"),
            Some("/law"),
        ),
        (
            "law of 201",
            with(json!({"law": "a".repeat(201)})),
            invalid,
            Some("invalid_decision"),
            Some("/law"),
        ),
        (
            "law on two lines",
            with(json!({"law": "a\nb"})),
            invalid,
            Some("invalid_decision"),
            Some("/law"),
        ),
        (
            "illegal with a rule",
            with(json!({"rule": "hate"})),
            invalid,
            Some("invalid_decision"),
            Some("/rule"),
        ),
        (
            "guideline with a law",
            with(json!({"ground": "guideline", "rule": "spam"})),
            invalid,
            Some("invalid_decision"),
            Some("/law"),
        ),
        (
            "guideline without a rule",
            with(json!({"ground": "guideline", "law": null})),
            invalid,
            Some("invalid_decision"),
            Some("/rule"),
        ),
        (
            "a topic of illegal content",
            with(json!({"outcome": "topic_removed", "topic": "music"})),
            invalid,
            Some("invalid_decision"),
            Some("/rule"),
        ),
        (
            "no topic",
            with(
                json!({"outcome": "topic_removed", "ground": "guideline", "law": null, "rule": "spam"}),
            ),
            invalid,
            Some("invalid_decision"),
            Some("/topic"),
        ),
        (
            "an id that is no place",
            with(
                json!({"outcome": "area_removed", "ground": "guideline", "law": null, "rule": "other",
                       "area": "q1"}),
            ),
            invalid,
            Some("invalid_decision"),
            Some("/area"),
        ),
        (
            "a mark by another rule",
            with(
                json!({"outcome": "marked_as_ad", "ground": "guideline", "law": null, "rule": "spam"}),
            ),
            invalid,
            Some("invalid_decision"),
            Some("/rule"),
        ),
        (
            "removal with a topic",
            with(json!({"topic": "music"})),
            invalid,
            Some("invalid_decision"),
            Some("/topic"),
        ),
        (
            "removal with a place",
            with(json!({"area": "de-sn"})),
            invalid,
            Some("invalid_decision"),
            Some("/area"),
        ),
        (
            "delist_media not a boolean",
            with(json!({"delist_media": "yes"})),
            StatusCode::BAD_REQUEST,
            Some("malformed"),
            None,
        ),
        (
            "guideline that delists media",
            with(json!({"ground": "guideline", "law": null, "rule": "spam", "delist_media": true})),
            invalid,
            Some("invalid_decision"),
            Some("/delist_media"),
        ),
        (
            "no action that delists media",
            with(
                json!({"outcome": "no_action", "ground": null, "law": null, "delist_media": true}),
            ),
            invalid,
            Some("invalid_decision"),
            Some("/delist_media"),
        ),
        (
            "guideline that is terrorist content",
            with(json!({"ground": "guideline", "law": null, "rule": "hate", "terrorist": true})),
            invalid,
            Some("invalid_decision"),
            Some("/terrorist"),
        ),
        (
            "a field of a post",
            with(json!({"fields": ["bio"]})),
            invalid,
            Some("invalid_decision"),
            Some("/fields"),
        ),
        (
            "unknown case",
            removal(),
            StatusCode::NOT_FOUND,
            Some("case_not_found"),
            None,
        ),
        (
            "explanation of 2000 and law of 200",
            with(json!({"explanation": "ä".repeat(2000), "law": "§".repeat(200)})),
            StatusCode::CREATED,
            None,
            None,
        ),
        ("guideline", with(by_rule), StatusCode::CREATED, None, None),
        (
            "illegal that delists media",
            delisting(),
            StatusCode::CREATED,
            None,
            None,
        ),
        ("no action", with(none), StatusCode::CREATED, None, None),
    ];
    for (i, (label, body, status, code, pointer)) in cases.into_iter().enumerate() {
        let reported = post(&format!("post {i}"));
        site.publish(reported, account(1)).await;
        site.report(account(10), &guideline(reported)).await;
        let case_id = match code {
            Some("case_not_found") => hex(&[7; 16]),
            _ => site.first_case().await,
        };
        let (got, answer) = site.decide(&case_id, "staff moderate", &body).await;
        assert_eq!(got, status, "{label}: {answer}");
        assert_eq!(answer["code"].as_str(), code, "{label}: {answer}");
        assert_eq!(answer["pointer"].as_str(), pointer, "{label}: {answer}");
        if status != StatusCode::CREATED {
            // Close the case, so the next case is first in the queue.
            let none = json!({"outcome": "no_action", "explanation": "Fine."});
            site.decide(&site.first_case().await, "staff moderate", &none)
                .await;
        }
    }
}

/// Both decisions start while the staff log is locked, so the first holds
/// its case row until the second asks for it.
#[sqlx::test(migrations = false)]
async fn two_decisions_of_a_case_at_once_leave_one(pool: PgPool) {
    let site = Site::start(pool).await;
    let reported = post("reported");
    site.publish(reported, account(1)).await;
    site.report(account(10), &illegal(reported)).await;
    let case_id = site.first_case().await;
    let (removed, no_action) = (
        removal(),
        json!({"outcome": "no_action", "explanation": "Satire."}),
    );
    let mut holder = site
        .pool
        .begin()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("LOCK TABLE test_staff.log IN EXCLUSIVE MODE")
        .execute(&mut *holder)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let release = async {
        lock_waiters(&site.pool, 2).await;
        holder.commit().await.unwrap_or_else(|err| panic!("{err}"));
    };
    let ((first, _), (second, _), ()) = tokio::join!(
        site.decide(&case_id, "staff moderate", &removed),
        site.decide(&case_id, "staff second", &no_action),
        release,
    );
    let mut statuses = [first, second];
    statuses.sort();
    assert_eq!(statuses, [StatusCode::CREATED, StatusCode::CONFLICT]);
    let rows: i64 = sqlx::query_scalar("SELECT count(*) FROM moderation.decisions")
        .fetch_one(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(rows, 1);
    assert_eq!(site.logged().await.len(), 1);
    let removal_stood = first == StatusCode::CREATED;
    assert_eq!(site.events().await.len(), usize::from(removal_stood));
}

/// A report and a removal of its case at the same moment both end, in
/// either order, because both take the post or the comment before the case
/// row, and a report that loses to the removal opens no case for what is
/// withheld.
/// The first to start waits on a lock held here, the reporter's standing
/// or the staff log, holding what it took before, until the second waits
/// too. A report of a comment holds none of the removal's locks while it
/// waits for the standing, so there only the removal comes first.
#[sqlx::test(migrations = false)]
async fn a_report_and_a_decision_of_its_case_at_once_both_end(pool: PgPool) {
    let site = Site::start(pool).await;
    let reporter = account(11);
    let (created, gone) = (StatusCode::CREATED, StatusCode::NOT_FOUND);
    for (label, report_first, expected) in [
        ("the report of a post first", true, [created, created]),
        ("the removal of a post first", false, [gone, created]),
        ("the removal of a comment first", false, [gone, created]),
    ] {
        let reported = post(label);
        site.publish(reported, account(1)).await;
        let (mut first, mut second) = (illegal(reported), guideline(reported));
        if label.contains("comment") {
            let comment = site.comment("reported", reported, account(2)).await;
            first = of_comment(first, comment);
            second = of_comment(second, comment);
        }
        site.report(account(10), &first).await;
        let case_id = site.first_case().await;
        let mut holder = site.pool.begin().await.unwrap_or_else(|e| panic!("{e}"));
        let hold = match report_first {
            true => sqlx::query("SELECT pg_advisory_xact_lock(hashtext(encode($1, 'hex')))")
                .bind(&reporter.as_bytes()[..]),
            false => sqlx::query("LOCK TABLE test_staff.log IN EXCLUSIVE MODE"),
        };
        hold.execute(&mut *holder)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        let report = async {
            if !report_first {
                lock_waiters(&site.pool, 1).await;
            }
            site.report(reporter, &second).await.0
        };
        let decision = async {
            if report_first {
                lock_waiters(&site.pool, 1).await;
            }
            site.decide(&case_id, "staff moderate", &removal()).await.0
        };
        let release = async {
            lock_waiters(&site.pool, 2).await;
            holder.commit().await.unwrap_or_else(|e| panic!("{e}"));
        };
        let (reported, decided, ()) = tokio::join!(report, decision, release);
        assert_eq!([reported, decided], expected, "{label}");
        assert_eq!(site.queue().await, Vec::<Value>::new(), "{label}");
    }
}

/// Only what the module alone decides: a report outcome on an appeal case
/// and the reverse get `invalid_decision`; the staff log entry of an
/// appeal decision holds no text. The whole path through the real comments
/// module is in `bins/ws-api/tests/appeals.rs`.
#[sqlx::test(migrations = false)]
async fn report_and_appeal_outcomes_are_refused_on_the_wrong_family_of_case(pool: PgPool) {
    let site = Site::start(pool).await;
    let (author, writer) = (account(1), account(20));
    let posted = post("post for family");
    site.publish(posted, author).await;
    let comment_id = site.comment("held", posted, writer).await;

    // An appeal case refuses report outcomes.
    let (_, received) = site.appeal(writer, &comment_id).await;
    let appeal_case = received["case_id"].as_str().unwrap_or_default().to_owned();
    for body in [
        json!({"outcome": "no_action", "explanation": "Fine."}),
        json!({"outcome": "removed", "ground": "guideline", "rule": "harassment", "explanation": "Bad."}),
    ] {
        let (status, answer) = site.decide(&appeal_case, "staff moderate", &body).await;
        assert_eq!(
            (status, answer["code"].as_str()),
            (StatusCode::UNPROCESSABLE_ENTITY, Some("invalid_decision"))
        );
    }

    // Decide the appeal; the staff log entry holds no text.
    let rejected = json!({"outcome": "appeal_rejected", "explanation": "The reviewer was right."});
    let (status, _) = site.decide(&appeal_case, "staff moderate", &rejected).await;
    assert_eq!(status, StatusCode::CREATED);

    // A report case refuses appeal outcomes.
    let other = post("other");
    site.publish(other, author).await;
    site.report(account(10), &guideline(other)).await;
    let report_case = site.first_case().await;
    for body in [
        json!({"outcome": "appeal_upheld", "explanation": "Wrong."}),
        json!({"outcome": "appeal_rejected", "explanation": "Also wrong."}),
    ] {
        let (status, answer) = site.decide(&report_case, "staff moderate", &body).await;
        assert_eq!(
            (status, answer["code"].as_str()),
            (StatusCode::UNPROCESSABLE_ENTITY, Some("invalid_decision"))
        );
    }
}

#[sqlx::test(migrations = false)]
async fn a_moderator_notes_that_the_police_were_told_and_only_staff_read_it(pool: PgPool) {
    let site = Site::start(pool).await;
    let (writer, reporter) = (account(1), account(2));
    site.publish(post("P"), writer).await;
    site.report(reporter, &illegal(post("P"))).await;
    let case_id = site.first_case().await;
    let path = format!("/moderation/cases/{case_id}/crime-reports");
    let note = async |signature: &str, body: &Value| {
        let body = body.to_string().into_bytes();
        site.send("POST", &path, signature, body).await
    };
    let body = json!({"authority": "Police of Example", "reference": null,
        "reported_at": 1_767_225_600, "sent": "The link and the words of the post."});
    let (status, first) = note("staff moderate", &body).await;
    assert_eq!(
        (status, &first["report"]),
        (StatusCode::CREATED, &body),
        "{first}"
    );
    let again = note("staff second", &body).await;
    assert_eq!(again, (StatusCode::OK, first.clone()));
    // The office gives its number later.
    let mut numbered = body.clone();
    numbered["reference"] = json!("Vg-17");
    let (_, second) = note("staff second", &numbered).await;
    let read = async || {
        let path = format!("/moderation/cases/{case_id}");
        site.staff_get(&path, "staff moderate").await.1
    };
    assert_eq!(read().await["crime_reports"], json!([first, second]));
    let logged = site.logged().await;
    let told: Vec<_> = logged
        .iter()
        .filter(|(_, action, _)| action == "crime_report")
        .collect();
    assert_eq!(told.len(), 2);
    assert_eq!(
        (&told[0].0[..], hex(&told[0].2)),
        (&MODERATOR[..], case_id.clone())
    );

    for (pointer, value) in [
        ("/authority", json!("")),
        ("/reference", json!("two\nlines")),
        ("/reported_at", json!(99_999_999_999_i64)),
        ("/sent", json!("x".repeat(2001))),
    ] {
        let mut wrong = body.clone();
        wrong[&pointer[1..]] = value;
        let (status, refused) = note("staff moderate", &wrong).await;
        assert_eq!(
            (status, &refused["pointer"]),
            (StatusCode::UNPROCESSABLE_ENTITY, &json!(pointer))
        );
    }

    // Neither of the two people learns of it, also once the case is decided.
    site.decide(&case_id, "staff moderate", &removal()).await;
    assert_eq!(read().await["crime_reports"][0], first);
    let told = json!([
        statements(&site, writer).await,
        export(&site, writer).await,
        own_reports(&site, reporter).await,
        export(&site, reporter).await,
        site.events().await,
    ]);
    let told = told.to_string();
    assert!(
        told.contains(&case_id) && !told.contains("Police"),
        "{told}"
    );
}
