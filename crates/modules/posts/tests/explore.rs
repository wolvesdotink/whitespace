//! The explore sample: the stored sample, its draw and its pages.

mod common;

use axum::http::StatusCode;
use common::*;
use sqlx::PgPool;
use std::collections::HashSet;
use ws_posts::ordering::{EXPLORE_PERIOD_SECS, EXPLORE_POSTS_PER_ACCOUNT};

/// Publishes a post of `creator` with the clock at `at`, returns its id.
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

/// Helper to decode a hex post id to bytes.
fn hex_to_bytes(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0))
        .collect()
}

// Route tests.

#[sqlx::test(migrations = false)]
async fn two_requests_in_one_period_get_the_same_order(pool: PgPool) {
    let site = Site::start(pool).await;
    let a = site.creator(account(1), 1).await;
    let b = site.creator(account(2), 2).await;
    publish_at(&site, &a, "Hello from A", START).await;
    publish_at(&site, &b, "Hello from B", START).await;

    let first = site.call("GET", &explore_path(""), None).await;
    first.assert_status(StatusCode::OK);
    let second = site.call("GET", &explore_path(""), None).await;
    second.assert_status(StatusCode::OK);

    assert_eq!(first.post_ids(), second.post_ids());
    assert_eq!(first.body["rule"], "explore_sample");
}

#[sqlx::test(migrations = false)]
async fn two_requests_in_one_period_agree_when_the_clock_moved(pool: PgPool) {
    let site = Site::start(pool).await;
    for i in 1..=5u8 {
        let creator = site.creator(account(i), i).await;
        publish_at(&site, &creator, &format!("Post {i}"), START).await;
    }

    let first = site.call("GET", &explore_path(""), None).await;
    first.assert_status(StatusCode::OK);

    // Move the clock forward inside the same period.
    site.set_clock(START + EXPLORE_PERIOD_SECS / 2).await;

    let second = site.call("GET", &explore_path(""), None).await;
    second.assert_status(StatusCode::OK);

    assert_eq!(first.post_ids(), second.post_ids());
}

#[sqlx::test(migrations = false)]
async fn a_walk_over_a_deletion_and_a_publication_sees_every_other_post_once(pool: PgPool) {
    let site = Site::start(pool).await;
    // Six posts, each from its own account, so the per-account limit
    // does not reduce them. ids[i] belongs to account(i+1).
    let mut creators = Vec::new();
    let mut ids = Vec::new();
    for i in 1..=6u8 {
        let c = site.creator(account(i), i).await;
        ids.push(publish_at(&site, &c, &format!("Post {i}"), START + u64::from(i)).await);
        creators.push(c);
    }

    // Draw the sample and read the first page (limit=2).
    let first = site.call("GET", &explore_path("limit=2"), None).await;
    first.assert_status(StatusCode::OK);
    let cursor = first.text("next_cursor").expect("should have a cursor");
    let first_page: HashSet<String> = first.post_ids().into_iter().collect();

    // Delete a post that was NOT on the first page.
    let victim_idx = ids
        .iter()
        .position(|id| !first_page.contains(id))
        .expect("at least one post is not on the first page");
    site.delete(creators[victim_idx].account, &ids[victim_idx])
        .await
        .assert_status(StatusCode::NO_CONTENT);

    // Publish a new post (not in the drawn sample).
    let extra = site.creator(account(99), 99).await;
    publish_at(&site, &extra, "New post after draw", START + 20).await;

    // Walk the rest.
    let mut all_ids: Vec<String> = first.post_ids();
    let mut next_cursor = Some(cursor);
    for _ in 0..10 {
        let Some(c) = next_cursor.take() else { break };
        let query = format!("limit=2&cursor={c}");
        let reply = site.call("GET", &explore_path(&query), None).await;
        reply.assert_status(StatusCode::OK);
        all_ids.extend(reply.post_ids());
        next_cursor = reply.text("next_cursor");
    }

    // The deleted post is not served after the first page.
    assert!(
        !all_ids[first_page.len()..].contains(&ids[victim_idx]),
        "deleted post served after deletion: {all_ids:?}"
    );
    // No post comes twice.
    let unique: HashSet<&String> = all_ids.iter().collect();
    assert_eq!(
        unique.len(),
        all_ids.len(),
        "a post came twice: {all_ids:?}"
    );
    // The new post published after the draw is not in the sample.
    assert_eq!(
        all_ids.len(),
        5,
        "expected 5 posts (6 drawn minus 1 deleted), got {}: {all_ids:?}",
        all_ids.len()
    );
}

#[sqlx::test(migrations = false)]
async fn a_withheld_post_is_not_served(pool: PgPool) {
    let site = Site::start(pool).await;
    let creator = site.creator(account(1), 1).await;
    let id = publish_at(&site, &creator, "Withheld soon", START).await;
    publish_at(&site, &creator, "Still here", START).await;

    // Draw the sample first.
    let _ = site.call("GET", &explore_path(""), None).await;

    // Withhold the post after the draw.
    let post_bytes = hex_to_bytes(&id);
    sqlx::query("UPDATE posts.posts SET withheld_by = $2 WHERE post_id = $1")
        .bind(&post_bytes)
        .bind(&[0xaa_u8; 16][..])
        .execute(&site.pool)
        .await
        .unwrap();

    let reply = site.call("GET", &explore_path(""), None).await;
    reply.assert_status(StatusCode::OK);
    assert!(
        !reply.post_ids().contains(&id),
        "withheld post is in the sample"
    );
}

#[sqlx::test(migrations = false)]
async fn an_account_with_ten_posts_has_exactly_three(pool: PgPool) {
    let site = Site::start(pool).await;
    let creator = site.creator(account(1), 1).await;
    let mut ids = Vec::new();
    for i in 0..10u64 {
        let id = publish_at(&site, &creator, &format!("Post {i}"), START + i).await;
        ids.push(id);
    }

    let reply = site.call("GET", &explore_path("limit=50"), None).await;
    reply.assert_status(StatusCode::OK);
    let served = reply.post_ids();
    assert_eq!(
        served.len(),
        EXPLORE_POSTS_PER_ACCOUNT as usize,
        "expected exactly {} posts, got {}: {:?}",
        EXPLORE_POSTS_PER_ACCOUNT,
        served.len(),
        served
    );
    // The three newest are the ones with the highest sequence numbers.
    let newest: HashSet<&String> = ids[7..].iter().collect();
    for id in &served {
        assert!(
            newest.contains(id),
            "served post {id} is not among the three newest"
        );
    }
}

#[sqlx::test(migrations = false)]
async fn a_cursor_of_an_earlier_period_starts_anew(pool: PgPool) {
    let site = Site::start(pool).await;
    let creator = site.creator(account(1), 1).await;
    for i in 0..5u64 {
        publish_at(&site, &creator, &format!("Post {i}"), START + i).await;
    }

    let first = site.call("GET", &explore_path("limit=2"), None).await;
    first.assert_status(StatusCode::OK);
    let cursor = first.text("next_cursor").expect("should have a cursor");

    // Move the clock forward by one period.
    site.set_clock(START + EXPLORE_PERIOD_SECS).await;

    // Use the old cursor.
    let query = format!("limit=2&cursor={cursor}");
    let reply = site.call("GET", &explore_path(&query), None).await;
    reply.assert_status(StatusCode::OK);

    // Also get the first page of the new period without a cursor.
    let fresh = site.call("GET", &explore_path("limit=2"), None).await;
    fresh.assert_status(StatusCode::OK);

    assert_eq!(reply.post_ids(), fresh.post_ids());
}

#[sqlx::test(migrations = false)]
async fn explore_has_no_store(pool: PgPool) {
    let site = Site::start(pool).await;
    let creator = site.creator(account(1), 1).await;
    publish_at(&site, &creator, "Cached", START).await;

    let reply = site.call("GET", &explore_path(""), None).await;
    reply.assert_status(StatusCode::OK);
    let cache = reply
        .headers
        .get("cache-control")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    assert_eq!(cache, "no-store", "unexpected cache-control: {cache}");
}

#[sqlx::test(migrations = false)]
async fn two_first_requests_at_once_draw_one_sample(pool: PgPool) {
    let site = Site::start(pool).await;
    let creator = site.creator(account(1), 1).await;
    for i in 0..3u64 {
        publish_at(&site, &creator, &format!("Post {i}"), START + i).await;
    }

    // Both requests hit the same period; the advisory lock serialises.
    let first = site.call("GET", &explore_path(""), None).await;
    first.assert_status(StatusCode::OK);
    let second = site.call("GET", &explore_path(""), None).await;
    second.assert_status(StatusCode::OK);

    assert_eq!(first.post_ids(), second.post_ids());

    // Only one draw row for this period.
    let count: i64 = sqlx::query_scalar("SELECT count(*) FROM posts.explore_draws")
        .fetch_one(&site.pool)
        .await
        .unwrap();
    assert_eq!(count, 1, "expected one draw, got {count}");
}

#[sqlx::test(migrations = false)]
async fn explore_refuses_a_malformed_cursor_or_query(pool: PgPool) {
    let site = Site::start(pool).await;
    site.call("GET", &explore_path("foo=1"), None)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    let feed_cursor = format!("cursor=02{:016x}", 42);
    site.call("GET", &explore_path(&feed_cursor), None)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "invalid_cursor");
    site.call("GET", &explore_path("limit=0"), None)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "invalid_limit");
}

#[sqlx::test(migrations = false)]
async fn explore_on_an_empty_hub_returns_no_posts(pool: PgPool) {
    let site = Site::start(pool).await;
    let reply = site.call("GET", &explore_path(""), None).await;
    reply.assert_status(StatusCode::OK);
    assert!(reply.post_ids().is_empty());
    assert!(reply.body["next_cursor"].is_null());
}
