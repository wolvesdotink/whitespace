//! What the side that paid has against a part, and what the other side says to
//! that, over HTTP. What staff decide, and what becomes of the money, stands in
//! `bins/ws-api/tests/organisation_accounts.rs`.

use crate::common;

use std::sync::Arc;
use std::sync::atomic::Ordering::SeqCst;

use axum::http::StatusCode;
use common::table::{DAY, ORGANISATION, START, labelled_post};
use common::work::{UNTIL, Work, priced};
use common::{Reply, TestBlockCheck, TestStanding, account};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_collaborations::{DraftRecords, RequestRecords};
use ws_core::{
    CollaborationDrafts, CollaborationRequests, DraftStanding, GoesLive, PartStage, PartsMoney,
    parse_hex,
};
use ws_protocol::{ContentId, UnixTime};

const CONFLICT: StatusCode = StatusCode::CONFLICT;

impl Work {
    /// Terms hold that name a post with a price for each of `shows`. Returns the
    /// keys of the parts.
    async fn paid_parts(&self, shows: &[&str], rounds: u8) -> Vec<String> {
        let parts: Vec<_> = shows.iter().map(|shows| (*shows, Some(5000))).collect();
        let mut terms = priced(1, &parts);
        terms["change_rounds"] = json!(rounds);
        self.agree(terms).await;
        let parts = self.table.parts(1).await.body["parts"].clone();
        let parts = parts.as_array().unwrap().iter();
        parts
            .map(|part| part["key"].as_str().unwrap().to_owned())
            .collect()
    }

    fn at(&self, key: &str, stage: PartStage) {
        self.money.at(parse_hex(key.as_bytes()).unwrap(), stage);
    }

    /// The side that pays, or the other one, says `text` about the part `key` at
    /// `path`.
    async fn say(&self, pays: bool, path: &str, key: &str, text: &str) -> Reply {
        let (who, query) = if pays {
            (3, self.organisation.as_str())
        } else {
            (1, "")
        };
        let path = format!("/requests/{}/{path}{query}", self.table.id);
        let body = json!({ "part": key, "text": text });
        self.table
            .site
            .tell("POST", account(who), &path, body)
            .await
    }

    async fn object(&self, key: &str, text: &str) -> Reply {
        self.say(true, "objections", key, text).await
    }

    async fn answer(&self, key: &str, text: &str) -> Reply {
        self.say(false, "objections/answer", key, text).await
    }

    /// The first part as the organisation reads it, and as the other side does.
    async fn read(&self) -> [Value; 2] {
        let path = format!("/requests/{}/parts{}", self.table.id, self.organisation);
        let paid = self.table.site.ask("GET", account(3), &path).await;
        let delivered = self.table.parts(1).await;
        [paid, delivered].map(|parts| parts.body["parts"][0].clone())
    }

    async fn submit(&self, text: &str) -> (Reply, ContentId) {
        let post = labelled_post(1, text, true);
        let reply = self.table.submit(1, (1, 0), &post).await;
        (reply, ContentId::of(&post))
    }

    fn day(&self, day: u64) {
        self.table.keys.clock.store(START + day * DAY, SeqCst);
    }
}

#[sqlx::test(migrations = false)]
async fn whoever_paid_objects_once_to_a_part_that_is_live(pool: PgPool) {
    let work = Work::start(pool).await;
    let keys = work.paid_parts(&["A", "B"], 2).await;
    let [live, waits] = keys.as_slice() else {
        panic!("{keys:?}")
    };
    work.at(live, PartStage::Live);
    work.at(waits, PartStage::Waits);
    let [paid, delivered] = work.read().await;
    assert_eq!(paid["object_until"], UNTIL);
    assert_eq!(delivered["object_until"], Value::Null);
    let unknown = "07".repeat(32);
    for refused in [
        work.say(false, "objections", live, "It is mine.").await,
        work.object(waits, "Nothing came.").await,
        work.object(&unknown, "Nothing came.").await,
    ] {
        refused.assert_refused(CONFLICT, "cannot_object");
    }
    let empty = work.object(live, " ").await;
    empty.assert_refused(StatusCode::BAD_REQUEST, "invalid_note");
    let moved = || work.money.moved.lock().unwrap().clone();
    assert_eq!(moved(), []);

    let once = [(parse_hex(live.as_bytes()).unwrap(), PartStage::Objected)];
    for _ in 0..2 {
        let objected = work.object(live, "It names no studio.").await;
        objected.assert_status(StatusCode::OK);
        assert_eq!(moved(), once);
    }
    let other = work.object(live, "It is too short.").await;
    other.assert_refused(CONFLICT, "objection_closed");
    for part in work.read().await {
        assert_eq!(part["money"], "objected");
        assert_eq!(part["object_until"], Value::Null);
        assert_eq!(
            part["objection"],
            json!({
                "text": "It names no studio.", "objected_at": START,
                "answer_by": START + 7 * DAY, "statement": null, "stated_at": null,
                "decide_by": UNTIL, "decision": null,
            })
        );
    }
    let told = work.table.site.told(&work.table.id).await;
    let told = told.iter().filter(|(_, change)| change == "part_objected");
    assert_eq!(told.map(|(who, _)| *who).collect::<Vec<_>>(), [account(1)]);
}

/// The hub withholds the first of two parts as it publishes them.
#[sqlx::test(migrations = false)]
async fn whoever_paid_does_not_read_that_the_hub_withholds_a_part(pool: PgPool) {
    let work = Work::start(pool.clone()).await;
    let keys = work.paid_parts(&["A", "B"], 2).await;
    let (id, query) = (&work.table.id, &work.organisation);
    let moves = PartsMoney(Arc::new(work.money.clone()));
    let state = work.table.state().with_extension(moves);
    let state = state.with_project_founding(work.table.projects.clone());
    for (part, key) in (0..).zip(&keys) {
        work.at(key, PartStage::Waits);
        let post = labelled_post(1, &format!("Door {part}."), true);
        let submitted = work.table.submit(1, (1, part), &post).await;
        submitted.assert_status(StatusCode::CREATED);
        let draft = ContentId::of(&post);
        let approval = format!("/requests/{id}/drafts/{}/approval{query}", draft.to_text());
        let approved = work.table.site.ask("POST", account(3), &approval).await;
        approved.assert_status(StatusCode::OK);
        let (at, is_withheld) = (UnixTime::from_secs(START), part == 0);
        let mut tx = pool.begin().await.unwrap();
        let live = DraftRecords.draft_goes_live(&state, &mut tx, &draft, None, at, is_withheld);
        assert!(matches!(live.await.unwrap(), GoesLive::Live { .. }));
        tx.commit().await.unwrap();
    }
    let parts = async |of: &str, who: u8| {
        let path = format!("/requests/{id}/parts{of}");
        let read = work.table.site.ask("GET", account(who), &path).await;
        read.body["parts"].clone()
    };
    let mut paid = parts(query, 3).await;
    for (part, key) in paid.as_array_mut().unwrap().iter_mut().zip(&keys) {
        assert_eq!(part["key"], *key);
        part["key"] = Value::Null;
        part["drafts"][0]["id"] = Value::Null;
    }
    assert_eq!(paid[0], paid[1]);
    assert_eq!(paid[0]["object_until"], START + 7 * DAY);
    let gone = |parts: &Value| [0, 1].map(|at| parts[at]["drafts"][0]["gone_at"].clone());
    assert_eq!(gone(&parts("", 1).await), [json!(START), Value::Null]);

    let exported = work.table.site.export(account(ORGANISATION)).await;
    let drafts = exported.iter().filter(|record| record["kind"] == "draft");
    let drafts: Vec<_> = drafts.map(|record| &record["data"]["gone_at"]).collect();
    assert_eq!(drafts, [&Value::Null, &Value::Null]);
    let mut conn = pool.acquire().await.unwrap();
    let open = DraftRecords.has_open_part(&state, &mut conn, &[0x11; 16], None);
    assert!(!open.await.unwrap());

    // As for any other live part.
    work.day(7);
    let late = work.object(&keys[0], "It names no studio.").await;
    late.assert_refused(CONFLICT, "cannot_object");
    let back = json!({ "number": 1, "part": 0 });
    let path = format!("/requests/{id}/parts/return{query}");
    let back = work.table.site.tell("POST", account(3), &path, back).await;
    back.assert_refused(CONFLICT, "part_live");
    work.day(6);
    let objected = work.object(&keys[0], "It names no studio.").await;
    objected.assert_status(StatusCode::OK);
    assert_eq!(gone(&objected.body["parts"]), [Value::Null, Value::Null]);
}

#[sqlx::test(migrations = false)]
async fn a_draft_is_objected_to_once_no_changes_can_be_asked_for(pool: PgPool) {
    let work = Work::start(pool.clone()).await;
    let keys = work.paid_parts(&["A"], 1).await;
    work.at(&keys[0], PartStage::Waits);
    let (_, first) = work.submit("A door.").await;
    let early = work.object(&keys[0], "It is a window.").await;
    early.assert_refused(CONFLICT, "cannot_object");
    let drafts = format!("/requests/{}/drafts", work.table.id);
    let changes = format!("{drafts}/{}/changes{}", first.to_text(), work.organisation);
    let note = json!({ "note": "It is a window." });
    let asked = work.table.site.tell("POST", account(3), &changes, note);
    asked.await.assert_status(StatusCode::OK);
    let (_, second) = work.submit("Another door.").await;
    let objected = work.object(&keys[0], "It is a window again.").await;
    objected.assert_status(StatusCode::OK);
    let answers = [
        &objected.body["parts"][0]["drafts"][0],
        &work.read().await[1]["drafts"][0],
    ]
    .map(|draft| draft["answer"].clone());
    assert_eq!(answers, ["objected", "objected"]);

    // Neither a yes nor silence publishes it any more.
    let approval = format!(
        "{drafts}/{}/approval{}",
        second.to_text(),
        work.organisation
    );
    let approved = work.table.site.ask("POST", account(3), &approval).await;
    assert_eq!(approved.status, CONFLICT);
    let mut conn = pool.acquire().await.unwrap();
    let standing = DraftRecords.lock_draft(&mut conn, &second).await.unwrap();
    assert!(matches!(standing, DraftStanding::NotApproved));
}

/// The organisation objected to the only draft on the first day.
async fn objected_draft(pool: PgPool) -> Work {
    let work = Work::start(pool).await;
    let keys = work.paid_parts(&["A"], 0).await;
    work.at(&keys[0], PartStage::Waits);
    let (submitted, _) = work.submit("A door.").await;
    submitted.assert_status(StatusCode::CREATED);
    let objected = work.object(&keys[0], "It is a window.").await;
    objected.assert_status(StatusCode::OK);
    work
}

/// How many drafts staff can read on the day `day`.
async fn kept(work: &Work, day: u64) -> i64 {
    work.day(day);
    let state = work.table.state();
    ws_collaborations::forget_old_drafts(&state).await.unwrap();
    let kept = "SELECT count(*) FROM collaborations.drafts WHERE envelope IS NOT NULL";
    work.table.site.count(kept).await
}

#[sqlx::test(migrations = false)]
async fn the_hub_keeps_an_objected_draft_until_staff_decide(pool: PgPool) {
    let work = objected_draft(pool.clone()).await;
    assert_eq!(kept(&work, 62).await, 1);
    let decide = "UPDATE collaborations.objections
                  SET decided_at = 1, returned = true, reason = 'It is a window.', staff = $1";
    let decide = sqlx::query(decide).bind(vec![1u8; 16]);
    decide.execute(&pool).await.unwrap();
    assert_eq!(kept(&work, 62).await, 0);
}

#[sqlx::test(migrations = false)]
async fn a_draft_about_which_nobody_decided_goes_after_the_money(pool: PgPool) {
    let work = objected_draft(pool).await;
    assert_eq!(kept(&work, 89).await, 1);
    assert_eq!(kept(&work, 91).await, 0);
}

#[sqlx::test(migrations = false)]
async fn the_other_side_answers_an_objection_once_within_seven_days(pool: PgPool) {
    let work = Work::start(pool.clone()).await;
    let keys = work.paid_parts(&["A", "B", "C", "D"], 2).await;
    for key in &keys {
        work.at(key, PartStage::Live);
    }
    for key in &keys[..3] {
        let objected = work.object(key, "It names no studio.").await;
        objected.assert_status(StatusCode::OK);
    }
    // Both signed this one away.
    work.at(&keys[2], PartStage::Back);
    let own = work
        .say(true, "objections/answer", &keys[0], "It is so.")
        .await;
    let none = work.answer(&keys[3], "It is not so.").await;
    for refused in [own, none] {
        refused.assert_refused(StatusCode::NOT_FOUND, "objection_not_found");
    }
    let gone = work.answer(&keys[2], "It is not so.").await;
    gone.assert_refused(CONFLICT, "objection_closed");
    // A block keeps nobody from the money.
    TestBlockCheck::block(&pool, account(ORGANISATION), account(1)).await;
    work.day(7);
    for _ in 0..2 {
        let answered = work.answer(&keys[0], "The last line names it.").await;
        answered.assert_status(StatusCode::OK);
    }
    let other = work.answer(&keys[0], "It is not so.").await;
    other.assert_refused(CONFLICT, "objection_closed");
    let read = &work.read().await[0]["objection"];
    let said = (&read["statement"], &read["stated_at"]);
    assert_eq!(
        said,
        (&json!("The last line names it."), &json!(START + 7 * DAY))
    );
    let clock = &work.table.keys.clock;
    clock.store(START + 7 * DAY + 1, SeqCst);
    let late = work.answer(&keys[1], "It is not so.").await;
    late.assert_refused(CONFLICT, "objection_closed");
}

#[sqlx::test(migrations = false)]
async fn what_a_side_said_goes_with_the_request_and_with_its_account(pool: PgPool) {
    let work = Work::start(pool.clone()).await;
    let keys = work.paid_parts(&["A"], 2).await;
    work.at(&keys[0], PartStage::Live);
    work.object(&keys[0], "It names no studio.").await;
    work.answer(&keys[0], "The last line names it.").await;
    let request = parse_hex(work.table.id.as_bytes()).unwrap();
    let mut conn = pool.acquire().await.unwrap();
    // Each side can report what the other one said.
    for (reader, said) in [
        (1, "It names no studio."),
        (ORGANISATION, "The last line names it."),
    ] {
        let reader = account(reader);
        let reported = RequestRecords.reported_request(&mut conn, &request, &reader, false);
        let words = reported.await.unwrap().unwrap().words;
        assert_eq!(words.answers, [said]);
    }

    let said = async || {
        let [paid, delivered] = work.read().await.map(|part| {
            let objection = &part["objection"];
            [objection["text"].clone(), objection["statement"].clone()]
        });
        let exported = work.table.site.export(account(1)).await;
        let exported = exported.iter().find(|record| record["kind"] == "objection");
        let exported = &exported.unwrap()["data"];
        assert_eq!(
            [&exported["text"], &exported["statement"]],
            [&delivered[0], &delivered[1]]
        );
        (paid, delivered)
    };
    let text = || json!("It names no studio.");
    let statement = || json!("The last line names it.");
    let both = ([text(), statement()], [text(), statement()]);
    assert_eq!(said().await, both);
    let withheld = RequestRecords.withhold_request(&mut conn, &request, [7; 16]);
    assert!(withheld.await.unwrap());
    let own = ([text(), Value::Null], [Value::Null, statement()]);
    assert_eq!(said().await, own);
    let lifted = RequestRecords.lift_request(&mut conn, &request, [7; 16]);
    lifted.await.unwrap();
    assert_eq!(said().await, both);

    // At once, and after the handler ran.
    TestStanding::delete(&pool, account(1)).await;
    let left = [text(), Value::Null];
    let read = |part: &Value| {
        let objection = &part["objection"];
        [objection["text"].clone(), objection["statement"].clone()]
    };
    assert_eq!(read(&work.read().await[0]), left);
    work.table.site.run_outbox().await;
    let stored: (Option<String>, Option<String>) =
        sqlx::query_as("SELECT text, statement FROM collaborations.objections")
            .fetch_one(&pool)
            .await
            .unwrap();
    assert_eq!(stored, (Some("It names no studio.".to_owned()), None));
}
