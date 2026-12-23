//! Who a search by name finds, and how it reads on.

mod common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::{Reply, Site, TestStanding, account};
use serde_json::json;
use sqlx::PgPool;

/// What a search answers a reader with a pass.
async fn search(site: &Site, query: &str) -> Reply {
    let request = Request::get(format!("/organisations/search?{query}"))
        .header(ws_core::READING_PASS_HEADER, "any")
        .body(Body::empty());
    site.send(request.unwrap()).await
}

/// Verifies every organisation, each for a website of its own and later than
/// the one before it by name.
const VERIFY: &str = "INSERT INTO organisations.verified_websites
     SELECT 'https://' || lower(split_part(name, ' ', 1)) || '.example', id,
            to_timestamp(row_number() OVER (ORDER BY name))
     FROM organisations.organisations";

#[sqlx::test]
async fn only_a_page_that_everyone_signed_in_reads_is_found(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = site.org_of(1).await;
    let found = async |state: &str, shown: bool| {
        let acme = json!({"id": org, "name": "Acme", "website": "https://acme.example"});
        let expected = if shown { vec![acme] } else { vec![] };
        let reply = search(&site, "q=acme").await;
        let page = json!({"organisations": expected, "next_cursor": null});
        assert_eq!(reply.assert_status(StatusCode::OK), &page, "{state}");
    };
    found("not verified", false).await;
    site.run(&[VERIFY]).await;
    found("verified", true).await;
    let request = Request::get("/organisations/search?q=acme").body(Body::empty());
    let visitor = site.send(request.unwrap()).await;
    visitor.assert_refused(StatusCode::UNAUTHORIZED, "sign_in_required");
    site.run(&["UPDATE organisations.organisations SET removed_by = ARRAY['\\x01'::bytea]"])
        .await;
    found("removed by a moderator", false).await;
    site.run(&["UPDATE organisations.organisations SET removed_by = '{}'"])
        .await;
    site.ask("DELETE", account(1), &format!("/{org}")).await;
    found("closed", false).await;
}

#[sqlx::test]
async fn a_search_matches_the_start_of_every_word_and_reads_on(pool: PgPool) {
    let site = Site::start(pool).await;
    for (owner, name) in [(1, "Moss North"), (2, "Mossy Works"), (3, "Würth")] {
        let owner = site.person(owner).await;
        let made = site.create(owner, name, "", 1).await;
        made.assert_status(StatusCode::CREATED);
    }
    site.run(&[VERIFY]).await;
    for (query, names) in [
        ("NOR%20mos", vec!["Moss North"]),
        ("w%C3%9C", vec!["Würth"]),
        ("oss", vec![]),
        ("!!", vec![]),
        ("moss'%20%7C%20w:*", vec!["Mossy Works", "Moss North"]),
    ] {
        let reply = search(&site, &format!("q={query}")).await;
        assert_eq!(reply.column("organisations", "name"), names, "{query}");
    }

    let first = search(&site, "q=moss&limit=1").await;
    let cursor = first.body["next_cursor"].as_str().unwrap();
    let second = search(&site, &format!("q=moss&limit=1&cursor={cursor}")).await;
    assert_eq!(first.column("organisations", "name"), ["Mossy Works"]);
    assert_eq!(second.column("organisations", "name"), ["Moss North"]);
    assert!(second.body["next_cursor"].is_null());

    // The pages whose only owner's account is closed go, and no cursor tells of
    // them. An open owner beside a closed one keeps the page.
    for owner in [2, 3] {
        TestStanding::close(&site.pool, account(owner)).await;
    }
    site.run(&["UPDATE organisations.organisations SET name = 'Moss' WHERE name = 'Würth'"])
        .await;
    let only = search(&site, "q=moss&limit=1").await;
    assert_eq!(only.column("organisations", "name"), ["Moss North"]);
    assert!(only.body["next_cursor"].is_null());
    site.run(&[
        "INSERT INTO organisations.members (organisation, account, role)
         SELECT id, decode(repeat('01', 16), 'hex'), 3
         FROM organisations.organisations WHERE name = 'Mossy Works'",
    ])
    .await;
    let both = search(&site, "q=moss").await;
    assert_eq!(both.column("organisations", "name").len(), 2);

    for (query, code) in [
        ("q=m", "query_too_short"),
        ("limit=1", "malformed"),
        ("q=a%20b%20c%20d%20e%20f%20g%20h%20i", "malformed"),
        ("q=moss&sort=handle", "malformed"),
    ] {
        let refused = search(&site, query).await;
        refused.assert_refused(StatusCode::BAD_REQUEST, code);
    }
}
