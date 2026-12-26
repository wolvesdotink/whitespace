//! Manifestly unfounded reports: the steps up to setting the reports of an
//! account aside, what always goes through, and what a complaint lifts.

use crate::common;

use axum::http::StatusCode;
use common::{
    Site, account, decide_complaint, export, guideline, hex, own_list, post, removal,
    reversal_removing, send_complaint_decision,
};
use serde_json::{Value, json};
use sqlx::PgPool;

/// Publishes the post `seed`, which the accounts `by` report as spam. Answers
/// its case and the ids of the reports.
async fn reported<const N: usize>(site: &Site, seed: &str, by: [u8; N]) -> (String, [String; N]) {
    reported_as(site, "spam", seed, by).await
}

/// [`reported`] in `category`.
async fn reported_as<const N: usize>(
    site: &Site,
    category: &str,
    seed: &str,
    by: [u8; N],
) -> (String, [String; N]) {
    let mut body = guideline(post(seed));
    body["category"] = json!(category);
    site.publish(post(seed), account(1)).await;
    let mut ids = [const { String::new() }; N];
    for (id, reporter) in ids.iter_mut().zip(by) {
        let (_, received) = site.report(account(reporter), &body).await;
        *id = text(&received["report_id"]);
    }
    let case_id: Vec<u8> = sqlx::query_scalar(
        "SELECT case_id FROM moderation.reports WHERE encode(report_id, 'hex') = $1",
    )
    .bind(&ids[0])
    .fetch_one(&site.pool)
    .await
    .unwrap_or_else(|err| panic!("{err}"));
    (hex(&case_id), ids)
}

fn text(value: &Value) -> String {
    value.as_str().unwrap_or_default().to_owned()
}

/// Decides `case_id` as no action, with `unfounded`, and moves every decision
/// a minute back, so that the next report comes after it. Answers the pointer
/// of a refusal.
async fn decide(site: &Site, case_id: &str, unfounded: Value) -> Option<String> {
    let body = json!({"outcome": "no_action", "explanation": "Made up.", "unfounded": unfounded});
    let (_, answer) = site.decide(case_id, "staff moderate", &body).await;
    sqlx::query("UPDATE moderation.decisions SET decided_at = decided_at - 60")
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    answer["pointer"].as_str().map(str::to_owned)
}

/// The member `member` of the first report or complaint in the case.
async fn in_case(site: &Site, case_id: &str, list: &str, member: &str) -> Value {
    let path = format!("/moderation/cases/{case_id}");
    let (_, mut case) = site.staff_get(&path, "staff moderate").await;
    case[list][0][member].take()
}

/// The status and the code of an answer to a new report of `by`.
async fn sends(site: &Site, by: u8, seed: &str) -> (u16, Value) {
    site.publish(post(seed), account(1)).await;
    let (status, mut answer) = site.report(account(by), &guideline(post(seed))).await;
    (status.as_u16(), answer["code"].take())
}

/// The decision that `by` reads of their own report of the post `seed`.
async fn own_decision(site: &Site, by: u8, seed: &str) -> Value {
    let reports = own_list(site, account(by), "reports").await;
    let of_post = |report: &Value| report["post_id"] == post(seed).to_text();
    let report = reports.into_iter().find(of_post);
    report.map_or(Value::Null, |mut report| report["decision"].take())
}

#[sqlx::test(migrations = false)]
async fn reports_are_set_aside_after_a_warning_and_never_those_of_a_danger(pool: PgPool) {
    let site = Site::start(pool).await;
    let refused = Some("/unfounded".to_owned());
    let (first, [report]) = reported(&site, "first", [10]).await;
    let mut body = removal();
    body["unfounded"] = json!({ &report: "counted" });
    let (_, answer) = site.decide(&first, "staff moderate", &body).await;
    assert_eq!(answer["pointer"], "/unfounded", "a removal agrees with it");
    // Nothing but a first count follows from a first one.
    for measure in ["warned", "set_aside"] {
        assert_eq!(
            decide(&site, &first, json!({ &report: measure })).await,
            refused
        );
    }
    assert_eq!(
        decide(&site, &first, json!({ &report: "counted" })).await,
        None
    );

    let (warning, [report]) = reported(&site, "warning", [10]).await;
    let (before, [sent_before]) = reported(&site, "before", [10]).await;
    assert_eq!(
        decide(&site, &warning, json!({ &report: "warned" })).await,
        None
    );
    // The person had not read the warning when they sent this one.
    sqlx::query("UPDATE moderation.reports SET received_at = received_at - 3600")
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let too_early = decide(&site, &before, json!({ &sent_before: "set_aside" })).await;
    assert_eq!(too_early, refused);
    assert_eq!(decide(&site, &before, json!({})).await, None);

    let (_, [open]) = reported(&site, "open", [10]).await;
    let (after, [report]) = reported(&site, "after", [10]).await;
    assert_eq!(
        in_case(&site, &after, "reports", "reporter_record").await,
        json!({"reports": 3, "unfounded": 2, "measures": ["counted", "warned", "set_aside"]})
    );
    assert_eq!(
        decide(&site, &after, json!({ &report: "set_aside" })).await,
        None
    );
    let actions = site.logged().await.into_iter().map(|(_, action, _)| action);
    assert_eq!(actions.filter(|a| a == "reports_set_aside").count(), 1);
    // The same decision with another measure is another decision.
    let other = json!({"outcome": "no_action", "explanation": "Made up."});
    let (_, answer) = site.decide(&after, "staff moderate", &other).await;
    assert_eq!(answer["code"], "case_closed");

    let set_aside = own_decision(&site, 10, "after").await["unfounded"].take();
    assert_eq!(set_aside["measure"], "set_aside");
    let sent = own_list(&site, account(10), "reports").await[0]["received_at"].as_i64();
    let days = |until: i64| sent.map(|sent| (until - sent) / 86_400);
    assert_eq!(set_aside["until"].as_i64().and_then(days), Some(30));
    let (status, answer) = site.report(account(10), &guideline(post("open"))).await;
    assert_eq!(
        (status, &answer["report_id"]),
        (StatusCode::OK, &json!(open))
    );
    site.publish(post("another"), account(1)).await;
    let (_, answer) = site.report(account(10), &guideline(post("another"))).await;
    assert_eq!(answer["code"], "reports_set_aside");
    assert_eq!(answer["until"], set_aside["until"]);
    assert_eq!(sends(&site, 11, "of somebody else").await.0, 201);

    // A danger always goes through and cannot be called unfounded.
    for category in ["child_sexual_abuse", "violence_or_threat", "self_harm"] {
        let (case_id, [report]) = reported_as(&site, category, category, [10]).await;
        let record = in_case(&site, &case_id, "reports", "reporter_record").await;
        let marked = decide(&site, &case_id, json!({ &report: "counted" })).await;
        assert_eq!((record, marked), (Value::Null, refused.clone()));
    }

    sqlx::query("UPDATE moderation.reports SET set_aside_until = 1 WHERE unfounded = 'set_aside'")
        .execute(&site.pool)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    assert_eq!(sends(&site, 10, "once it ended").await.0, 201);
}

#[sqlx::test(migrations = false)]
async fn a_complaint_lifts_what_a_decision_said_of_a_report(pool: PgPool) {
    let site = Site::start(pool).await;
    for (seed, measure) in [("first", "counted"), ("second", "warned")] {
        let (case_id, [report]) = reported(&site, seed, [10]).await;
        assert_eq!(
            decide(&site, &case_id, json!({ report: measure })).await,
            None
        );
    }
    let (case_id, [ten, eleven, twelve]) = reported(&site, "third", [10, 11, 12]).await;
    let unfounded = json!({ &ten: "set_aside", &eleven: "counted" });
    assert_eq!(decide(&site, &case_id, unfounded).await, None);
    assert_eq!(
        sends(&site, 10, "refused").await,
        (403, json!("reports_set_aside"))
    );
    let mut complaints = Vec::new();
    for (by, report_id) in [(10, ten), (11, eleven), (12, twelve)] {
        let body = json!({"report_id": report_id, "explanation": "I meant it."});
        let (_, lodged) = site.complain(account(by), &body).await;
        complaints.push(text(&lodged["complaint_id"]));
    }
    assert_eq!(
        in_case(&site, &case_id, "complaints", "unfounded").await,
        true
    );
    let lift = async |complaint: &str| {
        decide_complaint(
            &site,
            complaint,
            "staff second",
            "unfounded_lifted",
            "You did.",
        )
        .await
    };
    // Nothing was said of the third report.
    assert_eq!(lift(&complaints[2]).await.1["pointer"], "/outcome");

    assert_eq!(lift(&complaints[0]).await.0, StatusCode::CREATED);
    let own = own_decision(&site, 10, "third").await;
    assert!(own["unfounded"]["lifted_at"].is_i64(), "{own}");
    assert_eq!(own["complaint"]["outcome"], "unfounded_lifted");
    assert_eq!(own["reversed_at"], Value::Null);
    let exported = export(&site, account(10)).await;
    assert!(
        exported
            .iter()
            .any(|record| record["data"]["unfounded"] == own["unfounded"])
    );
    assert_eq!(
        in_case(&site, &case_id, "complaints", "unfounded").await,
        Value::Null
    );
    // What was lifted counts no more, and nothing does after 184 days.
    let (next, _) = reported(&site, "taken again", [10]).await;
    for (days_ago, reports, unfounded) in [(0, 3, 2), (185, 0, 0)] {
        sqlx::query("UPDATE moderation.decisions SET decided_at = decided_at - $1 * 86400")
            .bind(days_ago)
            .execute(&site.pool)
            .await
            .unwrap_or_else(|err| panic!("{err}"));
        let record = in_case(&site, &next, "reports", "reporter_record").await;
        assert_eq!(
            (&record["reports"], &record["unfounded"]),
            (&json!(reports), &json!(unfounded))
        );
    }
    let of_eleven = async || own_decision(&site, 11, "third").await["unfounded"].take();
    assert_eq!(of_eleven().await["lifted_at"], Value::Null);

    // The third person was right about the post, so nobody's report was unfounded.
    let (status, answer) =
        send_complaint_decision(&site, &complaints[2], "staff second", &reversal_removing()).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    assert!(of_eleven().await["lifted_at"].is_i64());
}
