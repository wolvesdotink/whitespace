//! Posts and stories with a picture that a list of known pictures knows
//! (docs/decisions/0010-known-images.md), with the real modules. The tests draw
//! the pictures, and write what the list says of them into the database: no
//! list is asked.

use crate::common;

use crate::kept_removals::handed_out;
use axum::http::StatusCode;
use common::comments::publish;
use common::images::{know, png};
use common::lock_waiters;
use common::reports::{Site, id as account_id, removal, removed, reversed, text};
use common::staff::staff_reply;
use common::storage::{grant, photo_post, register, upload};
use common::stories::{DAY, id, ids, live, put, signed};
use serde_json::{Value, json};
use sqlx::PgPool;
use ws_protocol::post::{AspectRatio, ImageBlock};
use ws_protocol::story::StoryContent;
use ws_protocol::{ContentId, UnixTime};

/// The length at which [`png`] gives a photo of 64 by 64 pixels.
const SQUARE: usize = 83 + 64 * 193 + 5;
/// The length at which [`png`] gives a photo of 9:16.
const PORTRAIT: usize = 22_090;

/// Publishes a story of the site's owner that shows `photo`. Returns its envelope.
async fn photo_story(site: &Site, photo: &[u8]) -> Vec<u8> {
    let (setup, owner) = (&site.setup, &site.owner);
    let (grant, _) = grant(setup, owner, photo).await;
    upload(setup, &grant, photo).await;
    let at = setup.now();
    let expiry = Some(at.saturating_add(DAY));
    let manifest = register(setup, owner, &[photo], at, expiry).await;
    let image = ImageBlock::new(ContentId::of(photo), AspectRatio::Portrait9x16, "A lake.")
        .unwrap_or_else(|err| panic!("{err}"));
    let story = signed(owner, at.as_secs(), StoryContent::Image { manifest, image });
    let reply = put(setup, owner, &story).await;
    assert_eq!(reply.status, StatusCode::CREATED, "{:?}", reply.body);
    story
}

async fn served(site: &Site, path: &str) -> bool {
    site.setup.send(common::get(path)).await.status == StatusCode::OK
}

async fn public(site: &Site, photo: &[u8]) -> bool {
    let id = ContentId::of(photo).to_text();
    served(site, &format!("/hosted-storage/v1/objects/{id}")).await
}

async fn queue(site: &Site) -> Vec<Value> {
    let queue = site.staff("GET", "/moderation/cases", None).await;
    queue["cases"].as_array().cloned().unwrap_or_default()
}

/// `decision` by a moderator who had `photo` before them, as one a list knows.
fn about(photo: &[u8], mut decision: Value) -> Value {
    decision["known_images"] = json!([ContentId::of(photo).to_text()]);
    decision
}

/// What the worker does every five minutes.
async fn pass(site: &Site) {
    let passed = ws_media::ask_about_waiting_pictures(&site.setup.state).await;
    passed.unwrap_or_else(|err| panic!("{err}"));
}

/// The ids of what the site's owner reads that waits, sorted.
async fn waiting(site: &Site) -> Vec<String> {
    let list = site.own(&site.owner, "/moderation/held").await;
    let held = list["held"].as_array().into_iter().flatten();
    let mut held: Vec<_> = held
        .map(|entry| {
            assert!(entry["since"].is_i64());
            text(&entry["post_id"]) + &text(&entry["story_id"])
        })
        .collect();
    held.sort();
    held
}

/// How many entries of the staff log hold `action`.
async fn logged(site: &Site, action: &str) -> usize {
    let log = site.staff("GET", "/staff/log", None).await;
    let entries = log["entries"].as_array().into_iter().flatten();
    entries.filter(|entry| entry["action"] == action).count()
}

fn no_action() -> Value {
    json!({"outcome": "no_action", "explanation": "It shows a lake."})
}

#[sqlx::test(migrations = false)]
async fn a_known_picture_is_shown_to_nobody_until_a_person_says_that_it_is_none(pool: PgPool) {
    let (site, _hosted, _dir) = Site::start_hosted(&pool).await;
    let author = account_id(&site.owner);
    let other = publish(&site.setup, &site.owner, "My brother.").await;
    let content = json!({"kind": "post", "post_id": other, "author": author});
    site.case_of(json!({ "post_id": other }), content).await;
    let photos = [png(SQUARE, 1), png(PORTRAIT, 2)];
    for photo in &photos {
        know(&pool, photo).await;
    }
    let post = photo_post(&site.setup, &site.owner, &photos[0]).await;
    let story = id(&photo_story(&site, &photos[1]).await);
    let shown = async || {
        [
            served(&site, &format!("/posts/{post}")).await,
            public(&site, &photos[0]).await,
            ids(&live(&site.setup, &site.owner).await).contains(&story),
            public(&site, &photos[1]).await,
        ]
    };
    assert_eq!(shown().await, [false; 4]);

    // Before the case that a report opened first.
    let cases = queue(&site).await;
    let started: Vec<_> = cases.iter().map(|case| text(&case["started_by"])).collect();
    assert_eq!(started, ["scan", "scan", "report"]);
    let named = [
        json!({"kind": "post", "post_id": post, "author": author}),
        json!({"kind": "story", "story_id": story, "author": author}),
    ];
    for ((case, named), photo) in cases.iter().zip(named).zip(&photos) {
        assert_eq!(case["content"], named);
        let path = format!("/moderation/cases/{}", text(&case["case_id"]));
        assert_eq!(
            site.staff("GET", &path, None).await["known_images"],
            json!([{"content_id": ContentId::of(photo).to_text(), "list": "test list",
                    "category": "test", "exact": true}])
        );
        site.decide(&text(&case["case_id"]), about(photo, no_action()))
            .await;
    }
    site.run_outbox().await;
    let renewal = ws_media::renew_leases(&site.setup.state).await;
    assert!(renewal.is_ok_and(|report| report.failed == 0));
    assert_eq!(shown().await, [true; 4]);
}

#[sqlx::test(migrations = false)]
async fn a_known_picture_its_author_deletes_stays_until_a_person_says_that_it_is_none(
    pool: PgPool,
) {
    let (site, _hosted, _dir) = Site::start_hosted(&pool).await;
    let photo = png(SQUARE, 1);
    know(&pool, &photo).await;
    let post = photo_post(&site.setup, &site.owner, &photo).await;
    let cases = queue(&site).await;
    let case = text(&cases[0]["case_id"]);
    let path = format!("/posts/{post}");
    let deletion = site.setup.call(&site.owner, "DELETE", &path).await;
    assert_eq!(deletion.status, StatusCode::NO_CONTENT);
    let kept = async || {
        site.run_outbox().await;
        let released = ws_posts::release_kept(&site.setup.state).await;
        assert_eq!(released, Ok(()));
        let id = ContentId::of(&photo).to_text();
        let path = format!("/moderation/cases/{case}/images/{id}?known=true");
        let by = (&site.moderator, site.moderator_id.as_str());
        let bytes = staff_reply(&site.setup, by, "GET", &path, None).await;
        (site.keeps(&case).await, bytes.status == StatusCode::OK)
    };
    let id = ContentId::of(&photo).to_text();
    let image = format!("/moderation/cases/{case}/images/{id}");
    let (_, unasked) = site.try_staff("GET", &image, None).await;
    assert_eq!(unasked["code"], "known_image", "{unasked}");
    assert_eq!(logged(&site, "match_view").await, 0);
    assert_eq!(kept().await, (true, true));
    assert_eq!(logged(&site, "match_view").await, 1);

    site.decide(&case, about(&photo, no_action())).await;
    assert_eq!(kept().await, (false, false));
    assert!(!served(&site, &path).await);
}

#[sqlx::test(migrations = false)]
async fn what_stood_before_the_match_is_withheld_and_its_author_reads_only_that_it_waits(
    pool: PgPool,
) {
    let (site, _hosted, _dir) = Site::start_hosted(&pool).await;
    let photos = [png(SQUARE, 1), png(PORTRAIT, 2)];
    let post = photo_post(&site.setup, &site.owner, &photos[0]).await;
    let story = photo_story(&site, &photos[1]).await;
    let content = json!({"kind": "post", "post_id": post, "author": account_id(&site.owner)});
    let reported = site.case_of(json!({ "post_id": post }), content).await;
    let path = format!("/posts/{post}");
    let envelope = site.setup.send(common::get(&path)).await.json()["post"].clone();
    for photo in &photos {
        know(&pool, photo).await;
    }
    pass(&site).await;
    assert!(!served(&site, &path).await);
    assert!(ids(&live(&site.setup, &site.owner).await).is_empty());
    let cases = queue(&site).await;
    let started: Vec<_> = cases.iter().map(|case| text(&case["started_by"])).collect();
    assert_eq!(started, ["report", "scan"]);

    // To its author, no sign that a case withholds it.
    let mut both = [post.clone(), id(&story)];
    both.sort();
    assert_eq!(waiting(&site).await, both);
    let again = json!({ "post": envelope });
    let again = site.send(&site.owner, "PUT", &path, &again).await;
    assert_eq!(again.status, StatusCode::OK, "{:?}", again.body);
    let again = put(&site.setup, &site.owner, &story).await;
    assert_eq!(again.status, StatusCode::OK, "{:?}", again.body);
    let withheld = format!("/posts/withheld/{post}");
    let withheld = site.setup.call(&site.owner, "GET", &withheld).await;
    assert_eq!(withheld.status, StatusCode::NOT_FOUND);

    let deleted = format!("/stories/{}", id(&story));
    let deleted = site.setup.call(&site.owner, "DELETE", &deleted).await;
    assert_eq!(deleted.status, StatusCode::NO_CONTENT);
    assert_eq!(waiting(&site).await, std::slice::from_ref(&post));
    let again = put(&site.setup, &site.owner, &story).await;
    assert_eq!(again.json()["code"], "story_deleted");

    site.enter("AO-1", json!({ "post_id": post })).await;
    let path = format!("/moderation/cases/{reported}");
    let case = site.staff("GET", &path, None).await;
    assert_eq!(case["orders"][0]["order"]["reference"], "AO-1");
}

/// A removal of illegal content that says whether the pictures are known.
/// An order of an authority that came at `at`.
fn order(at: u64) -> Value {
    json!({"kind": "content", "authority": "Office of the Interior", "country": "DE",
        "cross_border": false, "reference": "AO-1", "legal_basis": "Section 95a",
        "received_at": at, "category": "hate", "territory": "Germany",
        "redress": "An action within a month"})
}

fn illegal(matched: bool) -> Value {
    json!({"outcome": "removed", "ground": "illegal", "law": "Section 184b of the Criminal Code",
           "explanation": "It shows abuse.", "matched": matched})
}

/// The kinds of what the site's owner was notified of.
async fn notified(site: &Site) -> Vec<String> {
    site.run_outbox().await;
    let list = site.own(&site.owner, "/notifications/mine").await;
    let list = list["notifications"].as_array().into_iter().flatten();
    list.map(|entry| text(&entry["about"]["kind"])).collect()
}

/// How many statements about posts the site's owner reads.
async fn statements(site: &Site) -> Option<usize> {
    let list = site.own(&site.owner, "/moderation/statements").await;
    list["statements"].as_array().map(Vec::len)
}

/// Makes every decision and what it keeps `seconds` older, and runs the
/// worker's hourly round.
async fn later(site: &Site, seconds: i64) {
    for older in [
        "UPDATE moderation.decisions SET decided_at = decided_at - $1, told_at = told_at - $1",
        "UPDATE moderation.preserved SET until = until - $1",
    ] {
        sqlx::query(older)
            .bind(seconds)
            .execute(site.setup.state.pool())
            .await
            .unwrap_or_else(|err| panic!("{err}"));
    }
    let round = ws_moderation::clear_contacts_now(&site.setup.state).await;
    round.unwrap_or_else(|err| panic!("{err}"));
}

#[sqlx::test(migrations = false)]
async fn who_published_a_known_picture_reads_nothing_of_its_removal_until_an_owner_says_so(
    pool: PgPool,
) {
    let (site, _hosted, dir) = Site::start_hosted(&pool).await;
    let photo = png(SQUARE, 1);
    know(&pool, &photo).await;
    let post = photo_post(&site.setup, &site.owner, &photo).await;
    let case = text(&queue(&site).await[0]["case_id"]);
    let path = format!("/moderation/cases/{case}/decision");
    let (mut guideline, mut unfit) = (removed(), no_action());
    guideline["matched"] = json!(true);
    unfit["matched"] = json!(false);
    for decision in [removed(), guideline, unfit] {
        let decision = Some(about(&photo, decision));
        let (status, refused) = site.try_staff("POST", &path, decision).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
        assert_eq!(refused["pointer"], "/matched", "{refused}");
    }
    // Nor does taking its topic off or a mark show the post again.
    let topic = json!({"outcome": "topic_removed", "topic": "music", "ground": "guideline",
                       "rule": "other", "explanation": "It is no music."});
    let mark = json!({"outcome": "marked_as_ad", "ground": "guideline",
                      "rule": "unlabelled_ad", "explanation": "It sells music."});
    for (decision, pointer) in [(topic, "/topic"), (mark, "/outcome")] {
        let decision = Some(about(&photo, decision));
        let (status, refused) = site.try_staff("POST", &path, decision).await;
        assert_eq!(status, StatusCode::UNPROCESSABLE_ENTITY, "{refused}");
        assert_eq!(refused["pointer"], pointer, "{refused}");
    }
    // Nor does an order that ended before the decision keep it silent.
    let at = site.setup.now().as_secs();
    let entered = json!({"order": order(at), "content": [{"post_id": post}],
        "silent_until": at + 40 * DAY});
    let entered = site
        .staff("POST", "/moderation/orders", Some(entered))
        .await;
    let end = format!("/moderation/orders/{}/end", text(&entered["order_id"]));
    site.staff("POST", &end, Some(json!({"ended": "withdrawn"})))
        .await;
    let mut removal = about(&photo, illegal(true));
    removal["close_account"] = json!("grave");
    let decided = site.decide(&case, removal).await;
    let until = decided["decided_at"].as_i64().map(|at| at + 28 * 86_400);
    assert_eq!(decided["untold_until"].as_i64(), until);
    // The police need not wait for that.
    let (_, pictures) = handed_out(&site, Some(&dir), &case).await.unwrap();
    assert_eq!(pictures, [&photo[..]]);

    // That the account is closed cannot stay hidden. Why does.
    assert_eq!(notified(&site).await, ["account_closed"]);
    assert_eq!(statements(&site).await, Some(0));
    let withheld = format!("/posts/withheld/{post}");
    let withheld = site.setup.call(&site.owner, "GET", &withheld).await;
    assert_eq!(withheld.status, StatusCode::NOT_FOUND);
    assert_eq!(waiting(&site).await, [post]);
    assert!(!site.export(&site.owner).await.contains("kept_removal"));
    let exported = site.exported_statements(&site.owner, None).await;
    assert!(exported.is_empty(), "{exported:?}");
    let complaint = json!({"case_id": case, "explanation": "Why?"});
    let complain = async || {
        let path = "/moderation/complaints";
        site.send(&site.owner, "POST", path, &complaint).await
    };
    assert_eq!(complain().await.json()["code"], "decision_not_found");

    let path = format!("/moderation/cases/{case}/notice");
    for _ in 0..2 {
        let (status, _) = site.try_staff("POST", &path, None).await;
        assert_eq!(status, StatusCode::NO_CONTENT);
    }
    assert_eq!(logged(&site, "match_tell").await, 1);
    let mut kinds = notified(&site).await;
    kinds.sort();
    assert_eq!(kinds, ["account_closed", "post_removed"]);
    assert_eq!(statements(&site).await, Some(1));
    assert!(waiting(&site).await.is_empty());
    assert!(site.export(&site.owner).await.contains("kept_removal"));
    assert_eq!(complain().await.status, StatusCode::CREATED);
}

#[sqlx::test(migrations = false)]
async fn the_removal_of_a_known_picture_is_read_after_28_days_and_can_be_reversed(pool: PgPool) {
    let (site, _hosted, _dir) = Site::start_hosted(&pool).await;
    let photo = png(SQUARE, 1);
    know(&pool, &photo).await;
    let post = photo_post(&site.setup, &site.owner, &photo).await;
    let case = text(&queue(&site).await[0]["case_id"]);
    site.decide(&case, about(&photo, illegal(true))).await;
    pass(&site).await;
    assert!(queue(&site).await.is_empty(), "a second case");
    // What nobody told them of warns nobody.
    later(&site, 60).await;
    let next = publish(&site.setup, &site.owner, "My brother.").await;
    let content = json!({"kind": "post", "post_id": next, "author": account_id(&site.owner)});
    let reported = site.case_of(json!({ "post_id": next }), content).await;
    let path = format!("/moderation/cases/{reported}");
    let record = site.staff("GET", &path, None).await["author_record"].clone();
    assert_eq!(record["after_illegal"], Value::Null, "{record}");

    later(&site, 28 * 86_400 - 3600).await;
    assert_eq!(statements(&site).await, Some(0));
    later(&site, 3600).await;
    assert_eq!(statements(&site).await, Some(1));
    let path = format!("/posts/withheld/{post}");
    let read = site.setup.call(&site.owner, "GET", &path).await;
    assert_eq!(read.status, StatusCode::OK, "{:?}", read.body);
    // It is kept for 184 days from when they can read and contest it.
    later(&site, 183 * 86_400).await;
    assert!(site.keeps(&case).await);

    site.reverse(&site.owner, json!({ "case_id": case }), None)
        .await;
    site.run_outbox().await;
    let renewal = ws_media::renew_leases(&site.setup.state).await;
    assert!(renewal.is_ok_and(|report| report.failed == 0));
    assert!(served(&site, &format!("/posts/{post}")).await);
    assert!(public(&site, &photo).await);
}

#[sqlx::test(migrations = false)]
async fn a_picture_that_is_none_the_list_knows_can_be_removed_for_another_reason(pool: PgPool) {
    let (site, _hosted, _dir) = Site::start_hosted(&pool).await;
    let photo = png(SQUARE, 1);
    know(&pool, &photo).await;
    photo_post(&site.setup, &site.owner, &photo).await;
    let case = text(&queue(&site).await[0]["case_id"]);
    let decided = site.decide(&case, about(&photo, illegal(false))).await;
    assert_eq!(decided["untold_until"], Value::Null);
    assert_eq!(statements(&site).await, Some(1));
    assert!(!site.keeps(&case).await);
    let again = photo_post(&site.setup, &site.reporter, &photo).await;
    assert!(served(&site, &format!("/posts/{again}")).await);
    assert!(queue(&site).await.is_empty());

    let at = decided["decided_at"].as_u64().unwrap_or_default();
    let day = ws_core::format_day(ws_core::day_of(UnixTime::from_secs(at)));
    let path = format!("/moderation/transparency/{}", &day[..4]);
    let numbers = site.staff("GET", &path, None).await["exact"]["known_images"].clone();
    assert_eq!(numbers["kinds"], json!({"refuted": 1}), "{numbers}");
}

#[sqlx::test(migrations = false)]
async fn a_picture_that_is_none_the_list_knows_waits_no_more_after_a_silent_removal(pool: PgPool) {
    let (site, _hosted, _dir) = Site::start_hosted(&pool).await;
    let photo = png(SQUARE, 1);
    know(&pool, &photo).await;
    let post = photo_post(&site.setup, &site.owner, &photo).await;
    let case = text(&queue(&site).await[0]["case_id"]);
    let at = site.setup.now().as_secs();
    let entered = json!({"order": order(at), "content": [{"post_id": post}],
        "silent_until": at + 9 * DAY});
    site.staff("POST", "/moderation/orders", Some(entered))
        .await;
    assert_eq!(waiting(&site).await, [post]);
    let decided = site.decide(&case, about(&photo, illegal(false))).await;
    assert_eq!(
        (&decided["silent"], &decided["matched"]),
        (&json!(true), &json!(false))
    );
    assert_eq!(waiting(&site).await, Vec::<String>::new());
}

#[sqlx::test(migrations = false)]
async fn a_reversal_removes_nothing_that_waits_for_a_known_picture(pool: PgPool) {
    let (site, _hosted, _dir) = Site::start_hosted(&pool).await;
    let photo = png(SQUARE, 1);
    let post = photo_post(&site.setup, &site.owner, &photo).await;
    let report = site
        .report_of(&site.reporter, json!({ "post_id": post }))
        .await;
    let report = json!({"report_id": report.json()["report_id"]});
    let case = text(&queue(&site).await[0]["case_id"]);
    site.decide(&case, no_action()).await;
    let path = site.contest(&site.reporter, report).await;
    know(&pool, &photo).await;
    pass(&site).await;
    let (_, refused) = site
        .try_staff("POST", &path, Some(reversed(Some(removal()))))
        .await;
    assert_eq!(refused["code"], "reversal_not_built", "{refused}");
    assert_eq!(queue(&site).await.len(), 1);
}

/// Removes `content`, which `named` reports, for a reason of its own, and then a
/// list knows its picture `photo`. Returns the case of the removal and the one
/// that waits for a person.
async fn removed_then_known(site: &Site, named: Value, photo: &[u8]) -> (String, String) {
    let mut content = named.clone();
    let kind = if named["post_id"].is_string() {
        "post"
    } else {
        "story"
    };
    (content["kind"], content["author"]) = (json!(kind), json!(account_id(&site.owner)));
    let case = site.case_of(named, content).await;
    site.decide(&case, removed()).await;
    know(site.setup.state.pool(), photo).await;
    pass(site).await;
    let waits = queue(site).await.last().map(|case| text(&case["case_id"]));
    (case, waits.unwrap_or_default())
}

#[sqlx::test(migrations = false)]
async fn a_removal_that_ends_shows_nothing_that_waits_for_a_known_picture(pool: PgPool) {
    let (site, _hosted, _dir) = Site::start_hosted(&pool).await;
    let photos = [png(SQUARE, 1), png(PORTRAIT, 2)];
    let post = photo_post(&site.setup, &site.owner, &photos[0]).await;
    let story = id(&photo_story(&site, &photos[1]).await);
    let shown = async || {
        [
            served(&site, &format!("/posts/{post}")).await,
            ids(&live(&site.setup, &site.owner).await).contains(&story),
        ]
    };
    let named = [json!({ "post_id": post }), json!({ "story_id": story })];
    let mut cases = Vec::new();
    for (named, photo) in named.into_iter().zip(&photos) {
        cases.push(removed_then_known(&site, named, photo).await);
    }
    for (case, _) in &cases {
        site.reverse(&site.owner, json!({ "case_id": case }), None)
            .await;
    }
    assert_eq!(shown().await, [false; 2]);
    let mut both = [post.clone(), story.clone()];
    both.sort();
    assert_eq!(waiting(&site).await, both);
    for ((_, waits), photo) in cases.iter().zip(&photos) {
        site.decide(waits, about(photo, no_action())).await;
    }
    assert_eq!(shown().await, [true; 2]);
}

/// The second removal, of the known picture or for another reason, holds the post.
#[sqlx::test(migrations = false)]
async fn a_removal_that_ends_leaves_the_post_to_the_removal_of_its_picture(pool: PgPool) {
    let (site, _hosted, _dir) = Site::start_hosted(&pool).await;
    for (seed, matched) in [(1, false), (2, true)] {
        let photo = png(SQUARE, seed);
        let post = photo_post(&site.setup, &site.owner, &photo).await;
        let (case, second) = removed_then_known(&site, json!({ "post_id": post }), &photo).await;
        site.decide(&second, about(&photo, illegal(matched))).await;
        site.reverse(&site.owner, json!({ "case_id": case }), None)
            .await;
        assert!(!served(&site, &format!("/posts/{post}")).await);

        // The author reads the reasons of the second, once they may.
        let list = site.own(&site.owner, "/moderation/statements").await;
        let list = list["statements"].as_array().into_iter().flatten();
        let told = list.filter(|told| told["case_id"] == json!(second)).count();
        assert_eq!(told, usize::from(!matched));
        let withheld = format!("/posts/withheld/{post}");
        let withheld = site.setup.call(&site.owner, "GET", &withheld).await;
        assert_eq!(withheld.status == StatusCode::OK, !matched);
        assert_eq!(waiting(&site).await.contains(&post), matched);
    }
}

/// The pass has the post and did not write its case yet when the reversal starts.
#[sqlx::test(migrations = false)]
async fn a_removal_that_ends_while_its_picture_gets_known_does_not_show_the_post(pool: PgPool) {
    let (site, _hosted, _dir) = Site::start_hosted(&pool).await;
    let photo = png(SQUARE, 1);
    let post = photo_post(&site.setup, &site.owner, &photo).await;
    let content = json!({"kind": "post", "post_id": post, "author": account_id(&site.owner)});
    let case = site.case_of(json!({ "post_id": post }), content).await;
    site.decide(&case, removed()).await;
    let complaint = site.contest(&site.owner, json!({ "case_id": case })).await;
    know(site.setup.state.pool(), &photo).await;
    let reverse = || site.try_staff("POST", &complaint, Some(reversed(None)));
    let pool = site.setup.state.pool();
    let ((), (status, _)) =
        common::while_under_way(pool, "moderation.known_images", pass(&site), reverse()).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
    assert!(reverse().await.0.is_success());
    assert!(!served(&site, &format!("/posts/{post}")).await);
    assert_eq!(waiting(&site).await, [post]);
}

#[sqlx::test(migrations = false)]
async fn two_removals_of_a_story_that_end_at_once_show_it_again(pool: PgPool) {
    let (site, _hosted, _dir) = Site::start_hosted(&pool).await;
    let photo = png(PORTRAIT, 1);
    let story = id(&photo_story(&site, &photo).await);
    let (case, second) = removed_then_known(&site, json!({ "story_id": story }), &photo).await;
    site.decide(&second, about(&photo, illegal(false))).await;
    let first = site.contest(&site.owner, json!({ "case_id": case })).await;
    let second = site
        .contest(&site.owner, json!({ "case_id": second }))
        .await;
    let reverse = |path| site.try_staff("POST", path, Some(reversed(None)));
    let ((ended, _), (busy, _)) =
        common::while_under_way(&pool, "staff.log", reverse(&first), reverse(&second)).await;
    assert_eq!(
        (ended, busy),
        (StatusCode::CREATED, StatusCode::SERVICE_UNAVAILABLE)
    );
    assert!(reverse(&second).await.0.is_success());
    assert!(ids(&live(&site.setup, &site.owner).await).contains(&story));
}

#[sqlx::test(migrations = false)]
async fn a_removal_that_ends_leaves_a_deleted_post_to_who_decides_about_its_picture(pool: PgPool) {
    let (site, _hosted, _dir) = Site::start_hosted(&pool).await;
    let photo = png(SQUARE, 1);
    let post = photo_post(&site.setup, &site.owner, &photo).await;
    let (case, waits) = removed_then_known(&site, json!({ "post_id": post }), &photo).await;
    let path = format!("/posts/{post}");
    let deletion = site.setup.call(&site.owner, "DELETE", &path).await;
    assert_eq!(deletion.status, StatusCode::NO_CONTENT);
    site.reverse(&site.owner, json!({ "case_id": case }), None)
        .await;
    let state = async || {
        let path = format!("/moderation/cases/{waits}/post");
        site.staff("GET", &path, None).await["state"].clone()
    };
    assert_eq!(state().await, "withheld_deleted");
    assert_eq!(waiting(&site).await, Vec::<String>::new());
    site.decide(&waits, about(&photo, no_action())).await;
    assert_eq!(state().await, "gone");
    assert!(!served(&site, &path).await);
}

async fn take_back(site: &Site, case: &str) -> Value {
    let path = format!("/moderation/cases/{case}/take-back");
    let body = json!({"reasons": "The picture shows a doll."});
    site.staff("POST", &path, Some(body)).await
}

#[sqlx::test(migrations = false)]
async fn a_removal_that_staff_take_back_shows_nothing_that_waits_for_a_known_picture(pool: PgPool) {
    let (site, _hosted, _dir) = Site::start_hosted(&pool).await;
    let photo = png(SQUARE, 1);
    let post = photo_post(&site.setup, &site.owner, &photo).await;
    let (case, waits) = removed_then_known(&site, json!({ "post_id": post }), &photo).await;
    take_back(&site, &case).await;
    assert!(!served(&site, &format!("/posts/{post}")).await);
    site.decide(&waits, about(&photo, no_action())).await;
    assert!(served(&site, &format!("/posts/{post}")).await);
}

#[sqlx::test(migrations = false)]
async fn the_removal_of_a_known_picture_that_staff_take_back_leaves_the_post_to_an_earlier_one(
    pool: PgPool,
) {
    let (site, _hosted, _dir) = Site::start_hosted(&pool).await;
    let photo = png(SQUARE, 1);
    let post = photo_post(&site.setup, &site.owner, &photo).await;
    let (_, second) = removed_then_known(&site, json!({ "post_id": post }), &photo).await;
    site.decide(&second, about(&photo, illegal(true))).await;
    take_back(&site, &second).await;
    assert!(!served(&site, &format!("/posts/{post}")).await);
    // Its author reads why it is off, so it waits for nobody.
    assert_eq!(waiting(&site).await, Vec::<String>::new());
}

#[sqlx::test(migrations = false)]
async fn a_removal_taken_back_before_its_author_may_read_it_is_told_later_with_its_end(
    pool: PgPool,
) {
    let (site, _hosted, _dir) = Site::start_hosted(&pool).await;
    let photo = png(SQUARE, 1);
    know(&pool, &photo).await;
    let post = photo_post(&site.setup, &site.owner, &photo).await;
    let case = text(&queue(&site).await[0]["case_id"]);
    site.decide(&case, about(&photo, illegal(true))).await;
    let decided = take_back(&site, &case).await;
    assert!(served(&site, &format!("/posts/{post}")).await);
    assert!(!site.keeps(&case).await);
    assert!(waiting(&site).await.is_empty());
    assert_eq!(statements(&site).await, Some(0));
    assert_eq!(notified(&site).await, Vec::<String>::new());
    let at = decided["decided_at"].as_u64().unwrap_or_default();
    let day = ws_core::format_day(ws_core::day_of(UnixTime::from_secs(at)));
    let counted = async || {
        let path = format!("/moderation/transparency/{}", &day[..4]);
        site.staff("GET", &path, None).await["exact"]["taken_back"]["total"].clone()
    };
    assert_eq!(counted().await, 0);

    let path = format!("/moderation/cases/{case}/notice");
    site.staff("POST", &path, None).await;
    assert_eq!(notified(&site).await, ["decision_taken_back"]);
    let list = site.own(&site.owner, "/moderation/statements").await;
    let told = &list["statements"][0]["taken_back"];
    assert_eq!(told["reasons"], "The picture shows a doll.", "{list}");
    assert_eq!(counted().await, 1);
    assert!(served(&site, &format!("/posts/{post}")).await);
}

/// The hub writes the end of the decision when the author complains.
#[sqlx::test(migrations = false)]
async fn a_complaint_that_comes_while_staff_take_the_decision_back_is_refused(pool: PgPool) {
    let site = Site::start(pool).await;
    let post = publish(&site.setup, &site.owner, "My brother.").await;
    let content = json!({"kind": "post", "post_id": post, "author": account_id(&site.owner)});
    let case = site.case_of(json!({ "post_id": post }), content).await;
    site.decide(&case, removed()).await;
    let complaint = json!({"case_id": case, "explanation": "It is about my brother."});
    let complain = site.send(&site.owner, "POST", "/moderation/complaints", &complaint);
    let pool = site.setup.state.pool();
    let (_, late) =
        common::while_under_way(pool, "staff.log", take_back(&site, &case), complain).await;
    late.assert_problem(StatusCode::CONFLICT);
    assert_eq!(late.json()["code"], "decision_taken_back");
}

/// The order looks at the story while it is withheld, and at its case after.
#[sqlx::test(migrations = false)]
async fn an_order_that_comes_while_staff_take_the_removal_back_gets_a_case(pool: PgPool) {
    let (site, _hosted, _dir) = Site::start_hosted(&pool).await;
    let story = id(&photo_story(&site, &png(PORTRAIT, 1)).await);
    let content = json!({"kind": "story", "story_id": story, "author": account_id(&site.owner)});
    let case = site.case_of(json!({ "story_id": story }), content).await;
    site.decide(&case, removed()).await;
    let order = site.enter("A 1", json!({ "story_id": story }));
    let (_, order) =
        common::while_under_way(&pool, "staff.log", take_back(&site, &case), order).await;
    assert_eq!(order["content"][0]["effect"], "undecided", "{order}");
}

/// The moderator had one known picture before them, and a list knows another.
#[sqlx::test(migrations = false)]
async fn a_match_that_joins_a_case_stops_a_decision_that_does_not_name_it(pool: PgPool) {
    let (site, _hosted, _dir) = Site::start_hosted(&pool).await;
    let photo = png(SQUARE, 1);
    know(&pool, &photo).await;
    photo_post(&site.setup, &site.owner, &photo).await;
    let case = text(&queue(&site).await[0]["case_id"]);
    // Holds the decision at the row of its case.
    let mut first = pool.begin().await.unwrap_or_else(|err| panic!("{err}"));
    let case_id = ws_core::parse_hex::<16>(case.as_bytes()).unwrap_or_default();
    sqlx::query("SELECT FROM moderation.cases WHERE case_id = $1 FOR UPDATE")
        .bind(&case_id[..])
        .execute(&mut *first)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
    let path = format!("/moderation/cases/{case}/decision");
    let joining = async {
        lock_waiters(&pool, 1).await;
        sqlx::query(
            "INSERT INTO moderation.known_images VALUES ($1, $2, 'test list', 'test', true, 0)",
        )
        .bind(&case_id[..])
        .bind(ContentId::of(b"another").to_bytes().to_vec())
        .execute(&mut *first)
        .await
        .unwrap_or_else(|err| panic!("{err}"));
        first.commit().await.unwrap_or_else(|err| panic!("{err}"));
    };
    let decision = site.try_staff("POST", &path, Some(about(&photo, no_action())));
    let ((status, answer), ()) = tokio::join!(decision, joining);
    assert_eq!(status, StatusCode::CONFLICT, "{answer}");
    assert_eq!(answer["code"], "case_changed");
    let (_, none_named) = site.try_staff("POST", &path, Some(no_action())).await;
    assert_eq!(none_named["code"], "case_changed");
    assert_eq!(queue(&site).await.len(), 1);
    assert!(!public(&site, &photo).await);
}
