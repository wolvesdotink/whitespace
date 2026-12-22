//! The explore sample: the ordering function, the route and its pages.

mod common;

use axum::http::StatusCode;
use common::*;
use sqlx::PgPool;
use std::collections::HashSet;
use ws_posts::ordering::{EXPLORE_PERIOD_SECS, EXPLORE_POSTS_PER_ACCOUNT, EXPLORE_WINDOW_SECS};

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

// Route tests.

#[sqlx::test(migrations = false)]
async fn two_callers_in_one_period_get_the_same_page(pool: PgPool) {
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
async fn a_walk_within_a_period_shows_each_post_once(pool: PgPool) {
    let site = Site::start(pool).await;
    // Five accounts, one post each.
    for i in 1..=5u8 {
        let creator = site.creator(account(i), i).await;
        publish_at(&site, &creator, &format!("Post {i}"), START).await;
    }

    let mut all_ids = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..10 {
        let query = match &cursor {
            Some(c) => format!("limit=2&cursor={c}"),
            None => "limit=2".to_owned(),
        };
        let reply = site.call("GET", &explore_path(&query), None).await;
        reply.assert_status(StatusCode::OK);
        let ids = reply.post_ids();
        all_ids.extend(ids);
        match reply.text("next_cursor") {
            Some(next) => cursor = Some(next),
            None => break,
        }
    }
    let unique: HashSet<&String> = all_ids.iter().collect();
    assert_eq!(
        unique.len(),
        all_ids.len(),
        "a post came twice: {all_ids:?}"
    );
    assert_eq!(all_ids.len(), 5);
}

#[sqlx::test(migrations = false)]
async fn a_deleted_post_is_not_in_the_sample(pool: PgPool) {
    let site = Site::start(pool).await;
    let creator = site.creator(account(1), 1).await;
    let id = publish_at(&site, &creator, "Soon gone", START).await;
    publish_at(&site, &creator, "Stays", START).await;

    site.delete(creator.account, &id)
        .await
        .assert_status(StatusCode::NO_CONTENT);

    let reply = site.call("GET", &explore_path(""), None).await;
    reply.assert_status(StatusCode::OK);
    assert!(
        !reply.post_ids().contains(&id),
        "deleted post is in the sample"
    );
    assert_eq!(reply.post_ids().len(), 1);
}

#[sqlx::test(migrations = false)]
async fn a_withheld_post_is_not_in_the_sample(pool: PgPool) {
    let site = Site::start(pool).await;
    let creator = site.creator(account(1), 1).await;
    let id = publish_at(&site, &creator, "Withheld soon", START).await;
    publish_at(&site, &creator, "Still here", START).await;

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
async fn posts_outside_the_window_are_not_in_the_sample(pool: PgPool) {
    let site = Site::start(pool).await;
    let creator = site.creator(account(1), 1).await;
    // A post published at START, then moved to before the window.
    let old_id = publish_at(&site, &creator, "Old post", START).await;
    let old_time = START.saturating_sub(EXPLORE_WINDOW_SECS + 1);
    let post_bytes = hex_to_bytes(&old_id);
    let old_db = i64::try_from(old_time).unwrap_or(0);
    sqlx::query("UPDATE posts.posts SET received_at = $2, published_at = $2 WHERE post_id = $1")
        .bind(&post_bytes)
        .bind(old_db)
        .execute(&site.pool)
        .await
        .unwrap();

    // A post within the window.
    let new_id = publish_at(&site, &creator, "New post", START).await;

    let reply = site.call("GET", &explore_path(""), None).await;
    reply.assert_status(StatusCode::OK);
    let ids = reply.post_ids();
    assert!(!ids.contains(&old_id), "old post is in the sample");
    assert!(ids.contains(&new_id), "new post is not in the sample");
}

#[sqlx::test(migrations = false)]
async fn an_account_with_many_posts_gets_at_most_three(pool: PgPool) {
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
    assert!(
        served.len() <= EXPLORE_POSTS_PER_ACCOUNT as usize,
        "account has {} posts, limit is {}",
        served.len(),
        EXPLORE_POSTS_PER_ACCOUNT
    );
}

#[sqlx::test(migrations = false)]
async fn a_cursor_of_an_earlier_period_starts_from_the_beginning(pool: PgPool) {
    let site = Site::start(pool).await;
    let creator = site.creator(account(1), 1).await;
    for i in 0..5u64 {
        publish_at(&site, &creator, &format!("Post {i}"), START + i).await;
    }

    // Get the first page and its cursor.
    let first = site.call("GET", &explore_path("limit=2"), None).await;
    first.assert_status(StatusCode::OK);
    let cursor = first.text("next_cursor").expect("should have a cursor");
    // Move the clock forward by one period.
    site.set_clock(START + EXPLORE_PERIOD_SECS).await;

    // Use the old cursor: should start the new period from the beginning.
    let query = format!("limit=2&cursor={cursor}");
    let reply = site.call("GET", &explore_path(&query), None).await;
    reply.assert_status(StatusCode::OK);

    // Also get the first page of the new period without a cursor.
    let fresh = site.call("GET", &explore_path("limit=2"), None).await;
    fresh.assert_status(StatusCode::OK);

    // The old cursor should give the same as a fresh start.
    assert_eq!(reply.post_ids(), fresh.post_ids());
}

#[sqlx::test(migrations = false)]
async fn explore_has_cache_control_public(pool: PgPool) {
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
    assert!(
        cache.starts_with("public, max-age="),
        "unexpected cache-control: {cache}"
    );
}

#[sqlx::test(migrations = false)]
async fn explore_refuses_a_malformed_cursor_or_query(pool: PgPool) {
    let site = Site::start(pool).await;
    // Unknown query parameter.
    site.call("GET", &explore_path("foo=1"), None)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed");
    // A feed cursor (kind 0x02) in explore.
    let feed_cursor = format!("cursor=02{:016x}", 42);
    site.call("GET", &explore_path(&feed_cursor), None)
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "invalid_cursor");
    // Bad limit.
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

/// Helper to decode a hex post id to bytes.
fn hex_to_bytes(hex: &str) -> Vec<u8> {
    (0..hex.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0))
        .collect()
}
