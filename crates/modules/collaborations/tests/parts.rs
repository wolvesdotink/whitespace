//! Which parts are open, what may be published, and what the hub forgets, as
//! the posts and the projects module ask for it.

use crate::common;

use std::sync::atomic::Ordering::SeqCst;

use axum::http::StatusCode;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use common::table::{DAY, START, TODAY, Table, post, posts, story};
use common::{TestBlockCheck, account};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_collaborations::{DraftRecords, RequestRecords};
use ws_core::DraftStanding::{Approved, NoDraft, NotApproved};
use ws_core::{CollaborationDrafts, CollaborationRequests, DraftStanding, GoesLive};
use ws_protocol::{AccountId, ContentId, UnixTime};

/// The project that the table stands in for.
const PROJECT: [u8; 16] = [0x11; 16];
/// The standing of an approved draft that was submitted at the start.
const APPROVED: DraftStanding = Approved(UnixTime::from_secs(START));

impl Table {
    /// Whether an open part holds the account of `seed` in the project, or
    /// without one the project, `days` after the start.
    async fn holds(&self, seed: Option<u8>, days: u64) -> bool {
        self.keys.clock.store(START + days * DAY, SeqCst);
        let mut tx = self.site.pool.begin().await.unwrap();
        let seed = seed.map(account);
        let state = self.state();
        let open = DraftRecords.has_open_part(&state, &mut tx, &PROJECT, seed.as_ref());
        open.await.unwrap()
    }

    async fn standing(&self, draft: &str) -> DraftStanding {
        let mut tx = self.site.pool.begin().await.unwrap();
        let draft = ContentId::from_text(draft).unwrap();
        DraftRecords.lock_draft(&mut tx, &draft).await.unwrap()
    }

    async fn publish(&self, draft: &str) {
        let mut tx = self.site.pool.begin().await.unwrap();
        let draft = ContentId::from_text(draft).unwrap();
        let (state, at) = (self.state(), UnixTime::from_secs(START));
        let live = DraftRecords.draft_goes_live(&state, &mut tx, &draft, None, at, false);
        assert_eq!(live.await.unwrap(), GoesLive::Live { paid_by: None });
        tx.commit().await.unwrap();
    }
}

#[sqlx::test(migrations = false)]
async fn an_open_part_holds_both_sides_in_the_project(pool: PgPool) {
    let table = Table::start(pool.clone()).await;
    table.agree_on(posts(1, &["The door."])).await;
    // Its last day is the first after the start.
    for (seed, days, held) in [
        (None, 0, true),
        (Some(1), 1, true),
        (Some(2), 1, true),
        (Some(3), 1, false),
        (None, 2, false),
    ] {
        assert_eq!(table.holds(seed, days).await, held, "{seed:?} {days}");
    }
    table.keys.clock.store(START + DAY, SeqCst);
    let draft = table.submitted(0, "A door.").await;
    // It waits for its answer, and after that for three days for its author.
    assert!(table.holds(Some(1), 7).await);
    table.approve(2, &draft).await.assert_status(StatusCode::OK);
    assert!(table.holds(Some(2), 9).await);
    TestBlockCheck::block(&pool, account(2), account(1)).await;
    assert!(!table.holds(Some(2), 9).await);
    TestBlockCheck::unblock(&pool).await;
    let mut conn = pool.acquire().await.unwrap();
    let request = ws_core::parse_hex(table.id.as_bytes()).unwrap();
    for (removed, held) in [(true, false), (false, true)] {
        let decided = if removed {
            RequestRecords
                .withhold_request(&mut conn, &request, [7; 16])
                .await
                .map(|_| ())
        } else {
            RequestRecords
                .lift_request(&mut conn, &request, [7; 16])
                .await
        };
        decided.unwrap();
        assert_eq!(table.holds(None, 9).await, held);
    }
    assert!(!table.holds(Some(2), 10).await);
    table.publish(&draft).await;
    assert!(!table.holds(None, 9).await);
}

#[sqlx::test(migrations = false)]
async fn only_the_newest_draft_goes_live_and_only_with_a_yes(pool: PgPool) {
    let table = Table::start(pool).await;
    table.agree_on(posts(1, &["The door.", "The room."])).await;
    let other = ContentId::of(b"a post").to_text();
    assert_eq!(table.standing(&other).await, NoDraft);
    let first = table.submitted(0, "A door.").await;
    assert_eq!(table.standing(&first).await, NotApproved);
    table.approve(2, &first).await;
    assert_eq!(table.standing(&first).await, APPROVED);
    // Its author found a mistake.
    let second = table.submitted(0, "The door.").await;
    for draft in [&first, &second] {
        assert_eq!(table.standing(draft).await, NotApproved);
    }
    table.approve(2, &second).await;
    assert_eq!(table.standing(&second).await, APPROVED);
    table.publish(&second).await;
    let drafts = table.drafts(1, 0).await;
    assert_eq!(
        (&drafts[0]["live_at"], &drafts[1]["live_at"]),
        (&json!(START), &Value::Null)
    );
    let late = table.submit(1, (1, 0), &post(1, "Once more.")).await;
    late.assert_refused(StatusCode::CONFLICT, "part_live");

    // Both agree on terms without the part.
    let room = table.submitted(1, "A room.").await;
    table.approve(2, &room).await;
    assert_eq!(table.standing(&room).await, APPROVED);
    table.agree_on(posts(2, &["The door."])).await;
    assert_eq!(table.standing(&room).await, NotApproved);
}

#[sqlx::test(migrations = false)]
async fn the_exports_of_both_sides_hold_the_figures_of_a_part(pool: PgPool) {
    let table = Table::start(pool).await;
    table.agree_on(posts(1, &["The door."])).await;
    let draft = table.submitted(0, "A door.").await;
    table.approve(2, &draft).await;
    table.publish(&draft).await;
    let taken = "UPDATE collaborations.drafts
                 SET figures_due = NULL, figures_at = live_at, likes = 3, views = 40";
    table.site.run(&[taken]).await;
    for side in [1, 2] {
        let records = table.site.export(account(side)).await.into_iter();
        let drafts = records.filter(|record| record["kind"] == "draft");
        let of = |record: Value| json!([record["data"]["figures_at"], record["data"]["figures"]]);
        let figures = drafts.map(of);
        let taken = json!([START, { "likes": 3, "views": 40 }]);
        assert_eq!(figures.collect::<Vec<_>>(), [taken]);
    }
}

#[sqlx::test(migrations = false)]
async fn a_publication_and_a_new_draft_at_once_take_turns(pool: PgPool) {
    let table = Table::start(pool.clone()).await;
    table.agree_on(posts(1, &["The door."])).await;
    let draft = table.submitted(0, "A door.").await;
    table.approve(2, &draft).await;
    let id = ContentId::from_text(&draft).unwrap();
    let next = post(1, "Once more.");
    // The publication came first, and one of them gave up before it was stored.
    for (stored, status) in [(false, StatusCode::CREATED), (true, StatusCode::CONFLICT)] {
        let mut tx = pool.begin().await.unwrap();
        assert_eq!(
            DraftRecords.lock_draft(&mut tx, &id).await.unwrap(),
            APPROVED
        );
        let publication = async {
            table.site.until_waiting(1).await;
            if stored {
                let at = UnixTime::from_secs(START);
                let state = table.state();
                let live = DraftRecords.draft_goes_live(&state, &mut tx, &id, None, at, false);
                assert_eq!(live.await.unwrap(), GoesLive::Live { paid_by: None });
                tx.commit().await.unwrap();
            } else {
                tx.rollback().await.unwrap();
            }
        };
        let (submitted, ()) = tokio::join!(table.submit(1, (1, 0), &next), publication);
        assert_eq!(submitted.status, status);
        if !stored {
            assert_eq!(table.standing(&draft).await, NotApproved);
            sqlx::query("DELETE FROM collaborations.drafts WHERE number = 2")
                .execute(&pool)
                .await
                .unwrap();
        }
    }
}

#[sqlx::test(migrations = false)]
async fn sixty_days_after_the_last_day_the_hub_forgets_a_draft(pool: PgPool) {
    let table = Table::start(pool).await;
    table.agree_on(posts(1, &["The door."])).await;
    let draft = table.submitted(0, "A door.").await;
    let kept = "SELECT count(*) FROM collaborations.drafts WHERE envelope IS NOT NULL";
    for (today, left) in [(TODAY + 61, 1), (TODAY + 62, 0)] {
        table.keys.clock.store(u64::from(today) * DAY, SeqCst);
        ws_collaborations::forget_old_drafts(&table.state())
            .await
            .unwrap();
        assert_eq!(table.site.count(kept).await, left);
    }
    assert_eq!(table.drafts(2, 0).await[0]["id"], draft);
    // It waited all the time, and waits no longer.
    assert!(!table.holds(None, 62).await);
    let late = table.approve(2, &draft).await;
    late.assert_refused(StatusCode::CONFLICT, "draft_changed");
}

#[sqlx::test(migrations = false)]
async fn a_report_of_a_request_covers_the_drafts_nobody_published(pool: PgPool) {
    let table = Table::start(pool).await;
    table.agree_on(posts(1, &["The door.", "The room."])).await;
    let live = table.submitted(0, "A door.").await;
    let waits = table.submitted(1, "A room.").await;
    table.approve(2, &live).await;
    let path = format!("/requests/{}/drafts/{waits}/changes", table.id);
    let changes = table.site.tell(
        "POST",
        account(2),
        &path,
        json!({ "note": "Move the chair." }),
    );
    changes.await.assert_status(StatusCode::OK);
    let request = ws_core::parse_hex(table.id.as_bytes()).unwrap();
    // What the other side of `by` said in drafts, and to those of `by`.
    let reported = async |by: u8| {
        let mut conn = table.site.pool.acquire().await.unwrap();
        let by = account(by);
        let read = RequestRecords.reported_request(&mut conn, &request, &by, false);
        let words = read.await.unwrap().unwrap().words;
        (words.drafts, words.answers)
    };
    assert_eq!(
        reported(1).await,
        (vec![], vec!["Move the chair.".to_owned()])
    );
    let (mut drafts, _) = reported(2).await;
    drafts.sort();
    assert_eq!(drafts, ["A door.", "A room."]);
    // A post has reports of its own.
    table.publish(&live).await;
    assert_eq!(reported(2).await, (vec!["A room.".to_owned()], vec![]));
}

#[sqlx::test(migrations = false)]
async fn a_story_is_the_part_if_it_shows_what_was_approved(pool: PgPool) {
    let table = Table::start(pool).await;
    let mut terms = posts(1, &["The door."]);
    terms["parts"][0]["kind"] = json!("story");
    table.agree_on(terms).await;
    let (draft, opening) = story(1, START, "At the door.");
    let submitted = json!({ "story": URL_SAFE_NO_PAD.encode(draft.as_bytes()),
        "mention": URL_SAFE_NO_PAD.encode(opening.to_bytes()) });
    let submitted = table.submit_content(1, submitted).await;
    submitted.assert_status(StatusCode::CREATED);
    let id = draft.content_id();
    let (runs, _) = story(1, START + 2 * DAY, "At the door.");
    let (other, _) = story(1, START + 2 * DAY, "At the gate.");
    let named = Some(account(3));
    let may = async |story, mentioned: Option<AccountId>, draft| {
        let mut tx = table.site.pool.begin().await.unwrap();
        let may = DraftRecords.lock_story(&mut tx, story, mentioned.as_ref(), draft);
        may.await.unwrap()
    };
    assert!(!may(&runs, named, Some(&id)).await, "nobody approved it");
    table.approve(2, &id.to_text()).await;
    assert!(may(&runs, named, Some(&id)).await);
    for (story, mentioned, draft) in [
        (&other, named, Some(&id)),
        // Somebody else, whom the other side has not read of.
        (&runs, Some(account(2)), Some(&id)),
        (&runs, None, Some(&id)),
        // The very draft, as if it were a story like any other.
        (&draft, named, None),
    ] {
        assert!(!may(story, mentioned, draft).await);
    }
    assert!(may(&runs, named, None).await);

    // Once it ran, both read the draft in its place for 191 days.
    table.publish(&id.to_text()).await;
    assert!(!may(&runs, named, Some(&id)).await);
    let path = format!("/requests/{}/drafts/{}", table.id, id.to_text());
    // Neither reads the name, which the mentioned person takes out of the story.
    for side in [1, 2] {
        let read = table.site.ask("GET", account(side), &path).await.body;
        assert_eq!(
            [read["story"].is_string(), read["mention"].is_null()],
            [true; 2]
        );
    }
    let mut kept = table.site.export(account(1)).await.into_iter();
    let kept = kept.find(|record| record["kind"] == "draft").unwrap();
    let kept = kept["data"].as_object().unwrap();
    assert_eq!(
        ["envelope", "mention"].map(|field| kept.contains_key(field)),
        [true, false]
    );
    for (days, status) in [(190, StatusCode::OK), (191, StatusCode::NOT_FOUND)] {
        table.keys.clock.store(START + days * DAY, SeqCst);
        let state = table.state();
        ws_collaborations::forget_old_drafts(&state).await.unwrap();
        let read = table.site.ask("GET", account(2), &path).await;
        assert_eq!(read.status, status);
    }
}
