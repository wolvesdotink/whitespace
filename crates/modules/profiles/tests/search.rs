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
        (11, "cafe", "Caf\u{00e9}"),
    ];
    put_all(&site, &cases).await;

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
        (
            "Caf%65%CC%81",
            vec!["cafe"],
            "decomposed accent finds NFC name",
        ),
        ("%25%25", vec![], "percent signs are no wildcards"),
        ("__", vec![], "underscores are no wildcards"),
        ("r!", vec![], "a word of one character is no name search"),
        ("zzz", vec![], "no match"),
    ];

    for (query, mut expected, label) in search_cases {
        let reply = site
            .get(&format!("/profiles/search?q={query}&sort=handle"))
            .await;
        expected.sort_unstable();
        assert_eq!(handles(&reply), expected, "{label}");
        // Every answer, the empty ones too, may be cached as a profile is.
        assert_eq!(reply.header("cache-control"), Some(PROFILE_CACHE));
    }
}

#[sqlx::test(migrations = false)]
async fn search_deleted_inside_a_page(pool: PgPool) {
    let site = Site::start(pool).await;
    // 45 profiles of which 40 in a row are deleted: a walk finds the 5
    // live ones.
    for i in 1u8..=45 {
        TestStanding::add(&site.pool, account(i)).await;
        let handle = format!("srch{i:03}");
        put_all(&site, &[(i, handle.as_str(), "Searchable User")]).await;
    }
    for i in 2u8..=41 {
        TestStanding::delete(&site.pool, account(i)).await;
    }
    let live = ["srch045", "srch044", "srch043", "srch042", "srch001"];
    let first = "/profiles/search?q=Searchable&sort=newest&limit=1";
    assert_eq!(walk(&site, first).await, live);

    // With the 44 newest deleted and none erased yet, the first page holds the one live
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
        assert_eq!(handles(&reply), ["srch001"], "sort={sort}");
        assert!(reply.body["next_cursor"].is_null(), "sort={sort}");
    }
    site.run_outbox().await;
    assert_eq!(walk(&site, first).await, ["srch001"]);

    // A deleted account with live ones after it, where the last fetch
    // reaches the end of the matches and holds more than the page: the
    // walk still shows every live profile.
    for (i, handle) in [
        (46, "edge046"),
        (47, "edge047"),
        (48, "edge048"),
        (49, "edge049"),
    ] {
        TestStanding::add(&site.pool, account(i)).await;
        put_all(&site, &[(i, handle, "Edge Case")]).await;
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

/// Puts a profile for each `(seed, handle, name)`, ten seconds apart.
async fn put_all(site: &Site, profiles: &[(u8, &str, &str)]) {
    for &(seed, handle, name) in profiles {
        site.clock.advance(10);
        site.put(
            account(seed),
            &serde_json::json!({"handle": handle, "display_name": name}),
        )
        .await
        .assert_status(StatusCode::CREATED);
    }
}

/// The handles of one answer.
fn handles(reply: &Reply) -> Vec<String> {
    reply.assert_status(StatusCode::OK)["profiles"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["handle"].as_str().unwrap_or_default().to_owned())
        .collect()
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
        found.extend(handles(&reply));
        match reply.body["next_cursor"].as_str() {
            Some(c) => cursor = Some(c.to_owned()),
            None => return found,
        }
    }
    panic!("the walk of {first} did not end");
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
        // DEL (U+007F) is a control character.
        ("/profiles/search?q=ab%7Fcd", "malformed", "DEL in q"),
        // A ninth lexeme answers 400.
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
async fn both_orders_hold_over_the_pages(pool: PgPool) {
    let site = Site::start(pool).await;
    put_all(
        &site,
        &[
            (3, "charlie", "Test Person"),
            (1, "a_ice", "Test Person"),
            (4, "alice", "Test Person"),
            (2, "a.ice", "Test Person"),
            (5, "a1ice", "Test Person"),
        ],
    )
    .await;
    for (sort, rule, expected) in [
        (
            "newest",
            "Newest profile first.",
            ["a1ice", "a.ice", "alice", "a_ice", "charlie"],
        ),
        (
            "handle",
            "By handle, A to Z.",
            ["a.ice", "a1ice", "a_ice", "alice", "charlie"],
        ),
    ] {
        for limit in [2, 5] {
            let first = format!("/profiles/search?q=test&sort={sort}&limit={limit}");
            let reply = site.get(&first).await;
            assert_eq!(handles(&reply), expected[..limit], "{sort}");
            assert_eq!(reply.body["rule"], rule);
            assert_eq!(walk(&site, &first).await, expected, "{sort}");
        }
    }
}

#[sqlx::test(migrations = false)]
async fn search_answer_matches_lookup_answer(pool: PgPool) {
    let site = Site::start(pool).await;
    site.put(
        account(1),
        &serde_json::json!({
            "handle": "quill.fern",
            "display_name": "Quill Fern",
            "bio": "Grows moss.",
            "legal_notice": "Quill Fern, 1 Moss Lane"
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
    assert_eq!(lookup_body["legal_notice"], "Quill Fern, 1 Moss Lane");
    assert!(search_profile.get("legal_notice").is_none());
    assert_no_count_keys(search_body);
}
