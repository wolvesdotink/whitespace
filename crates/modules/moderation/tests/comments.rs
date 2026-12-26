//! Reports, cases and complaints about comments.

use crate::common;

use axum::http::StatusCode;
use common::{
    MODERATOR, SECOND, Site, account, decide_complaint, delisting, export, guideline, hex, illegal,
    of_comment, open_complaints, own_reports, possible, post, removal, reversal_removing,
    send_complaint_decision, unhex,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_protocol::AccountId;

#[sqlx::test(migrations = false)]
async fn a_report_of_a_comment_opens_a_case_the_staff_reads_name_with_its_post(pool: PgPool) {
    let site = Site::start(pool).await;
    let (author, writer, ada, bob) = (account(1), account(2), account(10), account(11));
    let under = post("under");
    site.publish(under, author).await;
    let comment = site.comment("comment", under, writer).await;
    let (status, first) = site
        .report(ada, &of_comment(guideline(under), comment))
        .await;
    assert_eq!(status, StatusCode::CREATED, "{first}");
    let (status, _) = site.report(bob, &of_comment(illegal(under), comment)).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(
        site.report(ada, &of_comment(illegal(under), comment)).await,
        (StatusCode::OK, first.clone())
    );
    let named = json!({"kind": "comment", "author": hex(writer.as_bytes()),
                       "post_id": under.to_text(), "comment_id": comment.to_text()});
    let queue = site.queue().await;
    assert_eq!(queue.len(), 1, "{queue:?}");
    assert_eq!(
        (&queue[0]["content"], &queue[0]["report_count"]),
        (&named, &json!(2))
    );
    let case_id = site.first_case().await;
    let (_, case) = site
        .staff_get(&format!("/moderation/cases/{case_id}"), "staff moderate")
        .await;
    assert_eq!(case["content"], named);
    assert_eq!(case["reports"].as_array().map(Vec::len), Some(2));
    // A report of the post itself opens a case of its own.
    let (status, of_post) = site.report(ada, &guideline(under)).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(site.queue().await.len(), 2);

    let page = own_reports(&site, ada).await;
    assert_eq!(page["reports"].as_array().map(Vec::len), Some(1));
    assert_eq!(page["reports"][0]["report_id"], of_post["report_id"]);
    assert_eq!(
        page["comment_reports"],
        json!([{"report_id": first["report_id"], "received_at": first["received_at"],
                "post_id": under.to_text(), "comment_id": comment.to_text(),
                "category": "spam", "decision": null}])
    );
    let exported = export(&site, ada).await;
    let named_in_export: Vec<&Value> = exported
        .iter()
        .map(|record| &record["data"]["comment_id"])
        .collect();
    assert!(
        named_in_export.contains(&&json!(comment.to_text())),
        "{exported:?}"
    );
}

#[sqlx::test(migrations = false)]
async fn a_comment_others_cannot_see_under_the_post_gets_one_answer(pool: PgPool) {
    let site = Site::start(pool).await;
    let (author, writer) = (account(1), account(2));
    let (under, other, withheld, never) = (
        post("under"),
        post("other"),
        post("withheld"),
        post("never"),
    );
    let (gone_writer, gone_author) = (account(3), account(4));
    let of_gone_author = post("of a deleted author");
    for (post_id, by) in [
        (under, author),
        (other, author),
        (withheld, author),
        (of_gone_author, gone_author),
    ] {
        site.publish(post_id, by).await;
    }
    sqlx::query("UPDATE test_posts.posts SET withheld_by = $2 WHERE post_id = $1")
        .bind(&withheld.to_bytes()[..])
        .bind(&[7u8; 16][..])
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    for gone in [gone_writer, gone_author] {
        sqlx::query("INSERT INTO test_identity.deleted (account) VALUES ($1)")
            .bind(&gone.as_bytes()[..])
            .execute(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }
    let shown = site.comment("shown", under, writer).await;
    // A label, the post the report names, and the comment.
    let cases = [
        ("unknown comment", under, post("unknown")),
        ("under another post", other, shown),
        (
            "post withheld",
            withheld,
            site.comment("w", withheld, writer).await,
        ),
        (
            "post not published",
            never,
            site.comment("n", never, writer).await,
        ),
        (
            "writer deleted",
            under,
            site.comment("g", under, gone_writer).await,
        ),
        (
            "post's author deleted",
            of_gone_author,
            site.comment("a", of_gone_author, writer).await,
        ),
    ];
    for (label, post_id, comment) in cases {
        let (status, answer) = site
            .report(account(10), &of_comment(guideline(post_id), comment))
            .await;
        assert_eq!(
            (status, answer["code"].as_str()),
            (StatusCode::NOT_FOUND, Some("comment_not_found")),
            "{label}: {answer}"
        );
    }
    assert_eq!(site.queue().await, Vec::<Value>::new());
}

/// The comment statements `writer` reads on the first page.
async fn comment_statements(site: &Site, writer: AccountId) -> Value {
    let signature = format!("test {}", hex(writer.as_bytes()));
    let (status, page) = site
        .send("GET", "/moderation/statements", &signature, Vec::new())
        .await;
    assert_eq!(status, StatusCode::OK, "{page}");
    page["comment_statements"].clone()
}

/// The writer's complaint against the removal of the case `case_id`,
/// reversed by a moderator.
async fn writer_reverses(site: &Site, writer: AccountId, case_id: &str) -> Value {
    let body = json!({"case_id": case_id, "explanation": "It quotes the threat."});
    let (_, lodged) = site.complain(writer, &body).await;
    let complaint = lodged["complaint_id"].as_str().unwrap_or_default();
    let (status, decided) =
        decide_complaint(site, complaint, "staff second", "reversed", "It quotes it.").await;
    assert_eq!(status, StatusCode::CREATED, "{decided}");
    decided
}

#[sqlx::test(migrations = false)]
async fn a_comment_case_closes_on_no_action_and_a_reporters_reversal_removes_the_comment(
    pool: PgPool,
) {
    let site = Site::start(pool).await;
    let (under, writer, ada, bob) = (post("under"), account(2), account(10), account(11));
    site.publish(under, account(1)).await;
    let comment = site.comment("comment", under, writer).await;
    let reported = of_comment(guideline(under), comment);
    let (_, adas) = site.report(ada, &reported).await;
    let (_, bobs) = site.report(bob, &reported).await;
    let case_id = site.first_case().await;
    let no_action = json!({"outcome": "no_action", "explanation": "Rude, not abusive."});
    let (status, _) = site.decide(&case_id, "staff moderate", &no_action).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(site.queue().await, Vec::<Value>::new());
    // Closed, the case answers a removal as any closed case does.
    let (status, closed) = site.decide(&case_id, "staff moderate", &removal()).await;
    assert_eq!(
        (status, closed["code"].as_str()),
        (StatusCode::CONFLICT, Some("case_closed")),
        "{closed}"
    );
    let decision = &own_reports(&site, ada).await["comment_reports"][0]["decision"];
    assert_eq!(
        (&decision["outcome"], &decision["complaint"]),
        (&json!("no_action"), &possible())
    );
    let mut complaints = Vec::new();
    for (by, report) in [(ada, &adas), (bob, &bobs)] {
        let body = json!({"report_id": report["report_id"], "explanation": "It is abusive."});
        let (_, lodged) = site.complain(by, &body).await;
        complaints.push(
            lodged["complaint_id"]
                .as_str()
                .unwrap_or_default()
                .to_owned(),
        );
    }
    let reverse = |body: Value| {
        let (site, complaint) = (&site, &complaints[0]);
        async move { send_complaint_decision(site, complaint, "staff second", &body).await }
    };

    // A comment has no media to delist, and while a later case's removal
    // stands, the reversal makes no second one.
    site.report(account(12), &reported).await;
    let later = site.first_case().await;
    site.decide(&later, "staff moderate", &removal()).await;
    let mut removing = reversal_removing();
    for (label, code, pointer) in [
        (
            "delisting",
            "invalid_decision",
            Some("/removal/delist_media"),
        ),
        ("plain", "reversal_not_built", None),
    ] {
        let (status, refused) = reverse(removing.clone()).await;
        assert_eq!(
            (
                status,
                refused["code"].as_str(),
                refused["pointer"].as_str()
            ),
            (StatusCode::UNPROCESSABLE_ENTITY, Some(code), pointer),
            "{label}: {refused}"
        );
        removing["removal"]["delist_media"] = json!(false);
    }
    assert_eq!(site.comment_withheld(comment).await, unhex(&later));
    assert_eq!(open_complaints(&site).await.len(), 2);

    // Once that removal is reversed and a report opens a case again, the
    // reversal removes the comment on that case, and the writer reads it.
    writer_reverses(&site, writer, &later).await;
    site.report(account(13), &reported).await;
    let open = site.first_case().await;
    let logged = site.logged().await.len();
    let (status, decided) = reverse(removing.clone()).await;
    assert_eq!(
        (status, &decided["removal_case_id"]),
        (StatusCode::CREATED, &json!(open)),
        "{decided}"
    );
    assert_eq!(site.comment_withheld(comment).await, unhex(&open));
    assert_eq!(site.queue().await, Vec::<Value>::new());
    let statements = comment_statements(&site, writer).await;
    let statement = statements.as_array().and_then(|all| {
        all.iter()
            .find(|statement| statement["case_id"] == json!(open))
    });
    assert_eq!(statement.map(|s| &s["complaint"]), Some(&possible()));
    let entry = |action: &str, case: &str| {
        (
            SECOND.to_vec(),
            action.to_owned(),
            unhex(case).unwrap_or_default(),
        )
    };
    assert_eq!(
        site.logged().await.split_off(logged),
        [
            entry("case_decide", &open),
            entry("complaint_decide", &case_id)
        ]
    );
    assert_eq!(site.events().await, Vec::<Value>::new());
    assert_eq!(
        site.comment_removals().await,
        [(later.clone(), writer), (open.clone(), writer)]
    );

    // Bob's reversal of the same decision names no removal and makes none.
    let (status, bobs) =
        decide_complaint(&site, &complaints[1], "staff second", "reversed", "Agreed.").await;
    assert_eq!(
        (status, &bobs["removal_case_id"]),
        (StatusCode::CREATED, &Value::Null)
    );

    // With no open case, the removal is a new case of the comment.
    let other = site.comment("other", under, writer).await;
    let (_, report) = site.report(ada, &of_comment(guideline(under), other)).await;
    site.decide(&site.first_case().await, "staff moderate", &no_action)
        .await;
    let body = json!({"report_id": report["report_id"], "explanation": "No."});
    let (_, lodged) = site.complain(ada, &body).await;
    let complaint = lodged["complaint_id"].as_str().unwrap_or_default();
    let (_, decided) = send_complaint_decision(&site, complaint, "staff second", &removing).await;
    let removal_case = decided["removal_case_id"].as_str().unwrap_or_default();
    assert_eq!(site.comment_withheld(other).await, unhex(removal_case));
}

#[sqlx::test(migrations = false)]
async fn a_removal_withholds_the_comment_and_a_reversal_of_the_writers_complaint_lifts_it(
    pool: PgPool,
) {
    let site = Site::start(pool).await;
    let (author, writer, ada) = (account(1), account(2), account(10));
    let under = post("under");
    site.publish(under, author).await;
    let comment = site.comment("comment", under, writer).await;
    let (_, report) = site.report(ada, &of_comment(illegal(under), comment)).await;
    let case_id = site.first_case().await;
    let case_bytes = unhex(&case_id).unwrap_or_default();
    // A comment has no media: a delisting is refused, and changes nothing.
    let (status, refused) = site.decide(&case_id, "staff moderate", &delisting()).await;
    assert_eq!(
        (
            status,
            refused["code"].as_str(),
            refused["pointer"].as_str()
        ),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            Some("invalid_decision"),
            Some("/delist_media")
        ),
        "{refused}"
    );
    assert_eq!(site.queue().await.len(), 1);
    assert_eq!(site.comment_withheld(comment).await, None);

    let (status, decided) = site.decide(&case_id, "staff moderate", &removal()).await;
    assert_eq!(
        (status, &decided["withheld"], &decided["delist_media"]),
        (StatusCode::CREATED, &json!(true), &json!(false)),
        "{decided}"
    );
    let (status, again) = site.decide(&case_id, "staff moderate", &removal()).await;
    assert_eq!((status, &again), (StatusCode::OK, &decided));
    assert_eq!(
        site.comment_withheld(comment).await,
        Some(case_bytes.clone())
    );
    // No longer published, so a new report of it is refused.
    let (status, refused) = site
        .report(account(11), &of_comment(guideline(under), comment))
        .await;
    assert_eq!(
        (status, refused["code"].as_str()),
        (StatusCode::NOT_FOUND, Some("comment_not_found"))
    );
    assert_eq!(
        site.logged().await,
        [(MODERATOR.to_vec(), "case_decide".to_owned(), case_bytes)]
    );
    // The writer and the reporter are told, and no module of posts.
    assert_eq!(site.events().await, Vec::<Value>::new());
    assert_eq!(site.comment_removals().await, [(case_id.clone(), writer)]);
    assert_eq!(
        site.notices().await,
        [(
            report["report_id"].as_str().unwrap_or_default().to_owned(),
            ada
        )]
    );
    let decision = &own_reports(&site, ada).await["comment_reports"][0]["decision"];
    assert_eq!(
        (&decision["outcome"], &decision["ground"]),
        (&json!("removed"), &json!("illegal"))
    );

    // The writer reads the statement apart from those of posts; nobody
    // else reads it.
    let read = |by: AccountId| {
        let signature = format!("test {}", hex(by.as_bytes()));
        let site = &site;
        async move {
            let (status, page) = site
                .send("GET", "/moderation/statements", &signature, Vec::new())
                .await;
            assert_eq!(status, StatusCode::OK, "{page}");
            page
        }
    };
    let page = read(writer).await;
    assert_eq!(
        page,
        json!({"statements": [], "story_statements": [], "profile_statements": [],
               "organisation_statements": [], "project_statements": [], "request_statements": [],
               "review_statements": [],
               "next_cursor": null,
               "comment_statements": [{"case_id": case_id,
                   "content": {"kind": "comment", "author": hex(writer.as_bytes()),
                               "post_id": under.to_text(), "comment_id": comment.to_text()},
                   "outcome": "removed", "reach": "platform", "ends_at": null,
                   "decided_at": decided["decided_at"], "started_by": "report",
                   "automated": false, "ground": "illegal",
                   "law": "Section 130 of the Criminal Code", "rule": null,
                   "explanation": "The post calls for violence against a group.",
                   "media_delisted": false, "complaint": possible(), "reversed_at": null}]})
    );
    for other in [author, ada] {
        assert_eq!(read(other).await["comment_statements"], json!([]));
    }

    // The writer's complaint reversed serves the comment again; the
    // writer and the reporter read the reversal.
    let decided = writer_reverses(&site, writer, &case_id).await;
    assert_eq!(site.comment_withheld(comment).await, None);
    let statement = &read(writer).await["comment_statements"][0];
    assert_eq!(
        [
            &statement["reversed_at"],
            &statement["complaint"]["outcome"]
        ],
        [&decided["decided_at"], &json!("reversed")]
    );
    assert_eq!(
        own_reports(&site, ada).await["comment_reports"][0]["decision"]["reversed_at"],
        decided["decided_at"]
    );
    let complaint_decide = (
        SECOND.to_vec(),
        "complaint_decide".to_owned(),
        unhex(&case_id),
    );
    assert_eq!(
        site.logged()
            .await
            .pop()
            .map(|(by, action, case)| (by, action, Some(case))),
        Some(complaint_decide)
    );
    assert_eq!(site.events().await, Vec::<Value>::new());

    // A removal of a comment that is gone stands, and withholds nothing.
    let gone = site.comment("gone", under, writer).await;
    site.report(ada, &of_comment(guideline(under), gone)).await;
    let gone_case = site.first_case().await;
    sqlx::query("DELETE FROM test_comments.comments WHERE comment_id = $1")
        .bind(&gone.to_bytes()[..])
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let (status, decided) = site.decide(&gone_case, "staff moderate", &removal()).await;
    assert_eq!(
        (status, &decided["withheld"]),
        (StatusCode::CREATED, &json!(false)),
        "{decided}"
    );
    assert_eq!(
        read(writer).await["comment_statements"]
            .as_array()
            .map(Vec::len),
        Some(1)
    );
    // Neither the reversal nor the removal that withheld nothing tells
    // the writer.
    assert_eq!(site.comment_removals().await, [(case_id, writer)]);
}
