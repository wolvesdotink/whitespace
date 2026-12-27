//! The drafts of the parts of terms that hold, over HTTP. What the hub checks
//! of a post itself stands in `bins/ws-api/tests/collaborations.rs`.

use crate::common;

use std::sync::atomic::Ordering::SeqCst;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::table::{DAY, START, TODAY, Table, device, labelled_post, post, posts, story};
use common::{Reply, TestBlockCheck, TestStanding, account};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_collaborations::RequestRecords;
use ws_core::CollaborationRequests;
use ws_protocol::post::TextBlock;
use ws_protocol::story::{Story, StoryContent};
use ws_protocol::{ContentId, UnixTime};

impl Table {
    async fn draft(&self, who: u8, post: &[u8]) -> Reply {
        let draft = ContentId::of(post).to_text();
        let path = format!("/requests/{}/drafts/{draft}", self.id);
        self.site.ask("GET", account(who), &path).await
    }
}

/// The ids of the drafts of each part in a reply.
fn drafts(parts: &Value) -> Vec<Vec<&str>> {
    let mut all = Vec::new();
    for part in parts["parts"].as_array().unwrap() {
        let drafts = part["drafts"].as_array().unwrap().iter();
        all.push(drafts.map(|draft| draft["id"].as_str().unwrap()).collect());
    }
    all
}

#[sqlx::test(migrations = false)]
async fn both_sides_read_a_draft_and_nobody_else(pool: PgPool) {
    let table = Table::start(pool).await;
    let nothing = json!({ "holds": null, "parts": [] });
    assert_eq!(table.parts(1).await.body, nothing);
    let draft = post(1, "The door.");
    let early = table.submit(1, (1, 0), &draft).await;
    early.assert_refused(StatusCode::CONFLICT, "terms_changed");
    table.agree_on(posts(1, &["The door.", "The room."])).await;

    let submitted = table.submit(1, (1, 1), &draft).await;
    let body = submitted.assert_status(StatusCode::CREATED);
    let expected = json!({ "id": ContentId::of(&draft).to_text(),
        "submitted_at": START, "answer_by": START + 7 * DAY,
        "answer": null, "answered_at": null, "note": null, "live_at": null });
    let parts = json!([{ "drafts": [] }, { "drafts": [expected] }]);
    assert_eq!(body, &json!({ "holds": 1, "parts": parts }));
    // A repeat finds it, later too.
    table.keys.clock.store(START + 5, SeqCst);
    let again = table.submit(1, (1, 1), &draft).await;
    assert_eq!(again.assert_status(StatusCode::OK), body);
    assert_eq!(table.parts(2).await.assert_status(StatusCode::OK), body);
    for reader in [1, 2] {
        let read = table.draft(reader, &draft).await;
        let read = read.assert_status(StatusCode::OK);
        assert_eq!(read["post"], URL_SAFE_NO_PAD.encode(&draft));
    }
    for refused in [
        table.parts(3).await,
        table.submit(3, (1, 0), &post(3, "Mine.")).await,
        table.draft(3, &draft).await,
    ] {
        refused.assert_refused(StatusCode::NOT_FOUND, "request_not_found");
    }
}

#[sqlx::test(migrations = false)]
async fn a_draft_is_for_one_part_that_its_side_delivers(pool: PgPool) {
    let table = Table::start(pool).await;
    let mut terms = posts(1, &["The door.", "The room.", "The yard."]);
    terms["parts"][2]["kind"] = json!("story");
    table.agree_on(terms).await;
    let (conflict, missing) = (StatusCode::CONFLICT, StatusCode::NOT_FOUND);
    for (who, by, part, status, code) in [
        (1, 1, (2, 0), conflict, "terms_changed"),
        (1, 1, (1, 3), missing, "part_not_found"),
        // A story is no post, and the other side delivers neither.
        (1, 1, (1, 2), missing, "part_not_found"),
        (2, 2, (1, 0), missing, "part_not_found"),
        (1, 2, (1, 0), StatusCode::FORBIDDEN, "wrong_account"),
    ] {
        let refused = table.submit(who, part, &post(by, "A door.")).await;
        refused.assert_refused(status, code);
    }
    let draft = post(1, "A door.");
    let submitted = table.submit(1, (1, 0), &draft).await;
    submitted.assert_status(StatusCode::CREATED);
    let second = table.submit(1, (1, 0), &post(1, "Two doors.")).await;
    second.assert_refused(conflict, "draft_waits");

    // The same post is no draft of another request either.
    let other = Table {
        id: table.site.requested(1, 3, 2).await,
        ..table
    };
    other.site.answer(3, &other.id, "accept").await;
    let used = other.submit(1, (1, 0), &draft).await;
    used.assert_refused(conflict, "draft_used");
}

#[sqlx::test(migrations = false)]
async fn a_draft_of_a_paid_part_carries_the_label(pool: PgPool) {
    let table = Table::start(pool).await;
    let mut terms = posts(1, &["The door.", "The room."]);
    terms["parts"][0]["kind"] = json!("story");
    table.agree_on_prices(terms).await;
    let text = StoryContent::Text(TextBlock::new("At the door.").unwrap());
    let story = Story::new(account(1), UnixTime::from_secs(START), text).unwrap();
    for (label, status) in [
        (false, StatusCode::UNPROCESSABLE_ENTITY),
        (true, StatusCode::CREATED),
    ] {
        let story = story.clone().with_paid_partnership(label);
        let story = story.sign(&device(1)).unwrap();
        let story = json!({ "story": URL_SAFE_NO_PAD.encode(story.as_bytes()) });
        let post = labelled_post(1, "A room.", label);
        for submitted in [
            table.submit_content(1, story).await,
            table.submit(1, (1, 1), &post).await,
        ] {
            assert_eq!(submitted.status, status, "{:?}", submitted.body);
            if !label {
                assert_eq!(submitted.body["code"], "missing_partnership_label");
            }
        }
    }
}

#[sqlx::test(migrations = false)]
async fn a_draft_comes_by_the_last_day(pool: PgPool) {
    let table = Table::start(pool).await;
    table.agree_on(posts(1, &["The door.", "The room."])).await;
    let start_of_today = u64::from(TODAY) * DAY;
    table.keys.clock.store(start_of_today + 2 * DAY - 1, SeqCst);
    let last = table.submit(1, (1, 0), &post(1, "A door.")).await;
    last.assert_status(StatusCode::CREATED);
    table.keys.clock.store(start_of_today + 2 * DAY, SeqCst);
    let late = table.submit(1, (1, 1), &post(1, "A room.")).await;
    late.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "last_day_passed");
}

#[sqlx::test(migrations = false)]
async fn a_part_keeps_its_drafts_while_its_words_stay(pool: PgPool) {
    let table = Table::start(pool).await;
    table
        .agree_on(posts(1, &["A door.", "A room.", "A door."]))
        .await;
    let posted = ["One.", "Two.", "Three."].map(|text| post(1, text));
    for (part, draft) in (0..).zip(&posted) {
        let submitted = table.submit(1, (1, part), draft).await;
        submitted.assert_status(StatusCode::CREATED);
    }
    let [one, two, three] = posted.map(|draft| ContentId::of(&draft).to_text());
    table
        .agree_on(posts(2, &["A room.", "A door.", "Two doors.", "A door."]))
        .await;
    let parts = table.parts(2).await.body;
    assert_eq!(
        drafts(&parts),
        [vec![&two[..]], vec![&one], vec![], vec![&three]]
    );
}

#[sqlx::test(migrations = false)]
async fn a_removal_a_block_and_a_deletion_end_drafts(pool: PgPool) {
    let table = Table::start(pool.clone()).await;
    table.agree_on(posts(1, &["The door.", "The room."])).await;
    let draft = post(1, "A door.");
    table.submit(1, (1, 0), &draft).await;
    let before = table.parts(2).await.body;
    TestBlockCheck::block(&pool, account(2), account(1)).await;
    let blocked = table.submit(1, (1, 1), &post(1, "A room.")).await;
    blocked.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "not_reachable");
    assert_eq!(table.parts(2).await.body, before);
    TestBlockCheck::unblock(&pool).await;

    let request = ws_core::parse_hex(table.id.as_bytes()).unwrap();
    let mut conn = pool.acquire().await.unwrap();
    let withheld = RequestRecords.withhold_request(&mut conn, &request, [7; 16]);
    assert!(withheld.await.unwrap());
    let removed = table.submit(1, (1, 1), &post(1, "A room.")).await;
    removed.assert_refused(StatusCode::CONFLICT, "request_removed");
    let none = [vec![""; 0], vec![]];
    assert_eq!(drafts(&table.parts(2).await.body), none);
    let one = table.draft(2, &draft).await;
    one.assert_refused(StatusCode::NOT_FOUND, "draft_not_found");
    // The export keeps to that, and gives each side its own.
    let exported = async |who| {
        let records = table.site.export(account(who)).await.into_iter();
        let drafts = records.filter(|record| record["kind"] == "draft");
        drafts
            .map(|record| record["data"]["envelope"].clone())
            .collect::<Vec<_>>()
    };
    let own = json!(URL_SAFE_NO_PAD.encode(&draft));
    assert_eq!((exported(1).await, exported(2).await.len()), (vec![own], 0));
    RequestRecords
        .lift_request(&mut conn, &request, [7; 16])
        .await
        .unwrap();
    assert_eq!(table.parts(2).await.body, before);
    assert_eq!(exported(2).await, [Value::Null]);

    // At once, and after the handler ran.
    TestStanding::delete(&pool, account(1)).await;
    assert_eq!(drafts(&table.parts(2).await.body), none);
    let one = table.draft(2, &draft).await;
    one.assert_refused(StatusCode::NOT_FOUND, "draft_not_found");
    table.site.run_outbox().await;
    let left = "SELECT count(*) FROM collaborations.drafts";
    assert_eq!(table.site.count(left).await, 0);
}

#[sqlx::test(migrations = false)]
async fn a_draft_of_a_story_says_whom_it_mentions(pool: PgPool) {
    let table = Table::start(pool.clone()).await;
    let mut terms = posts(1, &["The door."]);
    terms["parts"][0]["kind"] = json!("story");
    table.agree_on(terms).await;
    let (story, opening) = story(1, START, "At the door.");
    let story = URL_SAFE_NO_PAD.encode(story.as_bytes());
    let mention = URL_SAFE_NO_PAD.encode(opening.to_bytes());
    let both = json!({ "story": story, "post": URL_SAFE_NO_PAD.encode(post(1, "A")) });
    let both = table.submit_content(1, both).await;
    both.assert_refused(StatusCode::BAD_REQUEST, "malformed");
    let submitted = json!({ "story": story, "mention": mention });
    let submitted = table.submit_content(1, submitted).await;
    submitted.assert_status(StatusCode::CREATED);
    let bytes = URL_SAFE_NO_PAD.decode(&story).unwrap();
    let read = table.draft(2, &bytes).await.body;
    assert_eq!(
        [&read["post"], &read["story"], &read["mention"]],
        [&Value::Null, &json!(story), &json!(mention)]
    );

    TestStanding::delete(&pool, account(3)).await;
    table.site.run_outbox().await;
    let read = table.draft(2, &bytes).await.body;
    assert_eq!(
        [&read["story"], &read["mention"]],
        [&json!(story), &Value::Null]
    );
}
