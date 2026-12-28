//! The transparency numbers of a year, and the step that publishes them.

use crate::common;

use axum::http::StatusCode;
use common::{
    Site, account, decide_complaint, guideline, hex, illegal, post, removal, reversal_removing,
    send_complaint_decision,
};
use serde_json::{Value, json};
use sqlx::PgPool;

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
    assert_eq!(counted["not_counted"].take()[0], "authority_orders");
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
        "reviewer_counted_from": "2025-03-01",
        "not_counted": null,
    });
    assert_eq!(counted, expected);
    let next = &draft(&site, 2026).await["exact"]["complaint_decisions"];
    assert_eq!(next, &tally(json!({"author_reversed": 1}), Some(100)));
}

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
