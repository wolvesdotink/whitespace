//! A decision that staff take back without a complaint, and who may.

use crate::common;

use axum::http::StatusCode;
use common::{Site, account, decide_complaint, guideline, own_list, post, removal, statements};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_core::ContentCases as _;
use ws_protocol::ContentId;

async fn take_back(
    site: &Site,
    case_id: &str,
    signature: &str,
    reasons: &str,
) -> (StatusCode, Value) {
    let path = format!("/moderation/cases/{case_id}/take-back");
    let body = json!({ "reasons": reasons }).to_string().into_bytes();
    site.send("POST", &path, signature, body).await
}

/// The status and the code with which `signature` takes the decision of `case_id` back.
async fn refused(site: &Site, case_id: &str, signature: &str) -> (u16, String) {
    let (status, answer) = take_back(site, case_id, signature, "It is satire.").await;
    let code = answer["code"].as_str().unwrap_or_default();
    (status.as_u16(), code.to_owned())
}

/// Publishes a post of account 1, which account 10 reports, and decides its case
/// as `signature`.
async fn decided(site: &Site, seed: &str, signature: &str, decision: Value) -> (ContentId, String) {
    let id = post(seed);
    site.publish(id, account(1)).await;
    site.report(account(10), &guideline(id)).await;
    let case_id = site.first_case().await;
    let (status, answer) = site.decide(&case_id, signature, &decision).await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    (id, case_id)
}

#[sqlx::test(migrations = false)]
async fn staff_take_a_decision_back_once_and_its_author_reads_why(pool: PgPool) {
    let site = Site::start(pool).await;
    let (id, case_id) = decided(&site, "satire", "staff moderate", removal()).await;
    let take = |reasons| take_back(&site, &case_id, "staff moderate", reasons);
    let (_, empty) = take(" ").await;
    assert_eq!(empty["pointer"], "/reasons", "{empty}");
    assert!(site.withheld(id).await.is_some());

    let (status, answer) = take("It is satire.").await;
    assert_eq!(status, StatusCode::CREATED, "{answer}");
    assert_eq!(answer["taken_back_by"], answer["staff"]);
    assert_eq!(site.withheld(id).await, None);
    assert_eq!(
        take("It is satire.").await,
        (StatusCode::OK, answer.clone())
    );
    let nothing = (409, "nothing_to_take_back".to_owned());
    assert_eq!(refused(&site, &case_id, "staff second").await, nothing);

    let read = statements(&site, account(1)).await.remove(0);
    let taken_back = &answer["taken_back"];
    assert_eq!(taken_back["reasons"], "It is satire.");
    assert_eq!(&read["taken_back"], taken_back);
    assert_eq!(read["reversed_at"], taken_back["taken_back_at"]);
    assert_eq!(read["complaint"], json!({"state": "not_available"}));
    let theirs = own_list(&site, account(10), "reports").await.remove(0);
    let theirs = &theirs["decision"];
    assert_eq!(theirs["reversed_at"], taken_back["taken_back_at"]);
    let told = site
        .published("decision_taken_back", "case_id", "account")
        .await;
    assert_eq!(told, [(case_id.clone(), account(1))]);
    let logged = site.logged().await;
    let taken = logged
        .iter()
        .filter(|entry| entry.1 == "decision_take_back");
    assert_eq!(taken.count(), 1);
    let complaint = json!({"case_id": case_id, "explanation": "Again."});
    let (_, late) = site.complain(account(1), &complaint).await;
    assert_eq!(late["code"], "decision_taken_back", "{late}");

    let kept = json!({"outcome": "no_action", "explanation": "Satire."});
    let (_, kept) = decided(&site, "kept", "staff moderate", kept).await;
    assert_eq!(refused(&site, &kept, "staff moderate").await, nothing);
    let unknown = (404, "case_not_found".to_owned());
    assert_eq!(
        refused(&site, &"0".repeat(32), "staff second").await,
        unknown
    );
}

#[sqlx::test(migrations = false)]
async fn only_an_owner_takes_back_what_is_not_the_members_own_to_undo(pool: PgPool) {
    let site = Site::start(pool).await;
    let (_, theirs) = decided(&site, "theirs", "staff second", removal()).await;
    let (_, terrorist) = decided(&site, "terrorist", "staff moderate", removal()).await;
    let (_, known) = decided(&site, "known", "staff moderate", removal()).await;
    let (_, stands) = decided(&site, "stands", "staff moderate", removal()).await;
    let illegal = "UPDATE moderation.decisions
                   SET ground = 'illegal', law = 'A law', rule = NULL, told_at = decided_at,
                       terrorist = case_id = decode($1, 'hex'),
                       matched = nullif(case_id = decode($2, 'hex'), false)
                   WHERE case_id IN (decode($1, 'hex'), decode($2, 'hex'))";
    let illegal = sqlx::query(illegal).bind(&terrorist).bind(&known);
    let illegal = illegal.execute(&site.pool).await;
    illegal.unwrap_or_else(|err| panic!("{err}"));

    let complaint = json!({"case_id": stands, "explanation": "It is satire."});
    let (_, complaint) = site.complain(account(1), &complaint).await;
    let open = (409, "complaint_open".to_owned());
    assert_eq!(refused(&site, &stands, "staff second").await, open);
    let complaint = complaint["complaint_id"].as_str().unwrap_or_default();
    decide_complaint(&site, complaint, "staff second", "upheld", "It mocks.").await;

    for case_id in [&theirs, &terrorist, &known, &stands] {
        let owner_only = (403, "owner_only".to_owned());
        assert_eq!(refused(&site, case_id, "staff moderate").await, owner_only);
        let (status, answer) = take_back(&site, case_id, "staff second", "A court says so.").await;
        assert_eq!(status, StatusCode::CREATED, "{answer}");
    }
    let mut conn = site
        .pool
        .acquire()
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let post = post("stands");
    let removed = ws_moderation::Cases.removed_for_good(&mut conn, &post);
    assert!(matches!(removed.await, Ok(false)));
}
