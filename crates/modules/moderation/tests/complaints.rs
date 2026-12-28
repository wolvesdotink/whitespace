//! Complaints against decisions, and their decisions.

use crate::common;

use axum::http::StatusCode;
use common::{
    MODERATOR, SECOND, Site, account, decide_complaint, delisting, export, guideline, hex, illegal,
    open_complaints, own_list, possible, post, removal, reversal_removing, send_complaint_decision,
    statements, unhex,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::ContentCases;
use ws_protocol::{AccountId, ContentId};

#[sqlx::test(migrations = false)]
async fn the_author_and_a_reporter_complain_about_their_own_decision_and_only_staff_see_it(
    pool: PgPool,
) {
    let site = Site::start(pool).await;
    let (author, ada, bob) = (account(1), account(10), account(11));
    let (removed, kept) = (post("removed"), post("kept"));
    site.publish(removed, author).await;
    site.publish(kept, author).await;
    let (_, adas) = site.report(ada, &illegal(removed)).await;
    let (_, bobs) = site.report(bob, &guideline(removed)).await;
    let (_, adas_kept) = site.report(ada, &guideline(kept)).await;
    let removed_case = site.first_case().await;
    site.decide(&removed_case, "staff moderate", &removal())
        .await;
    let kept_case = site.first_case().await;
    let no_action = json!({"outcome": "no_action", "explanation": "Satire."});
    site.decide(&kept_case, "staff moderate", &no_action).await;
    let logged = site.logged().await;
    let by_case = |case_id: &str| json!({"case_id": case_id, "explanation": "I disagree."});
    let by_report =
        |report: &Value| json!({"report_id": report["report_id"], "explanation": "Wrong."});

    // Nobody complains about a decision that is not theirs, and a guess
    // learns nothing: every such id is refused alike.
    for (label, by, body) in [
        ("a stranger", account(2), by_case(&removed_case)),
        ("a reporter with the case id", ada, by_case(&removed_case)),
        ("the author with a report id", author, by_report(&adas)),
        ("another reporter's report", bob, by_report(&adas)),
        (
            "a decision that withheld nothing",
            author,
            by_case(&kept_case),
        ),
        ("an unknown case", author, by_case(&"00".repeat(16))),
    ] {
        let (status, refused) = site.complain(by, &body).await;
        assert_eq!(
            (status, &refused["code"], &refused["detail"]),
            (
                StatusCode::NOT_FOUND,
                &json!("decision_not_found"),
                &json!("No decision with this id is yours to complain about.")
            ),
            "{label}"
        );
    }
    let both = json!({"case_id": removed_case, "report_id": adas["report_id"], "explanation": "x"});
    let blank = json!({"report_id": adas_kept["report_id"], "explanation": "   "});
    for (body, status, code) in [
        (both, StatusCode::BAD_REQUEST, "malformed"),
        (blank, StatusCode::UNPROCESSABLE_ENTITY, "invalid_complaint"),
    ] {
        let (got, refused) = site.complain(ada, &body).await;
        assert_eq!((got, refused["code"].as_str()), (status, Some(code)));
    }

    // A reporter complains about a removal; the author is not told.
    let (status, bobs_complaint) = site.complain(bob, &by_report(&bobs)).await;
    assert_eq!(status, StatusCode::CREATED, "{bobs_complaint}");
    let statement = &statements(&site, author).await[0];
    assert_eq!(statement["complaint"], possible());
    // The author complains, and again with other words: the first stands.
    let (status, authors) = site.complain(author, &by_case(&removed_case)).await;
    assert_eq!(status, StatusCode::CREATED, "{authors}");
    assert_eq!(
        authors
            .as_object()
            .map(|o| o.keys().cloned().collect::<Vec<_>>()),
        Some(vec!["complaint_id".to_owned(), "received_at".to_owned()])
    );
    let again = json!({"case_id": removed_case, "explanation": "Still wrong."});
    assert_eq!(
        site.complain(author, &again).await,
        (StatusCode::OK, authors.clone())
    );
    // A reporter complains about no action.
    let (status, adas_complaint) = site.complain(ada, &by_report(&adas_kept)).await;
    assert_eq!(status, StatusCode::CREATED, "{adas_complaint}");
    // Lodging writes nothing to the staff log.
    assert_eq!(site.logged().await, logged);

    let lodged = |answer: &Value| {
        json!({"state": "lodged", "complaint_id": answer["complaint_id"],
               "lodged_at": answer["received_at"]})
    };
    let complaint_of = |list: &[Value], report: &Value| {
        let entry = list.iter().find(|r| r["report_id"] == report["report_id"]);
        entry.map_or(Value::Null, |r| r["decision"]["complaint"].clone())
    };
    // Each reads their own complaint, and nobody reads another's.
    assert_eq!(
        statements(&site, author).await[0]["complaint"],
        lodged(&authors)
    );
    let bobs_list = own_list(&site, bob, "reports").await;
    assert_eq!(complaint_of(&bobs_list, &bobs), lodged(&bobs_complaint));
    let adas_list = own_list(&site, ada, "reports").await;
    assert_eq!(
        complaint_of(&adas_list, &adas_kept),
        lodged(&adas_complaint)
    );
    assert_eq!(complaint_of(&adas_list, &adas), possible());

    // Staff see the complaints of the case: party, time and text, no account.
    let path = format!("/moderation/cases/{removed_case}");
    let (_, case) = site.staff_get(&path, "staff moderate").await;
    let mut complaints = case["complaints"].as_array().cloned().unwrap_or_default();
    complaints.sort_by_key(|c| c["party"].to_string());
    assert_eq!(
        complaints,
        [
            json!({"complaint_id": authors["complaint_id"], "party": "author",
                   "received_at": authors["received_at"], "explanation": "I disagree.",
                   "without_account": false, "decision": null}),
            json!({"complaint_id": bobs_complaint["complaint_id"], "party": "reporter",
                   "received_at": bobs_complaint["received_at"], "explanation": "Wrong.",
                   "without_account": false, "decision": null}),
        ]
    );
}

/// The decision of `report` in the list `by` reads.
async fn decision_read(site: &Site, by: AccountId, report: &Value) -> Value {
    let list = own_list(site, by, "reports").await;
    let entry = list.iter().find(|r| r["report_id"] == report["report_id"]);
    entry.map_or(Value::Null, |r| r["decision"].clone())
}

#[sqlx::test(migrations = false)]
async fn a_removal_is_for_good_once_the_complaint_of_its_author_is_upheld(pool: PgPool) {
    let site = Site::start(pool).await;
    let (author, ada) = (account(1), account(10));
    for (name, outcome) in [("one", "upheld"), ("two", "reversed")] {
        let removed = post(name);
        site.publish(removed, author).await;
        let (_, report) = site.report(ada, &guideline(removed)).await;
        let case = site.first_case().await;
        site.decide(&case, "staff moderate", &removal()).await;
        let is_final = async || {
            let mut conn = site.pool.acquire().await.unwrap();
            let asked = ws_moderation::Cases.removed_for_good(&mut conn, &removed);
            asked.await.unwrap()
        };
        let decide = async |by, mut of: Value, outcome| {
            of["explanation"] = json!("I disagree.");
            let (_, complaint) = site.complain(by, &of).await;
            assert!(!is_final().await, "a complaint is open");
            let id = complaint["complaint_id"].as_str().unwrap();
            let decided = decide_complaint(&site, id, "staff second", outcome, "So.").await;
            assert_eq!(decided.0, StatusCode::CREATED, "{}", decided.1);
        };
        decide(ada, json!({"report_id": report["report_id"]}), "upheld").await;
        assert!(!is_final().await, "the author can still contest it");
        decide(author, json!({ "case_id": case }), outcome).await;
        assert_eq!(is_final().await, outcome == "upheld", "{outcome}");
        // An order that the removal rested on ended.
        sqlx::query("UPDATE moderation.decisions SET fell_at = decided_at")
            .execute(&site.pool)
            .await
            .unwrap();
        assert!(!is_final().await, "{outcome}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_moderator_decides_a_complaint_once_and_a_reversal_serves_the_post_again(pool: PgPool) {
    let site = Site::start(pool).await;
    let (author, ada) = (account(1), account(10));
    let (reversed, upheld) = (post("reversed"), post("upheld"));
    site.publish(reversed, author).await;
    site.publish(upheld, author).await;
    let (_, adas) = site.report(ada, &illegal(reversed)).await;
    let (_, adas_upheld) = site.report(ada, &guideline(upheld)).await;
    let reversed_case = site.first_case().await;
    site.decide(&reversed_case, "staff moderate", &delisting())
        .await;
    let upheld_case = site.first_case().await;
    let path = format!("/moderation/cases/{upheld_case}");
    site.staff_get(&path, "staff moderate").await;
    site.decide(&upheld_case, "staff moderate", &removal())
        .await;
    let by_case = |case_id: &str| json!({"case_id": case_id, "explanation": "I disagree."});
    let (_, to_reverse) = site.complain(author, &by_case(&reversed_case)).await;
    let (_, to_uphold) = site.complain(author, &by_case(&upheld_case)).await;
    let by_report = json!({"report_id": adas["report_id"], "explanation": "Too mild."});
    let (_, reporters) = site.complain(ada, &by_report).await;
    let id = |answer: &Value| {
        answer["complaint_id"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };

    // Staff with `moderate` list the open complaints, oldest first,
    // without their text or the complainant's account.
    let listed = open_complaints(&site).await;
    // A read before the decision does not count as work on the complaint.
    for (signature, told) in [
        ("staff second", Value::Null),
        ("staff moderate", json!(hex(&SECOND))),
        ("staff second", json!(hex(&MODERATOR))),
    ] {
        let (_, case) = site.staff_get(&path, signature).await;
        assert_eq!(case["read_by_other"]["staff"], told, "{signature}");
    }
    let summary = |answer: &Value, case_id: &str, post_id: ContentId, party: &str| {
        json!({"complaint_id": answer["complaint_id"], "case_id": case_id, "party": party,
               "content": {"kind": "post", "author": hex(author.as_bytes()),
                           "post_id": post_id.to_text()},
               "received_at": answer["received_at"]})
    };
    assert_eq!(
        listed,
        [
            summary(&to_reverse, &reversed_case, reversed, "author"),
            summary(&to_uphold, &upheld_case, upheld, "author"),
            summary(&reporters, &reversed_case, reversed, "reporter"),
        ]
    );
    let logged = site.logged().await;
    // Refusals change nothing.
    let account_signature = format!("test {}", hex(author.as_bytes()));
    for signature in ["staff none", &account_signature] {
        let (status, _) = site.staff_get("/moderation/complaints", signature).await;
        assert!(status.is_client_error(), "{signature}: {status}");
    }
    for (label, complaint, signature, outcome, reasons, status, code) in [
        (
            "without moderate",
            id(&to_reverse),
            "staff none",
            "reversed",
            "Fine.",
            403,
            "missing_permission",
        ),
        (
            "an account",
            id(&to_reverse),
            &*account_signature,
            "reversed",
            "Fine.",
            401,
            "not_staff",
        ),
        (
            "unknown",
            "00".repeat(16),
            "staff moderate",
            "upheld",
            "Fine.",
            404,
            "complaint_not_found",
        ),
        (
            "malformed id",
            "zz".to_owned(),
            "staff moderate",
            "upheld",
            "Fine.",
            400,
            "malformed",
        ),
        (
            "blank reasons",
            id(&to_reverse),
            "staff moderate",
            "upheld",
            " \n",
            422,
            "invalid_decision",
        ),
        (
            "a reporter's reversal",
            id(&reporters),
            "staff moderate",
            "reversed",
            "Fine.",
            422,
            "reversal_not_built",
        ),
    ] {
        let (got, answer) = decide_complaint(&site, &complaint, signature, outcome, reasons).await;
        assert_eq!(
            (got.as_u16(), answer["code"].as_str()),
            (status, Some(code)),
            "{label}: {answer}"
        );
    }
    assert_eq!(open_complaints(&site).await, listed);
    assert_eq!(site.logged().await, logged);
    assert!(site.withheld(reversed).await.is_some());
    assert_eq!(
        site.complaint_notices().await,
        [],
        "a refused decision publishes none"
    );

    // Upheld by another moderator: the post stays withheld.
    let uphold = |signature, outcome, reasons| {
        let complaint = id(&to_uphold);
        let site = &site;
        async move { decide_complaint(site, &complaint, signature, outcome, reasons).await }
    };
    let (status, decided) = uphold("staff second", "upheld", "The post is spam.").await;
    assert_eq!(status, StatusCode::CREATED, "{decided}");
    let upheld_at = decided["decided_at"].clone();
    assert_eq!(
        decided,
        json!({"outcome": "upheld", "reasons": "The post is spam.", "staff": hex(&SECOND),
               "same_moderator": false, "decided_at": upheld_at, "removal_case_id": null})
    );
    let again = uphold("staff second", "upheld", "The post is spam.").await;
    assert_eq!(again, (StatusCode::OK, decided.clone()));
    for (signature, outcome, reasons) in [
        ("staff second", "reversed", "The post is spam."),
        ("staff second", "upheld", "Spam."),
        ("staff moderate", "upheld", "The post is spam."),
    ] {
        let (status, answer) = uphold(signature, outcome, reasons).await;
        assert_eq!(
            (status, answer["code"].as_str()),
            (StatusCode::CONFLICT, Some("complaint_decided")),
            "{signature} {outcome} {reasons}"
        );
    }
    let upheld_bytes = unhex(&upheld_case).unwrap_or_default();
    assert_eq!(site.withheld(upheld).await, Some(upheld_bytes.clone()));
    assert_eq!(
        site.complaint_notices().await,
        [(id(&to_uphold), author)],
        "upheld publishes one, repeat publishes no second"
    );

    // Reversed by the moderator of the first decision, which the hub
    // allows and records: the post is no longer withheld, and its media
    // stays delisted.
    let reverse = || {
        let complaint = id(&to_reverse);
        let site = &site;
        async move {
            let reasons = "It quotes to criticise.";
            decide_complaint(site, &complaint, "staff moderate", "reversed", reasons).await
        }
    };
    let (status, decided) = reverse().await;
    assert_eq!(status, StatusCode::CREATED, "{decided}");
    assert_eq!(decided["same_moderator"], true);
    let reversed_at = decided["decided_at"].clone();
    assert_eq!(reverse().await, (StatusCode::OK, decided.clone()));
    assert_eq!(site.withheld(reversed).await, None);
    assert_eq!(site.delisted().await, [reversed.to_bytes().to_vec()]);
    let reversed_bytes = unhex(&reversed_case).unwrap_or_default();
    let mut log = site.logged().await;
    assert_eq!(
        log.split_off(logged.len()),
        [
            (SECOND.to_vec(), "complaint_decide".to_owned(), upheld_bytes),
            (
                MODERATOR.to_vec(),
                "complaint_decide".to_owned(),
                reversed_bytes
            ),
        ]
    );
    assert_eq!(
        site.complaint_notices().await,
        [(id(&to_uphold), author), (id(&to_reverse), author)],
        "reversed publishes one, repeat publishes no second"
    );
    // The reporter's complaint stays open; the decided ones leave the list.
    assert_eq!(open_complaints(&site).await, [listed[2].clone()]);

    // The author reads each outcome with its reasons, that the removal was
    // reversed and that the media stays delisted.
    let decided_complaint = |answer: &Value, outcome: &str, at: &Value, reasons: &str| {
        json!({"state": "decided", "complaint_id": answer["complaint_id"],
               "lodged_at": answer["received_at"], "outcome": outcome, "decided_at": at,
               "reasons": reasons})
    };
    let mut read: Vec<[Value; 4]> = statements(&site, author)
        .await
        .into_iter()
        .map(|s| ["case_id", "media_delisted", "complaint", "reversed_at"].map(|m| s[m].clone()))
        .collect();
    read.sort_by_key(|entry| entry[0].to_string());
    let mut expected = vec![
        [
            json!(reversed_case),
            json!(true),
            decided_complaint(
                &to_reverse,
                "reversed",
                &reversed_at,
                "It quotes to criticise.",
            ),
            reversed_at.clone(),
        ],
        [
            json!(upheld_case),
            json!(false),
            decided_complaint(&to_uphold, "upheld", &upheld_at, "The post is spam."),
            Value::Null,
        ],
    ];
    expected.sort_by_key(|entry| entry[0].to_string());
    assert_eq!(read, expected);
    // The reporter reads that the decision was reversed, and no word of who
    // complained; their own complaint is still open.
    let adas_list = own_list(&site, ada, "reports").await;
    let decision_of = |report: &Value| {
        let entry = adas_list
            .iter()
            .find(|r| r["report_id"] == report["report_id"]);
        entry.map_or(Value::Null, |r| r["decision"].clone())
    };
    assert_eq!(
        decision_of(&adas),
        json!({"decided_at": decision_of(&adas)["decided_at"], "outcome": "removed",
               "ground": "illegal", "automated": false, "reversed_at": reversed_at,
               "replaced_by": null, "complaint": {"state": "lodged", "complaint_id": reporters["complaint_id"],
                             "lodged_at": reporters["received_at"]}})
    );
    assert_eq!(decision_of(&adas_upheld)["reversed_at"], Value::Null);
    // Staff see each complaint's decision in the case, which keeps its own.
    let path = format!("/moderation/cases/{reversed_case}");
    let (_, case) = site.staff_get(&path, "staff moderate").await;
    assert_eq!(case["decision"]["outcome"], "removed");
    assert_eq!(case["complaints"][0]["decision"], decided);
    assert_eq!(case["complaints"][1]["decision"], Value::Null);
    // The export gives the author the outcome and the reasons.
    let exported = export(&site, author).await;
    let reversal = exported
        .iter()
        .find(|r| r["data"]["complaint_id"] == to_reverse["complaint_id"])
        .map(|r| ["outcome", "reasons", "decided_at"].map(|m| r["data"][m].clone()));
    assert_eq!(
        reversal,
        Some([
            json!("reversed"),
            json!("It quotes to criticise."),
            reversed_at
        ])
    );
    // The post that is back can be reported again, which opens a new case.
    let (status, _) = site.report(account(11), &guideline(reversed)).await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(
        site.queue().await[0]["content"]["post_id"],
        reversed.to_text()
    );
}

#[sqlx::test(migrations = false)]
async fn a_reversal_of_a_reporters_complaint_against_no_action_removes_the_post(pool: PgPool) {
    let site = Site::start(pool).await;
    let (author, ada, bob, carol) = (account(1), account(10), account(11), account(12));
    let kept = post("kept");
    site.publish(kept, author).await;
    let (_, adas) = site.report(ada, &illegal(kept)).await;
    let (_, bobs) = site.report(bob, &guideline(kept)).await;
    let (_, carols) = site.report(carol, &guideline(kept)).await;
    let no_action_case = site.first_case().await;
    let no_action = json!({"outcome": "no_action", "explanation": "Satire."});
    site.decide(&no_action_case, "staff moderate", &no_action)
        .await;
    let by_report =
        |report: &Value| json!({"report_id": report["report_id"], "explanation": "No."});
    let (_, adas_complaint) = site.complain(ada, &by_report(&adas)).await;
    let (_, bobs_complaint) = site.complain(bob, &by_report(&bobs)).await;
    let (_, carols_complaint) = site.complain(carol, &by_report(&carols)).await;
    let id = |answer: &Value| {
        answer["complaint_id"]
            .as_str()
            .unwrap_or_default()
            .to_owned()
    };
    let (logged, listed) = (site.logged().await, open_complaints(&site).await);

    // A reversal without its removal, or with a removal that breaks a rule,
    // and a removal on an upheld complaint are refused and change nothing.
    let mut bad_law = reversal_removing();
    bad_law["removal"]["law"] = json!("");
    let mut upheld = reversal_removing();
    upheld["outcome"] = json!("upheld");
    for (label, body, pointer) in [
        (
            "no removal",
            json!({"outcome": "reversed", "reasons": "Yes."}),
            "/removal",
        ),
        ("an empty law", bad_law, "/removal/law"),
        ("upheld with a removal", upheld, "/removal"),
    ] {
        let (status, answer) =
            send_complaint_decision(&site, &id(&adas_complaint), "staff second", &body).await;
        assert_eq!(
            (status, &answer["code"], &answer["pointer"]),
            (
                StatusCode::UNPROCESSABLE_ENTITY,
                &json!("invalid_decision"),
                &json!(pointer)
            ),
            "{label}"
        );
    }
    assert_eq!(site.withheld(kept).await, None);
    assert_eq!(
        (site.logged().await, open_complaints(&site).await),
        (logged.clone(), listed)
    );

    // The reversal removes the post as a case's removal does, on a new
    // case; the same decision again answers the first and removes nothing
    // twice, and another removal is refused.
    let reverse = |body: Value| {
        let (site, complaint) = (&site, id(&adas_complaint));
        async move { send_complaint_decision(site, &complaint, "staff second", &body).await }
    };
    let (status, decided) = reverse(reversal_removing()).await;
    assert_eq!(status, StatusCode::CREATED, "{decided}");
    let removal_case = decided["removal_case_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned();
    assert_eq!(
        reverse(reversal_removing()).await,
        (StatusCode::OK, decided.clone())
    );
    let mut other = reversal_removing();
    other["removal"]["explanation"] = json!("Other words.");
    assert_eq!(reverse(other).await.0, StatusCode::CONFLICT);
    let removal_bytes = unhex(&removal_case).unwrap_or_default();
    assert_eq!(site.withheld(kept).await, Some(removal_bytes.clone()));
    assert_eq!(site.delisted().await, [kept.to_bytes().to_vec()]);
    let events = site.events().await;
    assert_eq!(
        (
            events.len(),
            &events[0]["case_id"],
            &events[0]["delist_media"]
        ),
        (1, &json!(removal_case), &json!(true))
    );
    let no_action_bytes = unhex(&no_action_case).unwrap_or_default();
    let mut log = site.logged().await;
    let entry = |action: &str, case: &[u8]| (SECOND.to_vec(), action.to_owned(), case.to_vec());
    assert_eq!(
        log.split_off(logged.len()),
        [
            entry("case_decide", &removal_bytes),
            entry("media_delist", &removal_bytes),
            entry("complaint_decide", &no_action_bytes),
        ]
    );

    // The author reads the removal's statement and can complain about it.
    let statement = &statements(&site, author).await[0];
    assert_eq!(
        ["case_id", "ground", "law", "explanation", "complaint"].map(|m| statement[m].clone()),
        [
            json!(removal_case),
            json!("illegal"),
            json!("Section 130 of the Criminal Code"),
            json!("The post calls for violence against a group."),
            possible(),
        ]
    );
    let (status, authors) = site
        .complain(
            author,
            &json!({"case_id": removal_case, "explanation": "Satire."}),
        )
        .await;
    assert_eq!(status, StatusCode::CREATED, "{authors}");

    // Ada reads her complaint reversed, and both reporters read the
    // decision reversed with the removal in its place, and nothing of who
    // complained.
    let reversed_at = decided["decided_at"].clone();
    let removed_at = statement["decided_at"].clone();
    let adas_read = decision_read(&site, ada, &adas).await;
    let bobs_read = decision_read(&site, bob, &bobs).await;
    let in_place = json!({"outcome": "removed", "ground": "illegal",
                          "decided_at": removed_at, "reversed_at": null});
    for (label, decision, complaint) in [
        (
            "ada",
            &adas_read,
            json!({"state": "decided", "complaint_id": adas_complaint["complaint_id"],
                                   "lodged_at": adas_complaint["received_at"], "outcome": "reversed",
                                   "decided_at": reversed_at, "reasons": "It is a call, not satire."}),
        ),
        (
            "bob",
            &bobs_read,
            json!({"state": "lodged", "complaint_id": bobs_complaint["complaint_id"],
                                   "lodged_at": bobs_complaint["received_at"]}),
        ),
    ] {
        assert_eq!(
            ["outcome", "complaint", "reversed_at", "replaced_by"].map(|m| decision[m].clone()),
            [
                json!("no_action"),
                complaint,
                reversed_at.clone(),
                in_place.clone()
            ],
            "{label}"
        );
    }
    let text = bobs_read.to_string();
    for needle in [
        id(&adas_complaint),
        "not satire".to_owned(),
        removal_case.clone(),
    ] {
        assert!(!text.contains(&needle), "{needle} in {text}");
    }

    // Bob's complaint, still open, is reversed on its own: the post is
    // removed already, so it names no removal and makes none.
    let bobs_id = id(&bobs_complaint);
    let (status, refused) =
        send_complaint_decision(&site, &bobs_id, "staff moderate", &reversal_removing()).await;
    assert_eq!(
        (status, refused["pointer"].as_str()),
        (StatusCode::UNPROCESSABLE_ENTITY, Some("/removal"))
    );
    let (status, bobs_decided) =
        decide_complaint(&site, &bobs_id, "staff moderate", "reversed", "Agreed.").await;
    assert_eq!(
        (status, &bobs_decided["removal_case_id"]),
        (StatusCode::CREATED, &Value::Null)
    );
    // A removal sent to the decided complaint answers as any other
    // decision of it.
    let (status, _) =
        send_complaint_decision(&site, &bobs_id, "staff moderate", &reversal_removing()).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(site.events().await.len(), 1);
    let (_, case) = site
        .staff_get(
            &format!("/moderation/cases/{no_action_case}"),
            "staff moderate",
        )
        .await;
    assert_eq!(case["complaints"][0]["decision"], decided);

    // The author's complaint reverses the removal: the post is served
    // again, and the reporters read that the removal was reversed too.
    let (status, _) = decide_complaint(
        &site,
        &id(&authors),
        "staff moderate",
        "reversed",
        "Satire.",
    )
    .await;
    assert_eq!(status, StatusCode::CREATED);
    assert_eq!(site.withheld(kept).await, None);
    let replaced = decision_read(&site, bob, &bobs).await["replaced_by"].clone();
    assert!(replaced["reversed_at"].is_i64(), "{replaced}");

    // Carol's complaint against the same decision can no longer be
    // reversed: a second removal on that decision is not built.
    let events = site.events().await.len();
    let (status, refused) = decide_complaint(
        &site,
        &id(&carols_complaint),
        "staff moderate",
        "reversed",
        "Agreed.",
    )
    .await;
    assert_eq!(
        (status, &refused["code"]),
        (
            StatusCode::UNPROCESSABLE_ENTITY,
            &json!("reversal_not_built")
        )
    );
    assert_eq!(
        (site.withheld(kept).await, site.events().await.len()),
        (None, events)
    );
}

#[sqlx::test(migrations = false)]
async fn a_reversal_removes_the_post_once_whatever_became_of_it_meanwhile(pool: PgPool) {
    let site = Site::start(pool).await;
    let (author, ada, carol) = (account(1), account(10), account(12));
    let no_action = json!({"outcome": "no_action", "explanation": "Satire."});
    for meanwhile in [
        "reported again",
        "removed by a later case",
        "deleted by its author",
    ] {
        let post_id = post(meanwhile);
        site.publish(post_id, author).await;
        let (_, adas) = site.report(ada, &guideline(post_id)).await;
        site.decide(&site.first_case().await, "staff moderate", &no_action)
            .await;
        let body = json!({"report_id": adas["report_id"], "explanation": "No."});
        let (_, complaint) = site.complain(ada, &body).await;
        let (_, carols) = site.report(carol, &guideline(post_id)).await;
        let open_case = site.queue().await.first().map(|c| c["case_id"].clone());
        let complaint = complaint["complaint_id"].as_str().unwrap_or_default();
        let later = open_case.clone().unwrap_or_default();
        let later = later.as_str().unwrap_or_default();
        match meanwhile {
            "removed by a later case" => {
                // While the later removal stands, the reversal is refused
                // and changes nothing; once the author's complaint reversed
                // that removal, the same request removes the post.
                site.decide(later, "staff moderate", &removal()).await;
                let logged = site.logged().await;
                let (status, refused) =
                    send_complaint_decision(&site, complaint, "staff second", &reversal_removing())
                        .await;
                assert_eq!(
                    (status, &refused["code"]),
                    (
                        StatusCode::UNPROCESSABLE_ENTITY,
                        &json!("reversal_not_built")
                    )
                );
                let adas_read = decision_read(&site, ada, &adas).await;
                assert_eq!(
                    (
                        site.withheld(post_id).await,
                        site.logged().await,
                        adas_read["complaint"]["state"].clone(),
                        adas_read["replaced_by"].clone(),
                    ),
                    (unhex(later), logged, json!("lodged"), Value::Null)
                );
                let body = json!({"case_id": later, "explanation": "Satire."});
                let (_, authors) = site.complain(author, &body).await;
                let authors = authors["complaint_id"].as_str().unwrap_or_default();
                decide_complaint(&site, authors, "staff moderate", "reversed", "Satire.").await;
            }
            "deleted by its author" => {
                sqlx::query("DELETE FROM test_posts.posts WHERE post_id = $1")
                    .bind(&post_id.to_bytes()[..])
                    .execute(&site.pool)
                    .await
                    .unwrap_or_else(|err| panic!("{err}"));
            }
            _ => {}
        }
        let (status, decided) =
            send_complaint_decision(&site, complaint, "staff second", &reversal_removing()).await;
        assert_eq!(status, StatusCode::CREATED, "{meanwhile}: {decided}");
        let removal_case = decided["removal_case_id"].clone();
        let mut withholding: Vec<String> = statements(&site, author)
            .await
            .into_iter()
            .filter(|s| s["content"]["post_id"] == post_id.to_text())
            .map(|s| s["case_id"].as_str().unwrap_or_default().to_owned())
            .collect();
        withholding.sort();
        let carols_outcome = decision_read(&site, carol, &carols).await["outcome"].clone();
        // An open case is decided by the removal, and its reporters read it;
        // after a reversed removal the reversal's removal withholds the post
        // on a new case, and the author reads its statement beside the
        // reversed one; a post that is gone is withheld by nobody.
        let removal = removal_case.as_str().unwrap_or_default().to_owned();
        let (decides_open, mut withheld_by) = match meanwhile {
            "reported again" => (true, vec![removal]),
            "removed by a later case" => (false, vec![later.to_owned(), removal]),
            _ => (true, vec![]),
        };
        withheld_by.sort();
        assert_eq!(
            (
                open_case.as_ref() == Some(&removal_case),
                withholding,
                carols_outcome
            ),
            (decides_open, withheld_by, json!("removed")),
            "{meanwhile}"
        );
        let replaced = decision_read(&site, ada, &adas).await["replaced_by"]["outcome"].clone();
        assert_eq!(replaced, "removed", "{meanwhile}");
        assert!(site.queue().await.is_empty(), "{meanwhile}");
        // A removal that decides the open case tells its reporters; the
        // reporter of the reversed decision was told of that one alone.
        let notices = site.notices().await;
        for (whose, received) in [(ada, &adas), (carol, &carols)] {
            let report = received["report_id"].as_str().unwrap_or_default();
            let told = notices.iter().filter(|(r, a)| r == report && *a == whose);
            assert_eq!(told.count(), 1, "{meanwhile}");
        }
    }
    // Only the removals that withheld the post delisted its media.
    let mut delisted = site.delisted().await;
    delisted.sort();
    let mut expected =
        ["reported again", "removed by a later case"].map(|p| post(p).to_bytes().to_vec());
    expected.sort();
    assert_eq!(delisted, expected);
}

/// The one waiting change of `test_staff.moderators`, as a change of staff
/// holds the log's lock until it commits, commits once `asked` waits for it.
async fn meanwhile<T>(site: &Site, change: &str, asked: impl Future<Output = T>) -> T {
    let mut tx = site
        .pool
        .begin()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let change = format!("LOCK TABLE test_staff.log IN EXCLUSIVE MODE; {change}");
    sqlx::raw_sql(sqlx::AssertSqlSafe(change))
        .execute(&mut *tx)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let commits = async {
        let waits = "SELECT count(*) > 0 FROM pg_locks l JOIN pg_database d ON d.oid = l.database
                     WHERE d.datname = current_database() AND NOT l.granted";
        while !sqlx::query_scalar::<_, bool>(waits)
            .fetch_one(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"))
        {
            tokio::task::yield_now().await;
        }
        tx.commit().await.unwrap_or_else(|err| panic!("{err}"));
    };
    tokio::join!(asked, commits).0
}

#[sqlx::test(migrations = false)]
async fn whoever_decided_a_case_decides_its_complaint_only_while_nobody_else_can(pool: PgPool) {
    let site = Site::start(pool).await;
    let author = account(1);
    let mut complaints = Vec::new();
    for name in ["alone", "joined", "left"] {
        let post_id = post(name);
        site.publish(post_id, author).await;
        site.report(account(10), &guideline(post_id)).await;
        let case = site.first_case().await;
        site.decide(&case, "staff moderate", &removal()).await;
        let body = json!({"case_id": case, "explanation": "It is satire."});
        let (_, complaint) = site.complain(author, &body).await;
        let complaint = complaint["complaint_id"].as_str().unwrap_or_default();
        complaints.push((
            post_id,
            format!("/moderation/cases/{case}"),
            complaint.to_owned(),
        ));
    }
    let left_to = async |case: &str, signature| {
        let (_, case) = site.staff_get(case, signature).await;
        case["complaints_left_to"].clone()
    };
    let reverse = async |complaint: &str| {
        decide_complaint(&site, complaint, "staff moderate", "reversed", "Satire.").await
    };
    let [(_, alone, by_me), (joined, case, theirs), (_, _, mine)] = &complaints[..] else {
        panic!("three complaints");
    };
    let (first, second) = (hex(&MODERATOR), hex(&SECOND));
    let join = format!("INSERT INTO test_staff.moderators VALUES ('\\x{first}'), ('\\x{second}')");
    let leave = format!("DELETE FROM test_staff.moderators WHERE staff = '\\x{second}'");

    // The only one who can decide does.
    assert_eq!(left_to(alone, "staff moderate").await, Value::Null);
    assert_eq!(reverse(by_me).await.0, StatusCode::CREATED);

    // A second moderator joins while the first decides: the first is refused,
    // nothing changes, and the case names who can decide.
    let (status, refused) = meanwhile(&site, &join, reverse(theirs)).await;
    assert_eq!(
        (status, &refused["code"]),
        (StatusCode::CONFLICT, &json!("own_decision"))
    );
    assert!(site.withheld(*joined).await.is_some());
    assert_eq!(left_to(case, "staff moderate").await, json!([second]));
    assert_eq!(left_to(case, "staff second").await, Value::Null);
    let (status, decided) =
        decide_complaint(&site, theirs, "staff second", "reversed", "Satire.").await;
    assert_eq!(
        (status, &decided["same_moderator"]),
        (StatusCode::CREATED, &json!(false))
    );
    // Nothing is left to decide, so the case names nobody.
    assert_eq!(left_to(case, "staff moderate").await, Value::Null);

    // The second leaves while the first decides: the complaint is the first's.
    let (status, _) = meanwhile(&site, &leave, reverse(mine)).await;
    assert_eq!(status, StatusCode::CREATED);
}
