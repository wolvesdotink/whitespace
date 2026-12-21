//! Search: what matches, what does not, both orders, pagination, deleted
//! accounts and the shape of the answer.

mod common;

use axum::http::StatusCode;
use common::*;
use sqlx::PgPool;
use ws_profiles::{PROFILE_CACHE, PUBLIC_CACHE};

#[sqlx::test(migrations = false)]
async fn search_matches_handle_prefix_and_name_words(pool: PgPool) {
    let site = Site::start(pool).await;
    // Set up profiles with varied handles and names.
    let cases: Vec<(u8, &str, &str)> = vec![
        (1, "quill.fern", "Quill Fern"),
        (2, "quilted", "Some Name"),
        (3, "moss.lark", "Moss Lark"),
        (4, "moonrise", "Fernanda Quill"),
        (5, "fern.gully", "Fern Gully"),
        (6, "alder", "Alder Moss"),
    ];
    for &(seed, handle, name) in &cases {
        site.put(
            account(seed),
            &serde_json::json!({"handle": handle, "display_name": name}),
        )
        .await
        .assert_status(StatusCode::CREATED);
    }

    let search_cases: Vec<(&str, Vec<&str>, &str)> = vec![
        // Handle prefix "qui%" matches quill.fern and quilted.
        // Name tsquery "qui:*" matches "Quill Fern" and "Fernanda Quill"
        // (quill starts with qui in both).
        (
            "qui",
            vec!["quill.fern", "quilted", "moonrise"],
            "handle and name prefix",
        ),
        // Handle prefix "quill%" matches only quill.fern.
        // Name tsquery "quill:*" matches "Quill Fern" and "Fernanda Quill".
        (
            "quill",
            vec!["quill.fern", "moonrise"],
            "exact handle prefix and name",
        ),
        // Handle prefix "fern%" matches fern.gully.
        // Name tsquery "fern:*" matches Quill Fern, Fern Gully, Fernanda Quill.
        (
            "Fern",
            vec!["quill.fern", "moonrise", "fern.gully"],
            "name word prefix",
        ),
        // Handle prefix "quill fern%" matches nothing (handles have no spaces).
        // Name tsquery "quill:* & fern:*" matches Quill Fern and Fernanda Quill
        // (fernanda starts with fern).
        (
            "Quill+Fern",
            vec!["quill.fern", "moonrise"],
            "two word query",
        ),
        // Case insensitive: handle prefix "moss%" matches moss.lark.
        // Name tsquery "moss:*" matches "Moss Lark" and "Alder Moss".
        ("MOSS", vec!["moss.lark", "alder"], "case insensitive"),
        // No match
        ("zzz", vec![], "no match"),
    ];

    for (query, expected_handles, label) in search_cases {
        let reply = site
            .get(&format!("/profiles/search?q={query}&sort=handle"))
            .await;
        let body = reply.assert_status(StatusCode::OK);
        let handles: Vec<String> = body["profiles"]
            .as_array()
            .unwrap_or(&vec![])
            .iter()
            .map(|p| p["handle"].as_str().unwrap_or_default().to_owned())
            .collect();
        for expected in &expected_handles {
            assert!(
                handles.contains(&expected.to_string()),
                "{label}: expected {expected} in {handles:?}"
            );
        }
        for handle in &handles {
            assert!(
                expected_handles.contains(&handle.as_str()),
                "{label}: unexpected {handle} in results, expected {expected_handles:?}"
            );
        }
    }
}

#[sqlx::test(migrations = false)]
async fn search_refuses_short_and_long_queries(pool: PgPool) {
    let site = Site::start(pool).await;

    // Too short: 1 character
    let reply = site.get("/profiles/search?q=a").await;
    reply.assert_refused(StatusCode::BAD_REQUEST, "query_too_short", None);
    assert_eq!(reply.header("cache-control"), Some(PUBLIC_CACHE));

    // Empty
    let reply = site.get("/profiles/search?q=").await;
    reply.assert_refused(StatusCode::BAD_REQUEST, "query_too_short", None);

    // Just at the minimum: 2 characters
    site.put(
        account(1),
        &serde_json::json!({"handle": "abcdef", "display_name": "Test"}),
    )
    .await
    .assert_status(StatusCode::CREATED);
    let reply = site.get("/profiles/search?q=ab").await;
    reply.assert_status(StatusCode::OK);

    // Too long: 101 characters
    let long_q = "a".repeat(101);
    let reply = site.get(&format!("/profiles/search?q={long_q}")).await;
    reply.assert_refused(StatusCode::BAD_REQUEST, "malformed", None);
}

#[sqlx::test(migrations = false)]
async fn search_refuses_bad_parameters(pool: PgPool) {
    let site = Site::start(pool).await;

    // Missing q
    site.get("/profiles/search")
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed", None);

    // Unknown parameter
    site.get("/profiles/search?q=test&foo=bar")
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed", None);

    // Duplicate parameter
    site.get("/profiles/search?q=test&q=other")
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "malformed", None);

    // Bad sort
    site.get("/profiles/search?q=test&sort=random")
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "invalid_sort", None);

    // Bad limit
    site.get("/profiles/search?q=test&limit=0")
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "invalid_limit", None);
    site.get("/profiles/search?q=test&limit=51")
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "invalid_limit", None);
    site.get("/profiles/search?q=test&limit=abc")
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "invalid_limit", None);

    // Bad cursor
    site.get("/profiles/search?q=test&cursor=zzzz")
        .await
        .assert_refused(StatusCode::BAD_REQUEST, "invalid_cursor", None);
}

#[sqlx::test(migrations = false)]
async fn search_newest_order_with_pagination(pool: PgPool) {
    let site = Site::start(pool).await;
    // Create profiles at different times so they sort by created_at desc.
    for i in 1u8..=5 {
        site.clock.advance(10);
        site.put(
            account(i),
            &serde_json::json!({
                "handle": format!("user{i}"),
                "display_name": format!("User {i}")
            }),
        )
        .await
        .assert_status(StatusCode::CREATED);
    }

    // Search with limit 2, newest first
    let reply = site
        .get("/profiles/search?q=user&sort=newest&limit=2")
        .await;
    let body = reply.assert_status(StatusCode::OK);
    assert_eq!(body["rule"], "Newest profile first.");
    let profiles = body["profiles"].as_array().unwrap();
    assert_eq!(profiles.len(), 2);
    assert_eq!(profiles[0]["handle"], "user5");
    assert_eq!(profiles[1]["handle"], "user4");
    assert!(body["next_cursor"].is_string());
    assert_eq!(reply.header("cache-control"), Some(PROFILE_CACHE));

    // Next page
    let cursor = body["next_cursor"].as_str().unwrap();
    let reply = site
        .get(&format!(
            "/profiles/search?q=user&sort=newest&limit=2&cursor={cursor}"
        ))
        .await;
    let body = reply.assert_status(StatusCode::OK);
    let profiles = body["profiles"].as_array().unwrap();
    assert_eq!(profiles.len(), 2);
    assert_eq!(profiles[0]["handle"], "user3");
    assert_eq!(profiles[1]["handle"], "user2");

    // Last page
    let cursor = body["next_cursor"].as_str().unwrap();
    let reply = site
        .get(&format!(
            "/profiles/search?q=user&sort=newest&limit=2&cursor={cursor}"
        ))
        .await;
    let body = reply.assert_status(StatusCode::OK);
    let profiles = body["profiles"].as_array().unwrap();
    assert_eq!(profiles.len(), 1);
    assert_eq!(profiles[0]["handle"], "user1");
    assert!(body["next_cursor"].is_null());
}

#[sqlx::test(migrations = false)]
async fn search_handle_order_with_pagination(pool: PgPool) {
    let site = Site::start(pool).await;
    for (seed, handle) in [(3, "charlie"), (1, "alice"), (2, "bob")] {
        site.put(
            account(seed),
            &serde_json::json!({
                "handle": handle,
                "display_name": "Test Person"
            }),
        )
        .await
        .assert_status(StatusCode::CREATED);
    }

    let reply = site
        .get("/profiles/search?q=Test&sort=handle&limit=2")
        .await;
    let body = reply.assert_status(StatusCode::OK);
    assert_eq!(body["rule"], "By handle, A to Z.");
    let profiles = body["profiles"].as_array().unwrap();
    assert_eq!(profiles.len(), 2);
    assert_eq!(profiles[0]["handle"], "alice");
    assert_eq!(profiles[1]["handle"], "bob");

    let cursor = body["next_cursor"].as_str().unwrap();
    let reply = site
        .get(&format!(
            "/profiles/search?q=Test&sort=handle&limit=2&cursor={cursor}"
        ))
        .await;
    let body = reply.assert_status(StatusCode::OK);
    let profiles = body["profiles"].as_array().unwrap();
    assert_eq!(profiles.len(), 1);
    assert_eq!(profiles[0]["handle"], "charlie");
    assert!(body["next_cursor"].is_null());
}

#[sqlx::test(migrations = false)]
async fn a_deleted_accounts_profile_is_not_in_the_search(pool: PgPool) {
    let site = Site::start(pool).await;
    let quill = account(1);
    let moss = account(2);
    site.put(
        quill,
        &serde_json::json!({"handle": "quill.fern", "display_name": "Quill Fern"}),
    )
    .await
    .assert_status(StatusCode::CREATED);
    TestStanding::add(&site.pool, quill).await;
    site.put(
        moss,
        &serde_json::json!({"handle": "moss.lark", "display_name": "Moss Lark"}),
    )
    .await
    .assert_status(StatusCode::CREATED);
    TestStanding::add(&site.pool, moss).await;

    // Both appear before deletion
    let reply = site.get("/profiles/search?q=quill").await;
    let body = reply.assert_status(StatusCode::OK);
    assert_eq!(body["profiles"].as_array().unwrap().len(), 1);

    // Delete quill's account. The profile row still exists until the
    // outbox handler runs, but the search must exclude it at once.
    TestStanding::delete(&site.pool, quill).await;

    let reply = site.get("/profiles/search?q=quill").await;
    let body = reply.assert_status(StatusCode::OK);
    assert!(
        body["profiles"].as_array().unwrap().is_empty(),
        "deleted account appears before erase"
    );

    // After the outbox handler removes the row, still gone.
    site.run_outbox().await;
    let reply = site.get("/profiles/search?q=quill").await;
    let body = reply.assert_status(StatusCode::OK);
    assert!(body["profiles"].as_array().unwrap().is_empty());

    // moss still appears
    let reply = site.get("/profiles/search?q=moss").await;
    let body = reply.assert_status(StatusCode::OK);
    assert_eq!(body["profiles"].as_array().unwrap().len(), 1);
    assert_eq!(body["profiles"][0]["handle"], "moss.lark");
}

#[sqlx::test(migrations = false)]
async fn search_answer_matches_lookup_answer(pool: PgPool) {
    let site = Site::start(pool).await;
    site.put(
        account(1),
        &serde_json::json!({
            "handle": "quill.fern",
            "display_name": "Quill Fern",
            "bio": "Grows moss."
        }),
    )
    .await
    .assert_status(StatusCode::CREATED);

    let lookup = site.get("/profiles/quill.fern").await;
    let lookup_body = lookup.assert_status(StatusCode::OK).clone();

    let search = site.get("/profiles/search?q=quill").await;
    let search_body = search.assert_status(StatusCode::OK);
    let search_profile = &search_body["profiles"][0];

    assert_eq!(search_profile["account"], lookup_body["account"]);
    assert_eq!(search_profile["handle"], lookup_body["handle"]);
    assert_eq!(search_profile["display_name"], lookup_body["display_name"]);
    assert_eq!(search_profile["bio"], lookup_body["bio"]);
    assert_eq!(search_profile["created_at"], lookup_body["created_at"]);
    // No updated_at, no counts
    assert!(search_profile.get("updated_at").is_none());
    assert_no_count_keys(search_body);
}

#[sqlx::test(migrations = false)]
async fn search_cache_headers(pool: PgPool) {
    let site = Site::start(pool).await;
    site.put(
        account(1),
        &serde_json::json!({"handle": "quill.fern", "display_name": "Quill Fern"}),
    )
    .await
    .assert_status(StatusCode::CREATED);

    // A search that finds profiles
    let reply = site.get("/profiles/search?q=quill").await;
    reply.assert_status(StatusCode::OK);
    assert_eq!(reply.header("cache-control"), Some(PROFILE_CACHE));

    // A search that finds nothing (still 200)
    let reply = site.get("/profiles/search?q=zzzzz").await;
    reply.assert_status(StatusCode::OK);
    assert_eq!(reply.header("cache-control"), Some(PROFILE_CACHE));

    // A refusal
    let reply = site.get("/profiles/search?q=a").await;
    reply.assert_refused(StatusCode::BAD_REQUEST, "query_too_short", None);
    assert_eq!(reply.header("cache-control"), Some(PUBLIC_CACHE));
}
