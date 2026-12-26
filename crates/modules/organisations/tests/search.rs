//! Which public pages a reader with a pass is told of, by a search and by an id.

use crate::common;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use common::{Reply, Site, TestStanding, account};
use serde_json::json;
use sqlx::PgPool;

/// What a search answers a reader with a pass.
async fn search(site: &Site, query: &str) -> Reply {
    read(site, &format!("search?{query}")).await
}

async fn read(site: &Site, path: &str) -> Reply {
    let request = Request::get(format!("/organisations/{path}"))
        .header(ws_core::READING_PASS_HEADER, "any")
        .body(Body::empty());
    site.send(request.unwrap()).await
}

/// Verifies every organisation, each for a website of its own and later than
/// the one before it by name.
const VERIFY: &str = "WITH named AS (
         UPDATE organisations.organisations
         SET website = 'https://' || lower(split_part(name, ' ', 1)) || '.example',
             website_code = 'code'
         RETURNING id, name, website)
     INSERT INTO organisations.verified_websites
     SELECT website, id, to_timestamp(row_number() OVER (ORDER BY name)) FROM named";

#[sqlx::test]
async fn only_a_page_that_everyone_signed_in_reads_is_found(pool: PgPool) {
    let site = Site::start(pool).await;
    let org = site.org_of(1).await;
    let found = async |state: &str, shown: bool| {
        let acme = json!({"id": org, "name": "Acme", "website": "https://acme.example"});
        let named = read(&site, &format!("{org}/page")).await;
        if shown {
            assert_eq!(named.assert_status(StatusCode::OK), &acme, "{state}");
        } else {
            named.assert_refused(StatusCode::NOT_FOUND, "not_found");
        }
        let expected = if shown { vec![acme] } else { vec![] };
        let reply = search(&site, "q=acme").await;
        let page = json!({"organisations": expected, "next_cursor": null});
        assert_eq!(reply.assert_status(StatusCode::OK), &page, "{state}");
    };
    found("not verified", false).await;
    site.run(&[VERIFY]).await;
    found("verified", true).await;
    for path in ["search?q=acme".to_owned(), format!("{org}/page")] {
        let request = Request::get(format!("/organisations/{path}")).body(Body::empty());
        let visitor = site.send(request.unwrap()).await;
        visitor.assert_refused(StatusCode::UNAUTHORIZED, "sign_in_required");
    }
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
        // The ninth word does not count.
        (
            "mo%20mos%20moss%20mossy%20wo%20wor%20work%20works%20fern",
            vec!["Mossy Works"],
        ),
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
    let works = first.body["organisations"][0]["id"].as_str().unwrap();
    let works = format!("{works}/page");
    let closed = read(&site, &works).await;
    closed.assert_refused(StatusCode::NOT_FOUND, "not_found");
    site.run(&[
        "INSERT INTO organisations.members (organisation, account, role)
         SELECT id, decode(repeat('01', 16), 'hex'), 3
         FROM organisations.organisations WHERE name = 'Mossy Works'",
    ])
    .await;
    let both = search(&site, "q=moss").await;
    assert_eq!(both.column("organisations", "name").len(), 2);
    read(&site, &works).await.assert_status(StatusCode::OK);

    for (query, code) in [
        ("q=m", "query_too_short"),
        ("limit=1", "malformed"),
        ("q=moss&sort=handle", "malformed"),
    ] {
        let refused = search(&site, query).await;
        refused.assert_refused(StatusCode::BAD_REQUEST, code);
    }
}
