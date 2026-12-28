//! The transparency numbers of a year, and the step that publishes them.

use crate::common;

use axum::http::StatusCode;
use common::{
    Site, account, decide_complaint, guideline, hex, illegal, post, removal, reversal_removing,
    send_complaint_decision,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_protocol::ContentId;

/// Moves what the module holds into 2025, but for the decision of the
/// author's complaint, which falls into the first second of 2026, and gives
/// each removal a measure, and the reporters of what was kept one each.
const INTO_2025: &str = "
    UPDATE moderation.cases SET opened_at = 1735689600;
    UPDATE moderation.reports SET received_at = 1735689600;
    UPDATE moderation.decisions SET decided_at = 1735689700;
    UPDATE moderation.decisions SET decided_at = 1735690500 WHERE outcome = 'no_action';
    UPDATE moderation.decisions SET closed = 'grave' WHERE law IS NOT NULL AND NOT delist_media;
    UPDATE moderation.decisions SET suspended_until = 1767225600 WHERE delist_media;
    UPDATE moderation.complaints SET received_at = 1767225500,
        decided_at = CASE party WHEN 'author' THEN 1767225600 ELSE 1767225599 END;
    UPDATE moderation.reports r SET unfounded = 'warned' FROM moderation.decisions d
        WHERE d.case_id = r.case_id AND d.outcome = 'no_action' AND r.unfounded IS NULL;
    UPDATE moderation.reports SET unfounded = 'set_aside', set_aside_until = 1
        WHERE seq = (SELECT min(seq) FROM moderation.reports WHERE unfounded = 'warned');
    UPDATE moderation.complaints SET outcome = 'unfounded_lifted'
        WHERE seq = (SELECT min(seq) FROM moderation.complaints WHERE party = 'reporter');";

async fn draft(site: &Site, year: i32) -> Value {
    sqlx::raw_sql(INTO_2025)
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let path = format!("/moderation/transparency/{year}");
    let (status, draft) = site.staff_get(&path, "staff none").await;
    assert_eq!(status, StatusCode::OK, "{draft}");
    draft
}

async fn complaint(site: &Site, by: u8, mut of: Value) -> String {
    of["explanation"] = json!("Look again.");
    let (_, lodged) = site.complain(account(by), &of).await;
    lodged["complaint_id"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

fn tally(kinds: Value, median: Option<i64>) -> Value {
    let counts = kinds
        .as_object()
        .into_iter()
        .flat_map(|kinds| kinds.values());
    let total: i64 = counts.filter_map(Value::as_i64).sum();
    json!({"total": total, "kinds": kinds, "median_seconds": median})
}

#[sqlx::test(migrations = false)]
async fn a_year_counts_each_thing_once_in_the_year_it_happened(pool: PgPool) {
    let site = Site::start(pool).await;
    // A removal whose author is right to complain.
    let removed = post("removed");
    site.publish(removed, account(1)).await;
    site.report(account(10), &illegal(removed)).await;
    let case_id = site.first_case().await;
    site.decide(&case_id, "staff moderate", &removal()).await;
    let theirs = complaint(&site, 1, json!({ "case_id": case_id })).await;
    decide_complaint(&site, &theirs, "staff second", "reversed", "Agreed.").await;
    // Two decisions of no action whose reporter is right to complain. The
    // second post has another case open by then, which the reversal decides.
    for (seed, reported_again) in [("kept", false), ("kept again", true)] {
        let kept = post(seed);
        site.publish(kept, account(1)).await;
        let (_, report) = site.report(account(10), &guideline(kept)).await;
        let no_action = json!({"outcome": "no_action", "explanation": "Satire."});
        let case_id = site.first_case().await;
        site.decide(&case_id, "staff moderate", &no_action).await;
        if reported_again {
            site.report(account(11), &guideline(kept)).await;
        }
        let theirs = complaint(&site, 10, json!({"report_id": report["report_id"]})).await;
        send_complaint_decision(&site, &theirs, "staff second", &reversal_removing()).await;
    }
    let sent_back = site.comment("sent back", removed, account(2)).await;
    let (_, appeal) = site.appeal(account(2), &sent_back).await;
    let rejected = json!({"outcome": "appeal_rejected", "explanation": "It insults."});
    let case_id = appeal["case_id"].as_str().unwrap_or_default();
    site.decide(case_id, "staff moderate", &rejected).await;

    let mut counted = draft(&site, 2025).await["exact"].take();
    assert_eq!(counted["not_counted"].take()[0], "media_checks");
    let expected = json!({
        "reports": tally(json!({"illegal_hate": 1, "guideline_spam": 3}), None),
        // The mean would be 500 seconds.
        "decisions": tally(json!({"no_action": 2, "removed_illegal": 2}), Some(100)),
        "known_images": tally(json!({}), None),
        "measures": tally(
            json!({"closed_grave": 1, "suspended_illegal": 2, "reports_warned": 1,
                   "reports_set_aside": 1}),
            None,
        ),
        "complaints": tally(json!({"author": 1, "reporter": 2}), None),
        "complaint_decisions": tally(
            json!({"reporter_reversed": 1, "reporter_unfounded_lifted": 1}),
            Some(99),
        ),
        "appeals": tally(json!({"comment": 1}), None),
        "appeal_decisions": tally(json!({"stands": 1}), Some(100)),
        "reviewer": tally(json!({"published": 40, "held_threat": 1}), None),
        "orders": tally(json!({}), None),
        "order_countries": tally(json!({}), None),
        "order_effects": tally(json!({}), None),
        "order_answers": tally(json!({}), None),
        "orders_ended": tally(json!({}), None),
        "content_back": tally(json!({}), None),
        "taken_back": tally(json!({}), None),
        "crime_reports": tally(json!({}), None),
        "reviewer_counted_from": "2025-03-01",
        "not_counted": null,
    });
    assert_eq!(counted, expected);
    let next = &draft(&site, 2026).await["exact"]["complaint_decisions"];
    assert_eq!(next, &tally(json!({"author_reversed": 1}), Some(100)));
}

/// Moves the orders into the first hours of 2025, each removed after five
/// minutes and answered after ten, but for what a moderator had removed the
/// year before, and the end of each silence into 2026.
const ORDERS_IN_2025: &str = "
    UPDATE moderation.orders SET received_at = 1735689600, entered_at = 1735689660,
        answered_at = answered_at * 0 + 1735690200, ended_at = ended_at * 0 + 1735776000,
        silent_until = silent_until * 0 + 1780272000;
    UPDATE moderation.decisions SET decided_at = 1735689900, fell_at = fell_at * 0 + 1735776000;
    UPDATE moderation.decisions d SET decided_at = 1735600000
        FROM moderation.ordered n WHERE n.case_id = d.case_id AND NOT n.rests;
    UPDATE moderation.crime_reports SET noted_at = 1735689900;";

/// Three orders for information of 2025, one without an answer.
const INFORMATION_IN_2025: &str = "
    INSERT INTO moderation.information_orders (order_id, authority, country, reference,
        legal_basis, received_at, redress, staff, entered_at, silent_until, answered_at, answered_by)
        SELECT decode(repeat(id, 16), 'hex'), 'x', 'DE', id, 'x', 1735689600, 'x', staff, 1735689660,
               1780272000, at, CASE WHEN at IS NOT NULL THEN staff END
        FROM (VALUES ('01', 1735690200), ('02', 1735690200), ('03', NULL)) AS i (id, at),
             (SELECT staff FROM moderation.orders LIMIT 1) s;
    INSERT INTO moderation.information_given
        VALUES (decode(repeat('01', 16), 'hex'), NULL, '{identity}', 1735689700);";

/// Sends what a moderator does, which the hub takes.
async fn act(site: &Site, path: &str, signature: &str, body: Value) -> Value {
    let body = body.to_string().into_bytes();
    let (status, answer) = site.send("POST", path, signature, body).await;
    assert!(status.is_success(), "{path}: {answer}");
    answer
}

/// Enters an order from `country` against `posts`, silent until `until`.
async fn enter(
    site: &Site,
    (country, category): (&str, &str),
    posts: &[ContentId],
    until: Option<i64>,
) -> Value {
    let content = posts.iter().map(|id| json!({"post_id": id.to_text()}));
    let content: Vec<_> = content.collect();
    let order = json!({
        "kind": "content", "authority": "Office", "country": country, "cross_border": false,
        "reference": country, "legal_basis": "A law", "received_at": 1_767_225_600,
        "territory": "The Union", "redress": "A court", "category": category,
    });
    let body = json!({"order": order, "content": content, "silent_until": until});
    act(site, "/moderation/orders", "staff moderate", body).await
}

/// Notes that the authority has the answer, or as another moderator that no
/// authority wrote `order`.
async fn answer(site: &Site, order: &Value, not_an_order: bool) {
    let id = order["order_id"].as_str().unwrap_or_default();
    let signature = if not_an_order {
        "staff second"
    } else {
        "staff moderate"
    };
    let body = json!({"not_an_order": not_an_order});
    act(
        site,
        &format!("/moderation/orders/{id}/answer"),
        signature,
        body,
    )
    .await;
}

async fn withdraw(site: &Site, order: &Value) {
    let id = order["order_id"].as_str().unwrap_or_default();
    let body = json!({"ended": "withdrawn", "keep": false});
    act(
        site,
        &format!("/moderation/orders/{id}/end"),
        "staff moderate",
        body,
    )
    .await;
}

async fn note_crime(site: &Site, case_id: &str, reference: Option<&str>) {
    let note = json!({"authority": "Police", "reference": reference, "reported_at": 1,
                      "sent": "The link."});
    let path = format!("/moderation/cases/{case_id}/crime-reports");
    act(site, &path, "staff moderate", note).await;
}

/// The case in which `order` names the post `id`.
fn case_of(order: &Value, id: ContentId) -> String {
    let content = order["content"].as_array().into_iter().flatten();
    let mut of = content.filter(|piece| piece["named"]["post_id"] == json!(id.to_text()));
    let case_id = of.next().and_then(|piece| piece["case_id"].as_str());
    case_id.unwrap_or_default().to_owned()
}

fn not_followed(why: &str) -> Value {
    json!({"outcome": "no_action", "explanation": "It is not clear.", "not_followed": why})
}

/// Runs `sql`, and answers the exact numbers of 2025 and 2026.
async fn after(site: &Site, sql: &'static str) -> [Value; 2] {
    let run = sqlx::raw_sql(sql).execute(&site.pool).await;
    run.unwrap_or_else(|err| panic!("{err}"));
    let mut years = [2025, 2026].map(|year| json!(year));
    for year in &mut years {
        let path = format!("/moderation/transparency/{year}");
        *year = site.staff_get(&path, "staff none").await.1["exact"].take();
    }
    years
}

#[sqlx::test(migrations = false)]
async fn orders_count_by_what_became_of_them(pool: PgPool) {
    let site = Site::start(pool).await;
    let named = ["ordered", "kept", "before", "deleted", "forged", "late"].map(post);
    for id in named {
        site.publish(id, account(1)).await;
    }
    let [ordered, kept, before, deleted, forged, late] = named;
    site.report(account(10), &illegal(before)).await;
    let case_id = site.first_case().await;
    site.decide(&case_id, "staff moderate", &removal()).await;
    let mut reports = Vec::new();
    for id in [kept, forged] {
        let (_, report) = site.report(account(10), &guideline(id)).await;
        reports.push(json!({"report_id": report["report_id"]}));
    }

    let posts = [ordered, kept, before, deleted, post("never")];
    let first = enter(&site, ("DE", "hate"), &posts, None).await;
    sqlx::query("DELETE FROM test_posts.posts WHERE post_id = $1")
        .bind(&deleted.to_bytes()[..])
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let unclear = not_followed("unclear");
    for (id, decision) in [
        (ordered, &removal()),
        (kept, &unclear),
        (deleted, &removal()),
    ] {
        let case_id = case_of(&first, id);
        site.decide(&case_id, "staff moderate", decision).await;
    }
    answer(&site, &first, false).await;
    withdraw(&site, &first).await;
    // No authority wrote this one.
    let second = enter(&site, ("FR", "hate"), &[forged], None).await;
    let none = not_followed("not_an_order");
    let case_id = case_of(&second, forged);
    site.decide(&case_id, "staff second", &none).await;
    // The authority took this one back before anybody decided, so nothing came
    // of it, and the removal ends with another that no authority wrote.
    let third = enter(&site, ("BE", "hate"), &[late], None).await;
    withdraw(&site, &third).await;
    let fourth = enter(&site, ("NL", "hate"), &[late], None).await;
    let case_id = case_of(&fourth, late);
    site.decide(&case_id, "staff second", &removal()).await;
    answer(&site, &fourth, true).await;
    // What a reporter's complaint removes later, no order did.
    for report in reports {
        let theirs = complaint(&site, 10, report).await;
        let (status, answer) =
            send_complaint_decision(&site, &theirs, "staff second", &reversal_removing()).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    let case_id = case_of(&first, ordered);
    for reference in [None, Some("Vg-17")] {
        note_crime(&site, &case_id, reference).await;
    }

    after(&site, ORDERS_IN_2025).await;
    let [counted, _] = after(&site, INFORMATION_IN_2025).await;
    let once = json!({"total": 1, "kinds": {}, "median_seconds": null});
    let expected = [
        tally(json!({"content_hate": 2, "information": 2}), None),
        tally(json!({"BE": 1, "DE": 3}), None),
        tally(
            json!({"removed": 1, "removed_before": 1, "not_removed_unclear": 1,
                   "not_removed_gone": 2, "given": 1, "nothing_to_give": 1}),
            Some(300),
        ),
        tally(json!({"content_hate": 1, "information": 2}), Some(600)),
        tally(json!({"withdrawn": 2}), None),
        once.clone(),
        once,
    ];
    assert_eq!(ORDER_TALLIES.map(|tally| counted[tally].clone()), expected);
}

#[sqlx::test(migrations = false)]
async fn a_silent_order_changes_no_number_before_its_silence_ends(pool: PgPool) {
    let site = Site::start(pool).await;
    let named = ["before", "ordered"].map(post);
    for id in named {
        site.publish(id, account(1)).await;
    }
    let [before, ordered] = named;
    site.report(account(10), &illegal(before)).await;
    let case_id = site.first_case().await;
    site.decide(&case_id, "staff moderate", &removal()).await;
    let [without, _] = after(
        &site,
        "UPDATE moderation.decisions SET decided_at = 1735600000",
    )
    .await;

    let now: i64 = sqlx::query_scalar("SELECT floor(extract(epoch FROM now()))::bigint")
        .fetch_one(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let order = enter(&site, ("AT", "spam"), &named, Some(now + 86_400)).await;
    let case_id = case_of(&order, ordered);
    note_crime(&site, &case_id, None).await;
    // Nobody decided yet: all the hub could tell is the report to the police.
    let [open, _] = after(&site, ORDERS_IN_2025).await;
    assert_eq!(open, without);

    // The silence of the real clock runs on.
    sqlx::query("UPDATE moderation.orders SET silent_until = $1")
        .bind(now + 86_400)
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let ordered_removal = json!({"outcome": "removed", "ground": "illegal", "law": "A law",
                                 "explanation": "It was ordered.", "delist_media": false});
    site.decide(&case_id, "staff moderate", &ordered_removal)
        .await;
    answer(&site, &order, false).await;
    withdraw(&site, &order).await;
    let [decided, next] = after(&site, ORDERS_IN_2025).await;
    assert_eq!(decided, without);
    let once = json!({"total": 1, "kinds": {}, "median_seconds": null});
    let expected = [
        tally(json!({"content_spam": 1}), None),
        tally(json!({"AT": 1}), None),
        tally(json!({"removed": 1, "removed_before": 1}), Some(300)),
        tally(json!({"content_spam": 1}), Some(600)),
        tally(json!({"withdrawn": 1}), None),
        once.clone(),
        once,
    ];
    assert_eq!(ORDER_TALLIES.map(|tally| next[tally].clone()), expected);
}

const ORDER_TALLIES: [&str; 7] = [
    "orders",
    "order_countries",
    "order_effects",
    "order_answers",
    "orders_ended",
    "content_back",
    "crime_reports",
];

#[sqlx::test(migrations = false)]
async fn a_silent_removal_counts_in_the_year_in_which_the_hub_tells_of_it(pool: PgPool) {
    let site = Site::start(pool).await;
    let id = post("removed");
    site.publish(id, account(1)).await;
    site.report(account(10), &illegal(id)).await;
    let case_id = site.first_case().await;
    site.decide(&case_id, "staff moderate", &removal()).await;
    let counted = async |told: Option<i64>| {
        let sql = "UPDATE moderation.decisions SET silent = true, delist_media = false,
                       decided_at = 1735689700, told_at = $1::bigint";
        let set = sqlx::query(sql).bind(told).execute(&site.pool).await;
        set.unwrap_or_else(|err| panic!("{err}"));
        let mut totals = Vec::new();
        for year in [2025, 2026] {
            let path = format!("/moderation/transparency/{year}");
            let (_, draft) = site.staff_get(&path, "staff none").await;
            totals.push(draft["exact"]["decisions"]["total"].clone());
        }
        totals
    };
    assert_eq!(counted(None).await, [0, 0]);
    assert_eq!(counted(Some(1_767_225_700)).await, [0, 1]);
}

#[sqlx::test(migrations = false)]
async fn a_finished_year_is_published_once_and_only_then_read_by_all(pool: PgPool) {
    let site = Site::start(pool).await;
    let published = async || {
        let path = "/moderation/transparency";
        site.send("GET", path, "", vec![]).await.1["years"].take()
    };
    let publish = async |year: &str, signature: &str| {
        let path = format!("/moderation/transparency/{year}");
        site.send("POST", &path, signature, vec![]).await
    };
    for (year, signature, status, code) in [
        ("2999", "staff moderate", 409, "year_not_over"),
        ("202a", "staff moderate", 400, "malformed"),
        ("2025", "staff revoked", 401, "not_staff"),
    ] {
        let (got, refused) = publish(year, signature).await;
        assert_eq!(
            (got.as_u16(), refused["code"].as_str()),
            (status, Some(code))
        );
    }
    assert_eq!(
        (published().await, site.logged().await),
        (json!([]), vec![])
    );

    let (one, two) = tokio::join!(
        publish("2025", "staff moderate"),
        publish("2025", "staff second")
    );
    assert_ne!(one.0, two.0, "{one:?}");
    assert_eq!(one.1, two.1);
    // The public does not learn that there was a single `held_threat`.
    let reviewer = &one.1["numbers"]["reviewer"];
    assert_eq!(
        reviewer,
        &json!({"total": 41, "kinds": {}, "median_seconds": null})
    );
    let logged = site.logged().await.into_iter();
    let logged: Vec<_> = logged.map(|(_, what, year)| (what, hex(&year))).collect();
    assert_eq!(
        logged,
        [("transparency_publish".to_owned(), "2025".to_owned())]
    );

    // What is found later changes the staff's numbers, not the published.
    let late = post("late");
    site.publish(late, account(1)).await;
    site.report(account(10), &illegal(late)).await;
    let draft = draft(&site, 2025).await;
    assert_eq!(draft["exact"]["reports"]["total"], 1);
    assert_eq!(draft["public"], one.1["numbers"]);
    assert_eq!(published().await, json!([one.1]));
}
