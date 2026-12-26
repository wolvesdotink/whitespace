//! What an author and a reporter read of their own, the export and account
//! deletion.

use crate::common;

use axum::http::StatusCode;
use common::site::lock_waiters;
use common::{
    MODERATOR, Site, account, decide_complaint, delisting, export, guideline, hex, illegal,
    of_comment, own_list, possible, post, removal, reversal_removing, send_complaint_decision,
    statements,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_protocol::{AccountId, ContentId};

/// A deletion takes the account's report rows by report id, as a decision
/// takes a case's: it waits at the first one a decision holds, holding no
/// later one, so two deletions and two decisions never wait in a circle.
#[sqlx::test(migrations = false)]
async fn a_deletion_takes_report_rows_in_the_order_a_decision_does(pool: PgPool) {
    let site = Site::start(pool).await;
    let reporter = account(10);
    // The rows stand in the table in the order opposite to their ids.
    for n in (1..=3u8).rev() {
        let reported = post(&format!("post {n}"));
        site.publish(reported, account(1)).await;
        site.report(reporter, &guideline(reported)).await;
        sqlx::query(
            "UPDATE moderation.reports SET report_id = $1
             WHERE seq = (SELECT max(seq) FROM moderation.reports)",
        )
        .bind(&[n; 16][..])
        .execute(&site.pool)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    }
    // With statistics, as on a running hub, the planner reads the table in
    // its own order; without them it happens to sort the ids.
    sqlx::query("ANALYZE moderation.reports")
        .execute(&site.pool)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let mut decision = site.pool.begin().await.unwrap_or_else(|e| panic!("{e}"));
    sqlx::query("SELECT 1 FROM moderation.reports WHERE report_id = $1 FOR SHARE")
        .bind(&[1u8; 16][..])
        .execute(&mut *decision)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
    let later = async {
        lock_waiters(&site.pool, 1).await;
        let free: Vec<Vec<u8>> = sqlx::query_scalar(
            "SELECT report_id FROM moderation.reports WHERE report_id > $1
             FOR UPDATE SKIP LOCKED",
        )
        .bind(&[1u8; 16][..])
        .fetch_all(&site.pool)
        .await
        .unwrap_or_else(|e| panic!("{e}"));
        decision.commit().await.unwrap_or_else(|e| panic!("{e}"));
        free.len()
    };
    let ((), free) = tokio::join!(delete_account(&site, reporter), later);
    assert_eq!(free, 2, "the deletion held a later row while it waited");
}

#[sqlx::test(migrations = false)]
async fn an_author_reads_the_statement_of_each_removal_and_nothing_of_the_reports(pool: PgPool) {
    let site = Site::start(pool).await;
    let (author, reporter) = (account(1), account(10));
    let (removed, kept, gone) = (post("removed"), post("kept"), post("gone"));
    for post_id in [removed, kept, gone] {
        site.publish(post_id, author).await;
        site.report(reporter, &illegal(post_id)).await;
    }
    let mut cases = Vec::new();
    for _ in 0..3 {
        cases.push(site.first_case().await);
        let no_action = json!({"outcome": "no_action", "explanation": "Satire."});
        let body = match cases.len() {
            1 => delisting(),
            2 => no_action,
            _ => removal(),
        };
        if cases.len() == 3 {
            // The post is gone before the decision: it withholds nothing.
            sqlx::query("DELETE FROM test_posts.posts WHERE post_id = $1")
                .bind(&gone.to_bytes()[..])
                .execute(&site.pool)
                .await
                .unwrap_or_else(|err| panic!("{err}"));
        }
        let (status, decided) = site
            .decide(&cases[cases.len() - 1], "staff moderate", &body)
            .await;
        assert_eq!(status, StatusCode::CREATED, "{decided}");
    }
    let (logged, events) = (site.logged().await, site.events().await);

    let read = statements(&site, author).await;
    let decided_at = read[0]["decided_at"].clone();
    assert_eq!(
        read,
        [json!({"case_id": cases[0],
                "content": {"kind": "post", "author": hex(author.as_bytes()),
                            "post_id": removed.to_text()},
                "outcome": "removed", "reach": "platform", "ends_at": null,
                "decided_at": decided_at, "started_by": "report", "automated": false,
                "ground": "illegal", "law": "Section 130 of the Criminal Code", "rule": null,
                "explanation": "The post calls for violence against a group.",
                "media_delisted": true, "complaint": possible(), "reversed_at": null})]
    );
    // Nothing of the reports or the moderator: no reporter, name, address,
    // report text or category.
    let text = read[0].to_string();
    for needle in [
        hex(reporter.as_bytes()),
        hex(&MODERATOR),
        "Rowan".to_owned(),
        "rowan@example.org".to_owned(),
        "Calls for".to_owned(),
        "hate".to_owned(),
    ] {
        assert!(!text.contains(&needle), "{needle} in {text}");
    }
    // Nobody else reads them, the reporter included, and reading writes
    // nothing.
    assert_eq!(statements(&site, reporter).await, Vec::<Value>::new());
    assert_eq!(statements(&site, account(2)).await, Vec::<Value>::new());
    assert_eq!((site.logged().await, site.events().await), (logged, events));

    // Newest first in pages, with decisions of the same second by case id.
    for seed in 0..50 {
        let post_id = post(&format!("more {seed}"));
        site.publish(post_id, author).await;
        site.report(reporter, &guideline(post_id)).await;
        let rule = json!({"outcome": "removed", "ground": "guideline", "rule": "spam",
                          "explanation": "The same advert again."});
        site.decide(&site.first_case().await, "staff moderate", &rule)
            .await;
    }
    let read = statements(&site, author).await;
    let order: Vec<(i64, String)> = read
        .iter()
        .map(|s| {
            (
                s["decided_at"].as_i64().unwrap_or_default(),
                s["case_id"].to_string(),
            )
        })
        .collect();
    let mut sorted = order.clone();
    sorted.sort_by(|a, b| b.cmp(a));
    sorted.dedup();
    assert_eq!((read.len(), &order), (51, &sorted));
    // Each person's export holds the ones that person reads.
    assert_eq!(exported_statements(&site, author).await, read);
    assert_eq!(
        exported_statements(&site, reporter).await,
        Vec::<Value>::new()
    );
    let signature = format!("test {}", hex(author.as_bytes()));
    let (status, refused) = site
        .send(
            "GET",
            "/moderation/statements?cursor=00",
            &signature,
            Vec::new(),
        )
        .await;
    assert_eq!(
        (status, refused["code"].as_str()),
        (StatusCode::BAD_REQUEST, Some("invalid_cursor"))
    );
}

#[sqlx::test(migrations = false)]
async fn a_reporter_reads_each_own_report_with_its_case_decision_and_nothing_else(pool: PgPool) {
    let site = Site::start(pool).await;
    let (author, ada, bob) = (account(1), account(10), account(11));
    let (reported, other) = (post("reported"), post("other"));
    site.publish(reported, author).await;
    site.publish(other, author).await;
    let (_, first) = site.report(ada, &illegal(reported)).await;
    let (_, bobs) = site.report(bob, &guideline(reported)).await;
    // Ada again while the case is open: still one report of hers.
    site.report(ada, &guideline(reported)).await;
    let mine = |received: &Value, category: &str, post_id: ContentId, decision: Value| {
        json!({"report_id": received["report_id"], "received_at": received["received_at"],
               "category": category, "post_id": post_id.to_text(), "decision": decision})
    };
    assert_eq!(
        own_list(&site, ada, "reports").await,
        [mine(&first, "hate", reported, Value::Null)]
    );
    let no_action = json!({"outcome": "no_action", "explanation": "Satire, not a call."});
    let case_a = site.first_case().await;
    site.decide(&case_a, "staff moderate", &no_action).await;
    // A report after the decision opens a new case, and so does one of
    // another post; each is decided on its own.
    let (_, second) = site.report(ada, &guideline(reported)).await;
    let case_b = site.first_case().await;
    let rule = json!({"outcome": "removed", "ground": "guideline", "rule": "fraud",
                      "explanation": "You posted the same advert again."});
    site.decide(&case_b, "staff moderate", &rule).await;
    let (_, third) = site.report(ada, &illegal(other)).await;
    let (_, authors) = site.report(author, &guideline(other)).await;
    let case_c = site.first_case().await;
    site.decide(&case_c, "staff moderate", &delisting()).await;
    let (logged, events) = (site.logged().await, site.events().await);
    // Each decision tells each reporter of its case, once per report and
    // whatever the outcome, the author of the post as a reporter too; a
    // report in an earlier, closed case is not one of the later case.
    let report = |received: &Value| {
        received["report_id"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    let mut of_a = vec![(report(&first), ada), (report(&bobs), bob)];
    let mut of_c = vec![(report(&third), ada), (report(&authors), author)];
    of_a.sort();
    of_c.sort();
    let told = [of_a, vec![(report(&second), ada)], of_c].concat();
    assert_eq!(site.notices().await, told);

    // The order is the paging's, below: these may share a second.
    let by_id = |mut list: Vec<Value>| {
        list.sort_by_key(|r| r["report_id"].to_string());
        list
    };
    let read = by_id(own_list(&site, ada, "reports").await);
    assert!(read.iter().all(|r| r["decision"]["decided_at"].is_i64()));
    let decided_at = |of: &Value| {
        let entry = read.iter().find(|r| r["report_id"] == of["report_id"]);
        entry.map_or(Value::Null, |r| r["decision"]["decided_at"].clone())
    };
    let decided = |at: Value, outcome: &str, ground: Value| {
        json!({"decided_at": at, "outcome": outcome, "ground": ground,
               "automated": false, "complaint": possible(), "reversed_at": null,
               "replaced_by": null})
    };
    let expected = by_id(vec![
        mine(
            &third,
            "hate",
            other,
            decided(decided_at(&third), "removed", json!("illegal")),
        ),
        mine(
            &second,
            "spam",
            reported,
            decided(decided_at(&second), "removed", json!("guideline")),
        ),
        mine(
            &first,
            "hate",
            reported,
            decided(decided_at(&first), "no_action", Value::Null),
        ),
    ]);
    assert_eq!(read, expected);
    // Bob sees the decision of his case, on his own report alone.
    let no_action_at = decided_at(&first);
    assert_eq!(
        own_list(&site, bob, "reports").await,
        [mine(
            &bobs,
            "spam",
            reported,
            decided(no_action_at, "no_action", Value::Null)
        )]
    );
    // Nothing of the author, the other reports, the cases, the moderator,
    // the law, the rule, the explanations or the delisting, and nothing of
    // the reporter's own name and address.
    let text = serde_json::to_string(&read).unwrap_or_default();
    for needle in [
        hex(author.as_bytes()),
        bobs["report_id"].as_str().unwrap_or_default().to_owned(),
        case_a.clone(),
        case_b.clone(),
        case_c.clone(),
        hex(&MODERATOR),
        "Section 130".to_owned(),
        "fraud".to_owned(),
        "Satire".to_owned(),
        "advert".to_owned(),
        "violence".to_owned(),
        "delist".to_owned(),
        "Rowan".to_owned(),
        "rowan@example.org".to_owned(),
    ] {
        assert!(!text.contains(&needle), "{needle} in {text}");
    }
    // The author reads only their own report, anyone else nothing, and
    // reading writes nothing.
    let authors_read = own_list(&site, author, "reports").await;
    assert_eq!(
        authors_read.iter().map(report).collect::<Vec<_>>(),
        [report(&authors)]
    );
    assert_eq!(
        own_list(&site, account(2), "reports").await,
        Vec::<Value>::new()
    );
    assert_eq!((site.logged().await, site.events().await), (logged, events));
    assert_eq!(site.notices().await, told);

    // Newest first in pages, with reports of the same second by report id.
    for seed in 0..50 {
        let post_id = post(&format!("more {seed}"));
        site.publish(post_id, author).await;
        site.report(ada, &guideline(post_id)).await;
    }
    let read = own_list(&site, ada, "reports").await;
    let order: Vec<(i64, String)> = read
        .iter()
        .map(|r| {
            (
                r["received_at"].as_i64().unwrap_or_default(),
                r["report_id"].to_string(),
            )
        })
        .collect();
    let mut sorted = order.clone();
    sorted.sort_by(|a, b| b.cmp(a));
    sorted.dedup();
    assert_eq!((read.len(), &order), (53, &sorted));
}

#[sqlx::test(migrations = false)]
async fn the_export_holds_own_reports_and_a_deletion_keeps_them_without_the_account(pool: PgPool) {
    let site = Site::start(pool).await;
    let reported = post("reported");
    let (ada, bob) = (account(10), account(11));
    site.publish(reported, account(1)).await;
    let (_, received) = site.report(ada, &illegal(reported)).await;
    site.report(bob, &guideline(reported)).await;
    let case_id = site.first_case().await;
    let no_action = json!({"outcome": "no_action", "explanation": "Satire."});
    site.decide(&case_id, "staff moderate", &no_action).await;
    let complaint = json!({"report_id": received["report_id"], "explanation": "It is not satire."});
    let (_, lodged) = site.complain(ada, &complaint).await;

    let exported = export(&site, ada).await;
    assert_eq!(
        exported,
        [
            json!({"kind": "report", "data": {
                "report_id": received["report_id"], "received_at": received["received_at"],
                "post_id": reported.to_text(), "category": "hate", "ground": "illegal",
                "explanation": "Calls for violence against a group.",
                "name": "Rowan Reporter", "email": "rowan@example.org", "unfounded": null}}),
            json!({"kind": "complaint", "data": {
                "complaint_id": lodged["complaint_id"], "received_at": lodged["received_at"],
                "party": "reporter", "case_id": null, "report_id": received["report_id"],
                "explanation": "It is not satire.", "outcome": null, "reasons": null,
                "decided_at": null}}),
        ]
    );
    // Ada and Bob report another post, whose case is decided after the
    // deletion.
    let later = post("later");
    site.publish(later, account(1)).await;
    site.report(ada, &guideline(later)).await;
    let (_, bobs_later) = site.report(bob, &guideline(later)).await;

    delete_account(&site, ada).await;

    assert_eq!(export(&site, ada).await, Vec::<Value>::new());
    assert_eq!(own_list(&site, ada, "reports").await, Vec::<Value>::new());
    let linked: Vec<Option<Vec<u8>>> =
        sqlx::query_scalar("SELECT reporter FROM moderation.reports ORDER BY received_at, ground")
            .fetch_all(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(linked.iter().filter(|r| r.is_none()).count(), 2);
    // A decision after the deletion tells only the reporter who is left.
    let told = site.notices().await.len();
    site.decide(&site.first_case().await, "staff moderate", &no_action)
        .await;
    let later_report = bobs_later["report_id"].as_str().unwrap_or_default();
    assert_eq!(
        site.notices().await.split_off(told),
        [(later_report.to_owned(), bob)]
    );
    let complainants: Vec<Option<Vec<u8>>> =
        sqlx::query_scalar("SELECT complainant FROM moderation.complaints")
            .fetch_all(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(complainants, [None]);
    // A complaint of a deleted account publishes no event when decided.
    let adas_complaint = lodged["complaint_id"].as_str().unwrap_or_default();
    let (status, _) =
        decide_complaint(&site, adas_complaint, "staff moderate", "upheld", "Satire.").await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(
        site.complaint_notices().await,
        [],
        "a deleted complainant gets no event"
    );
    // A complaint after the deletion is refused, as a report is.
    let (status, refused) = site.complain(ada, &complaint).await;
    assert_eq!(
        (status, refused["code"].as_str()),
        (StatusCode::GONE, Some("account_deleted"))
    );
    // The case still holds both reports, the notice of the deleted
    // reporter and their complaint.
    let (_, case) = site
        .staff_get(&format!("/moderation/cases/{case_id}"), "staff moderate")
        .await;
    assert_eq!(case["reports"].as_array().map(Vec::len), Some(2));
    assert_eq!(case["reports"][0]["contact"]["email"], "rowan@example.org");
    assert_eq!(case["complaints"][0]["explanation"], "It is not satire.");
}

#[sqlx::test(migrations = false)]
async fn the_export_holds_own_appeals_with_their_decisions(pool: PgPool) {
    let site = Site::start(pool).await;
    let posted = post("a photo");
    let (writer, other) = (account(20), account(21));
    site.publish(posted, account(1)).await;
    let mut records = Vec::new();
    for (seed, rejected) in [("rejected", true), ("open", false)] {
        let comment = site.comment(seed, posted, writer).await;
        let (_, appeal) = site.appeal(writer, &comment).await;
        let mut data = json!({
            "case_id": appeal["case_id"], "received_at": appeal["received_at"],
            "comment_id": comment.to_text(), "post_id": posted.to_text(),
            "outcome": null, "explanation": null, "decided_at": null});
        if rejected {
            let body = json!({"outcome": "appeal_rejected", "explanation": "It is a threat."});
            let case_id = appeal["case_id"].as_str().unwrap_or_default();
            let (_, decision) = site.decide(case_id, "staff moderate", &body).await;
            data["outcome"] = json!("appeal_rejected");
            data["explanation"] = json!("It is a threat.");
            data["decided_at"] = decision["decided_at"].clone();
            assert!(data["decided_at"].is_i64(), "{decision}");
        }
        records.push(json!({"kind": "appeal", "data": data}));
    }
    // Neither another person's appeal nor a report's case is in it.
    let theirs = site.comment("theirs", posted, other).await;
    site.appeal(other, &theirs).await;
    let reported = site.comment("reported", posted, writer).await;
    site.report(other, &of_comment(guideline(posted), reported))
        .await;

    records.sort_by_key(|record| record["data"]["case_id"].to_string());
    let mut exported = export(&site, writer).await;
    exported.retain(|record| record["kind"] == "appeal");
    assert_eq!(exported, records);
}

/// The statements in `account`'s export.
async fn exported_statements(site: &Site, account: AccountId) -> Vec<Value> {
    let records = export(site, account).await.into_iter();
    records
        .filter(|record| record["kind"] == "statement")
        .map(|record| record["data"].clone())
        .collect()
}

/// How many rows of the module's tables, whatever the column, and how many
/// events hold the id of `account`.
async fn naming(site: &Site, account: AccountId) -> (i64, i64) {
    let id = hex(account.as_bytes());
    let tables: Vec<String> = sqlx::query_scalar(
        "SELECT table_name::text FROM information_schema.tables WHERE table_schema = 'moderation'",
    )
    .fetch_all(&site.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    let mut rows = 0;
    for table in tables {
        let sql =
            format!("SELECT count(*) FROM moderation.{table} t WHERE position($1 IN t::text) > 0");
        rows += sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(sql))
            .bind(&id)
            .fetch_one(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }
    let events = sqlx::query_scalar(
        "SELECT count(*) FROM ws_core.events WHERE position($1 IN payload::text) > 0",
    )
    .bind(&id)
    .fetch_one(&site.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    (rows, events)
}

/// Sends `report` as `reporter`, decides no action and complains: the
/// complaint id.
async fn contested(site: &Site, reporter: AccountId, report: &Value) -> String {
    let (_, received) = site.report(reporter, report).await;
    let no_action = json!({"outcome": "no_action", "explanation": "Satire."});
    site.decide(&site.first_case().await, "staff moderate", &no_action)
        .await;
    let body = json!({"report_id": received["report_id"], "explanation": "It is not."});
    let (_, lodged) = site.complain(reporter, &body).await;
    lodged["complaint_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

/// The stand-in posts and comments outlive the deletion here, as the real
/// ones do until their modules' handlers ran.
#[sqlx::test(migrations = false)]
async fn a_deletion_takes_the_author_off_their_cases_which_staff_still_decide(pool: PgPool) {
    let site = Site::start(pool).await;
    let (author, ada) = (account(1), account(10));
    let (removed, satire, open) = (post("removed"), post("satire"), post("open"));
    for post_id in [removed, satire, open] {
        site.publish(post_id, author).await;
    }
    site.report(ada, &illegal(removed)).await;
    let removed_case = site.first_case().await;
    site.decide(&removed_case, "staff moderate", &removal())
        .await;
    let body = json!({"case_id": removed_case, "explanation": "It quotes a book."});
    site.complain(author, &body).await;
    let complaint = contested(&site, ada, &guideline(satire)).await;
    site.report(ada, &guideline(open)).await;
    let comment = site.comment("reply", satire, author).await;
    site.report(ada, &of_comment(guideline(satire), comment))
        .await;
    let appealed = site.comment("held", open, author).await;
    let (_, appeal) = site.appeal(author, &appealed).await;
    // Five cases and a complaint, and the event of the removal.
    assert_eq!(naming(&site, author).await, (6, 1));

    delete_account(&site, author).await;

    assert_eq!(naming(&site, author).await, (0, 0));
    let queue = site.queue().await;
    let ids: Vec<&str> = queue
        .iter()
        .filter_map(|case| {
            assert_eq!(case["content"]["author"], Value::Null);
            case["case_id"].as_str()
        })
        .collect();
    let [post_case, comment_case, appeal_case] = ids[..] else {
        panic!("{ids:?}");
    };
    assert_eq!(appeal["case_id"], appeal_case);
    let path = format!("/moderation/cases/{comment_case}");
    let (_, case) = site.staff_get(&path, "staff moderate").await;
    let named = json!({"kind": "comment", "author": null, "post_id": satire.to_text(),
                       "comment_id": comment.to_text()});
    assert_eq!(case["content"], named);
    let (_, read) = site
        .staff_get(&format!("{path}/comment"), "staff moderate")
        .await;
    assert_eq!(
        (&read["writer"], &read["state"]),
        (&Value::Null, &json!("gone"))
    );
    let decide =
        async |case_id: &str, body: Value| site.decide(case_id, "staff moderate", &body).await.0;
    let decision = |outcome: &str| json!({"outcome": outcome, "explanation": "Seen."});
    assert_eq!(
        [
            // Its post still stands, so the missing writer alone refuses it.
            decide(appeal_case, decision("appeal_upheld")).await,
            decide(appeal_case, decision("appeal_rejected")).await,
            decide(post_case, delisting()).await,
            decide(comment_case, removal()).await,
            send_complaint_decision(&site, &complaint, "staff second", &reversal_removing())
                .await
                .0,
        ],
        [
            StatusCode::CONFLICT,
            StatusCode::CREATED,
            StatusCode::CREATED,
            StatusCode::CREATED,
            StatusCode::CREATED,
        ]
    );
    // The removals of the posts still reach the media module, and name
    // nobody, and the comment's tells nobody.
    let told: Vec<(Value, Value)> = site
        .events()
        .await
        .into_iter()
        .map(|event| (event["account"].clone(), event["delist_media"].clone()))
        .collect();
    assert_eq!(
        told,
        [(Value::Null, json!(true)), (Value::Null, json!(true))]
    );
    assert_eq!(site.comment_removals().await, []);
    assert_eq!(naming(&site, author).await, (0, 0));
}

/// Each write has read what it needs of the author, or is about to, and
/// waits for the post while the deletion and its handler run to the end.
#[sqlx::test(migrations = false)]
async fn a_write_that_a_deletion_overtakes_names_nobody(pool: PgPool) {
    let site = Site::start(pool).await;
    let ada = account(10);
    for (seed, write, expected) in [
        (1, "a report", StatusCode::NOT_FOUND),
        (2, "a decision", StatusCode::CREATED),
        (3, "a reversal", StatusCode::CREATED),
    ] {
        let (author, reported) = (account(seed), post(write));
        site.publish(reported, author).await;
        let mut subject = String::new();
        match write {
            "a decision" => {
                site.report(ada, &guideline(reported)).await;
                subject = site.first_case().await;
            }
            "a reversal" => subject = contested(&site, ada, &guideline(reported)).await,
            _ => {}
        }
        let mut holder = site.pool.begin().await.unwrap_or_else(|e| panic!("{e}"));
        sqlx::query("SELECT FROM test_posts.posts WHERE post_id = $1 FOR UPDATE")
            .bind(&reported.to_bytes()[..])
            .execute(&mut *holder)
            .await
            .unwrap_or_else(|e| panic!("{e}"));
        let overtaken = async {
            match write {
                "a report" => site.report(ada, &guideline(reported)).await,
                "a decision" => site.decide(&subject, "staff moderate", &removal()).await,
                _ => {
                    send_complaint_decision(&site, &subject, "staff second", &reversal_removing())
                        .await
                }
            }
        };
        let deletion = async {
            lock_waiters(&site.pool, 1).await;
            delete_account(&site, author).await;
            holder.commit().await.unwrap_or_else(|e| panic!("{e}"));
        };
        let ((status, answer), ()) = tokio::join!(overtaken, deletion);
        assert_eq!(status, expected, "{write}: {answer}");
        assert_eq!(naming(&site, author).await, (0, 0), "{write}");
    }
}

/// Deletes `account` as the hub does, and runs what the deletion published.
async fn delete_account(site: &Site, account: AccountId) {
    let mut tx = site
        .pool
        .begin()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    sqlx::query("INSERT INTO test_identity.deleted (account) VALUES ($1)")
        .bind(&account.as_bytes()[..])
        .execute(&mut *tx)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    ws_core::erase_account(&mut tx, &account)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    ws_core::Dispatcher::new(
        site.state.clone(),
        &site.registry,
        ws_core::DispatcherConfig::default(),
    )
    .unwrap_or_else(|err| panic!("{err}"))
    .run_until_idle()
    .await
    .unwrap_or_else(|err| panic!("{err}"));
}
