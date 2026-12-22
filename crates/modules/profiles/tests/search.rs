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
    let cases: Vec<(u8, &str, &str)> = vec![
        (1, "quill.fern", "Quill Fern"),
        (2, "quilted", "Some Name"),
        (3, "moss.lark", "Moss Lark"),
        (4, "moonrise", "Fernanda Quill"),
        (5, "fern.gully", "Fern Gully"),
        (6, "alder", "Alder Moss"),
        (7, "jeanluc", "Jean-Luc Picard"),
        (8, "obrien", "Miles O'Brien"),
        // v2.0 stays one token in the simple parser.
        (9, "version2", "User v2.0"),
        (10, "urluser", "User http://example.com"),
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
        (
            "qui",
            vec!["quill.fern", "quilted", "moonrise"],
            "handle and name prefix",
        ),
        (
            "quill",
            vec!["quill.fern", "moonrise"],
            "exact handle prefix and name",
        ),
        (
            "Fern",
            vec!["quill.fern", "moonrise", "fern.gully"],
            "name word prefix",
        ),
        (
            "Quill+Fern",
            vec!["quill.fern", "moonrise"],
            "two word query",
        ),
        ("MOSS", vec!["moss.lark", "alder"], "case insensitive"),
        (
            "Jean-Luc",
            vec!["jeanluc"],
            "hyphen in query finds hyphenated name",
        ),
        (
            "O'Brien",
            vec!["obrien"],
            "apostrophe in query finds name with apostrophe",
        ),
        ("v2.0", vec!["version2"], "dot in query finds dotted name"),
        // URL-like queries answer 200 and find the profile whose name
        // holds that text (finding 1).
        (
            "http://example.com",
            vec!["urluser"],
            "URL-like query finds name",
        ),
        // The parser makes lexemes of these that hold `/`, `:` and `!`:
        // a query spliced into the search unquoted fails on them.
        ("http://example.com/a!b", vec![], "URL with a path"),
        ("foo.bar:8080", vec![], "host with a port"),
        ("!!!", vec![], "punctuation-only query"),
        ("zzz", vec![], "no match"),
    ];

    for (query, expected_handles, label) in &search_cases {
        let reply = site
            .get(&format!("/profiles/search?q={query}&sort=handle"))
            .await;
        let body = reply.assert_status(StatusCode::OK);
        // Every answer, the empty ones too, may be cached as a profile is.
        assert_eq!(reply.header("cache-control"), Some(PROFILE_CACHE));
        let handles: Vec<String> = body["profiles"]
            .as_array()
            .unwrap_or(&vec![])
            .iter()
            .map(|p| p["handle"].as_str().unwrap_or_default().to_owned())
            .collect();
        for expected in expected_handles {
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

    let reply = site.get("/profiles/search?q=r!&sort=handle").await;
    let body = reply.assert_status(StatusCode::OK);
    assert!(
        body["profiles"].as_array().unwrap().is_empty(),
        "q=r! must find nothing by name"
    );
}

#[sqlx::test(migrations = false)]
async fn search_wildcards_are_literal(pool: PgPool) {
    let site = Site::start(pool).await;
    let cases: Vec<(u8, &str, &str)> = vec![(1, "alder", "Alder Tree"), (2, "abc", "Abc Def")];
    for &(seed, handle, name) in &cases {
        site.put(
            account(seed),
            &serde_json::json!({"handle": handle, "display_name": name}),
        )
        .await
        .assert_status(StatusCode::CREATED);
    }

    // `%25%25` decodes to `%%` which must not match everything.
    let reply = site.get("/profiles/search?q=%25%25&sort=handle").await;
    let body = reply.assert_status(StatusCode::OK);
    assert!(
        body["profiles"].as_array().unwrap().is_empty(),
        "percent wildcards must not match"
    );

    // `__` (two underscores) must not match handles of length 2+ as a
    // LIKE wildcard would.
    let reply = site.get("/profiles/search?q=__&sort=handle").await;
    let body = reply.assert_status(StatusCode::OK);
    let handles: Vec<&str> = body["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| p["handle"].as_str())
        .collect();
    assert!(
        handles.is_empty(),
        "underscore wildcards must not match: {handles:?}"
    );
}

#[sqlx::test(migrations = false)]
async fn search_deleted_inside_a_page(pool: PgPool) {
    let site = Site::start(pool).await;

    let quill = account(99);
    site.put(
        quill,
        &serde_json::json!({"handle": "quill.fern", "display_name": "Quill Fern"}),
    )
    .await
    .assert_status(StatusCode::CREATED);
    TestStanding::add(&site.pool, quill).await;

    let reply = site.get("/profiles/search?q=quill").await;
    assert_eq!(
        reply.assert_status(StatusCode::OK)["profiles"]
            .as_array()
            .unwrap()
            .len(),
        1
    );

    TestStanding::delete(&site.pool, quill).await;
    let reply = site.get("/profiles/search?q=quill").await;
    assert!(
        reply.assert_status(StatusCode::OK)["profiles"]
            .as_array()
            .unwrap()
            .is_empty(),
        "deleted account appears before erase"
    );
    site.run_outbox().await;
    let reply = site.get("/profiles/search?q=quill").await;
    assert!(
        reply.assert_status(StatusCode::OK)["profiles"]
            .as_array()
            .unwrap()
            .is_empty()
    );

    // Create 45 profiles of which 40 in a row are deleted: a walk with
    // limit=1 must find all 5 live profiles with cursors that advance
    // past the deleted ones (finding 2).
    for i in 1u8..=45 {
        site.clock.advance(10);
        let acct = account(i);
        TestStanding::add(&site.pool, acct).await;
        site.put(
            acct,
            &serde_json::json!({
                "handle": format!("srch{i:03}"),
                "display_name": format!("Searchable User {i}")
            }),
        )
        .await
        .assert_status(StatusCode::CREATED);
    }

    // Delete accounts 2 through 41 (40 in a row).
    for i in 2u8..=41 {
        TestStanding::delete(&site.pool, account(i)).await;
    }

    let found = walk(&site, "/profiles/search?q=Searchable&sort=newest&limit=1").await;
    assert_eq!(found.len(), 5, "must find all 5 live profiles: {found:?}");

    // With the 44 newest deleted, the first page holds the one live
    // profile and no cursor: an empty page with a cursor would tell that
    // accounts were deleted, and which one it stopped at.
    for i in 42u8..=45 {
        TestStanding::delete(&site.pool, account(i)).await;
    }
    for sort in ["newest", "handle"] {
        let reply = site
            .get(&format!(
                "/profiles/search?q=Searchable&sort={sort}&limit=1"
            ))
            .await;
        let body = reply.assert_status(StatusCode::OK);
        assert_eq!(body["profiles"][0]["handle"], "srch001", "sort={sort}");
        assert!(body["next_cursor"].is_null(), "sort={sort}");
    }

    // A deleted account with live ones after it, where the last fetch
    // reaches the end of the matches and holds more than the page: the
    // walk still shows every live profile.
    for i in 46u8..=49 {
        site.clock.advance(10);
        TestStanding::add(&site.pool, account(i)).await;
        site.put(
            account(i),
            &serde_json::json!({"handle": format!("edge{i:03}"), "display_name": "Edge Case"}),
        )
        .await
        .assert_status(StatusCode::CREATED);
    }
    TestStanding::delete(&site.pool, account(47)).await;
    for sort in ["newest", "handle"] {
        let mut found = walk(
            &site,
            &format!("/profiles/search?q=Edge&sort={sort}&limit=1"),
        )
        .await;
        found.sort();
        assert_eq!(found, ["edge046", "edge048", "edge049"], "sort={sort}");
    }
}

/// The handles of every page of a search, walked by cursor to its end.
async fn walk(site: &Site, first: &str) -> Vec<String> {
    let mut found: Vec<String> = Vec::new();
    let mut cursor: Option<String> = None;
    for _ in 0..60 {
        let url = match &cursor {
            Some(c) => format!("{first}&cursor={c}"),
            None => first.to_owned(),
        };
        let reply = site.get(&url).await;
        let body = reply.assert_status(StatusCode::OK);
        for p in body["profiles"].as_array().unwrap() {
            found.push(p["handle"].as_str().unwrap_or_default().to_owned());
        }
        match body["next_cursor"].as_str() {
            Some(c) => cursor = Some(c.to_owned()),
            None => return found,
        }
    }
    panic!("the walk of {first} did not end");
}

#[sqlx::test(migrations = false)]
async fn search_decomposed_accent_finds_nfc_name(pool: PgPool) {
    let site = Site::start(pool).await;
    site.put(
        account(1),
        &serde_json::json!({"handle": "cafe", "display_name": "Caf\u{00e9}"}),
    )
    .await
    .assert_status(StatusCode::CREATED);

    let reply = site
        .get("/profiles/search?q=Caf%65%CC%81&sort=handle")
        .await;
    let body = reply.assert_status(StatusCode::OK);
    let handles: Vec<&str> = body["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|p| p["handle"].as_str())
        .collect();
    assert!(
        handles.contains(&"cafe"),
        "decomposed accent must find NFC name: {handles:?}"
    );
}

#[sqlx::test(migrations = false)]
async fn search_refuses_bad_input(pool: PgPool) {
    let site = Site::start(pool).await;

    site.put(
        account(1),
        &serde_json::json!({"handle": "abcdef", "display_name": "Test"}),
    )
    .await
    .assert_status(StatusCode::CREATED);

    let table: Vec<(&str, &str, &str)> = vec![
        // Bad input (finding 4).
        ("/profiles/search?q=ab%00cd", "malformed", "NUL in q"),
        ("/profiles/search?q=ab%ZZcd", "malformed", "bad percent"),
        (
            "/profiles/search?q=%ff%fe",
            "malformed",
            "invalid UTF-8 in q",
        ),
        (
            "/profiles/search?q=test&cursor=%ff%fe",
            "invalid_cursor",
            "invalid UTF-8 in cursor",
        ),
        // DEL (U+007F) is a control character (finding 5).
        ("/profiles/search?q=ab%7Fcd", "malformed", "DEL in q"),
        // A ninth lexeme answers 400 (finding 4).
        (
            "/profiles/search?q=aa+bb+cc+dd+ee+ff+gg+hh+ii",
            "malformed",
            "ninth lexeme",
        ),
        // Short and long queries.
        ("/profiles/search?q=a", "query_too_short", "one character"),
        ("/profiles/search?q=", "query_too_short", "empty"),
        // Missing q.
        ("/profiles/search", "malformed", "missing q"),
        // Unknown parameter.
        (
            "/profiles/search?q=test&foo=bar",
            "malformed",
            "unknown param",
        ),
        // Duplicate parameter.
        (
            "/profiles/search?q=test&q=other",
            "malformed",
            "duplicate q",
        ),
        // Bad sort.
        (
            "/profiles/search?q=test&sort=random",
            "invalid_sort",
            "bad sort",
        ),
        // Bad limit.
        (
            "/profiles/search?q=test&limit=0",
            "invalid_limit",
            "limit 0",
        ),
        (
            "/profiles/search?q=test&limit=51",
            "invalid_limit",
            "limit 51",
        ),
        (
            "/profiles/search?q=test&limit=abc",
            "invalid_limit",
            "limit abc",
        ),
        // Bad cursor.
        (
            "/profiles/search?q=test&cursor=zzzz",
            "invalid_cursor",
            "bad cursor",
        ),
    ];

    for (url, code, label) in &table {
        let reply = site.get(url).await;
        reply.assert_refused(StatusCode::BAD_REQUEST, code, None);
        if label == &"one character" {
            assert_eq!(reply.header("cache-control"), Some(PUBLIC_CACHE), "{label}");
        }
    }

    // Just at the minimum: 2 characters.
    let reply = site.get("/profiles/search?q=ab").await;
    reply.assert_status(StatusCode::OK);

    // Too long: 101 characters.
    let long_q = "a".repeat(101);
    let reply = site.get(&format!("/profiles/search?q={long_q}")).await;
    reply.assert_refused(StatusCode::BAD_REQUEST, "malformed", None);

    // Eight lexemes: accepted.
    let reply = site.get("/profiles/search?q=aa+bb+cc+dd+ee+ff+gg+hh").await;
    reply.assert_status(StatusCode::OK);
}

#[sqlx::test(migrations = false)]
async fn search_newest_order_with_pagination(pool: PgPool) {
    let site = Site::start(pool).await;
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
    assert!(search_profile.get("updated_at").is_none());
    assert_no_count_keys(search_body);
}
