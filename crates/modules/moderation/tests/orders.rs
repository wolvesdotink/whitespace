//! Orders of authorities: entering them and their place in the queue.

use crate::common;

use std::collections::BTreeSet;

use axum::http::StatusCode;
use common::{
    MODERATOR, SECOND, Site, account, decide_complaint, delisting, guideline, hex, illegal,
    own_list, post, removal, reversal_removing, send_complaint_decision, statements,
};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_protocol::{AccountId, ContentId};

const RECEIVED: i64 = 1_767_225_600;

/// An order of the kind `terrorist` with the reference `reference` against
/// `posts`.
fn terrorist(reference: &str, posts: &[ContentId]) -> Value {
    let content = posts.iter().map(|id| json!({"post_id": id.to_text()}));
    json!({
        "order": {
            "kind": "terrorist", "authority": "Office of the Interior", "country": "DE",
            "cross_border": false, "reference": reference,
            "legal_basis": "Article 3 of Regulation (EU) 2021/784", "received_at": RECEIVED,
            "territory": "All member states of the Union",
            "redress": "An action before the administrative court within a month",
        },
        "content": content.collect::<Vec<_>>(),
    })
}

/// One of the kind `content`, with a deadline or without.
fn against(reference: &str, posts: &[ContentId], deadline_at: Option<i64>) -> Value {
    let mut body = terrorist(reference, posts);
    body["order"]["kind"] = json!("content");
    body["order"]["category"] = json!("hate");
    body["order"]["deadline_at"] = json!(deadline_at);
    body
}

async fn enter(site: &Site, signature: &str, body: &Value) -> (StatusCode, Value) {
    let body = body.to_string().into_bytes();
    site.send("POST", "/moderation/orders", signature, body)
        .await
}

/// Says that the authority has the answer to `order`.
async fn answered(site: &Site, order: &Value, signature: &str) -> (StatusCode, Value) {
    let id = order["order_id"].as_str().unwrap_or_default();
    let path = format!("/moderation/orders/{id}/answer");
    let body = json!({"not_an_order": false}).to_string().into_bytes();
    site.send("POST", &path, signature, body).await
}

/// Says that `order` no longer holds, as `body` says why.
async fn end(site: &Site, order: &Value, body: Value) -> (StatusCode, Value) {
    let id = order["order_id"].as_str().unwrap_or_default();
    let path = format!("/moderation/orders/{id}/end");
    let body = body.to_string().into_bytes();
    site.send("POST", &path, "staff second", body).await
}

/// Says that no authority gave `order`.
async fn forged(site: &Site, order: &Value) -> (StatusCode, Value) {
    let id = order["order_id"].as_str().unwrap_or_default();
    let path = format!("/moderation/orders/{id}/answer");
    let body = json!({"not_an_order": true}).to_string().into_bytes();
    site.send("POST", &path, "staff second", body).await
}

/// The case ids and accounts of those told that a removal fell.
async fn fallen(site: &Site) -> Vec<(String, AccountId)> {
    site.published("removal_fell", "case_id", "account").await
}

/// The case that `order` gave the post `id`.
fn case_of(order: &Value, id: ContentId) -> String {
    let content = order["content"].as_array().into_iter().flatten();
    let mut named = content.filter(|c| c["named"]["post_id"] == json!(id.to_text()));
    let named = named.next().unwrap_or_else(|| panic!("{order}"));
    named["case_id"].as_str().unwrap_or_default().to_owned()
}

/// Whether `order` says of each post what became of it, and names no other.
fn says<const N: usize>(order: &Value, expected: [(ContentId, &str); N]) -> bool {
    let content = order["content"].as_array().into_iter().flatten();
    let said = content.map(|piece| (&piece["named"]["post_id"], &piece["effect"]));
    let said: Vec<_> = said
        .map(|(id, effect)| (id.clone(), effect.clone()))
        .collect();
    said.len() == N
        && expected
            .iter()
            .all(|(id, effect)| said.contains(&(json!(id.to_text()), json!(effect))))
}

#[sqlx::test(migrations = false)]
async fn an_order_opens_what_a_report_could_and_everybody_sees_who_entered_it(pool: PgPool) {
    let site = Site::start(pool).await;
    let (shown, reported, withheld) = (post("shown"), post("reported"), post("withheld"));
    for id in [shown, reported, withheld] {
        site.publish(id, account(1)).await;
    }
    site.report(account(10), &illegal(withheld)).await;
    let removed = site.first_case().await;
    site.decide(&removed, "staff moderate", &removal()).await;
    site.report(account(10), &illegal(reported)).await;
    let joined = site.first_case().await;

    let named = [shown, reported, withheld, post("never"), shown];
    let mut body = against("AO-1", &named, None);
    let nobody = json!({"account": hex(account(9).as_bytes())});
    if let Some(content) = body["content"].as_array_mut() {
        content.push(nobody.clone());
    }
    let (status, order) = enter(&site, "staff moderate", &body).await;
    assert_eq!(status, StatusCode::CREATED, "{order}");
    let case_of = |named: Value| {
        let content = order["content"].as_array().into_iter().flatten();
        let cases: Vec<_> = content.filter(|c| c["named"] == named).collect();
        assert_eq!(cases.len(), 1, "{named}: {order}");
        cases[0]["case_id"].clone()
    };
    let of_post = |id: ContentId| case_of(json!({"post_id": id.to_text()}));
    let opened = of_post(shown);
    assert_eq!(of_post(reported), json!(joined));
    assert_eq!(of_post(withheld), json!(removed));
    for hidden in [of_post(post("never")), case_of(nobody)] {
        assert_eq!(hidden, Value::Null);
    }

    // Somebody else enters the same mail, then one that says other words.
    let (status, again) = enter(&site, "staff second", &body).await;
    assert_eq!((status, &again), (StatusCode::OK, &order));
    body["order"]["redress"] = json!("None");
    let (status, answer) = enter(&site, "staff second", &body).await;
    let refused = (status, answer["code"].as_str());
    assert_eq!(refused, (StatusCode::CONFLICT, Some("order_entered")));
    let (_, other) = enter(&site, "staff second", &against("AO-2", &[shown], None)).await;
    assert_eq!(other["content"][0]["case_id"], opened);

    let (_, listed) = site.staff_get("/moderation/orders", "staff moderate").await;
    assert_eq!(
        listed,
        json!({"orders": [other, order], "next_cursor": null})
    );
    let entries = [(MODERATOR, &order), (SECOND, &other)];
    for (staff, view) in entries {
        assert_eq!(view["staff"], json!(hex(&staff)));
    }
    let entered = site.logged().await.into_iter();
    let entered = entered.filter(|(_, action, _)| action == "order_enter");
    assert_eq!(
        entered
            .map(|(staff, _, id)| (staff, json!(hex(&id))))
            .collect::<Vec<_>>(),
        entries.map(|(staff, view)| (staff.to_vec(), view["order_id"].clone()))
    );

    // A later report joins the case, which shows its orders and says that an
    // order started it, as the statement of its decision does.
    site.report(account(10), &guideline(shown)).await;
    let path = format!("/moderation/cases/{}", opened.as_str().unwrap_or_default());
    let (_, case) = site.staff_get(&path, "staff moderate").await;
    assert_eq!(
        json!([
            case["started_by"],
            case["orders"],
            case["reports"].as_array().map(Vec::len)
        ]),
        json!(["order", [other, order], 1])
    );
    for case_id in [opened.as_str().unwrap_or_default(), &joined] {
        let (status, answer) = site.decide(case_id, "staff moderate", &removal()).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    let decided = statements(&site, account(1)).await;
    let decided = decided
        .iter()
        .map(|s| json!([s["case_id"], s["started_by"]]));
    let mut decided: Vec<_> = decided.map(|pair| pair.to_string()).collect();
    decided.sort();
    let mut expected = [
        json!([opened, "order"]),
        json!([joined, "report"]),
        json!([removed, "report"]),
    ]
    .map(|pair| pair.to_string());
    expected.sort();
    assert_eq!(decided, expected);
}

#[sqlx::test(migrations = false)]
async fn ordered_cases_come_first_and_the_nearest_deadline_before_the_others(pool: PgPool) {
    let site = Site::start(pool).await;
    let ids = ["plain", "urgent", "without", "later", "hour", "both"].map(post);
    let [plain, urgent, without, later, hour, both] = ids;
    for id in ids {
        site.publish(id, account(1)).await;
    }
    let mut body = guideline(urgent);
    body["category"] = json!("self_harm");
    site.report(account(10), &body).await;
    site.report(account(10), &guideline(plain)).await;
    let day = RECEIVED + 86_400;
    for body in [
        against("AO-1", &[without, both], None),
        against("AO-2", &[later], Some(day)),
        terrorist("AO-3", &[hour]),
        against("AO-4", &[both], Some(day + 1)),
    ] {
        let (status, answer) = enter(&site, "staff moderate", &body).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    let place = |id: ContentId, ordered: bool, deadline_at: Option<i64>| {
        json!([id.to_text(), ordered, deadline_at])
    };
    let queue = site.queue().await;
    assert_eq!(
        queue
            .iter()
            .map(|case| json!([
                case["content"]["post_id"],
                case["ordered"],
                case["deadline_at"]
            ]))
            .collect::<Vec<_>>(),
        [
            place(hour, true, Some(RECEIVED + 3600)),
            place(later, true, Some(day)),
            place(both, true, Some(day + 1)),
            place(without, true, None),
            place(urgent, false, None),
            place(plain, false, None),
        ]
    );
    let (_, page) = site.staff_get("/moderation/cases", "staff moderate").await;
    let after = page["after_urgent"].as_str().unwrap_or_default();
    let rest = site.queue_from(format!("/moderation/cases?cursor={after}"));
    assert_eq!(rest.await, queue[5..]);
}

#[sqlx::test(migrations = false)]
async fn every_ordered_case_is_on_one_page_of_the_queue(pool: PgPool) {
    let site = Site::start(pool).await;
    let day = RECEIVED + 86_400;
    for (reference, deadline_at) in [("AO-1", day + 1), ("AO-2", day)] {
        let ids = (0..30).map(|i| post(&format!("{reference} {i}")));
        let ids: Vec<_> = ids.collect();
        for id in &ids {
            site.publish(*id, account(1)).await;
        }
        let body = against(reference, &ids, Some(deadline_at));
        let (status, answer) = enter(&site, "staff moderate", &body).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    let queue = site.queue().await;
    let deadlines: Vec<_> = queue.iter().map(|case| &case["deadline_at"]).collect();
    assert_eq!(deadlines, [[day; 30], [day + 1; 30]].concat());
    let cases: BTreeSet<_> = queue.iter().map(|c| c["case_id"].as_str()).collect();
    assert_eq!(cases.len(), 60);
}

#[sqlx::test(migrations = false)]
async fn no_action_says_why_an_order_is_not_followed_and_only_then(pool: PgPool) {
    let site = Site::start(pool).await;
    let id = post("reported");
    site.publish(id, account(1)).await;
    site.report(account(10), &guideline(id)).await;
    let case_id = site.first_case().await;
    let plain = json!({"outcome": "no_action", "explanation": "It breaks no rule."});
    let mut reasoned = plain.clone();
    reasoned["not_followed"] = json!("not_an_order");
    let mut removed = removal();
    removed["not_followed"] = json!("errors");
    let refused = async |body: &Value| {
        let (status, answer) = site.decide(&case_id, "staff second", body).await;
        let got = (status, answer["code"].as_str(), answer["pointer"].as_str());
        let status = StatusCode::UNPROCESSABLE_ENTITY;
        let expected = (status, Some("invalid_decision"), Some("/not_followed"));
        assert_eq!(got, expected, "{body}");
    };
    refused(&reasoned).await;
    enter(&site, "staff moderate", &terrorist("AO-1", &[id])).await;

    refused(&plain).await;
    refused(&removed).await;
    // Who entered an order cannot say alone that there was none.
    let (status, _) = site.decide(&case_id, "staff moderate", &reasoned).await;
    assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY);
    assert_eq!(site.first_case().await, case_id);

    for status in [StatusCode::CREATED, StatusCode::OK] {
        let (got, answer) = site.decide(&case_id, "staff second", &reasoned).await;
        assert_eq!(
            (got, &answer["not_followed"]),
            (status, &reasoned["not_followed"])
        );
    }
    assert!(site.queue().await.is_empty());
    let (_, listed) = site.staff_get("/moderation/orders", "staff moderate").await;
    assert_eq!(
        listed["orders"][0]["content"][0]["not_followed"],
        reasoned["not_followed"]
    );
}

#[sqlx::test(migrations = false)]
async fn a_report_of_ordered_content_is_not_unfounded_and_its_removal_lifts_what_was(pool: PgPool) {
    let site = Site::start(pool).await;
    let ids = [post("ordered"), post("other")];
    let unfounded = |report: &Value| {
        let report = report.as_str().unwrap_or_default();
        json!({"outcome": "no_action", "explanation": "Made up.", "unfounded": {report: "counted"}})
    };
    for id in ids {
        site.publish(id, account(1)).await;
        let (_, received) = site.report(account(10), &guideline(id)).await;
        let body = unfounded(&received["report_id"]);
        let (status, answer) = site
            .decide(&site.first_case().await, "staff moderate", &body)
            .await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }

    let (_, order) = enter(&site, "staff moderate", &against("AO-1", &ids[1..], None)).await;
    site.report(account(11), &guideline(ids[1])).await;
    end(&site, &order, json!({"ended": "withdrawn"})).await;
    let path = format!("/moderation/cases/{}", case_of(&order, ids[1]));
    let (_, case) = site.staff_get(&path, "staff moderate").await;
    let record = &case["reports"][0]["reporter_record"];
    assert!(record.is_object(), "no order holds: {case}");
    let none = json!({"outcome": "no_action", "explanation": "A joke."});
    let (status, answer) = site
        .decide(&case_of(&order, ids[1]), "staff moderate", &none)
        .await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");

    enter(&site, "staff moderate", &against("AO-2", &ids[..1], None)).await;
    let (_, received) = site.report(account(11), &guideline(ids[0])).await;
    let case_id = site.first_case().await;
    let path = format!("/moderation/cases/{case_id}");
    let (_, case) = site.staff_get(&path, "staff moderate").await;
    assert_eq!(case["reports"][0]["reporter_record"], Value::Null);
    let mut body = unfounded(&received["report_id"]);
    body["not_followed"] = json!("not_an_order");
    let (_, answer) = site.decide(&case_id, "staff second", &body).await;
    assert_eq!(answer["pointer"], "/unfounded", "{answer}");

    let (status, answer) = site.decide(&case_id, "staff second", &removal()).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    let reports = own_list(&site, account(10), "reports").await;
    let lifted = ids.map(|id| {
        let of_post = |report: &&Value| report["post_id"] == id.to_text();
        let report = reports.iter().find(of_post);
        report.map(|report| report["decision"]["unfounded"]["lifted_at"].is_i64())
    });
    assert_eq!(lifted, [Some(true), Some(false)]);
}

#[sqlx::test(migrations = false)]
async fn an_order_sent_again_finds_what_is_shown_again(pool: PgPool) {
    let site = Site::start(pool).await;
    let (removed, later) = (post("removed"), post("later"));
    site.publish(removed, account(1)).await;
    let body = against("AO-1", &[removed, later], None);
    let (_, order) = enter(&site, "staff moderate", &body).await;
    let case_id = site.first_case().await;
    let (status, answer) = site.decide(&case_id, "staff moderate", &removal()).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");

    site.publish(later, account(1)).await;
    let complaint = json!({"case_id": case_id, "explanation": "It is about my brother."});
    let (_, lodged) = site.complain(account(1), &complaint).await;
    let complaint = lodged["complaint_id"].as_str().unwrap_or_default();
    let reasons = "It reports an attack.";
    let (status, answer) =
        decide_complaint(&site, complaint, "staff second", "reversed", reasons).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");

    let sent = answered(&site, &order, "staff second").await;
    let expected = [(removed, "shown_again"), (later, "no_case")];
    assert!(says(&sent.1, expected), "{sent:?}");

    let (status, again) = enter(&site, "staff second", &body).await;
    let expected = [(removed, "undecided"), (later, "undecided")];
    assert!(says(&again, expected), "{again}");
    assert_eq!(again["answered_at"], Value::Null);
    assert_eq!(
        (status, &again["staff"]),
        (StatusCode::OK, &json!(hex(&MODERATOR)))
    );
    let content = again["content"].as_array().into_iter().flatten();
    let cases: BTreeSet<_> = content.filter_map(|c| c["case_id"].as_str()).collect();
    let queue = site.queue().await;
    let open: BTreeSet<_> = queue.iter().filter_map(|c| c["case_id"].as_str()).collect();
    assert_eq!((cases.len(), &cases), (2, &open));
    assert!(!cases.contains(&*case_id));
}

#[sqlx::test(migrations = false)]
async fn an_order_is_answered_once_after_its_cases_with_what_became_of_each_piece(pool: PgPool) {
    let site = Site::start(pool).await;
    let ids = ["before", "removed", "kept", "gone"].map(post);
    let [before, removed, kept, gone] = ids;
    for id in ids {
        site.publish(id, account(1)).await;
    }
    site.report(account(10), &illegal(before)).await;
    let case_id = site.first_case().await;
    site.decide(&case_id, "staff moderate", &removal()).await;
    sqlx::query("UPDATE moderation.decisions SET decided_at = decided_at - 60")
        .execute(&site.pool)
        .await
        .unwrap();
    let (_, order) = enter(&site, "staff moderate", &against("AO-1", &ids, None)).await;
    let (status, refused) = answered(&site, &order, "staff second").await;
    assert_eq!(
        (status, refused["code"].as_str()),
        (StatusCode::CONFLICT, Some("order_undecided"))
    );

    sqlx::query("DELETE FROM test_posts.posts WHERE post_id = $1")
        .bind(&gone.to_bytes()[..])
        .execute(&site.pool)
        .await
        .unwrap();
    let reasoned = json!({"outcome": "no_action", "explanation": "Which one?",
                          "not_followed": "unclear"});
    for (id, body) in [(removed, removal()), (kept, reasoned), (gone, removal())] {
        let (status, answer) = site
            .decide(&case_of(&order, id), "staff moderate", &body)
            .await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    let (status, first) = answered(&site, &order, "staff second").await;
    assert_eq!(status, StatusCode::OK, "{first}");
    let expected = [
        (before, "removed_before"),
        (removed, "removed"),
        (kept, "not_followed"),
        (gone, "gone"),
    ];
    assert!(says(&first, expected), "{first}");
    assert_eq!(first["answered_by"], json!(hex(&SECOND)));
    let again = answered(&site, &order, "staff moderate").await;
    assert_eq!(again, (StatusCode::OK, first));
    let entries = site.logged().await.into_iter();
    let mut entries = entries.filter(|(_, action, _)| action == "order_answer");
    let entry = entries
        .next()
        .map(|(staff, _, id)| (staff, json!(hex(&id))));
    assert_eq!(entry, Some((SECOND.to_vec(), order["order_id"].clone())));
    assert_eq!(entries.next(), None);

    let unknown = json!({"order_id": "0".repeat(32)});
    let (status, _) = answered(&site, &unknown, "staff second").await;
    assert_eq!(status, StatusCode::NOT_FOUND);
    let (status, _) = answered(&site, &order, "staff none").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
}

#[sqlx::test(migrations = false)]
async fn an_order_says_that_a_complaint_removed_what_a_moderator_had_kept(pool: PgPool) {
    let site = Site::start(pool).await;
    let kept = post("kept");
    site.publish(kept, account(1)).await;
    let (_, report) = site.report(account(10), &illegal(kept)).await;
    let body = against("AO-1", &[kept], None);
    let (_, order) = enter(&site, "staff moderate", &body).await;
    let case_id = site.first_case().await;
    let decision = json!({"outcome": "no_action", "explanation": "Satire.",
                          "not_followed": "errors"});
    site.decide(&case_id, "staff moderate", &decision).await;
    let complaint = json!({"report_id": report["report_id"], "explanation": "It is not."});
    let (_, lodged) = site.complain(account(10), &complaint).await;
    let complaint = lodged["complaint_id"].as_str().unwrap_or_default();
    let (status, made) =
        send_complaint_decision(&site, complaint, "staff second", &reversal_removing()).await;
    assert_eq!(status, StatusCode::CREATED, "{made}");

    let (_, order) = answered(&site, &order, "staff second").await;
    assert!(says(&order, [(kept, "removed")]), "{order}");
    let piece = &order["content"][0];
    assert_eq!(
        (&piece["decided_at"], &piece["not_followed"]),
        (&made["decided_at"], &Value::Null)
    );
}

#[sqlx::test(migrations = false)]
async fn a_removal_that_an_order_asks_for_is_of_what_the_order_says(pool: PgPool) {
    let site = Site::start(pool).await;
    let (content, terror) = (post("content"), post("terror"));
    for id in [content, terror] {
        site.publish(id, account(1)).await;
    }
    enter(&site, "staff moderate", &terrorist("AO-1", &[terror])).await;
    enter(&site, "staff moderate", &against("AO-2", &[content], None)).await;
    let queue = site.queue().await;
    let case = |at: usize| queue[at]["case_id"].as_str().unwrap_or_default();
    let by_guideline = json!({"outcome": "removed", "ground": "guideline", "rule": "hate",
                              "explanation": "It calls for violence."});
    let mut topic = by_guideline.clone();
    topic["outcome"] = json!("topic_removed");
    topic["topic"] = json!("music");
    let mut area = by_guideline.clone();
    area["outcome"] = json!("area_removed");
    area["area"] = json!("de-sn");
    let mut delisted = delisting();
    delisted["terrorist"] = json!(true);
    for (case_id, body, pointer) in [
        (case(0), &by_guideline, "/ground"),
        (case(1), &by_guideline, "/ground"),
        (case(1), &topic, "/outcome"),
        (case(1), &area, "/outcome"),
        (case(0), &removal(), "/terrorist"),
        (case(0), &delisted, "/delist_media"),
    ] {
        let (status, answer) = site.decide(case_id, "staff moderate", body).await;
        let got = (status, answer["pointer"].as_str());
        assert_eq!(got, (StatusCode::UNPROCESSABLE_ENTITY, Some(pointer)));
    }
    let (status, answer) = site.decide(case(1), "staff moderate", &delisting()).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
}

#[sqlx::test(migrations = false)]
async fn an_order_that_breaks_a_rule_records_nothing(pool: PgPool) {
    let site = Site::start(pool).await;
    let id = post("shown");
    site.publish(id, account(1)).await;
    let good = terrorist("AO-1", &[id]);
    let with = |member: &str, value: Value| {
        let mut body = good.clone();
        body["order"][member] = value;
        body
    };
    let top = |member: &str, value: Value| {
        let mut body = good.clone();
        body[member] = value;
        body
    };
    let many: Vec<_> = (0..51).map(|i| post(&format!("post {i}"))).collect();
    let (id, far) = (id.to_text(), 4_102_444_800_i64);
    let both = json!([{"post_id": id, "account": hex(account(1).as_bytes())}]);
    let mut without = against("AO-1", &[], None);
    without["order"]["category"] = Value::Null;
    for (body, pointer) in [
        (with("authority", json!("two\nlines")), "/order/authority"),
        (with("country", json!("de")), "/order/country"),
        (with("reference", json!("")), "/order/reference"),
        (
            with("legal_basis", json!("§".repeat(201))),
            "/order/legal_basis",
        ),
        (with("received_at", json!(far)), "/order/received_at"),
        (
            with("deadline_at", json!(RECEIVED + 7200)),
            "/order/deadline_at",
        ),
        (against("AO-1", &[], Some(RECEIVED)), "/order/deadline_at"),
        // A time in milliseconds.
        (
            against("AO-1", &[], Some(RECEIVED * 1000)),
            "/order/deadline_at",
        ),
        (with("category", json!("hate")), "/order/category"),
        (without, "/order/category"),
        (with("territory", json!("")), "/order/territory"),
        (with("redress", json!("a".repeat(2001))), "/order/redress"),
        (top("silent_until", json!(far)), "/silent_until"),
        (terrorist("AO-1", &many), "/content"),
        (terrorist("AO-1", &[]), "/content"),
        // No kind for one that asks for information about a person.
        (with("kind", json!("information")), ""),
        (top("content", json!([{}])), ""),
        (top("content", both), ""),
    ] {
        let (status, answer) = enter(&site, "staff moderate", &body).await;
        let expected = if pointer.is_empty() {
            (StatusCode::BAD_REQUEST, Some("malformed"), None)
        } else {
            let status = StatusCode::UNPROCESSABLE_ENTITY;
            (status, Some("invalid_order"), Some(pointer))
        };
        let got = (status, answer["code"].as_str(), answer["pointer"].as_str());
        assert_eq!(got, expected, "{answer}");
    }
    let (status, _) = enter(&site, "staff none", &good).await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (status, _) = site.staff_get("/moderation/orders", "staff none").await;
    assert_eq!(status, StatusCode::FORBIDDEN);
    let (_, listed) = site.staff_get("/moderation/orders", "staff moderate").await;
    assert_eq!(listed["orders"], json!([]));
    assert!(site.queue().await.is_empty());
}

#[sqlx::test(migrations = false)]
async fn what_was_removed_for_an_order_alone_is_shown_again_once_it_falls(pool: PgPool) {
    let site = Site::start(pool).await;
    let names = ["before", "removed", "shared", "open"];
    let ids = names.map(post);
    let [before, removed, shared, open] = ids;
    for (at, id) in (1..).zip(ids) {
        site.publish(id, account(at)).await;
    }
    site.report(account(10), &illegal(before)).await;
    let own = site.first_case().await;
    site.decide(&own, "staff moderate", &removal()).await;
    let body = against("AO-1", &ids, None);
    let (_, first) = enter(&site, "staff moderate", &body).await;
    let (_, second) = enter(&site, "staff moderate", &against("AO-2", &[shared], None)).await;
    let [case, both] = [removed, shared].map(|id| case_of(&first, id));
    for case in [&case, &both] {
        let (status, answer) = site.decide(case, "staff moderate", &removal()).await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    let stated = statements(&site, account(2)).await;
    let orders = &stated[0]["orders"];
    assert_eq!(orders[0]["order"], first["order"], "{stated:?}");
    assert_eq!(
        (orders.as_array().map(Vec::len), &orders[0]["ended"]),
        (Some(1), &Value::Null)
    );

    let (status, ended) = end(&site, &first, json!({"ended": "withdrawn"})).await;
    let expected = [
        (before, "removed_before"),
        (removed, "shown_again"),
        (shared, "removed"),
        (open, "undecided"),
    ];
    assert!(says(&ended, expected), "{status} {ended}");
    let withheld = async |id| site.withheld(id).await.is_some();
    assert_eq!(
        (withheld(removed).await, withheld(shared).await),
        (false, true)
    );
    assert!(
        withheld(before).await,
        "our own decision does not fall with an order"
    );
    assert_eq!(fallen(&site).await, [(case.clone(), account(2))]);
    let stated = statements(&site, account(2)).await;
    assert_eq!(stated[0]["reversed_at"], ended["ended_at"]);
    assert_eq!(stated[0]["orders"][0]["ended"], "withdrawn");

    // Said again it changes nothing, and entered again it opens nothing.
    let again = end(&site, &first, json!({"ended": "violation_found"})).await;
    assert_eq!(again, (StatusCode::OK, ended.clone()));
    let again = enter(&site, "staff moderate", &body).await;
    assert_eq!(again, (StatusCode::OK, ended));
    let entries = site.logged().await;
    let ends = entries
        .iter()
        .filter(|(_, action, _)| action == "order_end");
    assert_eq!(ends.count(), 1);

    // A moderator decides the open case as if the order had not come, so what
    // they remove by our rules does not fall with one that comes later.
    let ours = json!({"outcome": "removed", "ground": "guideline", "rule": "hate",
                      "explanation": "An insult."});
    let (status, answer) = site
        .decide(&case_of(&first, open), "staff moderate", &ours)
        .await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    let (_, first) = end(&site, &first, json!({"ended": "withdrawn"})).await;
    let expected = [
        (before, "removed_before"),
        (removed, "shown_again"),
        (shared, "removed"),
        (open, "removed_before"),
    ];
    assert!(says(&first, expected), "{first}");
    let (_, third) = enter(&site, "staff moderate", &against("AO-3", &[open], None)).await;
    let (_, ended) = end(&site, &third, json!({"ended": "withdrawn"})).await;
    assert!(says(&ended, [(open, "removed_before")]), "{ended}");
    assert!(withheld(open).await);
    let stated = statements(&site, account(4)).await;
    let orders = stated[0]["orders"].as_array().map(Vec::len);
    assert_eq!(orders, Some(1), "the first was over before the decision");

    end(&site, &second, json!({"ended": "violation_found"})).await;
    assert!(!withheld(shared).await);
    assert_eq!(fallen(&site).await.len(), 2);
}

/// The migration reads it from the times of what was decided before it.
#[sqlx::test(migrations = false)]
async fn staff_take_back_nothing_that_an_order_names_while_it_holds(pool: PgPool) {
    let site = Site::start(pool).await;
    let id = post("before the order");
    site.publish(id, account(1)).await;
    site.report(account(10), &illegal(id)).await;
    let case_id = site.first_case().await;
    site.decide(&case_id, "staff moderate", &removal()).await;
    let (_, order) = enter(&site, "staff moderate", &against("AO-1", &[id], None)).await;
    let take_back = async || {
        let path = format!("/moderation/cases/{case_id}/take-back");
        let body = json!({"reasons": "It is satire."}).to_string().into_bytes();
        site.send("POST", &path, "staff moderate", body).await
    };
    assert_eq!(take_back().await.1["code"], "order_holds");
    assert!(site.withheld(id).await.is_some());
    end(&site, &order, json!({"ended": "withdrawn"})).await;
    // It did not rest on the order.
    assert!(site.withheld(id).await.is_some());
    assert_eq!(take_back().await.0, StatusCode::CREATED);
    assert_eq!(site.withheld(id).await, None);
}

#[sqlx::test(migrations = false)]
async fn what_was_removed_for_an_order_before_the_migration_falls_with_it_too(pool: PgPool) {
    const MIGRATION: &str = include_str!("../migrations/0051_ended_orders.sql");
    let site = Site::start(pool).await;
    let ids = ["before", "removed", "open"].map(post);
    let [before, removed, open] = ids;
    for id in ids {
        site.publish(id, account(1)).await;
    }
    site.report(account(10), &illegal(before)).await;
    let own = site.first_case().await;
    site.decide(&own, "staff moderate", &removal()).await;
    let (_, order) = enter(&site, "staff moderate", &against("AO-1", &ids, None)).await;
    site.decide(&case_of(&order, removed), "staff moderate", &removal())
        .await;
    let filled = MIGRATION
        .split_inclusive(';')
        .find(|part| part.contains("UPDATE ordered"));
    let earlier = format!(
        "SET LOCAL search_path TO moderation;
         UPDATE orders SET entered_at = entered_at + 60;
         UPDATE decisions d SET decided_at = decided_at + 120 FROM ordered n
         WHERE n.case_id = d.case_id AND n.rests;
         UPDATE ordered SET rests = NULL; {}",
        filled.unwrap_or_default()
    );
    let mut tx = site.pool.begin().await.unwrap();
    let earlier = sqlx::raw_sql(sqlx::AssertSqlSafe(earlier));
    earlier.execute(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    let (_, ended) = end(&site, &order, json!({"ended": "withdrawn"})).await;
    let expected = [
        (before, "removed_before"),
        (removed, "shown_again"),
        (open, "undecided"),
    ];
    assert!(says(&ended, expected), "{ended}");
}

#[sqlx::test(migrations = false)]
async fn a_forged_order_takes_back_what_it_removed_and_the_author_reads_of_none(pool: PgPool) {
    let site = Site::start(pool).await;
    let id = post("removed");
    site.publish(id, account(1)).await;
    let (_, order) = enter(&site, "staff moderate", &against("AO-1", &[id], None)).await;
    let case_id = site.first_case().await;
    site.decide(&case_id, "staff moderate", &removal()).await;
    let (status, said) = forged(&site, &order).await;
    assert!(says(&said, [(id, "shown_again")]), "{status} {said}");
    assert_eq!(site.withheld(id).await, None);
    assert_eq!(fallen(&site).await, [(case_id, account(1))]);
    let stated = statements(&site, account(1)).await;
    assert!(stated[0]["reversed_at"].is_i64(), "{stated:?}");
    assert_eq!(stated[0]["orders"], Value::Null);
    let (_, refused) = end(&site, &order, json!({"ended": "withdrawn"})).await;
    assert_eq!(refused["pointer"], "/ended");

    let (_, order) = enter(&site, "staff moderate", &against("AO-2", &[id], None)).await;
    let decided = case_of(&order, id);
    site.decide(&decided, "staff moderate", &removal()).await;
    // The clock of the hub, which times a decision, can lead that of the database.
    sqlx::query("UPDATE moderation.decisions SET decided_at = decided_at + 60")
        .execute(&site.pool)
        .await
        .unwrap();
    let (_, ended) = end(&site, &order, json!({"ended": "withdrawn"})).await;
    assert!(says(&ended, [(id, "shown_again")]), "{ended}");
    let (_, refused) = forged(&site, &order).await;
    assert_eq!(refused["pointer"], "/not_an_order");
}

#[sqlx::test(migrations = false)]
async fn an_account_deleted_while_its_removal_falls_is_told_nothing(pool: PgPool) {
    let site = Site::start(pool).await;
    let id = post("removed");
    site.publish(id, account(1)).await;
    let (_, order) = enter(&site, "staff moderate", &against("AO-1", &[id], None)).await;
    let case_id = site.first_case().await;
    site.decide(&case_id, "staff moderate", &removal()).await;
    let mut deletion = site.pool.begin().await.unwrap();
    sqlx::query("UPDATE moderation.cases SET author = NULL")
        .execute(&mut *deletion)
        .await
        .unwrap();
    let deleted = async {
        let waits = "SELECT count(*) > 0 FROM pg_stat_activity
                     WHERE datname = current_database() AND wait_event_type = 'Lock'";
        while !sqlx::query_scalar::<_, bool>(waits)
            .fetch_one(&site.pool)
            .await
            .unwrap()
        {
            tokio::task::yield_now().await;
        }
        deletion.commit().await.unwrap();
    };
    let withdrawn = json!({"ended": "withdrawn"});
    let (ended, ()) = tokio::join!(end(&site, &order, withdrawn), deleted);
    assert!(says(&ended.1, [(id, "shown_again")]), "{ended:?}");
    assert_eq!(fallen(&site).await, []);
}

#[sqlx::test(migrations = false)]
async fn the_author_reads_of_an_order_and_its_end_only_once_its_silence_is_over(pool: PgPool) {
    let site = Site::start(pool).await;
    let [told, silent] = ["told", "silent"].map(post);
    for id in [told, silent] {
        site.publish(id, account(1)).await;
    }
    let day = sqlx::query_scalar("SELECT floor(extract(epoch FROM now()))::bigint + 86400");
    let day: i64 = day.fetch_one(&site.pool).await.unwrap();
    enter(&site, "staff moderate", &against("AO-1", &[told], None)).await;
    let case_id = site.first_case().await;
    site.decide(&case_id, "staff moderate", &removal()).await;
    let mut body = against("AO-2", &[told, silent], None);
    body["silent_until"] = json!(day);
    let (_, order) = enter(&site, "staff moderate", &body).await;
    let case_id = case_of(&order, silent);
    site.decide(&case_id, "staff moderate", &removal()).await;
    let (status, ended) = end(&site, &order, json!({"ended": "withdrawn"})).await;
    let expected = [(told, "removed_before"), (silent, "shown_again")];
    assert!(says(&ended, expected), "{status} {ended}");
    assert_eq!(site.withheld(silent).await, None);

    let stated = statements(&site, account(1)).await;
    let references = |statement: &Value| -> Vec<Value> {
        let orders = statement["orders"].as_array().into_iter().flatten();
        orders.map(|o| o["order"]["reference"].clone()).collect()
    };
    assert_eq!(stated.len(), 1);
    assert_eq!(references(&stated[0]), ["AO-1"]);
    assert_eq!(fallen(&site).await, []);
    let events = site.events().await.len();

    sqlx::query("UPDATE moderation.orders SET silent_until = 1")
        .execute(&site.pool)
        .await
        .unwrap();
    ws_moderation::clear_contacts_now(&site.state)
        .await
        .unwrap();
    let stated = statements(&site, account(1)).await;
    let of = |case: &str| stated.iter().find(|s| s["case_id"] == case).cloned();
    let of = of(&case_id).unwrap_or_default();
    assert_eq!(
        (references(&of), of["reversed_at"].is_i64()),
        (vec![json!("AO-2")], true)
    );
    assert_eq!(fallen(&site).await, [(case_id, account(1))]);
    assert_eq!(
        site.events().await.len(),
        events,
        "nobody hears of a removal that is over"
    );
}
