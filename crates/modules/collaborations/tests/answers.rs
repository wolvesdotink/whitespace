//! What the other side says to a draft, over HTTP and by the worker.

use crate::common;

use std::sync::atomic::Ordering::SeqCst;

use axum::http::StatusCode;
use common::table::{DAY, START, Table, posts};
use common::{Reply, TestBlockCheck, TestStanding, account};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_protocol::ContentId;

const CONFLICT: StatusCode = StatusCode::CONFLICT;

/// A table where the first side delivers the posts `shows`, with one round of
/// changes.
async fn table(pool: PgPool, shows: &[&str]) -> Table {
    let table = Table::start(pool).await;
    let mut terms = posts(1, shows);
    terms["change_rounds"] = json!(1);
    table.agree_on(terms).await;
    table
}

impl Table {
    async fn change(&self, draft: &str, note: &str) -> Reply {
        let path = format!("/requests/{}/drafts/{draft}/changes", self.id);
        let body = json!({ "note": note });
        self.site.tell("POST", account(2), &path, body).await
    }

    /// The worker runs `at` seconds after the start. Returns what the newest
    /// draft of the first part has for an answer then, and until when it waits.
    async fn worker(&self, at: u64) -> (Value, u64) {
        self.keys.clock.store(START + at, SeqCst);
        ws_collaborations::answer_drafts(&self.state())
            .await
            .unwrap();
        let newest = self.drafts(1, 0).await[0].clone();
        let answer_by = newest["answer_by"].as_u64().unwrap();
        (newest["answer"].clone(), answer_by - START)
    }

    /// Whom the module told of drafts, and what.
    async fn told(&self) -> Vec<(u8, String)> {
        let told = self.site.told(&self.id).await.into_iter();
        let told = told.filter(|(_, change)| {
            change.contains("draft") || change.contains("ask") || change.contains("due")
        });
        let who = |id| if id == account(1) { 1 } else { 2 };
        told.map(|(id, change)| (who(id), change)).collect()
    }
}

#[sqlx::test(migrations = false)]
async fn a_draft_goes_back_with_a_note_and_the_next_is_approved(pool: PgPool) {
    let table = table(pool, &["The door."]).await;
    let first = table.submitted(0, "A door.").await;
    let own = table.approve(1, &first).await;
    own.assert_refused(StatusCode::NOT_FOUND, "draft_not_found");
    let silent = table.change(&first, "").await;
    silent.assert_refused(StatusCode::BAD_REQUEST, "invalid_note");
    for _ in 0..2 {
        let changes = table.change(&first, "Show the handle.").await;
        changes.assert_status(StatusCode::OK);
    }
    let late = table.approve(2, &first).await;
    late.assert_refused(CONFLICT, "draft_changed");

    let second = table.submitted(0, "A door with a handle.").await;
    let drafts = table.drafts(1, 0).await;
    let read = |draft: &Value| {
        (
            draft["id"].clone(),
            draft["answer"].clone(),
            draft["note"].clone(),
        )
    };
    let changes = (json!(first), json!("changes"), json!("Show the handle."));
    let waits = (json!(second), Value::Null, Value::Null);
    assert_eq!((read(&drafts[0]), read(&drafts[1])), (waits, changes));
    // The hub keeps the words of the newest draft alone.
    let path = format!("/requests/{}/drafts/{first}", table.id);
    let gone = table.site.ask("GET", account(1), &path).await;
    gone.assert_refused(StatusCode::NOT_FOUND, "draft_not_found");

    let again = table.change(&second, "Once more.").await;
    again.assert_refused(CONFLICT, "no_rounds_left");
    for _ in 0..2 {
        let approved = table.approve(2, &second).await;
        let newest = &approved.assert_status(StatusCode::OK)["parts"][0]["drafts"][0];
        assert_eq!(
            (&newest["answer"], &newest["answered_at"]),
            (&json!("approved"), &json!(START))
        );
    }
    let late = table.change(&second, "Once more.").await;
    late.assert_refused(CONFLICT, "draft_changed");
    let told = [
        (2, "draft_submitted"),
        (1, "changes_asked"),
        (2, "draft_submitted"),
        (1, "draft_approved"),
    ];
    assert_eq!(
        table.told().await,
        told.map(|(who, what)| (who, what.to_owned()))
    );
}

#[sqlx::test(migrations = false)]
async fn silence_is_a_yes_a_day_after_the_reminder(pool: PgPool) {
    let table = table(pool, &["The door."]).await;
    table.submitted(0, "A door.").await;
    let (submitted, due) = (
        (2, "draft_submitted".to_owned()),
        (2, "answer_due".to_owned()),
    );
    assert_eq!(table.worker(6 * DAY - 1).await, (Value::Null, 7 * DAY));
    assert_eq!(table.told().await, std::slice::from_ref(&submitted));
    // A worker that was away for hours gives the whole day all the same.
    let late = 6 * DAY + 9_000;
    for _ in 0..2 {
        assert_eq!(table.worker(late).await, (Value::Null, late + DAY));
    }
    assert_eq!(table.told().await, [submitted, due]);
    assert_eq!(table.worker(late + DAY - 1).await.0, Value::Null);
    assert_eq!(table.worker(late + DAY).await.0, "approved_by_silence");
    assert_eq!(table.told().await[2..], [(1, "draft_approved".to_owned())]);
}

#[sqlx::test(migrations = false)]
async fn whoever_cannot_answer_does_not_agree_by_silence(pool: PgPool) {
    let table = table(pool.clone(), &["The door.", "The yard."]).await;
    let changed = table.submitted(1, "A yard.").await;
    table.change(&changed, "Show the gate.").await;
    let draft = table.submitted(0, "A door.").await;
    table.worker(6 * DAY).await;
    TestBlockCheck::block(&pool, account(2), account(1)).await;
    let blocked = table.approve(2, &draft).await;
    blocked.assert_refused(StatusCode::UNPROCESSABLE_ENTITY, "not_reachable");
    assert_eq!(table.worker(9 * DAY).await.0, Value::Null);
    TestBlockCheck::unblock(&pool).await;
    // The days are over, and the reminder of before counts for nothing: they
    // begin again, with a reminder of their own.
    assert_eq!(table.worker(10 * DAY).await, (Value::Null, 17 * DAY));
    assert_eq!(table.worker(16 * DAY).await, (Value::Null, 17 * DAY));
    // Whoever is suspended for an hour of the last day has another one.
    TestStanding::suspend(&pool, account(2)).await;
    assert_eq!(table.worker(16 * DAY + 3600).await.0, Value::Null);
    TestStanding::resume(&pool).await;
    let again = 16 * DAY + 7200;
    assert_eq!(table.worker(again).await, (Value::Null, again + DAY));
    assert_eq!(table.worker(again + DAY).await.0, "approved_by_silence");
    // Its words stand beside its signed bytes, for whoever submitted it.
    for (side, words) in [(1, json!(["A door."])), (2, Value::Null)] {
        let records = table.site.export(account(side)).await;
        let mut drafts = records.iter().filter(|record| record["kind"] == "draft");
        let approved = drafts.find(|draft| draft["data"]["answer"] == "approved_by_silence");
        assert_eq!(approved.unwrap()["data"]["words"], words);
        assert_eq!(
            table.drafts(side, 0).await[0]["answer"],
            "approved_by_silence"
        );
    }

    // Its words go with the account that wrote them.
    assert_eq!(table.drafts(1, 1).await[0]["note"], "Show the gate.");
    TestStanding::delete(&pool, account(2)).await;
    assert_eq!(table.drafts(1, 1).await[0]["note"], Value::Null);
    table.site.run_outbox().await;
    let left = "SELECT count(*) FROM collaborations.drafts WHERE note IS NOT NULL";
    assert_eq!(table.site.count(left).await, 0);
}

#[sqlx::test(migrations = false)]
async fn a_draft_the_hub_cannot_read_keeps_no_other_waiting(pool: PgPool) {
    let table = table(pool, &["The door.", "The room."]).await;
    let broken = table.submitted(0, "A door.").await;
    table.submitted(1, "A room.").await;
    let unchecked = "ALTER TABLE collaborations.drafts DROP CONSTRAINT drafts_side_check";
    table.site.run(&[unchecked]).await;
    let first =
        "UPDATE collaborations.drafts SET side = 3, due_at = due_at - 1 WHERE content_id = $1";
    let broken = ContentId::from_text(&broken).unwrap().to_bytes();
    let update = sqlx::query(first).bind(&broken[..]);
    update.execute(&table.site.pool).await.unwrap();
    table.keys.clock.store(START + 6 * DAY, SeqCst);
    let round = ws_collaborations::answer_drafts(&table.state()).await;
    assert!(round.is_err());
    assert_eq!(table.told().await[2..], [(2, "answer_due".to_owned())]);
}

#[sqlx::test(migrations = false)]
async fn of_two_answers_at_once_the_first_counts(pool: PgPool) {
    let table = table(pool.clone(), &["The door.", "The room."]).await;
    for (part, yes_first) in [(0, true), (1, false)] {
        let draft = table.submitted(part, &format!("Part {part}.")).await;
        let mut lock = pool.begin().await.unwrap();
        let request = "SELECT id FROM collaborations.requests FOR UPDATE";
        sqlx::query(request).execute(&mut *lock).await.unwrap();
        let after = async |waiting| table.site.until_waiting(waiting).await;
        let (yes, no, ()) = tokio::join!(
            async {
                after(i64::from(!yes_first)).await;
                table.approve(2, &draft).await
            },
            async {
                after(i64::from(yes_first)).await;
                table.change(&draft, "Later.").await
            },
            async {
                after(2).await;
                lock.rollback().await.unwrap();
            }
        );
        let (counts, refused) = if yes_first { (yes, no) } else { (no, yes) };
        counts.assert_status(StatusCode::OK);
        refused.assert_refused(CONFLICT, "draft_changed");
    }
}
