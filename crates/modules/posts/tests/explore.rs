//! The explore sample: the stored sample, its draw and its pages.

use crate::common;

use axum::http::StatusCode;
use common::*;
use sqlx::PgPool;
use std::collections::HashSet;
use ws_posts::ordering::{EXPLORE_PERIOD_SECS, EXPLORE_REDRAW_SECS, EXPLORE_WINDOW_SECS};
use ws_protocol::ContentId;

/// The time at which explore requests are made: the hour after START, so
/// that posts published at or just after START are in the window of 24 hours.
const EXPLORE_AT: u64 = START + EXPLORE_PERIOD_SECS;

async fn publish_at(site: &Site, creator: &Creator, text: &str, at: u64) -> String {
    site.set_clock(at).await;
    let envelope = creator.post_at(&[text], at);
    site.publish(creator, &envelope)
        .await
        .assert_status(StatusCode::CREATED);
    post_id(&envelope)
}

fn explore_path(query: &str) -> String {
    if query.is_empty() {
        "/posts/explore".to_owned()
    } else {
        format!("/posts/explore?{query}")
    }
}

fn hex_to_bytes(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0))
        .collect()
}

async fn walk(site: &Site, limit: u32) -> Vec<String> {
    let mut ids = Vec::new();
    let mut cursor = None;
    for _ in 0..100 {
        let q = match &cursor {
            Some(c) => format!("limit={limit}&cursor={c}"),
            None => format!("limit={limit}"),
        };
        let reply = site.call("GET", &explore_path(&q), None).await;
        reply.assert_status(StatusCode::OK);
        ids.extend(reply.post_ids());
        cursor = reply.text("next_cursor");
        if cursor.is_none() {
            break;
        }
    }
    ids
}

#[sqlx::test(migrations = false)]
async fn two_requests_in_one_period_agree_when_the_clock_moved(pool: PgPool) {
    let site = Site::start(pool).await;
    for i in 1..=5u8 {
        let c = site.creator(account(i), i).await;
        publish_at(&site, &c, &format!("P{i}"), START).await;
    }
    site.set_clock(EXPLORE_AT).await;
    let first = site.call("GET", &explore_path(""), None).await;
    first.assert_status(StatusCode::OK);
    site.set_clock(EXPLORE_AT + EXPLORE_PERIOD_SECS / 2).await;
    let second = site.call("GET", &explore_path(""), None).await;
    second.assert_status(StatusCode::OK);
    assert_eq!(first.post_ids(), second.post_ids());
    assert_eq!(first.body["rule"], "explore_sample");
    assert_eq!(first.header("cache-control"), Some("no-store"));
}

#[sqlx::test(migrations = false)]
async fn a_walk_over_a_deletion_and_a_new_draw_sees_every_other_post_once(pool: PgPool) {
    let site = Site::start(pool).await;
    let mut creators = Vec::new();
    let mut ids = Vec::new();
    for i in 1..=6u8 {
        let c = site.creator(account(i), i).await;
        ids.push(publish_at(&site, &c, &format!("P{i}"), START + u64::from(i)).await);
        creators.push(c);
    }
    site.set_clock(EXPLORE_AT).await;
    let first = site.call("GET", &explore_path("limit=2"), None).await;
    first.assert_status(StatusCode::OK);
    let cursor = first.text("next_cursor").expect("cursor");
    let first_page: HashSet<String> = first.post_ids().into_iter().collect();
    let victim = ids
        .iter()
        .position(|id| !first_page.contains(id))
        .expect("victim");
    site.delete(creators[victim].account, &ids[victim])
        .await
        .assert_status(StatusCode::NO_CONTENT);
    let extra = site.creator(account(99), 99).await;
    let new = publish_at(&site, &extra, "New", EXPLORE_AT + EXPLORE_REDRAW_SECS).await;
    assert!(walk(&site, 20).await.contains(&new));
    let mut all: Vec<String> = first.post_ids();
    let mut next = Some(cursor);
    for _ in 0..10 {
        let Some(c) = next.take() else { break };
        let r = site
            .call("GET", &explore_path(&format!("limit=2&cursor={c}")), None)
            .await;
        r.assert_status(StatusCode::OK);
        all.extend(r.post_ids());
        next = r.text("next_cursor");
    }
    assert!(!all[first_page.len()..].contains(&ids[victim]));
    let unique: HashSet<&String> = all.iter().collect();
    assert_eq!(unique.len(), all.len(), "duplicate: {all:?}");
    assert_eq!(all.len(), 5, "expected 5, got {}: {all:?}", all.len());
}

#[sqlx::test(migrations = false)]
async fn a_withheld_post_is_not_served(pool: PgPool) {
    let site = Site::start(pool).await;
    let c = site.creator(account(1), 1).await;
    let id = publish_at(&site, &c, "Withheld", START).await;
    publish_at(&site, &c, "Kept", START).await;
    site.set_clock(EXPLORE_AT).await;
    let _ = site.call("GET", &explore_path(""), None).await;
    sqlx::query("UPDATE posts.posts SET withheld_by = $2 WHERE post_id = $1")
        .bind(hex_to_bytes(&id))
        .bind(&[0xaa_u8; 16][..])
        .execute(&site.pool)
        .await
        .unwrap();
    let reply = site.call("GET", &explore_path(""), None).await;
    reply.assert_status(StatusCode::OK);
    assert!(!reply.post_ids().contains(&id));
}

#[sqlx::test(migrations = false)]
async fn a_quiet_hub_shows_week_old_posts_and_a_new_one_after_a_minute(pool: PgPool) {
    let site = Site::start(pool).await;
    let c = site.creator(account(1), 1).await;
    let mut ids = Vec::new();
    for i in 0..4u64 {
        ids.push(publish_at(&site, &c, &format!("P{i}"), START + i).await);
    }
    let later = START + 7 * EXPLORE_WINDOW_SECS;
    site.set_clock(later).await;
    let first = walk(&site, 20).await;
    let shown = |ids: &[String]| ids.iter().cloned().collect::<HashSet<String>>();
    assert_eq!(shown(&first), shown(&ids[1..]));
    ids.push(publish_at(&site, &c, "New", later + 1).await);
    // Whoever asks again at once draws nothing.
    assert_eq!(walk(&site, 20).await, first);
    site.set_clock(later + EXPLORE_REDRAW_SECS).await;
    assert_eq!(shown(&walk(&site, 20).await), shown(&ids[2..]));
}

#[sqlx::test(migrations = false)]
async fn each_account_adds_its_newest_three_and_a_quiet_hub_the_newest_hundred(pool: PgPool) {
    let site = Site::start(pool).await;
    let mut creators = Vec::new();
    for i in 1..=34u8 {
        creators.push(site.creator(account(i), i).await);
    }
    let mut ids = Vec::new();
    for round in 0..4u64 {
        for (c, i) in creators.iter().zip(0..) {
            let at = START + round * 34 + i;
            ids.push(publish_at(&site, c, &format!("P{round}_{i}"), at).await);
        }
    }
    // The first round is the fourth newest of each account. The window holds
    // the other 102, and a week later the two oldest of them are left out.
    for (at, left_out) in [(EXPLORE_AT, 34), (EXPLORE_AT + 7 * EXPLORE_WINDOW_SECS, 36)] {
        site.set_clock(at).await;
        let shown: HashSet<String> = walk(&site, 50).await.into_iter().collect();
        let expected: HashSet<String> = ids[left_out..].iter().cloned().collect();
        assert_eq!(shown, expected, "at {at}");
    }
}

#[sqlx::test(migrations = false)]
async fn a_cursor_of_an_earlier_hour_starts_anew(pool: PgPool) {
    let site = Site::start(pool).await;
    let c = site.creator(account(1), 1).await;
    for i in 0..5u64 {
        publish_at(&site, &c, &format!("P{i}"), START + i).await;
    }
    site.set_clock(EXPLORE_AT).await;
    let first = site.call("GET", &explore_path("limit=2"), None).await;
    first.assert_status(StatusCode::OK);
    let cursor = first.text("next_cursor").expect("cursor");
    site.set_clock(EXPLORE_AT + EXPLORE_PERIOD_SECS).await;
    let old = site
        .call(
            "GET",
            &explore_path(&format!("limit=2&cursor={cursor}")),
            None,
        )
        .await;
    old.assert_status(StatusCode::OK);
    let fresh = site.call("GET", &explore_path("limit=2"), None).await;
    fresh.assert_status(StatusCode::OK);
    assert_eq!(old.post_ids(), fresh.post_ids());
}

/// A small sample, where a topic with ten posts takes one place of the first 13.
#[sqlx::test(migrations = false)]
async fn a_draw_knows_the_topics_of_its_posts(pool: PgPool) {
    let site = Site::start(pool).await;
    let mut about_music = Vec::new();
    for i in 1..=8u8 {
        let c = site.creator(account(i), i).await;
        for n in 0..3u8 {
            let post = publish_at(&site, &c, &format!("P{i}_{n}"), START).await;
            if i <= 4 {
                about_music.push(post);
            }
        }
    }
    sqlx::query("UPDATE posts.posts SET topic = 'music' WHERE post_id = ANY($1)")
        .bind(
            about_music
                .iter()
                .map(|id| hex_to_bytes(id))
                .collect::<Vec<_>>(),
        )
        .execute(&site.pool)
        .await
        .unwrap();
    site.set_clock(EXPLORE_AT).await;
    let first = site.call("GET", &explore_path("limit=13"), None).await;
    let shown = first.post_ids();
    let music = shown.iter().filter(|id| about_music.contains(id));
    assert_eq!((shown.len(), music.count()), (13, 1));
}

#[sqlx::test(migrations = false)]
async fn two_first_requests_at_once_draw_one_sample(pool: PgPool) {
    let site = Site::start(pool).await;
    let c = site.creator(account(1), 1).await;
    for i in 0..3u64 {
        publish_at(&site, &c, &format!("P{i}"), START + i).await;
    }
    site.set_clock(EXPLORE_AT).await;
    let path = explore_path("");
    let (a, b) = tokio::join!(site.call("GET", &path, None), site.call("GET", &path, None),);
    a.assert_status(StatusCode::OK);
    b.assert_status(StatusCode::OK);
    assert_eq!(a.post_ids(), b.post_ids());
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM posts.explore_draws")
        .fetch_one(&site.pool)
        .await
        .unwrap();
    assert_eq!(count, 1);
}

#[sqlx::test(migrations = false)]
async fn a_full_sample_holds_posts_of_its_window_only_and_lasts_the_hour(pool: PgPool) {
    let site = Site::start(pool).await;
    // The draw happens a window and an hour after START, so its window
    // begins at `START + hour`. Were that bound missing, the chance that
    // the draw of 500 from 507 left out all three posts from before it
    // would be about one in a million.
    let from = START + EXPLORE_PERIOD_SECS;
    let drawn_at = from + EXPLORE_WINDOW_SECS;
    let early = site.creator(account(171), 171).await;
    let mut outside = Vec::new();
    for j in 0..3u64 {
        outside.push(publish_at(&site, &early, &format!("early{j}"), START + j).await);
    }
    let mut ids = Vec::new();
    for i in 1..=170u8 {
        let c = site.creator(account(i), i).await;
        // One post through the route, and two copies of its row.
        let at = from + u64::from(i) * 3;
        site.set_clock(at).await;
        let envelope = c.post_at(&[&format!("P{i}_0")], at);
        site.publish(&c, &envelope)
            .await
            .assert_status(StatusCode::CREATED);
        ids.push(post_id(&envelope));
        // Each account takes three numbers, after the three of the early posts.
        let seq = 3 * i64::from(i) + 1;
        for j in 1..3u8 {
            let copy = ContentId::of(&[i, j]);
            let original = ContentId::of(&envelope);
            let number = seq + i64::from(j);
            site.copy_post(original, copy, number, at + u64::from(j))
                .await;
            ids.push(copy.to_text());
        }
    }
    // Two accounts the hub deleted: the sample takes the next posts
    // instead, and 501 are left to fill it.
    for i in [169u8, 170] {
        TestStanding::delete(&site.pool, account(i)).await;
    }
    // A highlight is no candidate.
    let highlight = "UPDATE posts.posts SET on_timeline = false, highlight = true
         WHERE account = $1";
    let highlight = sqlx::query(highlight).bind(&account(168).as_bytes()[..]);
    assert_eq!(
        highlight.execute(&site.pool).await.unwrap().rows_affected(),
        3
    );
    site.set_clock(drawn_at).await;
    let all = walk(&site, 50).await;
    assert_eq!(all.len(), 500, "sample capped at 500, got {}", all.len());
    assert!(outside.iter().all(|id| !all.contains(id)));
    assert!(ids[501..504].iter().all(|id| !all.contains(id)));
    let old_set: HashSet<&String> = ids[..9].iter().collect();
    assert!(
        all.iter().any(|id| old_set.contains(id)),
        "no old post appeared"
    );
    // A publication draws a full sample again only in the next hour.
    let late = site.creator(account(172), 172).await;
    publish_at(&site, &late, "late", drawn_at + EXPLORE_REDRAW_SECS).await;
    assert_eq!(walk(&site, 50).await, all);
}

#[sqlx::test(migrations = false)]
async fn a_walk_past_revoked_keys_finds_every_live_post(pool: PgPool) {
    let site = Site::start(pool).await;
    let mut creators = Vec::new();
    let mut ids = Vec::new();
    for i in 1..=5u8 {
        let c = site.creator(account(i), i).await;
        ids.push(publish_at(&site, &c, &format!("P{i}"), START + u64::from(i)).await);
        creators.push(c);
    }
    site.set_clock(EXPLORE_AT).await;
    let drawn = site.call("GET", &explore_path(""), None).await.post_ids();
    assert_eq!(drawn.len(), 5);
    // Revoke the keys of the first and the third post of the drawn order
    // at their post's receipt time, so those posts are no longer servable:
    // one at the front of the walk and one in its middle.
    for place in [0usize, 2] {
        let idx = ids.iter().position(|id| *id == drawn[place]).unwrap();
        site.revoke_at(creators[idx].key_id(), START + idx as u64 + 1)
            .await;
    }
    let all = walk(&site, 1).await;
    assert_eq!(
        all,
        [drawn[1].as_str(), drawn[3].as_str(), drawn[4].as_str()]
    );
}

#[sqlx::test(migrations = false)]
async fn explore_refuses_a_malformed_cursor_or_query(pool: PgPool) {
    let site = Site::start(pool).await;
    site.call("GET", &explore_path("foo=1"), None)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    site.call("GET", &explore_path(&format!("cursor=02{:016x}", 42)), None)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "invalid_cursor");
    site.call("GET", &explore_path("limit=0"), None)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "invalid_limit");
}

#[sqlx::test(migrations = false)]
async fn explore_on_an_empty_hub_returns_no_posts(pool: PgPool) {
    let site = Site::start(pool).await;
    site.set_clock(EXPLORE_AT).await;
    let r = site.call("GET", &explore_path(""), None).await;
    r.assert_status(StatusCode::OK);
    assert!(r.post_ids().is_empty());
    assert!(r.body["next_cursor"].is_null());
}
